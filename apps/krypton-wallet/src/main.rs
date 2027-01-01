// A desktop app: no console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! krypton-wallet: desktop wallet with a local web interface.
//!
//! The UI is served on 127.0.0.1 only and every API call needs a random session
//! token that is passed to the browser in the URL fragment (never sent to a server).

use anyhow::{Context, Result, anyhow};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use clap::Parser;
use krypton_core::Network;
use krypton_core::address::Address;
use krypton_core::emission::parse_amount;
use krypton_crypto::kdf::Argon2Params;
use krypton_light::client::NodeClient;
use krypton_wallet_core::{ChainSource, DEFAULT_FEE, Wallet, keys};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(not(target_os = "macos"))]
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

mod assets;
mod board;
mod centers;
mod coins;
mod console;
mod contacts;
#[cfg(target_os = "macos")]
#[path = "../macos/handoff.rs"]
mod handoff;
mod i18n;
mod incoming;
mod locks;
mod market_link;
mod news;
mod node;
mod proxy;
#[cfg(not(target_os = "macos"))]
mod resume;
mod swaps;
mod tor;
mod trades;
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod update;
mod vault;
mod verified;

/// The project's public mainnet node (genoryn.io explorer and light wallets).
const PUBLIC_NODE: &str = "https://genoryn.io";

#[cfg(target_os = "macos")]
const UI: &str = include_str!(concat!(env!("OUT_DIR"), "/mac.html"));
#[cfg(not(target_os = "macos"))]
const UI: &str = include_str!("ui.html");

/// The page's scripts and style sheets with this version in their address: the window keeps
/// them for a day, and after an update it must load the new ones at once.
fn versioned(page: &str) -> String {
    let mut out = String::with_capacity(page.len() + 512);
    let mut rest = page;
    while let Some(i) = rest.find("=\"/assets/") {
        let (head, tail) = rest.split_at(i + 2);
        out.push_str(head);
        let end = tail.find('"').unwrap_or(tail.len());
        let path = &tail[..end];
        out.push_str(path);
        if (path.ends_with(".js") || path.ends_with(".css")) && !path.contains('?') {
            out.push_str(concat!("?v=", env!("CARGO_PKG_VERSION")));
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod page_tests {
    #[tokio::test]
    async fn the_desktop_order_book_script_is_embedded_and_served() {
        let src = concat!("/assets/order-book.js?v=", env!("CARGO_PKG_VERSION"));
        assert!(super::versioned(super::UI).contains(&format!("src=\"{src}\"")));
        let response = super::asset(axum::extract::Path("order-book.js".into())).await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        assert_eq!(
            body.as_ref(),
            include_bytes!("../../../design/assets/order-book.js")
        );
    }

    #[test]
    fn scripts_and_style_sheets_carry_the_version() {
        let v = super::versioned(
            r#"<link href="/assets/fx.css"><script src="/assets/netmap3d.js"></script><img src="/assets/a.svg"><a href="/assets/x.js?v=1">"#,
        );
        let want = concat!("?v=", env!("CARGO_PKG_VERSION"));
        assert!(v.contains(&format!("/assets/fx.css{want}\"")));
        assert!(v.contains(&format!("/assets/netmap3d.js{want}\"")));
        assert!(v.contains(r#"/assets/a.svg""#) && v.contains(r#"/assets/x.js?v=1""#));
        assert!(super::versioned(super::UI).contains(&format!("/assets/netmap3d.js{want}")));
    }

    #[test]
    fn every_wallet_turns_its_node_on_once() {
        use super::{full_default, node};
        let load = |j: &str| -> super::Settings { serde_json::from_str(j).unwrap() };
        const M: super::Network = super::Network::Mainnet;
        let plenty = 100 << 30;
        let mut s = load(r#"{"mode":"light","nodes":["https://genoryn.io"]}"#);
        assert_eq!(full_default(&mut s, plenty, M), node::NOTICE_FULL);
        assert!(s.mode == "full" && s.full_default_applied);
        // Once: an owner who went back to light mode stays there.
        s.mode = "light".into();
        assert_eq!(full_default(&mut s, plenty, M), 0);
        assert_eq!(s.mode, "light");
        // Too little disk for the chain: light, and the page says why.
        let mut s = load(r#"{"mode":"light","nodes":[]}"#);
        assert_eq!(full_default(&mut s, 1 << 30, M), node::NOTICE_NO_ROOM);
        assert!(s.mode == "light" && s.full_default_applied);
        // Behind Tor the node would show this computer's address: left alone.
        let mut s = load(r#"{"mode":"light","nodes":[],"proxy":"socks5h://127.0.0.1:9050"}"#);
        assert_eq!(full_default(&mut s, plenty, M), 0);
        assert!(s.mode == "light" && s.full_default_applied);
        let mut s = load(r#"{"mode":"light","nodes":[],"proxy":"  "}"#);
        assert_eq!(full_default(&mut s, plenty, M), node::NOTICE_FULL);
        // A devnet (a private chain on this computer) is left as it is.
        let mut s = load(r#"{"mode":"light","nodes":[]}"#);
        assert_eq!(full_default(&mut s, plenty, super::Network::Devnet), 0);
        assert!(s.mode == "light" && s.full_default_applied);
        assert!(super::helps(super::Network::Testnet) && !super::helps(super::Network::Devnet));
    }
}

async fn asset(axum::extract::Path(p): axum::extract::Path<String>) -> Response {
    match assets::get(&p) {
        Some((b, ct)) => (
            [
                (header::CONTENT_TYPE, ct),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            b,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Parser)]
#[command(
    name = "krypton-wallet",
    version,
    about = "Genoryn Krypton desktop wallet"
)]
struct Args {
    #[arg(long, default_value = "mainnet")]
    network: String,
    /// Port for the local interface (0 = random)
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Do not open a browser window
    #[arg(long)]
    no_browser: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    /// "light" (remote nodes, verified locally) or "full" (own node)
    mode: String,
    nodes: Vec<String>,
    /// Install signed updates as soon as they are found (otherwise offer them).
    #[serde(default)]
    auto_update: bool,
    /// The owner has set `auto_update` themselves. Until then updates install by
    /// themselves (from 1.0.43): a wallet that is never updated misses security fixes.
    #[serde(default)]
    auto_update_chosen: bool,
    /// Bitcoin connection for swaps: `esplora:<url>` or `rpc:<url>` (default per network).
    #[serde(default)]
    btc_backend: Option<String>,
    /// Bitcoin network for swaps (`bitcoin`, `signet`, `regtest`); default per GNR network.
    #[serde(default)]
    btc_network: Option<String>,
    /// Report completed swaps (amounts, hash lock and the bitcoin contract) for the market price.
    #[serde(default)]
    share_prices: Option<bool>,
    /// Let other nodes connect to our own node (helps the network). On unless the owner
    /// turned it off (1.0.65; before, off unless turned on).
    #[serde(default)]
    accept_peers: Option<bool>,
    /// Open the node's port on the home router (NAT-PMP or UPnP). On unless turned off.
    #[serde(default)]
    portmap: Option<bool>,
    /// 1.0.65 turned this wallet's own full node on once (or found too little disk for it).
    #[serde(default)]
    full_default_applied: bool,
    /// Language of the page ("en", "de", ...); None until the first start has chosen one.
    #[serde(default)]
    language: Option<String>,
    /// SOCKS5 proxy for the wallet's own connections (`socks5h://host:port`, e.g. Tor on
    /// another computer) while no private mode is on; used at once. None or empty: direct.
    #[serde(default)]
    proxy: Option<String>,
    /// How many hours an unlocked wallet stays open: 1 or 24 (None or anything else: 24).
    /// Longer times live in the wallet file ([`vault::LONG_LOCK_KEY`]). Changed only through
    /// `/api/auto-lock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lock_hours: Option<u64>,
    #[cfg(not(target_os = "macos"))]
    /// The miner pauses a graphics card at this temperature in °C until it is 5 °C cooler
    /// (0: no limit); None: [`MINER_MAX_TEMP`]. Changed only with a start of the miner.
    #[serde(default)]
    miner_max_temp: Option<u32>,
    /// Preference only. A matching encrypted run approval is also required at unlock.
    #[cfg(not(target_os = "macos"))]
    #[serde(default)]
    miner_restart: Option<bool>,
    /// Preserve the old opt-out on downgrade. This version has no embedded chat.
    #[serde(default, rename = "talks_off")]
    legacy_chat_disabled: bool,
}

/// The miner's temperature limit unless the owner chose another one (°C).
#[cfg(not(target_os = "macos"))]
const MINER_MAX_TEMP: u32 = 85;

/// The temperature limits the owner can choose (°C), besides 0 (none).
#[cfg(not(target_os = "macos"))]
const MINER_TEMPS: std::ops::RangeInclusive<u32> = 50..=100;

/// Whether a miner of version `v` ("1.0.67") takes `--max-temp`.
#[cfg(not(target_os = "macos"))]
fn miner_knows_max_temp(v: &str) -> bool {
    update::newer(v, "1.0.66")
}

/// One device of the running miner, as its status line reports it.
#[cfg(not(target_os = "macos"))]
#[derive(Default, Clone, Serialize)]
struct MinerDevice {
    name: String,
    hashrate: f64,
    /// Temperature (°C) and power draw (W), where the miner can read them (NVIDIA cards).
    temp_c: Option<f64>,
    power_w: Option<f64>,
    /// Waits to cool down below the temperature limit.
    paused: bool,
    /// Failed (e.g. a solution the CPU check refused): it mines no more until the miner
    /// starts again, while the other devices go on.
    failed: bool,
}

/// The devices of a status line of the miner (at most 64, names cut to 120 characters).
#[cfg(not(target_os = "macos"))]
fn miner_devices(v: &Value) -> Vec<MinerDevice> {
    let num = |x: &Value| x.as_f64().filter(|f| f.is_finite() && *f >= 0.0);
    v.as_array()
        .map(|a| {
            a.iter()
                .take(64)
                .map(|d| MinerDevice {
                    name: d["name"].as_str().unwrap_or("").chars().take(120).collect(),
                    hashrate: num(&d["hashrate_hs"]).unwrap_or(0.0),
                    temp_c: num(&d["temp_c"]),
                    power_w: num(&d["power_w"]),
                    paused: d["paused"].as_bool().unwrap_or(false),
                    failed: d["failed"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The environment variables the miner reads (its `--address` and `--node`). They are
/// cleared for the miners this wallet starts: one left in the environment would decide
/// where their rewards go, or which node gives them work.
#[cfg(not(target_os = "macos"))]
const MINER_ENV: [&str; 4] = [
    "KRYPTON_MINER_ADDRESS",
    "KRYPTON_NODE",
    "KRYPTON_CUDA_KERNEL",
    "KRYPTON_CUDA_LANES",
];

#[cfg(not(target_os = "macos"))]
fn clear_miner_env(cmd: &mut Command) {
    for v in MINER_ENV {
        cmd.env_remove(v);
    }
}

/// Whether the miner's `start` line says it pays `addr` (the full address this wallet
/// started it for): it names the short form of the address it mines to.
#[cfg(not(target_os = "macos"))]
fn miner_pays(start: &Value, addr: &str) -> bool {
    let Ok(want) = krypton_core::address::Address::decode(addr) else {
        return false;
    };
    start["address"].as_str() == Some(want.short().as_str())
}

#[cfg(not(target_os = "macos"))]
#[derive(Default, Clone, Serialize)]
struct MinerStats {
    running: bool,
    backend: String,
    hashrate: f64,
    blocks: u64,
    shares: u64,
    /// Solutions the node refused this run (stale work, or a node that could not check them).
    rejected: u64,
    uptime_secs: u64,
    /// Unix time of the last share the node accepted, 0 before the first.
    last_share_at: u64,
    device: String,
    last: String,
    /// This miner's fraction of the network hashrate and the GNR/day it implies.
    network_fraction: f64,
    expected_per_day: f64,
    /// Name of the wallet the miner pays, filled in per request.
    wallet: String,
    /// The miner's last error line (why it stopped, e.g. no usable GPU).
    error: String,
    /// Each device: hashrate, temperature, power draw, paused to cool down.
    devices: Vec<MinerDevice>,
    /// Power draw of the devices that report it, in W (None: no device does).
    power_w: Option<f64>,
    /// The temperature limit the miner runs with (°C, 0: none).
    max_temp: u32,
    /// A limit is set, but no graphics card's temperature can be read: it does nothing.
    temp_unreadable: bool,
    /// The miner said it pays another address than this wallet started it for: it was
    /// stopped and is not started again by itself (that address, for the message).
    #[serde(skip)]
    wrong_payee: Option<String>,
}

/// When the miner was last started, and how many times in a row it stopped within a
/// minute of starting (then the watchdog gives up and shows the reason).
#[cfg(not(target_os = "macos"))]
static MINER_RUN: Mutex<(Option<std::time::Instant>, u32)> = Mutex::new((None, 0));

struct App {
    network: Network,
    dir: PathBuf,
    token: String,
    settings: Mutex<Settings>,
    wallet: Mutex<Option<Wallet>>,
    busy: Mutex<String>,
    /// How far a payment that merges notes first has come, while it runs (the page draws
    /// it; `busy` says the same in a sentence).
    progress: Mutex<Option<krypton_wallet_core::SendProgress>>,
    node: Mutex<Option<Child>>,
    #[cfg(not(target_os = "macos"))]
    miner: Mutex<Option<Child>>,
    /// The miner the user asked for (address, device, CPU cap) until they press Stop: the
    /// watchdog restarts it if its process ends (a GPU reset, a crash).
    #[cfg(not(target_os = "macos"))]
    miner_want: Mutex<Option<(String, String, u32)>>,
    #[cfg(not(target_os = "macos"))]
    miner_stats: Arc<Mutex<MinerStats>>,
    /// Unpaid rewards of this wallet's owner, refreshed with every sync.
    account: Mutex<Option<krypton_light::client::MinerAccount>>,
    last_error: Mutex<String>,
    quit: tokio::sync::Notify,
    /// A newer signed release, if one was found.
    update: Mutex<Option<update::Available>>,
    update_status: Mutex<String>,
    /// All wallets of this network; `wallet` above holds the active one when unlocked.
    vault: vault::Vault,
    /// Last "where does my short address resolve" check: (short, when, result).
    published: Mutex<Option<(String, std::time::Instant, Value)>>,
    /// Bounded pool cache and read-only receipt preview.
    incoming: incoming::Monitor,
    /// The way to the window thread, when this wallet has native windows: it opens a
    /// section in a window of its own, or shows the main window again.
    ui: Mutex<Option<UiHook>>,
    /// A single, expiring website suggestion. Never written to disk.
    market_inbox: Mutex<market_link::Inbox>,
}

/// What the window thread can be asked for. (Native windows exist on Windows and macOS;
/// elsewhere the wallet runs in the system browser and nothing reads these.)
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum UiCmd {
    /// A section in a window of its own (one of [`WINDOW_TABS`]).
    Open(String),
    /// The main window, shown again and brought to the front.
    ShowMain,
}

/// Hands a request to the window thread; false when that thread is gone.
type UiHook = Box<dyn Fn(UiCmd) -> bool + Send + Sync>;

/// The sections a window can be opened for: the page's tabs.
const WINDOW_TABS: &[&str] = &[
    "wallet",
    "history",
    "swap",
    "market",
    "publish",
    "swaps",
    "trades",
    #[cfg(not(target_os = "macos"))]
    "mining",
    "network",
    "netmap",
    "node",
    "settings",
    "console",
    "security",
    "about",
    "contacts",
    "refunds",
    "vaults",
    "privacy",
    "dev",
    "news",
    "guide",
];

/// Where a window was, so that it opens there again: its outer position and inner size
/// in physical pixels, and whether it was maximized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Geo {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    #[serde(default)]
    max: bool,
}

/// A monitor's rectangle in physical pixels.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Screen {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Geo {
    /// The place as it can be used now. `None` when no monitor shows the part of the
    /// title bar a hand takes hold of (the monitor it was on is gone); otherwise the same
    /// place, no larger than that monitor.
    pub(crate) fn on(self, screens: &[Screen]) -> Option<Geo> {
        let (px, py) = (self.x.saturating_add(80), self.y.saturating_add(14));
        let s = screens.iter().find(|s| {
            px >= s.x
                && px < s.x.saturating_add(s.w as i32)
                && py >= s.y
                && py < s.y.saturating_add(s.h as i32)
        })?;
        (self.w >= 240 && self.h >= 240).then_some(Geo {
            w: self.w.min(s.w),
            h: self.h.min(s.h),
            ..self
        })
    }
}

/// What this wallet remembers of its windows (`windows.json`): where each one was, by name
/// ("main", or a section), and which sections were in windows of their own. Those open
/// again at the next start, so the screens look as they were left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Windows {
    #[serde(default)]
    places: std::collections::HashMap<String, Geo>,
    #[serde(default)]
    open: Vec<String>,
}

/// Reads `windows.json`. Only this wallet's windows are kept (the main one and its
/// sections, each section once); a file that cannot be read is no memory at all.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn load_windows(dir: &std::path::Path) -> Windows {
    let mut w = std::fs::read(dir.join("windows.json"))
        .ok()
        .filter(|b| b.len() <= 64 << 10)
        .and_then(|b| serde_json::from_slice::<Windows>(&b).ok())
        .unwrap_or_default();
    w.places
        .retain(|k, _| k == "main" || WINDOW_TABS.contains(&k.as_str()));
    let mut open: Vec<String> = Vec::new();
    for t in std::mem::take(&mut w.open) {
        if WINDOW_TABS.contains(&t.as_str()) && !open.contains(&t) {
            open.push(t);
        }
    }
    w.open = open;
    w
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn save_windows(dir: &std::path::Path, w: &Windows) {
    if let Ok(b) = serde_json::to_vec(w) {
        let _ = std::fs::write(dir.join("windows.json"), b);
    }
}

/// The node's pending transactions as (all fetched, ids still in the pool). The whole
/// pool is downloaded, a bounded number of new transactions per round, so the node
/// cannot tell which of them a wallet is interested in.
pub(crate) type Pool = (
    Vec<krypton_core::types::Transaction>,
    Vec<krypton_core::Hash32>,
);

impl App {
    /// File of the active wallet.
    fn wallet_path(&self) -> PathBuf {
        let id = self.vault.active_id();
        self.vault
            .path(&self.dir, &id)
            .unwrap_or_else(|| self.dir.join("wallet.krypton"))
    }
    fn settings_path(&self) -> PathBuf {
        self.dir.join("wallet-settings.json")
    }
    fn local_node(&self) -> String {
        format!("http://127.0.0.1:{}", self.network.params().rpc_port)
    }
    fn sources(&self) -> Result<Vec<NodeClient>> {
        let s = self.settings.lock().clone();
        // Full-node mode reads from the own node once it has caught up; until then (a new
        // node syncs for a while) from the light-mode nodes, so the wallet keeps working.
        // Behind a proxy (Tor) it keeps reading and sending through the light-mode nodes over
        // it: the own node would relay its transactions from this computer's address.
        #[cfg(target_os = "macos")]
        let urls = {
            if s.mode == "full"
                && !proxied(&s)
                && let Some(c) = handoff::local(self)
            {
                return Ok(vec![c]);
            }
            let mut light = s.nodes;
            light.retain(|u| {
                !node::is_local(u, self.network.params().rpc_port)
                    && (!proxy::active() || !centers::on_this_computer(u))
            });
            anyhow::ensure!(!light.is_empty(), "no eligible light source");
            light
        };
        #[cfg(not(target_os = "macos"))]
        let urls = if s.mode == "full" && node::synced() && !proxied(&s) {
            vec![self.local_node()]
        } else {
            s.nodes
        };
        // Through Tor a new circuit can take a minute and a connection sometimes fails.
        let slow = proxy::private();
        urls.iter()
            .map(|u| {
                let c = if slow && !centers::on_this_computer(u) {
                    NodeClient::slow_link(u)?
                } else {
                    NodeClient::new(u)?
                };
                #[cfg(target_os = "macos")]
                let c = handoff::public(c);
                Ok(c)
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    fn miner_running(&self) -> bool {
        false
    }
    #[cfg(not(target_os = "macos"))]
    fn miner_running(&self) -> bool {
        self.miner
            .lock()
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }
    /// Every node a short address should resolve on: the public node(s), the configured
    /// light-mode nodes and this computer's own node when it runs.
    fn publish_targets(&self) -> Vec<String> {
        let s = self.settings.lock().clone();
        let mut urls: Vec<String> = Vec::new();
        if self.network == Network::Mainnet {
            urls.push(PUBLIC_NODE.into());
        }
        urls.extend(
            s.nodes
                .iter()
                .map(|u| u.trim().trim_end_matches('/').to_string()),
        );
        let own = self
            .node
            .lock()
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none());
        if s.mode == "full" || own {
            urls.push(self.local_node());
        }
        let mut seen = std::collections::HashSet::new();
        urls.retain(|u| !u.is_empty() && seen.insert(u.clone()));
        urls
    }
    fn node_label(&self, url: &str) -> String {
        if url == self.local_node() {
            "your node".into()
        } else {
            url.trim_start_matches("https://")
                .trim_start_matches("http://")
                .to_string()
        }
    }
    fn save_settings(&self) -> Result<()> {
        write_settings(
            &self.settings_path(),
            &serde_json::to_vec_pretty(&*self.settings.lock())?,
        )
    }
}

/// The settings file, replaced whole: a full disk or a crash never leaves half a file (the
/// wallet would start with the defaults, without the owner's proxy).
fn write_settings(path: &std::path::Path, b: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// A wallet of this network runs a node that helps it by default (lets other nodes in, asks
/// the router). Not on a devnet: a private chain on one computer.
pub(crate) fn helps(network: Network) -> bool {
    network != Network::Devnet
}

/// The wallet's connections go through a proxy (Tor), or will from the next start.
pub(crate) fn proxied(s: &Settings) -> bool {
    proxy::active() || s.proxy.as_deref().is_some_and(|p| !p.trim().is_empty())
}

struct Multi(Vec<NodeClient>);
impl ChainSource for Multi {
    fn tip_height(&self) -> Result<u64> {
        let mut last = Err(anyhow!("no node reachable"));
        for c in &self.0 {
            match c.tip_height() {
                Ok(h) => return Ok(h),
                Err(e) => last = Err(e),
            }
        }
        last
    }
    fn header(&self, h: u64) -> Result<krypton_core::BlockHeader> {
        ChainSource::header(self.first()?, h)
    }
    fn compact_blocks(&self, f: u64, c: u32) -> Result<Vec<krypton_light::CompactBlock>> {
        // Never report an interrupted scan as a successful sync.
        #[cfg(target_os = "macos")]
        anyhow::ensure!(!vault::lock_pending(), "wallet locking");
        ChainSource::compact_blocks(self.first()?, f, c)
    }
    fn frontier(&self, h: u64) -> Result<krypton_core::tree::Frontier> {
        ChainSource::frontier(self.first()?, h)
    }
    fn witness(&self, p: u64) -> Result<(Vec<krypton_crypto::Digest>, krypton_crypto::Digest)> {
        ChainSource::witness(self.first()?, p)
    }
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&krypton_core::BlockHeader>,
    ) -> Result<Option<krypton_core::BlockHeader>> {
        ChainSource::verified_tip(self.first()?, params, pow, known)
    }
    fn header_in(
        &self,
        h: &krypton_core::BlockHeader,
        tip: &krypton_core::BlockHeader,
    ) -> Result<bool> {
        ChainSource::header_in(self.first()?, h, tip)
    }
    fn tip_work(&self, tip: &krypton_core::BlockHeader) -> Result<Option<u128>> {
        ChainSource::tip_work(self.first()?, tip)
    }
    fn mempool_ids(&self) -> Result<Option<Vec<krypton_core::Hash32>>> {
        ChainSource::mempool_ids(self.first()?)
    }
    fn submit(&self, tx: &krypton_core::Transaction) -> Result<krypton_core::Hash32> {
        // Pin one relay for the entire confirmation. The wallet core persists
        // signed bytes for recovery from an uncertain submission.
        #[cfg(target_os = "macos")]
        {
            let c = self.first()?;
            ChainSource::submit(c, tx)
        }
        #[cfg(not(target_os = "macos"))]
        krypton_light::submit_outcome(self.0.iter().map(|c| ChainSource::submit(c, tx)).collect())
    }
    fn privacy(&self) -> u8 {
        proxy::mode().rank()
    }
}
// Only independent read-only preflight requests may overlap. At most one
// extra worker, joined before the next pair. A worker failure aborts the check.
// Never race submissions, skip a configured node, or accept just the first reply.
fn payment_reads<T: Sync, R: Send>(
    nodes: &[T],
    parallel: bool,
    read: impl Fn(&T) -> R + Sync,
) -> Result<Vec<R>> {
    if !parallel || nodes.len() < 2 {
        return Ok(nodes.iter().map(read).collect());
    }
    let mut out = Vec::with_capacity(nodes.len());
    for pair in nodes.chunks(2) {
        if let [first, second] = pair {
            std::thread::scope(|scope| -> Result<()> {
                let worker = std::thread::Builder::new().spawn_scoped(scope, || read(second))?;
                out.push(read(first));
                out.push(
                    worker
                        .join()
                        .map_err(|_| anyhow!("node check interrupted"))?,
                );
                Ok(())
            })?;
        } else {
            out.push(read(&pair[0]));
        }
    }
    Ok(out)
}

impl Multi {
    /// With several nodes configured, refuses to continue when they disagree about a
    /// recent common block (an attack or a network split).
    fn cross_check(&self) -> Result<()> {
        self.check_nodes(false)
    }
    fn check_payment_sources(&self) -> Result<()> {
        self.check_nodes(!cfg!(target_os = "macos") && !proxy::active())
    }
    fn check_nodes(&self, parallel: bool) -> Result<()> {
        if self.0.len() < 2 {
            return Ok(());
        }
        let replies = payment_reads(&self.0, parallel, |c| c.info().ok())?;
        let heights: Vec<_> = self
            .0
            .iter()
            .zip(replies)
            .filter_map(|(c, i)| i.map(|info| (c, info)))
            .collect();
        let Some(min) = heights.iter().map(|(_, info)| info.height).min() else {
            return Ok(());
        };
        // Derive the checkpoint from the same response used for the height.
        let mut points = vec![min.saturating_sub(2)];
        let net = heights
            .iter()
            .find_map(|(_, info)| krypton_core::Network::parse(&info.network));
        if let Some(cp) = net.and_then(|n| n.params().checkpoint) {
            anyhow::ensure!(
                min > cp.height,
                "a configured node is behind this release's checkpoint (block {})",
                cp.height
            );
            points.push(cp.height);
        }
        for at in points {
            let answers = payment_reads(&heights, parallel, |(c, _)| {
                NodeClient::header(c, at).ok().map(|h| h.hash())
            })?;
            let hashes: std::collections::HashSet<_> = answers.into_iter().flatten().collect();
            anyhow::ensure!(
                hashes.len() <= 1,
                "configured nodes disagree about block {at}: possible attack or network split"
            );
        }
        Ok(())
    }
    fn first(&self) -> Result<&NodeClient> {
        #[cfg(target_os = "macos")]
        anyhow::ensure!(!vault::lock_pending(), "wallet locking");
        for c in &self.0 {
            if c.info().is_ok() {
                return Ok(c);
            }
        }
        self.0.first().context("no node configured")
    }
}

type S = State<Arc<App>>;

#[allow(clippy::result_large_err)]
fn check(app: &App, h: &HeaderMap) -> Result<(), Response> {
    let given = h.get("x-token").map(|v| v.as_bytes()).unwrap_or_default();
    let want = app.token.as_bytes();
    // Constant time: the comparison does not reveal how many characters matched.
    let same = given.len() == want.len()
        && given
            .iter()
            .zip(want)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    if same {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, "missing session token").into_response())
    }
}

/// [`check`] for handlers that use the active wallet: past its time it is refused at
/// once, even if the background task has not locked it yet.
#[allow(clippy::result_large_err)]
fn check_open(app: &Arc<App>, h: &HeaderMap) -> Result<(), Response> {
    check(app, h)?;
    let id = app.vault.active_id();
    if vault::expired(app, &id) {
        let a = app.clone();
        tokio::task::spawn_blocking(move || vault::lock_wallet(&a, &id));
        return Err(err(
            "this wallet locked itself after the time chosen under Security; unlock it again",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct QrQ {
    d: String,
}

/// A QR code (SVG) for a payment request, drawn here so nothing leaves this computer.
async fn qr(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<QrQ>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    // A full address is about 2,650 characters: it fits a code at the lowest level of
    // error correction (version 38 of 40), which a screen does not need more of.
    if q.d.len() > 2_900 {
        return err("too long for a QR code");
    }
    let level = if q.d.len() > 512 {
        qrcode::EcLevel::L
    } else {
        qrcode::EcLevel::M
    };
    match qrcode::QrCode::with_error_correction_level(q.d.as_bytes(), level) {
        Ok(c) => {
            let svg = c
                .render::<qrcode::render::svg::Color>()
                .min_dimensions(220, 220)
                .quiet_zone(true)
                .dark_color(qrcode::render::svg::Color("#000000"))
                .light_color(qrcode::render::svg::Color("#ffffff"))
                .build();
            ([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response()
        }
        Err(e) => err(e),
    }
}

/// Only requests addressed to this computer: a web page that points its own domain at
/// 127.0.0.1 (DNS rebinding) is refused even before the session token is checked.
async fn local_only(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let name = host.rsplit_once(':').map_or(host, |(n, p)| {
        if p.chars().all(|c| c.is_ascii_digit()) {
            n
        } else {
            host
        }
    });
    if name == "127.0.0.1" || name == "localhost" {
        let mut r = next.run(req).await;
        harden(r.headers_mut());
        r
    } else {
        (StatusCode::FORBIDDEN, "not a local request").into_response()
    }
}

/// No other page may frame the wallet or have its answers read as something else. A
/// response with a policy of its own keeps it; such a policy
/// says `frame-ancestors 'none'` itself.
fn harden(h: &mut HeaderMap) {
    h.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static("frame-ancestors 'none'"),
        );
    }
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
}

#[cfg(test)]
mod harden_tests {
    #[test]
    fn a_stricter_policy_keeps_its_sandbox() {
        use axum::http::header::CONTENT_SECURITY_POLICY as CSP;
        let mut r = axum::http::HeaderMap::new();
        r.insert(
            CSP,
            axum::http::HeaderValue::from_static(
                "sandbox; default-src 'none'; frame-ancestors 'none'",
            ),
        );
        super::harden(&mut r);
        let p = r[CSP].to_str().unwrap();
        assert!(p.contains("sandbox") && p.contains("default-src 'none'"));
        assert!(p.contains("frame-ancestors 'none'"));
        let mut h = axum::http::HeaderMap::new();
        super::harden(&mut h);
        assert_eq!(h[CSP], "frame-ancestors 'none'");
    }
}

fn err(e: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error": e.to_string()})),
    )
        .into_response()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow!("{e}"))?
}

fn sibling(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    dir.join(file)
}

async fn state(State(app): S, h: HeaderMap) -> Response {
    if let Err(r) = check(&app, &h) {
        return r;
    }
    let a = app.clone();
    let v = blocking(move || {
        // Never combine an old wallet view with a new active ID after a network wait.
        let view_id = a.vault.active_id();
        let view_session = a.vault.unlocked.lock().get(&view_id).copied();
        let view_path = a.vault.path(&a.dir, &view_id);
        // While the active wallet is busy (syncing, a swap round), show its last snapshot
        // instead of stalling the page: a freshly picked wallet appears at once.
        let mut fresh_wallet = false;
        let wv = match a.wallet.try_lock() {
            Some(w) => match w.as_ref() {
                Some(w) if Some(w.path()) != view_path.as_deref() => Value::Null,
                Some(w) => {
                    let v = wallet_view(w);
                    remember_view(w, &v);
                    fresh_wallet = true;
                    v
                }
                None => {
                    // The wallet just made active can still be out with the background
                    // sync; it is back within moments. Show its last snapshot meanwhile,
                    // not the password form.
                    let id = a.vault.active_id();
                    let away = a.vault.syncing.lock().contains(&id)
                        && a.vault.unlocked.lock().contains_key(&id)
                        && !vault::expired(&a, &id);
                    if !away {
                        Value::Null
                    } else if let Some(v) = active_view(&a) {
                        v
                    } else {
                        return Ok(json!({"working": true, "unlocked": true, "exists": true, "busy": a.busy.lock().clone(), "network": a.network.as_str()}));
                    }
                }
            },
            None => {
                match active_view(&a) {
                    Some(v) => v,
                    None => {
                        return Ok(json!({"working": true, "unlocked": true, "exists": true, "busy": a.busy.lock().clone(), "network": a.network.as_str()}));
                    }
                }
            }
        };
        // What the page shows as "install automatically" is what the wallet does.
        let mut s = a.settings.lock().clone();
        s.auto_update = !cfg!(target_os = "macos") && (s.auto_update || !s.auto_update_chosen);
        let sources = a.sources().ok();
        // Match Multi::first when a configured primary is offline. Reuse the
        // successful status response, without an extra round trip per refresh.
        let responding = sources.as_ref().and_then(|cs| {
            cs.iter().find_map(|c| c.info().ok().map(|i| (c, i)))
        });
        #[cfg(target_os = "macos")]
        let selected = responding.as_ref().map(|(c, _)| *c);
        let info = responding.map(|(_, i)| i)
            .map(|mut i| {
                i.stats = i.stats.map(scrub);
                i
            });
        let node_running = a.node.lock().as_mut().map(|c| c.try_wait().ok().flatten().is_none()).unwrap_or(false);
        #[cfg(not(target_os = "macos"))]
        let miner_running = a.miner.lock().as_mut().map(|c| c.try_wait().ok().flatten().is_none()).unwrap_or(false);
        #[cfg(not(target_os = "macos"))]
        let mut ms = a.miner_stats.lock().clone();
        #[cfg(not(target_os = "macos"))]
        { ms.running = miner_running; }
        #[cfg(not(target_os = "macos"))]
        if ms.running
            && let Ok(addr) = std::fs::read_to_string(a.dir.join("miner-address.txt"))
            && let Some(name) = vault::name_for_address(&a, &addr)
        {
            ms.wallet = name;
        }
        let reg = a.vault.reg.lock().clone();
        let same_session = view_session.is_some()
            && reg.active == view_id
            && a.vault.unlocked.lock().get(&view_id).copied() == view_session;
        let wv = if same_session && !vault::expired(&a, &view_id) {
            wv
        } else {
            Value::Null
        };
        let address = wv["address"].as_str().map(str::to_string);
        let unlocked = address.is_some();
        let state = json!({
            "network": a.network.as_str(),
            "exists": !reg.wallets.is_empty(),
            "unlocked": unlocked,
            "active": {
                "id": reg.active,
                "name": reg.get(&reg.active).map(|e| e.name.clone()),
                "locks_in": a.vault.locks_in(&reg.active),
                "held": a.vault.held(&reg.active),
            },
            "lock_hours": vault::unlock_hours(),
            "wallet_count": reg.wallets.len(),
            "wallet_names": reg.wallets.iter().map(|e| json!({"id": e.id, "name": e.name, "unlocked": a.vault.locks_in(&e.id).is_some(), "work": e.work, "swap_attention": e.swap_attention()})).collect::<Vec<_>>(),
            "address": address,
            "short": wv["short"],
            "owner": wv["owner"],
            "incoming": wv["incoming"],
            "balance": wv["balance"],
            // A cached view can populate the home page but cannot authorize a
            // balance preview. The UI also rechecks the wallet and network.
            "market_available": if fresh_wallet && unlocked && a.network == Network::Mainnet {
                wv["market_available"].clone()
            } else { Value::Null },
            "swaps_open": wv["swaps_open"],
            "swap_locked": wv["swap_locked"],
            "reserved": wv["reserved"],
            "cooling": wv["cooling"],
            "market": board::cached_market(),
            "market_review": if cfg!(windows) && a.network==Network::Mainnet {
                let owner = (address.is_some() && !vault::expired(&a, &reg.active)).then_some(reg.active.as_str());
                a.market_inbox.lock().view(owner,std::time::Instant::now())
            } else { Value::Null },
            "synced_height": wv["synced_height"],
            "history": wv["history"],
            "recent": wv["recent"],
            "settings": s,
            "proxy_active": proxy::active(),
            "privacy": proxy::mode().name(),
            "tip": info,
            "node_running": node_running,
            "rewards": a.account.lock().clone(),
            "payout_interval": a.network.params().payout_interval,
            "busy": a.busy.lock().clone(),
            "progress": a.progress.lock().clone(),
            "error": a.last_error.lock().clone(),
            "maturity": a.network.params().coinbase_maturity,
            "min_fee": krypton_wallet_core::MIN_FEE,
            "version": env!("CARGO_PKG_VERSION"),
            "update": a.update.lock().clone(),
            "update_status": a.update_status.lock().clone(),
            "genesis": hex::encode(krypton_core::consensus::genesis_block(&a.network.params()).hash()),
        });
        #[cfg(not(target_os = "macos"))]
        let state = {
            let mut state = state;
            state["miner"] = json!(ms);
            state["miner_resume"] = json!(resume::waiting());
            // Stop must remain available while a node update or watchdog retry
            // temporarily leaves no running miner on the lock screen.
            state["miner_requested"] = json!(a.miner_want.lock().is_some());
            state["miner_restart_active"] = json!(s.miner_restart == Some(true) && a.dir.join(resume::FILE).is_file());
            state
        };
        #[cfg(target_os = "macos")]
        let state = {
            let mut state=state;
            let local=s.mode=="full" && selected.is_some_and(|c|c.base==a.local_node()) && !proxied(&s) && node::synced();
            let anchor=wv["synced_height"].as_u64().zip(wv["verified_hash"].as_str().and_then(|v|hex::decode(v).ok()?.try_into().ok()));
            state["wallet_ready"]=json!(state["unlocked"]==true && info.as_ref().is_some_and(|i|handoff::ready(a.network,i,anchor)) && state["error"].as_str().unwrap_or_default().is_empty());
            state["wallet_source"]=json!(if local {"local"}else{"light"});
            state
        };
        Ok(state)
    })
    .await;
    match v {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
        Err(e) => err(e),
    }
}

// A pending transfer uses a transaction ID. The matching history row uses
// note:<commitment>. A process-local label joins only these UI notifications,
// without adding a raw commitment to a pending payment. Never used for credit.
fn receipt_label(note: &str) -> String {
    use std::hash::{BuildHasher, RandomState};
    static LABELS: std::sync::OnceLock<RandomState> = std::sync::OnceLock::new();
    format!(
        "{:016x}",
        LABELS.get_or_init(RandomState::new).hash_one(note)
    )
}

/// The wallet-specific part of `/api/state`.
fn wallet_view(w: &Wallet) -> Value {
    let balance = w.balance();
    let reserved = board::reserved(w);
    let history: Vec<Value> = w
        .history()
        .iter()
        .rev()
        .filter(|h| h.coin.is_none())
        .take(100)
        .map(|h| {
            json!({
                "txid": h.txid, "height": h.height, "amount": h.amount, "fee": h.fee,
                "notice": h.txid.split_once(':').and_then(|(kind, id)| (kind == "note").then(|| receipt_label(id))),
                "memo": h.memo, "to": h.to, "time": h.time, "provable": h.disclosure.is_some(),
            })
        })
        .collect();
    json!({
        "address": w.address().encode(),
        "short": w.address().short(),
        "owner": hex::encode(krypton_crypto::field::digest_to_bytes(&w.address().owner)),
        "incoming": w.incoming().iter().map(|i| {
            let mut row = json!(i);
            row["notice"] = json!(receipt_label(&hex::encode(i.cm)));
            row
        }).collect::<Vec<_>>(),
        // Held notes have already been excluded from spendable.
        "market_available": balance.spendable.saturating_sub(reserved),
        "balance": balance,
        "swaps_open": swaps::active_count(w),
        "swap_locked": w.locked_balance(),
        // Set aside for open sell offers, and what is being released after cancelled ones.
        "reserved": reserved.saturating_add(board::held(w).0),
        "cooling": board::held(w).1.into_iter().map(|(value, until)| json!({"value": value, "until": until})).collect::<Vec<_>>(),
        "synced_height": w.synced_height(),
        "verified_hash": w.verified_anchor().map(|(_,hash)|hex::encode(hash)),
        "history": history,
        // The latest five, with their states, for the Wallet page.
        "recent": hist_latest(w, 5),
    })
}

/// Last view of every wallet this session, by wallet fingerprint. Keyed by fingerprint so
/// storing needs no registry lock (callers may hold a wallet lock) and a switch in between
/// cannot file a view under the wrong wallet.
fn views() -> &'static Mutex<std::collections::HashMap<String, Value>> {
    static V: std::sync::OnceLock<Mutex<std::collections::HashMap<String, Value>>> =
        std::sync::OnceLock::new();
    V.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn remember_view(w: &Wallet, v: &Value) {
    views().lock().insert(vault::fingerprint(w), v.clone());
}

/// The last view of the active wallet (no wallet lock needed).
fn active_view(a: &App) -> Option<Value> {
    let active = a.vault.active_id();
    let fp = a.vault.reg.lock().get(&active).map(|e| e.fp.clone())?;
    views().lock().get(&fp).cloned()
}

pub(crate) fn snapshot(w: &Wallet) {
    remember_view(w, &wallet_view(w));
}

#[derive(Deserialize)]
struct CreateReq {
    password: String,
    mnemonic: Option<String>,
    birthday: Option<u64>,
}

/// First-run wallet creation (onboarding); later wallets come from the Wallets tab.
async fn create(State(app): S, h: HeaderMap, Json(r): Json<CreateReq>) -> Response {
    let n = app.vault.reg.lock().wallets.len();
    let name = if n == 0 {
        "Main wallet".to_string()
    } else {
        format!("Wallet {}", n + 1)
    };
    vault::add(
        State(app),
        h,
        Json(vault::AddReq {
            name,
            password: r.password,
            mnemonic: r.mnemonic,
            birthday: r.birthday,
            owner_password: String::new(),
        }),
    )
    .await
}

#[derive(Deserialize)]
struct PassReq {
    password: String,
}
impl Drop for PassReq {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
    }
}

async fn unlock(State(app): S, h: HeaderMap, Json(r): Json<PassReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let w = password_check(|| Wallet::open(&a.wallet_path(), &r.password))?;
        let weak = !krypton_wallet_core::password::strength(&r.password).ok;
        let id = a.vault.active_id();
        vault::remember_fp(&a, &id, &w);
        a.vault.note(&id, &w);
        a.vault.unlocked.lock().insert(id, vault::Since::now());
        vault::apply_lock_choice(&a, Some(&w));
        *a.wallet.lock() = Some(w);
        Ok(weak)
    })
    .await
    {
        Ok(weak) => Json(json!({"ok": true, "weak_password": weak})).into_response(),
        Err(e) => err(e),
    }
}

async fn reveal(State(app): S, h: HeaderMap, Json(r): Json<PassReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        Ok(
            password_check(|| Wallet::open(&a.wallet_path(), &r.password))?
                .mnemonic()
                .to_string(),
        )
    })
    .await
    {
        Ok(m) => Json(json!({"mnemonic": m})).into_response(),
        Err(e) => err(e),
    }
}

async fn lock(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let id = a.vault.active_id();
        vault::lock_wallet(&a, &id);
    })
    .await;
    Json(json!({"ok": true})).into_response()
}

#[derive(Deserialize)]
struct SendReq {
    // Optional for older local clients. The desktop passes the wallet it reviewed.
    wallet_id: Option<String>,
    #[cfg(target_os = "macos")]
    intent: String,
    #[cfg(target_os = "macos")]
    expected_address: String,
    #[cfg(target_os = "macos")]
    max_merges: usize,
    to: String,
    amount: String,
    memo: Option<String>,
    /// Exact fee in GNR; otherwise `speed` picks one from the node's estimate.
    fee: Option<String>,
    /// economy, normal (default) or fast.
    speed: Option<String>,
    /// The wallet's password: every send is confirmed with it.
    #[serde(default)]
    password: String,
}

/// Confirms an action that moves coins with the active wallet's password, so the session
/// token alone (readable by programs of this user) cannot spend. After 5 wrong passwords
/// it refuses for 5 minutes.
pub(crate) fn confirm_password(app: &App, password: &str) -> Result<()> {
    anyhow::ensure!(!password.is_empty(), "confirm with this wallet's password");
    let path = app
        .wallet
        .lock()
        .as_ref()
        .context("wallet locked")?
        .path()
        .to_path_buf();
    confirm_password_for_path(&path, password)
}

fn confirm_password_for_path(path: &std::path::Path, password: &str) -> Result<()> {
    anyhow::ensure!(!password.is_empty(), "confirm with this wallet's password");
    password_check(|| krypton_wallet_core::file::FileKey::open(path, password).map(|_| ())).map_err(
        |e| {
            if wrong_password(&e) {
                anyhow!("wrong password")
            } else {
                e
            }
        },
    )
}

fn wrong_password(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("wrong password")
}

/// Every check of a wallet password runs through here (unlocking, showing the recovery
/// phrase, changing the password, deleting, confirming a payment): after 5 wrong
/// passwords, for any wallet, it refuses for 5 minutes. One check runs at a time, as each
/// takes 256 MiB for its key derivation.
pub(crate) fn password_check<T>(open: impl FnOnce() -> Result<T>) -> Result<T> {
    use std::time::{Duration, Instant};
    static FAILS: Mutex<(u32, Option<Instant>)> = Mutex::new((0, None));
    static ONE: Mutex<()> = Mutex::new(());
    let barred = || {
        let f = FAILS.lock();
        f.0 >= 5 && f.1.is_some_and(|t| t.elapsed() < Duration::from_secs(300))
    };
    anyhow::ensure!(
        !barred(),
        "too many wrong passwords; try again in a few minutes"
    );
    let _one = ONE.lock();
    anyhow::ensure!(
        !barred(),
        "too many wrong passwords; try again in a few minutes"
    );
    match open() {
        Ok(v) => {
            *FAILS.lock() = (0, None);
            Ok(v)
        }
        Err(e) => {
            if wrong_password(&e) {
                let mut f = FAILS.lock();
                f.0 = if f.1.is_some_and(|t| t.elapsed() > Duration::from_secs(300)) {
                    1
                } else {
                    f.0 + 1
                };
                f.1 = Some(Instant::now());
            }
            Err(e)
        }
    }
}

/// Where the wallet reads the chains from (GNR nodes, the Bitcoin connection) decides
/// what it believes was paid: once a wallet exists, changing it takes the open wallet's
/// password. Before the first wallet there is nothing to protect.
pub(crate) fn confirm_source_change(app: &App, password: &str) -> Result<()> {
    if app.vault.reg.lock().wallets.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(
        app.wallet.lock().is_some(),
        "unlock the wallet to change where it reads the network from"
    );
    confirm_password(app, password)
}

/// A node the wallet may read from: https to a named host, or plain http to this computer.
fn node_url_ok(u: &str) -> bool {
    u.len() <= 200
        && !u.chars().any(|c| c.is_whitespace() || c.is_control())
        && (krypton_swap::btc::is_remote_https(u) || krypton_swap::btc::is_local_http(u))
}

/// The full address behind a short one: this app's own wallets first (they need no
/// publishing), then the directory of every known node. Nodes' answers are checked
/// against the short form's hash, so none can substitute another recipient.
fn resolve_short_any(a: &App, short: &str) -> Result<String> {
    let (net, id) = Address::parse_short(short).context("this is not a valid short address")?;
    anyhow::ensure!(
        net == a.network,
        "this short address is for {}, not {}",
        net.as_str(),
        a.network.as_str()
    );
    if let Some(full) = vault::own_address(a, id.as_slice()) {
        return Ok(full);
    }
    for u in a.publish_targets() {
        if let Ok(full) = NodeClient::new(&u).and_then(|c| c.resolve_short(short)) {
            return Ok(full);
        }
    }
    anyhow::bail!(
        "no node knows the full address for this short address yet. Ask the recipient to press \
         \"Publish short form\" in their wallet, or paste their full address instead"
    )
}

#[derive(Deserialize)]
struct ResolveQ {
    to: String,
}

/// Checks a recipient before sending: valid, its short form, and whether it is one of
/// this app's own wallets.
async fn resolve(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ResolveQ>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let r = blocking(move || {
        let to = address_text(&q.to);
        let full = if to.contains("s1") && to.len() < 120 {
            resolve_short_any(&a, &to)?
        } else {
            to
        };
        let addr = Address::decode(&full)
            .map_err(|e| anyhow!("this is not a valid {} address: {e}", a.network.as_str()))?;
        anyhow::ensure!(
            addr.network == a.network,
            "this address is for {}",
            addr.network.as_str()
        );
        let own = a
            .vault
            .reg
            .lock()
            .wallets
            .iter()
            .find(|e| e.addr == full)
            .map(|e| e.name.clone());
        Ok(json!({"short": addr.short(), "own": own}))
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// An address as a person gave it: without the spaces and line breaks a copy may carry,
/// and in lower case (addresses are written in lower case; one typed or scanned in
/// capitals is the same address).
fn address_text(s: &str) -> String {
    s.split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}

#[derive(Deserialize)]
struct AddressCheckReq {
    text: String,
    /// Also ask the nodes whether they know a short address (they are asked nothing about
    /// a full one).
    #[serde(default)]
    lookup: bool,
}

/// What a text is as an address, without sending anything: a full address (its checksum
/// and its network), or a short one (its form, and with `lookup` whether this app or a
/// node knows the full address behind it). The page shows it under the recipient's field
/// and after copying one's own address.
fn address_check(a: &App, text: &str, lookup: bool) -> Value {
    let t = address_text(text);
    if t.is_empty() {
        return json!({"empty": true, "valid": false});
    }
    let own_name = |full: &str| {
        a.vault
            .reg
            .lock()
            .wallets
            .iter()
            .find(|e| e.addr == full)
            .map(|e| e.name.clone())
    };
    if t.contains("s1") && t.len() < 120 {
        let (net, id) = match Address::parse_short(&t) {
            Ok(x) => x,
            Err(_) => return json!({"valid": false, "kind": "short", "why": "form"}),
        };
        if net != a.network {
            return json!({"valid": false, "kind": "short", "why": "network", "network": net.as_str()});
        }
        let mine = vault::own_address(a, id.as_slice());
        let own = mine.as_deref().and_then(own_name);
        // Known here, or (when asked to look) by a node that publishes it.
        let found = if mine.is_some() {
            Some(true)
        } else if lookup {
            Some(a.publish_targets().iter().any(|u| {
                NodeClient::new(u)
                    .and_then(|c| c.resolve_short(&t))
                    .is_ok_and(|full| {
                        Address::decode(&full)
                            .is_ok_and(|x| x.short_id().as_slice() == id.as_slice())
                    })
            }))
        } else {
            None
        };
        return json!({"valid": true, "kind": "short", "network": net.as_str(), "short": t, "own": own, "found": found});
    }
    match Address::decode(&t) {
        Ok(addr) if addr.network != a.network => {
            json!({"valid": false, "kind": "full", "why": "network", "network": addr.network.as_str()})
        }
        Ok(addr) => json!({
            "valid": true, "kind": "full", "network": addr.network.as_str(),
            "short": addr.short(), "own": own_name(&t), "chars": t.len(),
        }),
        Err(e) => json!({"valid": false, "kind": "full", "why": "form", "error": e.to_string()}),
    }
}

async fn address_check_api(
    State(app): S,
    h: HeaderMap,
    Json(r): Json<AddressCheckReq>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if r.text.len() > 8_000 {
        return Json(json!({"valid": false, "kind": "full", "why": "form"})).into_response();
    }
    let a = app.clone();
    match blocking(move || Ok(address_check(&a, &r.text, r.lookup))).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Fee suggestions for one transfer, in krypton: economy, normal, fast (from the first
/// node that offers estimates; the built-in default otherwise).
fn fee_options(src: &Multi) -> (u64, u64, u64, bool) {
    match src.0.iter().find_map(|c| c.fee_rates().ok().flatten()) {
        Some(r) => (
            krypton_wallet_core::transfer_fee(r.economy_per_kb),
            krypton_wallet_core::transfer_fee(r.normal_per_kb),
            krypton_wallet_core::transfer_fee(r.fast_per_kb.max(r.normal_per_kb.saturating_mul(2))),
            true,
        ),
        None => (
            krypton_wallet_core::MIN_FEE,
            DEFAULT_FEE,
            DEFAULT_FEE * 2,
            false,
        ),
    }
}

async fn fees(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let (economy, normal, fast, live) = fee_options(&Multi(a.sources()?));
        Ok(json!({
            "economy": economy, "normal": normal, "fast": fast, "live": live,
            "min": krypton_wallet_core::MIN_FEE, "max": krypton_wallet_core::MAX_FEE,
        }))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

async fn send(State(app): S, h: HeaderMap, Json(r): Json<SendReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        // Bind the review, password and spend to one open wallet. Node reads may
        // outlive a switch in a second window, including a lock and a re-unlock.
        let id = a.vault.active_id();
        anyhow::ensure!(
            r.wallet_id.as_ref().is_none_or(|expected| expected == &id),
            "wallet changed, review the payment again"
        );
        let path = a.vault.path(&a.dir, &id).context("wallet unavailable")?;
        let opened = a.vault.unlocked.lock().get(&id).copied().context("wallet locked")?;
        #[cfg(not(target_os="macos"))]
        confirm_password_for_path(&path, &r.password)?;
        let src = Multi(a.sources()?);
        src.check_payment_sources()?;
        let to = address_text(&r.to);
        anyhow::ensure!(!to.is_empty(), "enter the recipient's address");
        let full = if to.contains("s1") && to.len() < 120 {
            resolve_short_any(&a, &to)?
        } else {
            to
        };
        let addr = Address::decode(&full)
            .map_err(|e| anyhow!("this is not a valid {} address: {e}", a.network.as_str()))?;
        let amount = parse_amount(&r.amount).context("invalid amount")?;
        #[cfg(target_os="macos")]
        anyhow::ensure!(r.fee.as_deref().is_some_and(|f|!f.trim().is_empty()),"confirm a fee first");
        let fee = match r.fee.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(f) => parse_amount(f).context("invalid fee")?,
            None => {
                let (economy, normal, fast, _) = fee_options(&src);
                match r.speed.as_deref().unwrap_or("normal") {
                    "economy" => economy,
                    "fast" => fast,
                    _ => normal,
                }
            }
        };
        let mut guard = a.wallet.lock();
        let w = guard.as_mut().context("wallet locked")?;
        let still_open = a.vault.unlocked.lock().get(&id) == Some(&opened);
        anyhow::ensure!(
            w.path() == path && still_open
                && !vault::expired(&a, &id),
            "wallet changed or locked, review the payment again"
        );
        let held = board::reserved(w);
        anyhow::ensure!(
            held == 0 || board::available(w) >= amount.saturating_add(fee),
            "{} GNR of this wallet is reserved for your open sell offers, so a buyer can take them at once. \
             Send at most {} GNR, or cancel an offer in the Swap tab first.",
            krypton_core::emission::format_amount(held),
            krypton_core::emission::format_amount(board::available(w).saturating_sub(fee))
        );
        #[cfg(target_os = "macos")]
        {
            let info=src.first()?.info()?;
            anyhow::ensure!(handoff::ready(a.network,&info,w.verified_anchor()),"wait for verified sync before sending");
            // Password check and payment hold the same wallet guard throughout.
            confirm_password_for_path(w.path(),&r.password)?;
            anyhow::ensure!(w.merge_plan(amount,fee).iter().sum::<usize>()==r.max_merges,"fee plan changed, review the payment again");
            anyhow::ensure!(!vault::lock_pending() && !vault::expired(&a, &id), "wallet locked");
            handoff::claim(w,&r.expected_address,&r.intent)?;
        }
        *a.busy.lock() = "Proving a zero-knowledge transfer...".into();
        let (busy, progress) = (&a.busy, &a.progress);
        #[cfg(target_os="macos")]
        let max_merges=r.max_merges;
        #[cfg(not(target_os="macos"))]
        let max_merges=usize::MAX;
        let res = w.send_auto_limited(
            &src,
            &addr,
            amount,
            (fee,max_merges),
            r.memo.as_deref().unwrap_or(""),
            |p| {
                *busy.lock() = p.text();
                *progress.lock() = Some(p.clone());
            },
        );
        *a.busy.lock() = String::new();
        *a.progress.lock() = None;
        let id = res?;
        Ok((hex::encode(id), w.unacknowledged(&id)))
    })
    .await
    {
        // `unconfirmed`: sent, but no node confirmed taking it yet; it is sent again.
        Ok((id, unconfirmed)) => Json(json!({"txid": id, "unconfirmed": unconfirmed})).into_response(),
        Err(e) => err(e),
    }
}

/// How far the payment being sent is: the numbers of
/// [`krypton_wallet_core::SendProgress`] and the same in a sentence. The page asks often
/// while a payment runs, so this takes no lock of the wallet.
async fn send_progress(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    Json(json!({"busy": app.busy.lock().clone(), "progress": app.progress.lock().clone()}))
        .into_response()
}

#[derive(Deserialize)]
struct PlanQ {
    #[serde(default)]
    amount: String,
    fee: Option<u64>,
    /// Asks for the most that can be sent at this fee, instead of naming an amount.
    max: Option<String>,
}

/// Whether a payment of this amount must first merge notes (a transfer spends two notes;
/// mining rewards arrive as many). With `max`: the most one payment can send at this fee
/// (`max`, in krypton, and `max_text`), and whether sending it merges notes first.
async fn send_plan(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<PlanQ>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let fee = q.fee.unwrap_or(krypton_wallet_core::DEFAULT_FEE);
    if q.max.is_some() {
        if !(krypton_wallet_core::MIN_FEE..=krypton_wallet_core::MAX_FEE).contains(&fee) {
            return err(anyhow::anyhow!("choose a network fee first"));
        }
        let Some(g) = app.wallet.try_lock_for(std::time::Duration::from_secs(5)) else {
            return err(anyhow::anyhow!(
                "the wallet is busy syncing; try again in a few seconds"
            ));
        };
        let Some(w) = g.as_ref() else {
            return err(anyhow::anyhow!("unlock the wallet first"));
        };
        let max = w.max_send(fee);
        return Json(json!({
            "max": max,
            "max_text": krypton_core::emission::format_amount(max),
            "merge": max > 0 && w.needs_consolidation(max, fee),
        }))
        .into_response();
    }
    let Some(amount) = parse_amount(&q.amount) else {
        return Json(json!({"merge": false})).into_response();
    };
    #[cfg(target_os = "macos")]
    {
        let Some(g) = app.wallet.try_lock_for(std::time::Duration::from_secs(2)) else {
            return err("wallet busy syncing");
        };
        let Some(w) = g.as_ref() else {
            return err("wallet locked");
        };
        let merges = w.merge_plan(amount, fee).iter().sum::<usize>();
        Json(json!({"merge":merges>0,"merges":merges,"total_fee":fee.saturating_mul(merges as u64+1)})).into_response()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let merge = app
            .wallet
            .try_lock_for(std::time::Duration::from_secs(2))
            .and_then(|g| g.as_ref().map(|w| w.needs_consolidation(amount, fee)))
            .unwrap_or(false);
        Json(json!({"merge": merge})).into_response()
    }
}

async fn publish(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let addr = active_address(&a)?;
        let results = for_each_target(&a, |c| c.publish_address(&addr).map(|_| true));
        let ok = results.iter().filter(|r| r["ok"] == true).count();
        if ok == 0 {
            let why = results
                .iter()
                .map(|r| {
                    format!(
                        "{}: {}",
                        r["node"].as_str().unwrap_or("?"),
                        r["error"].as_str().unwrap_or("?")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            anyhow::bail!("could not publish on any node ({why})");
        }
        *a.published.lock() = None;
        Ok(json!({"published": ok, "nodes": results}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct HistQ {
    offset: Option<usize>,
    limit: Option<usize>,
    kind: Option<String>,
    q: Option<String>,
}

fn hist_mining(e: &krypton_wallet_core::HistoryEntry) -> bool {
    e.txid.starts_with("payout:")
}

/// Zero-amount records of a transfer to oneself say nothing; the fee row does.
fn hist_internal(e: &krypton_wallet_core::HistoryEntry) -> bool {
    e.txid.starts_with("self:")
}

fn hist_newest_first(v: &mut Vec<&krypton_wallet_core::HistoryEntry>) {
    v.sort_by_key(|e| std::cmp::Reverse((e.height.unwrap_or(u64::MAX), e.time)));
}

/// The entries of a history as the page shows them. Merging notes before a payment takes
/// many transactions: they are one row per block.
fn hist_rows(list: Vec<&krypton_wallet_core::HistoryEntry>) -> Vec<Value> {
    let merge = |e: &krypton_wallet_core::HistoryEntry| {
        e.memo == "consolidate" && e.amount <= 0 && e.to.is_some()
    };
    let mut out: Vec<Value> = Vec::new();
    let mut groups: std::collections::HashMap<Option<u64>, usize> = Default::default();
    for e in list {
        if merge(e) {
            if let Some(&i) = groups.get(&e.height) {
                let r = &mut out[i];
                let n = r["count"].as_u64().unwrap_or(1) + 1;
                r["count"] = json!(n);
                r["amount"] = json!(r["amount"].as_i64().unwrap_or(0) + e.amount as i64);
                r["fee"] = json!(r["fee"].as_u64().unwrap_or(0) + e.fee);
                r["time"] = json!(r["time"].as_u64().unwrap_or(0).max(e.time));
                r["memo"] = json!(format!("Notes merged before a payment ({n} transactions)"));
            } else {
                groups.insert(e.height, out.len());
                out.push(json!({
                    "txid": e.txid, "height": e.height, "amount": e.amount as i64, "fee": e.fee,
                    "memo": "Notes merged before a payment (1 transaction)", "to": null,
                    "time": e.time, "provable": false, "kind": "merge", "count": 1,
                }));
            }
            continue;
        }
        out.push(json!({
            "txid": e.txid, "height": e.height, "amount": e.amount, "fee": e.fee,
            "memo": e.memo, "to": e.to, "to_full": e.to_full, "time": e.time, "provable": e.disclosure.is_some(),
            "kind": if hist_mining(e) { "mining" } else if e.amount < 0 { "out" } else { "in" },
        }));
    }
    out
}

/// A payment to this wallet that is still in the mempool.
fn hist_incoming(i: &krypton_wallet_core::Incoming) -> Value {
    json!({
        "txid": i.txid, "height": null, "amount": i.value, "fee": 0, "memo": i.memo,
        "to": null, "time": i.seen, "provable": false, "kind": "in", "incoming": true,
    })
}

/// Payments of this wallet that never got into a block and came back, of the last week.
fn hist_returned(w: &Wallet) -> Vec<Value> {
    let now = krypton_core::now();
    w.returned_sends()
        .into_iter()
        .filter(|r| r.returned + 7 * 86_400 > now)
        .map(|r| {
            json!({
                "txid": r.txid, "height": null, "amount": r.amount, "fee": r.fee, "memo": r.memo,
                "to": r.to, "to_full": r.to_full, "time": r.returned, "sent_at": r.time, "provable": false, "kind": "returned",
            })
        })
        .collect()
}

/// The latest `n` rows of the history, as [`history_page`] orders them: payments coming
/// in, payments on their way, payments that came back, then what is in blocks.
fn hist_latest(w: &Wallet, n: usize) -> Vec<Value> {
    let mut own: Vec<_> = w
        .history()
        .iter()
        .filter(|e| e.coin.is_none() && !hist_internal(e))
        .collect();
    hist_newest_first(&mut own);
    let waiting = own.iter().take_while(|e| e.height.is_none()).count();
    let confirmed: Vec<_> = own.split_off(waiting).into_iter().take(n).collect();
    w.incoming()
        .iter()
        .filter(|i| i.coin.is_none())
        .map(hist_incoming)
        .chain(hist_rows(own))
        .chain(hist_returned(w))
        .chain(hist_rows(confirmed))
        .take(n)
        .collect()
}

/// One page of the active wallet's history, newest first, with filters and totals.
async fn history_page(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<HistQ>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let g = a
            .wallet
            .try_lock_for(std::time::Duration::from_secs(5))
            .context("the wallet is busy syncing; try again in a few seconds")?;
        let w = g.as_ref().context("unlock the wallet first")?;
        let kind = q.kind.as_deref().unwrap_or("all");
        let needle = q.q.as_deref().unwrap_or("").trim().to_lowercase();
        let (mining, internal, rows) = (hist_mining, hist_internal, hist_rows);
        let (mut received, mut sent, mut mined, mut fees) = (0i128, 0i128, 0i128, 0u64);
        for e in w.history() {
            // Coin amounts are not GNR (the Coins tab shows them); their fees are.
            if e.coin.is_some() {
                fees += e.fee;
                continue;
            }
            if mining(e) {
                mined += e.amount;
            } else if e.amount < 0 {
                sent += e.amount;
                fees += e.fee;
            } else {
                received += e.amount;
            }
        }
        let newest_first = hist_newest_first;
        let mut everything: Vec<_> = w
            .history()
            .iter()
            .filter(|e| e.coin.is_none() && !internal(e))
            .collect();
        newest_first(&mut everything);
        let all = rows(everything).len();
        let mut items: Vec<_> = w
            .history()
            .iter()
            .filter(|e| e.coin.is_none() && !internal(e))
            .filter(|e| match kind {
                "in" => e.amount >= 0 && !mining(e),
                "out" => e.amount < 0,
                "mining" => mining(e),
                "pending" => e.height.is_none(),
                _ => true,
            })
            .filter(|e| {
                needle.is_empty()
                    || e.memo.to_lowercase().contains(&needle)
                    || e.txid.to_lowercase().contains(&needle)
                    || e.to
                        .as_deref()
                        .is_some_and(|t| t.to_lowercase().contains(&needle))
                    || e.height.is_some_and(|h| h.to_string() == needle)
            })
            .collect();
        newest_first(&mut items);
        let items = rows(items);
        // Payments to us still in the mempool come first, marked pending.
        let incoming: Vec<Value> = w
            .incoming()
            .iter()
            .filter(|_| matches!(kind, "all" | "in" | "pending"))
            .filter(|i| i.coin.is_none())
            .filter(|i| {
                needle.is_empty()
                    || i.memo.to_lowercase().contains(&needle)
                    || i.txid.contains(&needle)
            })
            .map(hist_incoming)
            .collect();
        // Payments of ours that never got into a block: their time ran out and the amount
        // is back. Told for a week, after what is still on its way and before the rest.
        let returned: Vec<Value> = hist_returned(w)
            .into_iter()
            .filter(|_| matches!(kind, "all" | "out"))
            .filter(|r| {
                let has = |k: &str| {
                    r[k].as_str()
                        .is_some_and(|t| t.to_lowercase().contains(&needle))
                };
                needle.is_empty() || has("memo") || has("txid") || has("to")
            })
            .collect();
        let waiting = items.iter().take_while(|x| x["height"].is_null()).count();
        let mut items = items;
        let confirmed = items.split_off(waiting);
        let total = incoming.len() + items.len() + returned.len() + confirmed.len();
        let limit = q.limit.unwrap_or(15).clamp(1, 100);
        let page: Vec<Value> = incoming
            .into_iter()
            .chain(items)
            .chain(returned)
            .chain(confirmed)
            .skip(q.offset.unwrap_or(0))
            .take(limit)
            .collect();
        Ok(json!({
            "total": total,
            "items": page,
            "all": all,
            "sums": {"received": received, "sent": sent, "mining": mined, "fees": fees},
        }))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Node JSON shown in the UI is informational: keep numbers and plain tokens (hex,
/// versions, network names) and drop any string that could carry markup or script.
fn scrub(v: Value) -> Value {
    match v {
        Value::String(s) => {
            let ok = s.len() <= 160
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " ._:/+-≈()".contains(c));
            Value::String(if ok { s } else { String::new() })
        }
        Value::Array(a) => Value::Array(a.into_iter().take(10_000).map(scrub).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .take(256)
                .filter(|(k, _)| {
                    k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
                .map(|(k, v)| (k, scrub(v)))
                .collect(),
        ),
        other => other,
    }
}

#[derive(Deserialize)]
struct ChainQ {
    what: String,
}

/// Read-only network summaries (peers, mempool, supply) from the first data source.
async fn chain_info(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ChainQ>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let c = a
            .sources()?
            .into_iter()
            .next()
            .context("no node configured")?;
        match q.what.as_str() {
            "peers" => c.peers(),
            "mempool" => c.mempool(),
            "supply" => c.supply(),
            _ => Err(anyhow!("unknown request")),
        }
        .map(scrub)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// The network map from the first data source, with what marks this wallet on it: the first
/// digits of its owner (as the map names miners and paid addresses) and the node it reads
/// from. Both stay on this computer; the node is asked for nothing about this wallet.
async fn netmap(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let url = {
            let s = a.settings.lock().clone();
            if s.mode == "full" && (!cfg!(target_os = "macos") || node::synced() && !proxied(&s)) {
                a.local_node()
            } else {
                s.nodes
                    .first()
                    .cloned()
                    .unwrap_or_else(|| PUBLIC_NODE.to_string())
            }
        };
        let c = a
            .sources()?
            .into_iter()
            .next()
            .context("no node configured")?;
        let mut v = c.netmap().map_err(|_| {
            anyhow!("this node does not draw the network map yet (it needs version 1.0.63)")
        })?;
        let owner = a
            .wallet
            .try_lock_for(std::time::Duration::from_secs(2))
            .and_then(|g| {
                g.as_ref().map(|w| {
                    hex::encode(krypton_crypto::field::digest_to_bytes(&w.address().owner))[..12]
                        .to_string()
                })
            });
        anyhow::ensure!(v.is_object(), "not a network map");
        v["me"] = json!({"owner": owner, "node_label": a.node_label(&url)});
        Ok::<_, anyhow::Error>(v)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Where the active wallet's short address resolves (cached for ten minutes).
async fn published(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let short = {
            let g = a
                .wallet
                .try_lock_for(std::time::Duration::from_secs(3))
                .context("the wallet is busy; try again")?;
            g.as_ref()
                .context("unlock the wallet first")?
                .address()
                .short()
        };
        if let Some((s, t, v)) = a.published.lock().as_ref()
            && *s == short
            && t.elapsed() < std::time::Duration::from_secs(600)
        {
            return Ok(v.clone());
        }
        let nodes = for_each_target(&a, |c| c.resolves(&short));
        let v = json!({"short": short, "nodes": nodes});
        *a.published.lock() = Some((short, std::time::Instant::now(), v.clone()));
        Ok(v)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

fn active_address(a: &App) -> Result<String> {
    let g = a
        .wallet
        .try_lock_for(std::time::Duration::from_secs(5))
        .context("the wallet is busy syncing; try again in a few seconds")?;
    Ok(g.as_ref()
        .context("unlock the wallet first")?
        .address()
        .encode())
}

/// Runs `f` against every publish target in parallel: `[{node, ok, error}]`.
fn for_each_target(a: &App, f: impl Fn(&NodeClient) -> Result<bool> + Sync) -> Vec<Value> {
    let targets = a.publish_targets();
    std::thread::scope(|s| {
        let jobs: Vec<_> = targets
            .iter()
            .map(|u| {
                let f = &f;
                s.spawn(move || NodeClient::new(u).and_then(|c| f(&c)))
            })
            .collect();
        targets
            .iter()
            .zip(jobs)
            .map(|(u, j)| {
                let label = a.node_label(u);
                match j.join().unwrap_or_else(|_| Err(anyhow!("internal error"))) {
                    Ok(ok) => json!({"node": label, "ok": ok}),
                    Err(e) => json!({"node": label, "ok": false, "error": format!("{e:#}")}),
                }
            })
            .collect()
    })
}

#[derive(Deserialize)]
struct CountQ {
    count: Option<u32>,
}

/// The latest blocks from the first data source, for the overview.
async fn recent_blocks(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<CountQ>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        a.sources()?
            .into_iter()
            .next()
            .context("no node configured")?
            .blocks(q.count.unwrap_or(14).clamp(1, 100))
            .map(scrub)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct LanguageReq {
    language: String,
}

/// The language of the page; the next page load uses it (nothing else restarts).
async fn set_language(State(app): S, h: HeaderMap, Json(r): Json<LanguageReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if !i18n::known(&r.language) {
        return err("unknown language");
    }
    app.settings.lock().language = Some(r.language);
    match app.save_settings() {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

/// A language's catalog (the same that is embedded in the page), for tools and tests.
async fn language_catalog(
    State(app): S,
    h: HeaderMap,
    axum::extract::Path(lang): axum::extract::Path<String>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    match i18n::catalog(&lang) {
        Some(j) => ([(header::CONTENT_TYPE, "application/json")], j).into_response(),
        None if lang == "en" => {
            Json(json!({"lang": "en", "dom": {}, "js": {}, "rust": []})).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "unknown language"})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SaveSettingsReq {
    #[serde(flatten)]
    settings: Settings,
    /// Needed when the node list changes (see [`confirm_source_change`]).
    #[serde(default)]
    password: String,
}

impl Drop for SaveSettingsReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// Merge the form under the same lock to preserve concurrent lock-time changes
/// and the opt-out stored by older versions.
fn replace_settings(slot: &Mutex<Settings>, mut s: Settings) {
    let mut cur = slot.lock();
    s.lock_hours = cur.lock_hours;
    s.legacy_chat_disabled = cur.legacy_chat_disabled;
    #[cfg(not(target_os = "macos"))]
    {
        s.miner_restart = cur.miner_restart;
        s.miner_max_temp = cur.miner_max_temp;
    }
    *cur = s;
}

#[cfg(test)]
mod settings_tests {
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_a_miner_that_knows_it_gets_the_temperature_limit() {
        for v in ["1.0.67", "1.0.70", "1.1.0", "2.0.0"] {
            assert!(super::miner_knows_max_temp(v), "{v}");
        }
        for v in ["1.0.66", "1.0.43", "0.9.9", "", "garbage"] {
            assert!(!super::miner_knows_max_temp(v), "{v}");
        }
    }

    #[test]
    fn the_settings_form_keeps_the_lock_time() {
        let load = |j: &str| -> super::Settings { serde_json::from_str(j).unwrap() };
        let slot = parking_lot::Mutex::new(load(r#"{"mode":"light","nodes":[],"lock_hours":1}"#));
        super::replace_settings(
            &slot,
            load(r#"{"mode":"full","nodes":["x"],"lock_hours":0}"#),
        );
        let s = slot.lock();
        assert_eq!(s.lock_hours, Some(1));
        assert_eq!(s.mode, "full");
    }

    #[test]
    fn the_settings_form_preserves_legacy_opt_out() {
        let load = |j: &str| -> super::Settings { serde_json::from_str(j).unwrap() };
        let slot = parking_lot::Mutex::new(load(r#"{"mode":"light","nodes":[]}"#));
        assert!(!slot.lock().legacy_chat_disabled);
        slot.lock().legacy_chat_disabled = true;
        // The form of the nodes (and the Privacy Center's) never sends the switch.
        super::replace_settings(&slot, load(r#"{"mode":"full","nodes":["x"]}"#));
        assert!(slot.lock().legacy_chat_disabled);
        super::replace_settings(
            &slot,
            load(r#"{"mode":"light","nodes":["x"],"talks_off":false}"#),
        );
        assert!(slot.lock().legacy_chat_disabled);
        let saved = serde_json::to_value(&*slot.lock()).unwrap();
        assert_eq!(saved["talks_off"], true);
        assert!(load(&saved.to_string()).legacy_chat_disabled);
    }
}

async fn save_settings(State(app): S, h: HeaderMap, Json(r): Json<SaveSettingsReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let s = r.settings.clone();
    if s.mode != "light" && s.mode != "full" {
        return err("mode must be light or full");
    }
    // Remote nodes only over HTTPS (plain HTTP would let anyone on the path feed data);
    // plain HTTP is fine for a node on this computer.
    if s.nodes.is_empty() || s.nodes.len() > 8 {
        return err("configure between 1 and 8 nodes");
    }
    if let Some(u) = s.nodes.iter().find(|u| !node_url_ok(u)) {
        return err(format!("use https:// for remote nodes: {u}"));
    }
    let mut s = s;
    let cur_proxy = app.settings.lock().proxy.clone().unwrap_or_default();
    let new_proxy = match &s.proxy {
        Some(p) => p.trim().to_string(),
        None => cur_proxy.clone(),
    };
    if let Err(e) = proxy::check(&new_proxy) {
        return err(e);
    }
    s.proxy = (!new_proxy.is_empty()).then(|| new_proxy.clone());
    // Which nodes are read and the path to them are confirmed with the password; so is a
    // full node behind a proxy, which connects to other nodes from this computer's address.
    let changed = app.settings.lock().nodes != s.nodes;
    let (was_full, was_open, was_mapped) = {
        let cur = app.settings.lock();
        (
            cur.mode == "full",
            cur.accept_peers.unwrap_or(helps(app.network)),
            cur.portmap.unwrap_or(helps(app.network)),
        )
    };
    let full_behind_proxy = s.mode == "full" && !was_full && proxied(&s);
    if changed || cur_proxy != new_proxy || full_behind_proxy {
        let (a, password) = (app.clone(), zeroize::Zeroizing::new(r.password.clone()));
        if let Err(e) = blocking(move || confirm_source_change(&a, &password)).await {
            return err(e);
        }
    }
    // The update preference and the swap connection have their own forms; saving nodes
    // must not reset them.
    {
        let cur = app.settings.lock();
        s.auto_update = cur.auto_update;
        s.auto_update_chosen = cur.auto_update_chosen;
        s.btc_backend = cur.btc_backend.clone();
        s.btc_network = cur.btc_network.clone();
        s.share_prices = cur.share_prices;
        s.language = cur.language.clone();
        if s.accept_peers.is_none() {
            s.accept_peers = cur.accept_peers;
        }
        if s.portmap.is_none() {
            s.portmap = cur.portmap;
        }
        s.full_default_applied = true;
    }
    let (full, open, mapped) = (
        s.mode == "full",
        s.accept_peers.unwrap_or(helps(app.network)),
        s.portmap.unwrap_or(helps(app.network)),
    );
    #[cfg(target_os = "macos")]
    if changed || cur_proxy != new_proxy || was_full != full {
        handoff::clear();
    }
    replace_settings(&app.settings, s);
    if let Err(e) = app.save_settings() {
        return err(e);
    }
    // Full-node mode starts the own node and keeps it running; light mode stops it. A node
    // that runs starts again when other nodes may now connect, or no longer may.
    if full != was_full {
        node::WANTED.store(full, std::sync::atomic::Ordering::Relaxed);
        if !full {
            node::forget();
            if let Some(mut c) = app.node.lock().take() {
                let _ = c.kill();
            }
        }
    }
    if full
        && (open != was_open || mapped != was_mapped)
        && let Some(mut c) = app.node.lock().take()
    {
        let _ = c.kill();
    }
    if full {
        let _ = spawn_node(&app);
    }
    // The gate takes a new proxy setting at once.
    if cur_proxy != new_proxy {
        proxy::set_custom(&new_proxy);
    }
    Json(json!({"ok": true, "restart": false})).into_response()
}

async fn node_start(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    // Its peers would see this computer's address: a less private mode, chosen as such.
    if proxy::mode() == proxy::Privacy::Private {
        return err(
            "Fully private keeps your node off: choose Private with my node in the Privacy Center to run it",
        );
    }
    node::WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
    match spawn_node(&app) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

/// Starts our own full node unless it already runs, or the owner no longer wants it (a
/// Stop that came while the watchdog was about to start it).
fn spawn_node(app: &App) -> Result<()> {
    wait_programs();
    start_node(app)
}

/// [`spawn_node`], also while the programs are being replaced (the update's own start).
fn start_node(app: &App) -> Result<()> {
    let mut n = app.node.lock();
    if !node::WANTED.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    if n.as_mut()
        .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    {
        return Ok(());
    }
    let mut cmd = Command::new(sibling("kryptond"));
    cmd.args(["--network", app.network.as_str()]);
    {
        let s = app.settings.lock();
        // The packaged node retains its built-in seeds. Only add a discovery peer
        // for direct Mainnet connections, never a validation or wallet RPC source.
        if app.network == Network::Mainnet && !proxied(&s) {
            cmd.args(["--peer", "seed.genoryn.net:30333"]);
        }
        // Behind a proxy (Tor) the node keeps its address to itself as far as it can: nobody
        // is let in and the router is asked for nothing.
        if !s.accept_peers.unwrap_or(helps(app.network)) || proxied(&s) {
            cmd.arg("--no-listen");
        } else if s.portmap.unwrap_or(helps(app.network)) {
            cmd.arg("--portmap");
        }
    }
    let c = hidden(&mut cmd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("could not start kryptond: {e}"))?;
    *n = Some(c);
    Ok(())
}

async fn node_stop(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    node::WANTED.store(false, std::sync::atomic::Ordering::Relaxed);
    node::forget();
    if let Some(mut c) = app.node.lock().take() {
        let _ = c.kill();
    }
    Json(json!({"ok": true})).into_response()
}

#[derive(Deserialize)]
struct AutoLockReq {
    /// One of [`vault::LOCK_CHOICES`]; 0 for never.
    hours: u64,
    #[serde(default)]
    password: String,
}

impl Drop for AutoLockReq {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
    }
}

/// `POST /api/auto-lock`: how long an unlocked wallet stays open. A longer time than now
/// (never above all: then anyone at this computer can spend) is confirmed with the open
/// wallet's password; a shorter one is not. 1 week and never are kept in the open wallet's
/// encrypted file, never in the settings file, so no other program can choose them.
async fn set_auto_lock(State(app): S, h: HeaderMap, Json(r): Json<AutoLockReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if !vault::LOCK_CHOICES.contains(&r.hours) {
        return err("choose 1 hour, 24 hours, 1 week or never");
    }
    let long = vault::long_choice(Some(&json!(r.hours))).is_some();
    let longer = |h: u64, than: u64| than != 0 && (h == 0 || h > than);
    if long || longer(r.hours, vault::unlock_hours()) {
        let (a, password) = (app.clone(), zeroize::Zeroizing::new(r.password.clone()));
        if let Err(e) = blocking(move || confirm_password(&a, &password)).await {
            return err(e);
        }
    }
    let (a, hours) = (app.clone(), r.hours);
    let res = blocking(move || {
        let mut g = a
            .wallet
            .try_lock_for(std::time::Duration::from_secs(5))
            .context("the wallet is busy syncing; try again in a few seconds")?;
        let w = g.as_mut().context("unlock the wallet first")?;
        let want = long.then_some(hours);
        if vault::long_choice(w.app_data(vault::LONG_LOCK_KEY)) != want {
            w.set_app_data(vault::LONG_LOCK_KEY, want.map_or(Value::Null, |h| json!(h)))?;
        }
        if !long {
            let was = a.settings.lock().lock_hours.replace(hours);
            if let Err(e) = a.save_settings() {
                a.settings.lock().lock_hours = was;
                return Err(e);
            }
        }
        vault::apply_lock_choice(&a, Some(w));
        Ok(())
    })
    .await;
    match res {
        Ok(()) => Json(json!({"ok": true, "hours": vault::unlock_hours()})).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Deserialize)]
struct MinerReq {
    backend: String,
    max_cpu: Option<u32>,
    /// The temperature limit to keep (°C, 0: none); None: the one kept so far.
    max_temp: Option<u32>,
    /// No recurring consent from callers that do not send the checkbox.
    #[serde(default)]
    restart: bool,
}

#[cfg(not(target_os = "macos"))]
async fn miner_start(State(app): S, h: HeaderMap, Json(r): Json<MinerReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let addr = match app.wallet.lock().as_ref() {
        Some(w) => w.address().encode(),
        None => return err("unlock the wallet first"),
    };
    if !matches!(r.backend.as_str(), "auto" | "cpu" | "cuda" | "opencl") {
        return err("unknown backend");
    }
    if let Some(t) = r.max_temp
        && t != 0
        && !MINER_TEMPS.contains(&t)
    {
        return err("choose a temperature limit between 50 and 100 °C, or none");
    }
    match blocking(move || {
        let _gate = resume::CONTROL.lock();
        anyhow::ensure!(
            !PROGRAMS_UPDATING.load(std::sync::atomic::Ordering::Acquire),
            "the miner is being updated"
        );
        let active = app.vault.active_id();
        anyhow::ensure!(
            !vault::expired(&app, &active)
                && app
                    .wallet
                    .lock()
                    .as_ref()
                    .is_some_and(|w| w.address().encode() == addr),
            "unlock the payout wallet first"
        );
        if let Some(t) = r.max_temp {
            app.settings.lock().miner_max_temp = Some(t);
            app.save_settings()?;
        }
        resume::cancel(&app.dir)?;
        MINER_RUN.lock().1 = 0;
        start_miner(
            &app,
            &addr,
            &r.backend,
            r.max_cpu.unwrap_or(50).clamp(1, 100),
        )?;
        let run = app.miner_want.lock().clone();
        if let Err(e) = resume::configure(&app, r.restart, run.as_ref()) {
            // A failed start must not leave a miner running behind an error dialog.
            stop_requested_miner(&app)?;
            return Err(e);
        }
        Ok(())
    })
    .await
    {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Deserialize)]
struct MinerRestart {
    enabled: bool,
}

/// Toggle the preference without spawning or restarting the current miner.
#[cfg(not(target_os = "macos"))]
async fn miner_restart(State(app): S, h: HeaderMap, Json(r): Json<MinerRestart>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    match blocking(move || {
        let _gate = resume::CONTROL.lock();
        let run = app.miner_want.lock().clone();
        resume::configure(&app, r.enabled, run.as_ref())
    })
    .await
    {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

/// How long a miner that was asked to stop may take before it is killed. It ends within a
/// fraction of a second while it searches; one that is building its dataset on the
/// graphics card finishes that first (it gives itself ten seconds), and is waited for.
#[cfg(not(target_os = "macos"))]
const MINER_STOP_PATIENCE: std::time::Duration = std::time::Duration::from_secs(12);

/// Ends a miner process. It is asked first (the line `stop` on its standard input): it then
/// finishes the launch that is running, releases the graphics card in order and ends by
/// itself, usually within a fraction of a second. A process killed in the middle of a GPU
/// launch leaves the driver to tear the work down, and the same card draws the screen:
/// that showed as a frozen display and a blank window (and as an error of the display
/// driver in the system's log, every time). It is killed only if it does not end in time.
#[cfg(not(target_os = "macos"))]
fn stop_miner_process(mut c: Child, patience: std::time::Duration) -> bool {
    use std::io::Write;
    let asked = c
        .stdin
        .as_mut()
        .is_some_and(|i| i.write_all(b"stop\n").and_then(|_| i.flush()).is_ok());
    if asked {
        let t = std::time::Instant::now();
        while t.elapsed() < patience {
            if matches!(c.try_wait(), Ok(Some(_))) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    let ended = matches!(c.try_wait(), Ok(Some(_)));
    let _ = c.kill();
    let _ = c.wait();
    ended
}

/// Whether a line of the miner's error output tells of its progress (what it is, the
/// dataset it prepares), not of something that went wrong: such a line is not shown as
/// the reason the miner stopped. (A temperature limit nothing can measure is shown with
/// the devices instead.)
#[cfg(not(target_os = "macos"))]
fn miner_progress(line: &str) -> bool {
    line.starts_with("krypton-miner ")
        || line.starts_with("preparing epoch ")
        || (line.starts_with("epoch ") && line.contains(" ready in "))
        || line == "stopped"
        || line.starts_with("temperature limit set but no card's temperature can be read")
}

/// A second way to a miner's standard input, for the reader of its output: it asks the
/// miner to stop there (as [`stop_miner_process`] does) when the miner says it pays
/// someone else.
#[cfg(not(target_os = "macos"))]
fn stdin_twin(i: &std::process::ChildStdin) -> Option<std::fs::File> {
    #[cfg(windows)]
    let h = std::os::windows::io::AsHandle::as_handle(i);
    #[cfg(unix)]
    let h = std::os::fd::AsFd::as_fd(i);
    h.try_clone_to_owned().ok().map(std::fs::File::from)
}

/// Starts krypton-miner paying `addr` and follows its JSON status lines.
#[cfg(not(target_os = "macos"))]
fn start_miner(app: &App, addr: &str, backend: &str, max_cpu: u32) -> Result<()> {
    if !["auto", "cpu", "cuda", "opencl"].contains(&backend) {
        anyhow::bail!("unknown backend");
    }
    let node = {
        let s = app.settings.lock();
        // Mining on a node that has not caught up would be work on an old chain.
        if s.mode == "full" && node::synced() {
            app.local_node()
        } else {
            s.nodes.first().cloned().unwrap_or_else(|| app.local_node())
        }
    };
    // The miner's own connections do not go through Tor.
    anyhow::ensure!(
        !proxy::private() || centers::on_this_computer(&node),
        "in a private mode the miner mines only with a node on this computer (it would reach {} from this computer's address): wait until your own node has caught up, or turn privacy off",
        app.node_label(&node)
    );
    *centers::MINER_NODE.lock() = node.clone();
    *app.miner_want.lock() = None;
    let old = app.miner.lock().take();
    if let Some(c) = old {
        stop_miner_process(c, MINER_STOP_PATIENCE);
    }
    let addr_file = app.dir.join("miner-address.txt");
    std::fs::write(&addr_file, addr)?;
    std::fs::write(
        app.dir.join("miner-settings.json"),
        json!({"backend": backend, "max_cpu": max_cpu}).to_string(),
    )?;
    let mut cmd = Command::new(sibling("krypton-miner"));
    hidden(&mut cmd);
    cmd.arg("--node")
        .arg(&node)
        .arg("--address-file")
        .arg(&addr_file)
        .arg("--backend")
        .arg(backend)
        .arg("--json")
        .arg("--stdin-control");
    cmd.arg("--max-cpu").arg(max_cpu.clamp(1, 100).to_string());
    // A miner older than 1.0.67 refuses the flag and would not start at all: it mines with
    // no limit, and the page says so (0).
    let max_temp = if program_version("krypton-miner").is_some_and(|v| miner_knows_max_temp(&v)) {
        let t = app.settings.lock().miner_max_temp.unwrap_or(MINER_MAX_TEMP);
        cmd.arg("--max-temp").arg(t.to_string());
        t
    } else {
        0
    };
    clear_miner_env(&mut cmd);
    match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(mut c) => {
            let out = c.stdout.take();
            if let Some(err) = c.stderr.take() {
                let stats = app.miner_stats.clone();
                std::thread::spawn(move || {
                    for line in std::io::BufReader::new(err).lines().map_while(|l| l.ok()) {
                        let l = line.trim().trim_start_matches("Error: ").to_string();
                        if !l.is_empty() && !miner_progress(&l) {
                            stats.lock().error = l.chars().take(600).collect();
                        }
                    }
                });
            }
            MINER_RUN.lock().0 = Some(std::time::Instant::now());
            *app.miner_stats.lock() = MinerStats {
                running: true,
                backend: backend.to_string(),
                max_temp,
                ..Default::default()
            };
            let stats = app.miner_stats.clone();
            let mut stop = c.stdin.as_ref().and_then(stdin_twin);
            let payee = addr.to_string();
            std::thread::spawn(move || {
                if let Some(o) = out {
                    for line in std::io::BufReader::new(o).lines().map_while(|l| l.ok()) {
                        if let Ok(v) = serde_json::from_str::<Value>(&line) {
                            let mut s = stats.lock();
                            match v["event"].as_str() {
                                Some("start") if !miner_pays(&v, &payee) => {
                                    use std::io::Write;
                                    if let Some(i) = stop.as_mut() {
                                        let _ = i.write_all(b"stop\n").and_then(|_| i.flush());
                                    }
                                    let got: String = v["address"]
                                        .as_str()
                                        .unwrap_or("")
                                        .chars()
                                        .take(120)
                                        .collect();
                                    s.error = format!(
                                        "the miner was about to mine for another address ({got}) than this wallet's: it was stopped"
                                    );
                                    s.wrong_payee = Some(got);
                                }
                                Some("temp_unreadable") => s.temp_unreadable = true,
                                Some("device_failed") => {
                                    let i = v["device"].as_u64().unwrap_or(u64::MAX);
                                    if let Some(d) =
                                        usize::try_from(i).ok().and_then(|i| s.devices.get_mut(i))
                                    {
                                        d.failed = true;
                                    }
                                }
                                Some("status") => {
                                    s.temp_unreadable =
                                        v["temp_unreadable"].as_bool().unwrap_or(false);
                                    s.hashrate = v["hashrate_hs"].as_f64().unwrap_or(0.0);
                                    s.blocks = v["accepted_blocks"].as_u64().unwrap_or(0);
                                    s.shares = v["accepted_shares"].as_u64().unwrap_or(0);
                                    s.rejected = v["rejected"].as_u64().unwrap_or(0);
                                    s.uptime_secs = v["uptime_secs"].as_u64().unwrap_or(0);
                                    s.last_share_at = v["last_share_at"].as_u64().unwrap_or(0);
                                    s.device = v["device"].as_str().unwrap_or("").to_string();
                                    s.network_fraction =
                                        v["network_fraction"].as_f64().unwrap_or(0.0);
                                    s.expected_per_day =
                                        v["expected_gnr_per_day"].as_f64().unwrap_or(0.0);
                                    s.devices = miner_devices(&v["devices"]);
                                    s.power_w = v["power_w"]
                                        .as_f64()
                                        .filter(|p| p.is_finite() && *p >= 0.0);
                                }
                                Some(e @ ("temp_pause" | "temp_resume")) => {
                                    let i = v["device"].as_u64().unwrap_or(u64::MAX);
                                    if let Some(d) =
                                        usize::try_from(i).ok().and_then(|i| s.devices.get_mut(i))
                                    {
                                        d.paused = e == "temp_pause";
                                        if let Some(t) = v["temp_c"].as_f64() {
                                            d.temp_c = Some(t);
                                        }
                                    }
                                }
                                Some("block") => {
                                    s.blocks += 1;
                                    s.shares += 1;
                                    s.last = format!("block {} found", v["height"]);
                                }
                                Some("share") => {
                                    s.shares += 1;
                                    s.last = format!("share at height {}", v["height"]);
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
            *app.miner.lock() = Some(c);
            *app.miner_want.lock() = Some((addr.to_string(), backend.to_string(), max_cpu));
            Ok(())
        }
        Err(e) => Err(anyhow!("could not start krypton-miner: {e}")),
    }
}

/// Restarts the miner the user asked for if its process has ended, at most every 30 s.
#[cfg(not(target_os = "macos"))]
fn miner_watchdog(app: &App) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Some(_gate) = resume::CONTROL.try_lock() else {
        return;
    };
    // Stopped for an update of the programs: the update starts it again itself.
    if PROGRAMS_UPDATING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some((addr, backend, max_cpu)) = app.miner_want.lock().clone() else {
        return;
    };
    // A miner that said it pays someone else is not started again: it stays stopped until
    // the owner starts mining anew.
    let wrong = app.miner_stats.lock().wrong_payee.clone();
    if let Some(got) = wrong {
        *app.miner_want.lock() = None;
        let _ = resume::cancel(&app.dir);
        let child = app.miner.lock().take();
        if let Some(c) = child {
            stop_miner_process(c, MINER_STOP_PATIENCE);
        }
        let msg = format!(
            "the miner was about to mine for another address ({got}) than this wallet's: it was stopped"
        );
        app.miner_stats.lock().error = msg.clone();
        *app.last_error.lock() = msg;
        return;
    }
    if app.miner_running() {
        return;
    }
    {
        // Stopping again and again right after starting is not a crash to retry: show why.
        let mut run = MINER_RUN.lock();
        if let Some(t) = run.0.take() {
            run.1 = if t.elapsed() < std::time::Duration::from_secs(60) {
                run.1 + 1
            } else {
                0
            };
        }
        if run.1 >= 3 {
            run.1 = 0;
            drop(run);
            *app.miner_want.lock() = None;
            let _ = resume::cancel(&app.dir);
            let why = app.miner_stats.lock().error.clone();
            let msg = format!(
                "the miner keeps stopping right after it starts ({}); check Mining → Detect devices, or choose another device",
                if why.is_empty() {
                    "no reason given".into()
                } else {
                    why
                }
            );
            app.miner_stats.lock().error = msg.clone();
            *app.last_error.lock() = msg;
            return;
        }
    }
    let mut last = LAST.lock();
    if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30)) {
        return;
    }
    *last = Some(std::time::Instant::now());
    drop(last);
    match start_miner(app, &addr, &backend, max_cpu) {
        Ok(()) => *app.last_error.lock() = "The miner stopped by itself; restarted it.".into(),
        Err(e) => {
            *app.miner_want.lock() = Some((addr, backend, max_cpu));
            *app.last_error.lock() = format!("The miner stopped; restarting failed: {e}");
        }
    }
}

#[cfg(not(target_os = "macos"))]
async fn miner_stop(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    match blocking(move || {
        let _gate = resume::CONTROL.lock();
        stop_requested_miner(&app)
    })
    .await
    {
        Ok(clean) => Json(json!({"ok": true, "clean": clean})).into_response(),
        Err(e) => err(e),
    }
}

/// Always stop the process, even when the observer cannot remove the disk marker.
#[cfg(not(target_os = "macos"))]
fn stop_requested_miner(app: &App) -> Result<bool> {
    let canceled = resume::cancel(&app.dir);
    *app.miner_want.lock() = None;
    let child = app.miner.lock().take();
    {
        let mut s = app.miner_stats.lock();
        s.running = false;
        s.error.clear();
    }
    let clean = child.is_none_or(|c| stop_miner_process(c, MINER_STOP_PATIENCE));
    canceled?;
    Ok(clean)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowReq {
    tab: String,
    review: Option<String>,
    finish_review: Option<market_link::Decision>,
}

/// Opens a section in a window of its own ("main": shows the main window again). The
/// answer says whether this wallet has native windows; without them (the wallet in a
/// browser) the page opens a browser window itself.
async fn window_open(State(app): S, h: HeaderMap, Json(r): Json<WindowReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    // Only the existing authenticated local IPC channel may carry a draft. No site
    // can open a socket to the wallet with an origin, callback URL or credentials.
    if r.review.is_some() || r.finish_review.is_some() {
        if !cfg!(windows) || app.network != Network::Mainnet || r.tab != "main" {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let now = std::time::Instant::now();
        match (r.review, r.finish_review) {
            (Some(text), None) => {
                let Some(draft) = market_link::Draft::parse(&text) else {
                    return StatusCode::BAD_REQUEST.into_response();
                };
                if !app.market_inbox.lock().offer(draft, now) {
                    return StatusCode::CONFLICT.into_response();
                }
            }
            (None, Some(decision)) => {
                let id = app.vault.active_id();
                if vault::expired(&app, &id) || !app.vault.unlocked.lock().contains_key(&id) {
                    return StatusCode::CONFLICT.into_response();
                }
                let Some(draft) = app.market_inbox.lock().finish(decision, &id, now) else {
                    return StatusCode::CONFLICT.into_response();
                };
                return Json(json!({"ok":true,"draft":draft})).into_response();
            }
            _ => return StatusCode::BAD_REQUEST.into_response(),
        }
    }
    let cmd = if r.tab == "main" {
        UiCmd::ShowMain
    } else if WINDOW_TABS.contains(&r.tab.as_str()) {
        UiCmd::Open(r.tab)
    } else {
        return err("unknown section");
    };
    let native = app.ui.lock().as_ref().is_some_and(|ask| ask(cmd));
    Json(json!({"ok": true, "native": native})).into_response()
}

#[cfg(not(target_os = "macos"))]
async fn devices(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    match blocking(|| {
        let mut cmd = Command::new(sibling("krypton-miner"));
        clear_miner_env(&mut cmd);
        Ok(hidden(&mut cmd).arg("--list-devices").output()?)
    })
    .await
    {
        Ok(o) => Json(json!({"devices": String::from_utf8_lossy(&o.stdout)})).into_response(),
        Err(e) => err(e),
    }
}

fn data_dir(network: Network) -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join("GenorynKrypton"))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".genoryn-krypton")))
        .unwrap_or_else(|| PathBuf::from(".genoryn-krypton"));
    base.join(network.as_str())
}

/// Child processes (node, miner, browser launcher) never open console windows.
fn hidden(cmd: &mut Command) -> &mut Command {
    proxy::strip(cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Downloads and verifies the newer release, then hands over to its installer, which
/// replaces the programs and starts the wallet again. Only an opted-in miner resumes.
async fn install_update(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Some(av) = app.update.lock().clone() else {
        return err("no update available");
    };
    if !av.can_install {
        open_browser(&av.page);
        return Json(json!({"ok": true, "opened": av.page})).into_response();
    }
    #[cfg(target_os = "macos")]
    return err("Install the macOS release manually");
    #[cfg(not(target_os = "macos"))]
    match start_install(&app).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

/// Checks GitHub for a newer signed release right now.
async fn check_update(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    match tokio::task::spawn_blocking(update::check).await {
        Ok(Ok(found)) => {
            *app.update.lock() = found.clone();
            Json(json!({"update": found, "version": env!("CARGO_PKG_VERSION")})).into_response()
        }
        Ok(Err(e)) => err(format!("could not reach GitHub: {e}")),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
#[cfg(not(target_os = "macos"))]
struct AutoReq {
    on: bool,
}

/// Turns automatic installation of signed updates on or off.
#[cfg(not(target_os = "macos"))]
async fn auto_update(State(app): S, h: HeaderMap, Json(r): Json<AutoReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    {
        let mut s = app.settings.lock();
        s.auto_update = r.on;
        s.auto_update_chosen = true;
    }
    match app.save_settings() {
        Ok(()) => Json(json!({"ok": true, "auto_update": r.on})).into_response(),
        Err(e) => err(e),
    }
}

/// How often the wallet looks for a newer release, and how often it looks whether it is free
/// to install one it has found.
const UPDATE_CHECK_SECS: u64 = 600;
#[cfg(not(target_os = "macos"))]
const UPDATE_LOOK_SECS: u64 = 30;

/// The node and the miner are being replaced (see [`update_programs_with`]): nothing else
/// starts either meanwhile, and the watchdogs leave them alone.
pub static PROGRAMS_UPDATING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// How long the installer may take over the two programs before it is ended (it takes a
/// few seconds; one that hangs must not keep the node and the miner stopped).
#[cfg(not(target_os = "macos"))]
const INSTALLER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// Waits while the node and the miner are being replaced (some seconds; never longer than
/// the replacing may take at most).
fn wait_programs() {
    let t = std::time::Instant::now();
    while PROGRAMS_UPDATING.load(std::sync::atomic::Ordering::Acquire)
        && t.elapsed() < std::time::Duration::from_secs(240)
    {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// What `--version` of an installed program says ("1.0.66"), if it runs.
#[cfg(not(target_os = "macos"))]
fn program_version(name: &str) -> Option<String> {
    let out = hidden(&mut Command::new(sibling(name)))
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    Some(s.split_whitespace().last()?.to_string())
}

/// A wallet-only release may still ship an earlier node and miner. Remember only
/// successful applications of a verified installer, for this process only.
#[cfg(not(target_os = "macos"))]
struct AppliedPrograms {
    installer: String,
    programs: [String; 2],
}

#[cfg(not(target_os = "macos"))]
impl AppliedPrograms {
    fn matches(&self, installer: Option<&str>, read: impl FnOnce() -> Option<[String; 2]>) -> bool {
        installer == Some(&self.installer) && read().as_ref() == Some(&self.programs)
    }
}

#[cfg(not(target_os = "macos"))]
fn installed_hashes() -> Option<[String; 2]> {
    Some([
        update::sha256_file(&sibling("kryptond")).ok()?,
        update::sha256_file(&sibling("krypton-miner")).ok()?,
    ])
}

#[cfg(all(test, not(target_os = "macos")))]
mod program_update_tests {
    use super::AppliedPrograms;

    #[test]
    fn only_identical_installer_and_identical_programs_skip_reapplication() {
        let applied = AppliedPrograms {
            installer: "signed-setup".into(),
            programs: ["node".into(), "miner".into()],
        };
        let same = || Some(applied.programs.clone());
        assert!(applied.matches(Some("signed-setup"), same));
        assert!(!applied.matches(Some("changed-setup"), same));
        assert!(!applied.matches(None, same));
        assert!(!applied.matches(Some("signed-setup"), || None));
        for i in 0..2 {
            let mut changed = applied.programs.clone();
            changed[i].push_str("-changed");
            assert!(!applied.matches(Some("signed-setup"), || Some(changed)));
        }
    }
}

/// The wallet is busy (a swap runs or an offer is open) and cannot restart for the found
/// release: its node and miner are updated on their own, so that no node stays behind
/// because its owner trades. The wallet follows when it is free. A previously applied
/// installer can be skipped only while the installed program hashes still match.
#[cfg(not(target_os = "macos"))]
async fn update_programs(app: &Arc<App>) {
    let Some(av) = app.update.lock().clone().filter(|a| a.can_install) else {
        return;
    };
    // One attempt an hour for a release: a download that keeps failing is not fetched again
    // every ten minutes.
    {
        static TRIED: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);
        let mut t = TRIED.lock();
        if t.as_ref()
            .is_some_and(|(v, at)| *v == av.version && at.elapsed().as_secs() < 3600)
        {
            return;
        }
        *t = Some((av.version.clone(), std::time::Instant::now()));
    }
    let a = app.clone();
    let r = blocking(move || {
        static APPLIED: Mutex<Option<AppliedPrograms>> = Mutex::new(None);
        if APPLIED
            .lock()
            .as_ref()
            .is_some_and(|last| last.matches(av.installer_sha256.as_deref(), installed_hashes))
        {
            return Ok(None);
        }
        let versions = || program_version("kryptond").zip(program_version("krypton-miner"));
        if versions().is_some_and(|(n, m)| update::programs_current(&av.version, &n, &m)) {
            return Ok(None);
        }
        let dir = std::env::temp_dir().join(format!("genoryn-update-{}", av.version));
        let (installer, digest) = update::download_verified(&av, &dir, &a.dir)?;
        let done = update_programs_with(&a, &installer);
        // The download is not kept: the wallet's own update fetches and checks it again.
        if let Some(folder) = installer.parent() {
            let _ = std::fs::remove_dir_all(folder);
        }
        done?;
        *APPLIED.lock() = installed_hashes().map(|programs| AppliedPrograms {
            installer: digest,
            programs,
        });
        Ok(versions().map(|(node, miner)| {
            if node == miner {
                node
            } else {
                format!("kryptond {node} / krypton-miner {miner}")
            }
        }))
    })
    .await;
    match r {
        Ok(Some(v)) => {
            let text = format!(
                "The node and the miner were updated to {v}. The wallet itself updates as soon as no swap runs and no offer is open."
            );
            *app.update_status.lock() = text;
        }
        Ok(None) => {}
        Err(e) => {
            let text = format!("The node could not be updated yet ({e}); the wallet tries again.");
            *app.update_status.lock() = text;
        }
    }
}

/// Runs a verified installer over the node and the miner only (`--node-only`): both are
/// stopped in order, replaced and started again as their owner wants them at that moment.
/// The wallet keeps running.
#[cfg(not(target_os = "macos"))]
fn update_programs_with(a: &App, installer: &std::path::Path) -> Result<()> {
    use std::sync::atomic::Ordering;
    let install_dir = std::env::current_exe()?
        .parent()
        .context("install directory")?
        .to_path_buf();
    // From here to the end nothing else starts the node or the miner, and the watchdogs
    // leave them alone; one update at a time.
    if PROGRAMS_UPDATING.swap(true, Ordering::AcqRel) {
        anyhow::bail!("another node update is already in progress");
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            PROGRAMS_UPDATING.store(false, Ordering::Release);
        }
    }
    let _done = Done;
    // The miner ends in order (see `start_install`). What its owner wants stays as it is:
    // whoever stops or starts mining meanwhile is heard.
    {
        let _gate = resume::CONTROL.lock();
        let child = a.miner.lock().take();
        if let Some(c) = child {
            stop_miner_process(c, MINER_STOP_PATIENCE);
        }
    }
    {
        // No payment and no round of a swap is in the middle of using the node (they hold
        // the wallet; waited for, half a minute at most), and from here on the wallet reads
        // from the other nodes until its own is back at the tip.
        let _quiet = a.wallet.try_lock_for(std::time::Duration::from_secs(30));
        node::forget();
        let node = a.node.lock().take();
        if let Some(mut c) = node {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    let done = run_node_installer(installer, &install_dir);
    // Whatever happened, the node and the miner run again. The miner waits for the node
    // to be back at the tip (a minute at most), so it mines on it as before.
    node::forget();
    if node::WANTED.load(Ordering::Relaxed) {
        let _ = start_node(a);
        if a.miner_want.lock().is_some() {
            for _ in 0..30 {
                if node::synced() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
    }
    // As its owner wants it now. If it does not start, the wish stays, and the miner's
    // watchdog tries again.
    let _gate = resume::CONTROL.lock();
    let want = a.miner_want.lock().clone();
    if let Some((addr, backend, max_cpu)) = want
        && !a.miner_running()
        && start_miner(a, &addr, &backend, max_cpu).is_err()
    {
        *a.miner_want.lock() = Some((addr, backend, max_cpu));
    }
    done
}

/// The installer over the two programs, waited for at most [`INSTALLER_PATIENCE`].
#[cfg(not(target_os = "macos"))]
fn run_node_installer(installer: &std::path::Path, install_dir: &std::path::Path) -> Result<()> {
    let mut c = hidden(&mut Command::new(installer))
        .args(["--silent", "--node-only", "--dir"])
        .arg(install_dir)
        .stdin(Stdio::null())
        .spawn()
        .context("start the installer")?;
    let t = std::time::Instant::now();
    let status = loop {
        if let Some(s) = c.try_wait()? {
            break Some(s);
        }
        if t.elapsed() >= INSTALLER_PATIENCE {
            let _ = c.kill();
            let _ = c.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    anyhow::ensure!(
        status.is_some_and(|s| s.success()),
        "the installer did not replace the node"
    );
    Ok(())
}

/// Debug builds only (never in a release): runs the installer named by
/// `GENORYN_TEST_NODE_INSTALLER` over the node and the miner, as an update would, so the
/// whole step can be tried on a test network without a release.
#[cfg(not(target_os = "macos"))]
#[cfg(debug_assertions)]
async fn debug_update_programs(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Some(p) = std::env::var_os("GENORYN_TEST_NODE_INSTALLER") else {
        return err("GENORYN_TEST_NODE_INSTALLER is not set");
    };
    let a = app.clone();
    match blocking(move || update_programs_with(&a, std::path::Path::new(&p))).await {
        Ok(()) => Json(json!({"ok": true, "node": program_version("kryptond")})).into_response(),
        Err(e) => err(e),
    }
}

/// Downloads and verifies the found release, then hands over to its installer, which
/// replaces the programs and starts the wallet again (an opted-in miner resumes).
#[cfg(not(target_os = "macos"))]
async fn start_install(app: &Arc<App>) -> Result<()> {
    let av = app.update.lock().clone().context("no update available")?;
    anyhow::ensure!(
        av.can_install,
        "this update has no installer for this computer"
    );
    *app.update_status.lock() = format!("Downloading {} and checking its signature…", av.version);
    let a = app.clone();
    let r = blocking(move || {
        let dir = std::env::temp_dir().join(format!("genoryn-update-{}", av.version));
        let (installer, _) = update::download_verified(&av, &dir, &a.dir)?;
        // Do not re-arm an opted-out miner. Its restart plan is recorded at Start.
        let _gate = resume::CONTROL.lock();
        // The miner ends in order before the installer replaces it: the installer ends by
        // force whatever still runs, and a miner ended that way in the middle of its work
        // freezes the display for a moment. The new wallet starts it again.
        let want = a.miner_want.lock().take();
        let child = a.miner.lock().take();
        if let Some(c) = child {
            stop_miner_process(c, MINER_STOP_PATIENCE);
        }
        let started = (|| -> Result<()> {
            let install_dir = std::env::current_exe()?
                .parent()
                .context("install directory")?
                .to_path_buf();
            hidden(&mut Command::new(&installer))
                .arg("--silent")
                .arg("--launch")
                .arg("--dir")
                .arg(&install_dir)
                .spawn()
                .context("start the installer")?;
            Ok(())
        })();
        if started.is_err() {
            // Nothing is being installed: mining goes on as it was, and the download is
            // not kept (the next attempt fetches and checks it again).
            if let Some(folder) = installer.parent() {
                let _ = std::fs::remove_dir_all(folder);
            }
            if let Some((addr, backend, max_cpu)) = want {
                let _ = start_miner(&a, &addr, &backend, max_cpu);
            }
        }
        started
    })
    .await;
    match r {
        Ok(()) => {
            *app.update_status.lock() =
                "Installing the update; the wallet restarts in a moment".into();
            let q = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                q.quit.notify_one();
            });
            Ok(())
        }
        Err(e) => {
            *app.update_status.lock() = format!("Update failed: {e}");
            Err(e)
        }
    }
}

#[derive(Deserialize)]
struct RangeQ {
    range: Option<String>,
}

async fn net_stats(
    State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<RangeQ>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let range = q.range.unwrap_or_else(|| "24h".into());
    if !["1h", "6h", "24h", "7d", "30d", "all"].contains(&range.as_str()) {
        return err("unknown range");
    }
    let a = app.clone();
    match blocking(move || {
        let src = a
            .sources()?
            .into_iter()
            .next()
            .context("no node configured")?;
        src.stats(&range).map(scrub)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

async fn payment_proof(State(app): S, h: HeaderMap, Json(b): Json<Value>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let txid = b["txid"].as_str().unwrap_or("").to_string();
    let expected = b["wallet"].as_str().map(str::to_owned);
    let a = app.clone();
    match blocking(move || {
        let g = a.wallet.lock();
        let w = g.as_ref().context("unlock the wallet first")?;
        // Check under the same lock as the proof export. Another window may
        // have switched wallets since the transaction list was displayed.
        if expected.is_some_and(|short| short != w.address().short()) {
            anyhow::bail!("Wallet changed");
        }
        Ok(json!({ "proof": w.payment_proof(&txid)? }))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

async fn verify_proof(State(app): S, h: HeaderMap, Json(b): Json<Value>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let text = b["proof"].as_str().unwrap_or("").trim().to_string();
    let a = app.clone();
    match blocking(move || {
        let src = a
            .sources()?
            .into_iter()
            .next()
            .context("no node configured")?;
        let g = a.wallet.lock();
        let w = g.as_ref().context("unlock the wallet first")?;
        Ok(serde_json::to_value(w.verify_payment(&src, &text)?)?)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Opens a fixed project page in the system browser; the UI never passes a raw URL.
async fn open_link(State(app): S, h: HeaderMap, Json(b): Json<Value>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let own;
    // A transaction or block of the history, by its id: only a 64-character hexadecimal id
    // or a height ever becomes part of the link.
    let id = b["id"].as_str().unwrap_or("");
    let url = match b["target"].as_str().unwrap_or("") {
        "tx" if id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()) => {
            own = format!(
                "https://genoryn.io/explorer#/tx/{}",
                id.to_ascii_lowercase()
            );
            own.as_str()
        }
        "block" if !id.is_empty() && id.len() <= 12 && id.bytes().all(|c| c.is_ascii_digit()) => {
            own = format!("https://genoryn.io/explorer#/block/{id}");
            own.as_str()
        }
        // A Bitcoin transaction of a completed swap, on a public Bitcoin explorer (the
        // trade history shows them so anyone can look them up). Mainnet only.
        "btctx"
            if app.network == Network::Mainnet
                && id.len() == 64
                && id.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            own = format!("https://mempool.space/tx/{}", id.to_ascii_lowercase());
            own.as_str()
        }
        "address" => {
            let Some(short) = app
                .wallet
                .try_lock()
                .and_then(|g| g.as_ref().map(|w| w.address().short()))
            else {
                return err("unlock the wallet first");
            };
            own = format!("https://genoryn.io/explorer#/address/{short}");
            own.as_str()
        }
        "explorer" => "https://genoryn.io/explorer",
        "website" => "https://genoryn.io/",
        "docs" => "https://genoryn.io/docs",
        "node-guide" => "https://genoryn.io/full-node",
        "help" => "https://genoryn.io/help",
        "bugs" => "https://genoryn.io/bug-reports",
        "news" => "https://genoryn.io/updates",
        "hub" => "https://genoryn.org/",
        "community" => "https://genoryn.community/",
        "chat" => "https://genoryn.chat/",
        "apps" => "https://genoryn.app/",
        "live" => "https://genoryn.live/",
        "network" => "https://genoryn.net/",
        "audits" => "https://genoryn.io/audits",
        "source" => "https://github.com/genoryn/genoryn",
        "releases" => "https://github.com/genoryn/genoryn/releases",
        "exchange-sdk" => "https://github.com/genoryn/genoryn/tree/main/exchange-sdk",
        "integrate" => "https://genoryn.io/integrate",
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "unknown link"})),
            )
                .into_response();
        }
    };
    open_browser(url);
    Json(json!({"ok": true})).into_response()
}

async fn quit(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    board::stop::clear();
    app.quit.notify_one();
    Json(json!({"ok": true})).into_response()
}

/// If a wallet is already running for this network, returns its URL. `patient` waits
/// longer for the answer: a wallet that is proving can take seconds to reply.
fn running_instance(dir: &std::path::Path, patient: bool) -> Option<String> {
    use std::io::{Read, Write};
    let (connect, read) = if patient { (2_000, 6_000) } else { (600, 800) };
    let url = std::fs::read_to_string(dir.join("wallet-instance.url")).ok()?;
    let host = url
        .trim()
        .strip_prefix("http://")?
        .split('/')
        .next()?
        .to_string();
    let addr: std::net::SocketAddr = host.parse().ok()?;
    // The file is only a hint: the window opens nothing but a wallet on this computer.
    if !addr.ip().is_loopback() {
        return None;
    }
    let mut s =
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(connect))
            .ok()?;
    s.set_read_timeout(Some(std::time::Duration::from_millis(read)))
        .ok()?;
    write!(s, "GET /api/ping HTTP/1.0\r\nHost: {host}\r\n\r\n").ok()?;
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    buf.contains("genoryn-krypton-wallet")
        .then(|| url.trim().to_string())
}

/// Asks the wallet that is already running to show its main window (a second launch: the
/// desktop icon clicked again). True when that wallet has native windows and did; false
/// when it cannot (then this process shows a window on it, as before).
fn ask_main_window(url: &str, review: Option<&market_link::Draft>) -> bool {
    use std::io::{Read, Write};
    let Some((origin, token)) = url.trim().split_once("/#") else {
        return false;
    };
    let Some(host) = origin.strip_prefix("http://") else {
        return false;
    };
    let Ok(addr) = host.parse::<std::net::SocketAddr>() else {
        return false;
    };
    if !addr.ip().is_loopback() || token.is_empty() || !token.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return false;
    }
    let Ok(mut s) =
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(2_000))
    else {
        return false;
    };
    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(4_000)));
    let body = json!({"tab":"main","review":review.map(market_link::Draft::uri)}).to_string();
    let sent = write!(
        s,
        "POST /api/window HTTP/1.0\r\nHost: {host}\r\nx-token: {token}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    if sent.is_err() {
        return false;
    }
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    if review.is_some()
        && buf
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("HTTP/1.") && line.contains(" 409 "))
    {
        // A draft is already being reviewed. Leave that window and its focus alone.
        return true;
    }
    buf.starts_with("HTTP/1.") && buf.contains(" 200 ") && buf.contains("\"native\":true")
}

/// Links the embedded window may hand to the system browser.
#[cfg(any(windows, target_os = "macos"))]
fn project_link(url: &str) -> bool {
    let path = url.strip_prefix("https://").unwrap_or("");
    (url.starts_with("https://genoryn.io/") || url.starts_with("https://github.com/genoryn/"))
        && url
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~:/?#=+".contains(&c))
        // No dot segments or empty segments: `github.com/genoryn/../x` is another repository.
        && !path.split(['/', '?', '#']).any(|seg| seg == ".." || seg == ".")
        && !path.contains("//")
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let _ = hidden(Command::new("rundll32").args(["url.dll,FileProtocolHandler", url])).spawn();
    #[cfg(unix)]
    {
        let opener = if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "xdg-open"
        };
        let mut cmd = Command::new(opener);
        cmd.arg(url);
        proxy::strip(&mut cmd);
        let _ = cmd.spawn();
    }
}

/// Runs the local wallet server. Sends (url, app) once listening; returns after shutdown.
/// From 1.0.65 every wallet runs its own full node and helps the network, switched on once
/// here; the owner can go back to light mode with one switch. Not behind a proxy (Tor): that
/// node would connect to other nodes from this computer's own address. Not without `room`
/// for the chain either. Returns the notice the page shows once.
fn full_default(s: &mut Settings, room: u64, network: Network) -> u8 {
    if s.full_default_applied {
        return 0;
    }
    s.full_default_applied = true;
    if !helps(network) {
        return 0;
    }
    if s.proxy.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        return 0;
    }
    if room < node::MIN_FREE_DISK {
        return node::NOTICE_NO_ROOM;
    }
    s.mode = "full".into();
    node::NOTICE_FULL
}

async fn serve(
    port: u16,
    network: Network,
    dir: PathBuf,
    inbox: market_link::Inbox,
    ready: std::sync::mpsc::Sender<Result<(String, Arc<App>)>>,
) -> Result<()> {
    let mut settings: Settings = std::fs::read(dir.join("wallet-settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Settings {
            mode: "light".into(),
            nodes: vec![PUBLIC_NODE.into()],
            auto_update: false,
            auto_update_chosen: false,
            btc_backend: None,
            btc_network: None,
            share_prices: None,
            accept_peers: None,
            portmap: None,
            full_default_applied: false,
            language: None,
            proxy: None,
            lock_hours: None,
            #[cfg(not(target_os = "macos"))]
            miner_max_temp: None,
            #[cfg(not(target_os = "macos"))]
            miner_restart: None,
            legacy_chat_disabled: false,
        });
    settings.language = settings.language.filter(|l| i18n::known(l));
    // Start the full node under the same disk and proxy rules as Windows.
    // Inbound connections and router port mapping require an explicit opt-in.
    #[cfg(target_os = "macos")]
    {
        settings.accept_peers.get_or_insert(false);
        settings.portmap.get_or_insert(false);
    }
    if !settings.full_default_applied {
        // Free space unknown: no node by itself (the owner can still switch it on).
        let room = fs4::available_space(&dir).unwrap_or(0);
        let notice = full_default(&mut settings, room, network);
        node::NOTICE.store(notice, std::sync::atomic::Ordering::Relaxed);
        if let Ok(b) = serde_json::to_vec_pretty(&settings) {
            let _ = write_settings(&dir.join("wallet-settings.json"), &b);
        }
    }
    let token = hex::encode(rand::random::<[u8; 24]>());
    let vault = vault::Vault::new(&dir);
    let app = Arc::new(App {
        network,
        dir,
        token: token.clone(),
        settings: Mutex::new(settings),
        wallet: Mutex::new(None),
        busy: Mutex::new(String::new()),
        progress: Mutex::new(None),
        node: Mutex::new(None),
        #[cfg(not(target_os = "macos"))]
        miner: Mutex::new(None),
        #[cfg(not(target_os = "macos"))]
        miner_want: Mutex::new(None),
        #[cfg(not(target_os = "macos"))]
        miner_stats: Arc::new(Mutex::new(MinerStats::default())),
        account: Mutex::new(None),
        last_error: Mutex::new(String::new()),
        quit: tokio::sync::Notify::new(),
        update: Mutex::new(None),
        update_status: Mutex::new(String::new()),
        vault,
        published: Mutex::new(None),
        incoming: incoming::Monitor::default(),
        ui: Mutex::new(None),
        market_inbox: Mutex::new(inbox),
    });
    vault::apply_lock_choice(&app, None);

    // Full-node mode: our node starts with the wallet, and is watched from then on.
    if app.settings.lock().mode == "full" {
        node::WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = spawn_node(&app);
    }
    tokio::spawn(node::watch(app.clone()));
    proxy::start(&app.dir);
    // A miner the user chose to resume waits for the matching payout wallet.
    #[cfg(not(target_os = "macos"))]
    resume::start(&app);
    // Look for a newer signed release shortly after start and then every ten minutes; with
    // automatic updates on, install it the moment the wallet is free.
    let up = app.clone();
    tokio::spawn(async move {
        if up.network == Network::Devnet {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        // When GitHub's API was last asked although the release page could not be read.
        let mut asked: Option<std::time::Instant> = None;
        loop {
            // The look itself is one small request to the release page. GitHub's API (sixty
            // requests an hour for everyone behind one address) is asked only for a release
            // this wallet does not know yet, or once an hour if the page cannot be read.
            let known = up.update.lock().as_ref().map(|u| u.version.clone());
            let ask = match tokio::task::spawn_blocking(update::latest_version).await {
                Ok(Some(v)) => {
                    update::newer(&v, env!("CARGO_PKG_VERSION")) && known.as_deref() != Some(&v)
                }
                _ => asked.is_none_or(|t| t.elapsed().as_secs() >= 3600),
            };
            if ask {
                asked = Some(std::time::Instant::now());
                if let Ok(Ok(found)) = tokio::task::spawn_blocking(update::check).await {
                    *up.update.lock() = found;
                }
            }
            #[cfg(target_os = "macos")]
            tokio::time::sleep(std::time::Duration::from_secs(UPDATE_CHECK_SECS)).await;
            #[cfg(not(target_os = "macos"))]
            {
                let auto = {
                    let s = up.settings.lock();
                    s.auto_update || !s.auto_update_chosen
                };
                let ready = up.update.lock().as_ref().is_some_and(|u| u.can_install);
                if auto && ready {
                    // The wallet itself: never while a swap runs or an offer is open, in any
                    // wallet, even a locked one (the wallet restarts locked, and only an
                    // unlocked wallet can carry them on). Looked at every 30 seconds for ten
                    // minutes; an attempt that failed is made again after five minutes (one
                    // whose download failed waits an hour or longer: see
                    // `update::download_verified`). The node and the miner: at once, also
                    // while the wallet is busy, but not in the middle of a payment being made.
                    let mut wait = 0u32;
                    let mut programs = false;
                    for _ in 0..UPDATE_CHECK_SECS / UPDATE_LOOK_SECS {
                        let working = !up.busy.lock().is_empty();
                        let free =
                            !working && up.vault.hold.lock().is_empty() && !vault::any_work(&up);
                        if free && wait == 0 {
                            if start_install(&up).await.is_ok() {
                                // The installer ends this wallet within moments. If it is still
                                // here after ten minutes, the installer failed: look again.
                                tokio::time::sleep(std::time::Duration::from_secs(
                                    UPDATE_CHECK_SECS,
                                ))
                                .await;
                                break;
                            }
                            wait = 300 / UPDATE_LOOK_SECS as u32;
                        } else if !free && !working && !programs {
                            programs = true;
                            update_programs(&up).await;
                        }
                        wait = wait.saturating_sub(1);
                        tokio::time::sleep(std::time::Duration::from_secs(UPDATE_LOOK_SECS)).await;
                    }
                } else {
                    tokio::time::sleep(std::time::Duration::from_secs(UPDATE_CHECK_SECS)).await;
                }
            }
        }
    });

    // The automatic lock runs on its own timer: a slow or hostile node stalling the sync
    // below must not keep a wallet open.
    let ttl = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            let a = ttl.clone();
            let _ = tokio::task::spawn_blocking(move || {
                vault::expire(&a);
                #[cfg(not(target_os = "macos"))]
                miner_watchdog(&a);
            })
            .await;
        }
    });

    tokio::spawn(incoming::run(app.clone()));

    // Background sync while unlocked.
    // Every 5 s a quick look at the swap board's mailboxes (a buyer taking an offer gets
    // an answer within seconds), every 15 s the full round.
    let bg = app.clone();
    tokio::spawn(async move {
        // Start with the full round, including the first pool snapshot.
        let mut round: u64 = 2;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            round += 1;
            let a = bg.clone();
            if !round.is_multiple_of(3) {
                let _ = tokio::task::spawn_blocking(move || {
                    let wait = centers::tor_wait(&a.settings.lock().nodes);
                    centers::wait_over(&mut a.last_error.lock(), wait);
                    if wait.is_some() {
                        return;
                    }
                    let Ok(sources) = a.sources() else { return };
                    let src = Multi(sources);
                    if let Some(mut g) = a.wallet.try_lock()
                        && let Some(w) = g.as_mut()
                    {
                        swaps::quick(&a, w, &src);
                        snapshot(w);
                    }
                    vault::quick_others(&a, &src);
                })
                .await;
                continue;
            }
            let _ = tokio::task::spawn_blocking(move || {
                vault::expire(&a);
                // A private mode sends nothing until Tor carries it: the card says so, and
                // the sync starts by itself once Tor is ready.
                let wait = centers::tor_wait(&a.settings.lock().nodes);
                if let Some(wait) = wait {
                    *a.last_error.lock() = wait.to_string();
                    return;
                }
                let Ok(sources) = a.sources() else { return };
                let src = Multi(sources);
                // Lock order everywhere: registry, then active wallet, then others.
                let reg = a.vault.reg.lock().clone();
                let local = incoming::endpoint(&a).is_some();
                let pool = src.0.first().and_then(|c| incoming::fetch(&a, c, None));
                if let Some(mut g) = a.wallet.try_lock()
                    && let Some(w) = g.as_mut()
                {
                    let sync = src.cross_check().and_then(|_| w.sync(&src, |_, _| {}));
                    #[cfg(target_os = "macos")]
                    if sync.is_err() && src.0.first().is_some_and(|c| c.base == a.local_node()) {
                        node::forget();
                    }
                    #[cfg(target_os = "macos")]
                    if vault::lock_pending() {
                        return;
                    }
                    let synced = sync.is_ok();
                    match sync {
                        Ok(_) => a.last_error.lock().clear(),
                        Err(e) => {
                            let host = src
                                .0
                                .first()
                                .map(|c| a.node_label(&c.base))
                                .unwrap_or_default();
                            *a.last_error.lock() =
                                centers::sync_problem(&e, proxy::private(), &host);
                        }
                    }
                    if let Some(batch) = &pool {
                        batch.observe(&a, w, local, synced);
                    }
                    snapshot(w);
                    let txs = pool.as_ref().map(|p| p.pool.0.as_slice()).unwrap_or(&[]);
                    swaps::tick(&a, w, &src, txs);
                    if synced {
                        board::stop::tick(&a, w, &src);
                    }
                    snapshot(w);
                    // Name the wallet by what it is, not by what was active before we
                    // got it (a switch may have happened in between).
                    let fp = vault::fingerprint(w);
                    if let Some(e) = reg.wallets.iter().find(|e| e.fp == fp) {
                        a.vault.note(&e.id, w);
                        a.vault.note_work(&e.id, w);
                    }
                    let owner = krypton_crypto::field::digest_to_bytes(&w.address().owner);
                    let encoded = w.address().encode();
                    drop(g);
                    vault::save_work(&a);
                    vault::remember_addr(&a, &fp, &encoded);
                    if let Some(c) = src.0.first() {
                        *a.account.lock() = c.miner_account(&owner).ok();
                    }
                }
                vault::sync_others(&a, &src, pool.as_ref().map(|p| &p.pool));
            })
            .await;
        }
    });

    let page: &'static str = Box::leak(
        versioned(&UI.replace("<!--FX_HEAD-->", &format!("<!--I18N-->{}", assets::FX_HEAD)))
            .into_boxed_str(),
    );
    let router = Router::new()
        .route(
            "/",
            get(move |State(app): S| async move {
                let lang = app.settings.lock().language.clone().unwrap_or_default();
                (
                    [(header::CACHE_CONTROL, "no-store")],
                    Html(i18n::page(page, &lang)),
                )
            }),
        )
        .route("/api/language", post(set_language))
        .route("/api/i18n/{lang}", get(language_catalog))
        .route("/assets/{*path}", get(asset))
        .route("/api/state", get(state))
        .route("/api/incoming-status", get(incoming::status))
        .route("/api/create", post(create))
        .route("/api/unlock", post(unlock))
        .route("/api/wallets", get(vault::list))
        .route("/api/wallets/add", post(vault::add))
        .route("/api/wallets/unlock", post(vault::unlock_one))
        .route("/api/wallets/lock", post(vault::lock_one))
        .route("/api/wallets/lock-all", post(vault::lock_all))
        .route("/api/wallets/use", post(vault::use_wallet))
        .route("/api/wallets/rename", post(vault::rename))
        .route("/api/wallets/remove", post(vault::remove))
        .route("/api/wallets/password", post(vault::change_password))
        .route("/api/wallets/reveal", post(vault::reveal_one))
        .route("/api/wallets/export", post(vault::export))
        .route(
            "/api/wallets/import",
            post(vault::import).layer(axum::extract::DefaultBodyLimit::max(
                vault::MAX_BACKUP + (1 << 20),
            )),
        )
        .route("/api/auto-lock", post(set_auto_lock))
        .route("/api/password/strength", post(vault::password_strength))
        .route("/api/lock", post(lock))
        .route("/api/reveal", post(reveal))
        .route("/api/send", post(send))
        .route("/api/send-plan", get(send_plan))
        .route("/api/send-progress", get(send_progress))
        .route("/api/publish", post(publish))
        .route("/api/settings", post(save_settings))
        .route("/api/node/start", post(node_start))
        .route("/api/node/stop", post(node_stop))
        .route("/api/window", post(window_open))
        .route("/api/ping", get(|| async { "genoryn-krypton-wallet" }))
        .route("/api/quit", post(quit))
        .route("/api/open", post(open_link))
        .route("/api/proof", post(payment_proof))
        .route("/api/stats", get(net_stats))
        .route("/api/blocks", get(recent_blocks))
        .route("/api/published", get(published))
        .route("/api/history", get(history_page))
        .route("/api/contacts", get(contacts::list))
        .route("/api/contacts/save", post(contacts::save))
        .route("/api/contacts/delete", post(contacts::delete))
        .route(
            "/api/contacts/import",
            post(contacts::import).layer(axum::extract::DefaultBodyLimit::max(
                contacts::IMPORT_MAX + (1 << 20),
            )),
        )
        .route("/api/contacts/export", post(contacts::export))
        .route("/api/fees", get(fees))
        .route("/api/resolve", get(resolve))
        .route("/api/address/check", post(address_check_api))
        .route("/api/qr", get(qr))
        .route("/api/update/check", post(check_update));
    #[cfg(not(target_os = "macos"))]
    let router = router
        .route("/api/miner/start", post(miner_start))
        .route("/api/miner/stop", post(miner_stop))
        .route("/api/miner/restart", post(miner_restart))
        .route("/api/devices", get(devices))
        .route("/api/update/auto", post(auto_update));
    #[cfg(not(target_os = "macos"))]
    #[cfg(debug_assertions)]
    let router = router.route("/api/debug/update-programs", post(debug_update_programs));
    let router = router
        .route("/api/chain", get(chain_info))
        .route("/api/netmap", get(netmap))
        .route("/api/node", get(node::status))
        .route("/api/node/peers", get(node::peers))
        .route("/api/node/netmap", get(node::netmap))
        .route("/api/node/notice", post(node::notice_seen))
        .route("/api/privacy", get(centers::privacy))
        .route("/api/privacy/test", post(centers::privacy_test))
        .route("/api/privacy/mode", post(centers::privacy_mode))
        .route("/api/dev", get(centers::dev))
        .route("/api/dev/call", get(centers::dev_call))
        .route("/api/news", get(news::news))
        .route("/api/update", post(install_update))
        .route("/api/verify-proof", post(verify_proof))
        .route("/api/swaps", get(swaps::list))
        .route("/api/swap/request", post(swaps::request))
        .route("/api/swap/accept", post(swaps::accept))
        .route("/api/swap/receive", post(swaps::receive))
        .route("/api/swap/decode", post(swaps::decode))
        .route("/api/swap/cancel", post(swaps::cancel))
        .route("/api/board", get(board::list))
        .route("/api/board/publish", post(board::publish))
        .route("/api/board/take", post(board::take))
        .route("/api/board/preview-all", post(board::batch::preview))
        .route("/api/board/take-all", post(board::batch::start))
        .route("/api/board/cancel", post(board::cancel))
        .route("/api/board/recover-btc", post(board::recover_btc))
        .route("/api/refunds", get(board::refunds_list))
        .route("/api/refunds/check", post(board::refunds_check))
        .route("/api/board/untake", post(board::untake))
        .route("/api/quick/quote", post(board::quick_quote))
        .route("/api/quick/start", post(board::quick_start))
        .route("/api/quick/stop", post(board::stop::change))
        .route("/api/btc", get(board::btc_info))
        .route("/api/btc/send", post(board::btc_send))
        .route("/api/btc/speedup", post(board::btc_speedup))
        .route("/api/swap/adopt", post(board::adopt))
        .route("/api/console", post(console::run))
        .route("/api/console/commands", get(console::commands))
        .route("/api/swap/settings", post(swaps::settings))
        .route("/api/trades", get(trades::page))
        .route("/api/trades/summary", get(trades::summary))
        .route("/api/trades/mine", get(trades::mine))
        .route("/api/trades/export", post(trades::export))
        .route("/api/coins", get(coins::list))
        .route("/api/coin/send", post(coins::send))
        .route("/api/coin/preview", post(coins::preview))
        .route("/api/coin/deploy", post(coins::deploy))
        .route("/api/coin/issuer", post(coins::issuer))
        .route("/api/coin/market", get(coins::market))
        .route("/api/coin/offer", post(coins::post_offer))
        .route("/api/coin/offer/cancel", post(coins::cancel_offer))
        .route("/api/coin/take", post(coins::take))
        .merge(locks::start(&app))
        .with_state(app.clone())
        .layer(axum::middleware::from_fn(local_only));
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(Err(anyhow!("cannot listen on 127.0.0.1:{port}: {e}")));
            return Err(e.into());
        }
    };
    let url = format!("http://{}/#{}", listener.local_addr()?, token);
    let instance_file = app.dir.join("wallet-instance.url");
    // The fragment is a bearer credential, even for a loopback listener.
    let mut instance = std::fs::OpenOptions::new();
    instance.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut instance, 0o600);
    std::io::Write::write_all(&mut instance.open(&instance_file)?, url.as_bytes())?;
    // The address with its session token is in the file only (readable by this user
    // alone): printed, it would end up in terminal scrollback and logs.
    println!(
        "Genoryn Krypton wallet ({}) running at http://{}/ (the link with its session token is in {})",
        network.as_str(),
        listener.local_addr()?,
        instance_file.display()
    );
    let _ = ready.send(Ok((url, app.clone())));
    let q = app.clone();
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = q.quit.notified() => {},
            }
            board::stop::clear();
        })
        .await?;
    let _ = std::fs::remove_file(&instance_file);
    #[cfg(not(target_os = "macos"))]
    let miner = {
        let _gate = resume::CONTROL.lock();
        *app.miner_want.lock() = None;
        resume::closing(&app);
        app.miner.lock().take()
    };
    #[cfg(not(target_os = "macos"))]
    if let Some(c) = miner {
        let _ =
            tokio::task::spawn_blocking(move || stop_miner_process(c, MINER_STOP_PATIENCE)).await;
    }
    // The watchdog must not start the node again while the wallet closes.
    node::WANTED.store(false, std::sync::atomic::Ordering::Relaxed);
    if let Some(mut c) = app.node.lock().take() {
        let _ = c.kill();
    }
    tor::stop();
    Ok(())
}

fn main() -> Result<()> {
    // The registry command always prefixes its single untrusted argument with a
    // fixed switch. Reject any extra arguments before command-line parsing or I/O.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let open_only = cfg!(windows) && market_link::open_only(&args);
    let review = if open_only {
        None
    } else {
        match market_link::activation(&args) {
            Ok(None) => None,
            Ok(Some(draft)) if cfg!(windows) => Some(draft),
            _ => return Ok(()),
        }
    };
    let a = if open_only || review.is_some() {
        Args {
            network: "mainnet".into(),
            port: 0,
            no_browser: false,
        }
    } else {
        Args::parse()
    };
    let network = Network::parse(&a.network).context("unknown network")?;
    verified::set_network(network);
    let dir = data_dir(network);
    std::fs::create_dir_all(&dir)?;
    // Wallet files, settings and the session link: for this user alone.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for d in [dir.parent(), Some(dir.as_path())].into_iter().flatten() {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    // Before any thread exists (see `proxy::install`).
    proxy::install(&dir);
    // Only one wallet may use a data directory: two would overwrite each other's wallet
    // files. The lock is held until this process ends. The lock is taken first: only a
    // wallet that holds it is asked to show itself (a second launch, the desktop icon
    // clicked again), so a link left by one that crashed is never followed. A wallet that
    // holds it but does not answer is busy (proving) or just closing: wait for it.
    let instance_lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("wallet.lock"))
        .context("open the wallet lock file")?;
    let mut waited = 0;
    while instance_lock.try_lock().is_err() {
        if let Some(url) = running_instance(&dir, waited > 0) {
            // The running wallet shows its own main window; a wallet without windows (in
            // a browser, or started with --no-browser) gets one from this process.
            if !a.no_browser && !ask_main_window(&url, review.as_ref()) {
                window::show(&url, None, None);
            }
            return Ok(());
        }
        waited += 1;
        anyhow::ensure!(
            waited < 30,
            "Genoryn Krypton is already running for this network but does not answer; wait a moment and try again"
        );
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let _ = std::fs::remove_file(dir.join("wallet-instance.url"));
    let (tx, rx) = std::sync::mpsc::channel();
    let port = a.port;
    let mut inbox = market_link::Inbox::default();
    if let Some(draft) = review {
        inbox.offer(draft, std::time::Instant::now());
    }
    let server = std::thread::spawn(move || -> Result<()> {
        let rt = tokio::runtime::Runtime::new()?;
        rt.block_on(serve(port, network, dir, inbox, tx))
    });
    let (url, app) = rx.recv().context("wallet server stopped")??;
    if a.no_browser {
        let _ = server.join();
        return Ok(());
    }
    window::show(&url, Some(app), Some(server));
    Ok(())
}

/// The wallet window: a native window with an embedded WebView2 view on Windows,
/// WebKit on macOS and the system browser elsewhere (or when WebView2 is missing).
mod window {
    use super::App;
    use std::sync::Arc;

    type Server = std::thread::JoinHandle<anyhow::Result<()>>;

    #[cfg(any(windows, target_os = "macos"))]
    pub fn show(url: &str, app: Option<Arc<App>>, server: Option<Server>) {
        use super::{Geo, Screen, UiCmd, Windows};
        use std::collections::HashMap;
        use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
        use tao::event::{Event, WindowEvent};
        use tao::event_loop::{
            ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget,
        };
        use tao::window::{Icon, Window, WindowBuilder, WindowId};

        #[derive(Debug)]
        enum User {
            Quit,
            /// A section in a window of its own.
            Open(String),
            /// The main window, shown again.
            ShowMain,
            /// The page of a section's window named itself.
            Title(WindowId, String),
            /// The main window goes out of sight, once its closing sound has played.
            HideMain,
        }
        /// A section's own window. The view goes before its window.
        struct Extra {
            _view: wry::WebView,
            window: Window,
            tab: String,
        }

        fn screens(t: &EventLoopWindowTarget<User>) -> Vec<Screen> {
            t.available_monitors()
                .map(|m| {
                    let (p, s) = (m.position(), m.size());
                    Screen {
                        x: p.x,
                        y: p.y,
                        w: s.width,
                        h: s.height,
                    }
                })
                .collect()
        }
        /// A window where it was last time, if a monitor still shows that place; else of
        /// the given size, at `at` or where the system puts it.
        fn window_at(
            t: &EventLoopWindowTarget<User>,
            icon: Option<Icon>,
            size: LogicalSize<f64>,
            place: Option<Geo>,
            at: Option<PhysicalPosition<i32>>,
        ) -> Option<Window> {
            // Dark before the page has drawn, and whenever the view has nothing to show:
            // a window without a colour of its own is white until then.
            let b = WindowBuilder::new()
                .with_title("Genoryn Krypton")
                .with_min_inner_size(LogicalSize::new(420.0, 600.0))
                .with_window_icon(icon)
                .with_background_color((0, 0, 0, 255))
                .with_theme(Some(tao::window::Theme::Dark));
            let b = match place.and_then(|g| g.on(&screens(t))) {
                Some(g) => b
                    .with_position(PhysicalPosition::new(g.x, g.y))
                    .with_inner_size(PhysicalSize::new(g.w, g.h))
                    .with_maximized(g.max),
                None => {
                    let b = b.with_inner_size(size);
                    match at {
                        Some(p) => b.with_position(p),
                        None => b,
                    }
                }
            };
            b.build(t).ok()
        }
        /// The wallet's page in a native view, with what it may and may not do.
        fn view(
            window: &Window,
            url: &str,
            origin: String,
            title: Option<(EventLoopProxy<User>, WindowId)>,
        ) -> Option<wry::WebView> {
            let mut b = wry::WebViewBuilder::new()
                .with_url(url)
                .with_background_color((0, 0, 0, 255))
                .with_devtools(false)
                .with_incognito(cfg!(target_os = "macos"))
                // The page reads the clipboard back after copying an address, to say that
                // it holds exactly that address (it has no other use for it).
                .with_clipboard(true)
                .with_navigation_handler(move |to| {
                    if to.starts_with(&origin) || to == "about:blank" {
                        return true;
                    }
                    if super::project_link(&to) {
                        super::open_browser(&to);
                    }
                    false
                })
                .with_new_window_req_handler(|to, _| {
                    if super::project_link(&to) {
                        super::open_browser(&to);
                    }
                    wry::NewWindowResponse::Deny
                });
            if let Some((proxy, id)) = title {
                b = b.with_document_title_changed_handler(move |t| {
                    let _ = proxy.send_event(User::Title(id, t));
                });
            }
            b.build(window).ok()
        }
        /// Remembers where a window is, as a normal window (not while it is minimized or
        /// hidden; a maximized one keeps the size it had before). True when that changed.
        fn note(places: &mut HashMap<String, Geo>, name: &str, w: &Window) -> bool {
            if w.is_minimized() || !w.is_visible() {
                return false;
            }
            let old = places.get(name).copied();
            let new = if w.is_maximized() {
                old.map(|g| Geo { max: true, ..g })
            } else {
                w.outer_position()
                    .ok()
                    .map(|p| {
                        let s = w.inner_size();
                        Geo {
                            x: p.x,
                            y: p.y,
                            w: s.width,
                            h: s.height,
                            max: false,
                        }
                    })
                    .filter(|g| g.w >= 240 && g.h >= 240)
            };
            match new {
                Some(g) if Some(g) != old => {
                    places.insert(name.to_string(), g);
                    true
                }
                _ => false,
            }
        }
        /// With no window left to see: keep running while there is work that needs the
        /// wallet (the miner, open offers, swaps in progress), else stop the server (and
        /// its node); the watcher then ends the loop.
        fn quit_if_idle(a: &App) {
            let busy = !a.vault.hold.lock().is_empty();
            #[cfg(target_os = "macos")]
            let idle = !busy && a.busy.lock().is_empty() && !super::vault::any_work(a);
            #[cfg(not(target_os = "macos"))]
            let idle = !busy && !a.miner_running() && a.miner_want.lock().is_none();
            if idle {
                a.quit.notify_one();
            }
        }

        let event_loop = EventLoopBuilder::<User>::with_user_event().build();
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn genoryn_menu();
            }
            // Tao has initialized NSApplication on the main thread.
            unsafe {
                genoryn_menu();
            }
        }
        let icon = decode_icon().and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok());
        let dir = app.as_ref().map(|a| a.dir.clone());
        let Windows {
            mut places,
            mut open,
        } = dir.as_deref().map(super::load_windows).unwrap_or_default();
        let Some(window) = window_at(
            &event_loop,
            icon.clone(),
            LogicalSize::new(1280.0, 860.0),
            places.get("main").copied(),
            None,
        ) else {
            return fallback(url, server);
        };
        let origin = url.split('#').next().unwrap_or(url).to_string();
        let token = url.split_once('#').map(|x| x.1).unwrap_or("").to_string();
        let main_title = Some((event_loop.create_proxy(), window.id()));
        let Some(webview) = view(&window, url, origin.clone(), main_title) else {
            drop(window);
            return fallback(url, server);
        };
        // The server's way to this thread: the page asks it for a section in a window of
        // its own, a second launch for the main window.
        if let Some(a) = &app {
            let ask = parking_lot::Mutex::new(event_loop.create_proxy());
            *a.ui.lock() = Some(Box::new(move |c| {
                ask.lock()
                    .send_event(match c {
                        UiCmd::Open(tab) => User::Open(tab),
                        UiCmd::ShowMain => User::ShowMain,
                    })
                    .is_ok()
            }));
        }
        // When the server stops (Quit button), close the windows too.
        let proxy = event_loop.create_proxy();
        let mut server = server;
        let watcher = server.take().map(|s| {
            std::thread::spawn(move || {
                let _ = s.join();
                let _ = proxy.send_event(User::Quit);
            })
        });
        let _keep = (webview, watcher);
        #[cfg(target_os = "macos")]
        let mut _keep = _keep;
        let titles = event_loop.create_proxy();
        // The sections that were in windows of their own when the wallet was last running
        // open again, each where it was; the main window stays the one in front.
        if app.is_some() && !open.is_empty() {
            for tab in open.clone() {
                let _ = titles.send_event(User::Open(tab));
            }
            let _ = titles.send_event(User::ShowMain);
        }
        let main_id = window.id();
        let mut extras: HashMap<WindowId, Extra> = HashMap::new();
        // Places are written when a window opens or closes and at the end, and while one
        // is being moved every two seconds at most; the loop wakes up to write the last
        // of a move.
        const FLUSH: std::time::Duration = std::time::Duration::from_secs(2);
        let mut dirty = false;
        let mut written = std::time::Instant::now();
        // The main window was asked to close and waits for its closing sound.
        let mut closing = false;
        event_loop.run(move |event, target, flow| {
            *flow = ControlFlow::Wait;
            let mut write = false;
            match event {
                Event::WindowEvent {
                    window_id, event, ..
                } => match event {
                    WindowEvent::CloseRequested => {
                        if window_id == main_id {
                            note(&mut places, "main", &window);
                            match &app {
                                // The main window goes out of sight. Sections in their own
                                // windows stay; with none of them open, the wallet keeps
                                // running only while it has work (the desktop icon shows
                                // the window again; Quit stops everything). It goes once
                                // the page has played its closing sound: at most 0.6 s
                                // later, whatever the page does.
                                Some(_) if !closing => {
                                    closing = true;
                                    let late = titles.clone();
                                    std::thread::spawn(move || {
                                        std::thread::sleep(std::time::Duration::from_millis(600));
                                        let _ = late.send_event(User::HideMain);
                                    });
                                    let soon = titles.clone();
                                    let asked = _keep.0.evaluate_script_with_callback(
                                        "typeof sndStop==='function'?sndStop():0",
                                        move |r| {
                                            let ms = r.trim().parse::<u64>().unwrap_or(0).min(550);
                                            let soon = soon.clone();
                                            std::thread::spawn(move || {
                                                std::thread::sleep(
                                                    std::time::Duration::from_millis(ms),
                                                );
                                                let _ = soon.send_event(User::HideMain);
                                            });
                                        },
                                    );
                                    if asked.is_err() {
                                        let _ = titles.send_event(User::HideMain);
                                    }
                                }
                                Some(_) => {}
                                None => *flow = ControlFlow::Exit,
                            }
                        } else if let Some(x) = extras.remove(&window_id) {
                            note(&mut places, &x.tab, &x.window);
                            // Closed by hand: it does not open again by itself.
                            open.retain(|t| t != &x.tab);
                            drop(x);
                            if extras.is_empty()
                                && !window.is_visible()
                                && let Some(a) = &app
                            {
                                quit_if_idle(a);
                            }
                        }
                        write = true;
                    }
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        dirty |= if window_id == main_id {
                            note(&mut places, "main", &window)
                        } else if let Some(x) = extras.get(&window_id) {
                            note(&mut places, &x.tab, &x.window)
                        } else {
                            false
                        };
                    }
                    _ => {}
                },
                Event::UserEvent(User::Open(tab)) => {
                    if let Some(x) = extras.values().find(|x| x.tab == tab) {
                        // One window per section: it comes to the front.
                        x.window.set_minimized(false);
                        x.window.set_focus();
                    } else {
                        // A little down and to the right of the main window, each further.
                        let step = 44 * (extras.len() as i32 + 1);
                        let at = if window.is_visible() && !window.is_minimized() {
                            window
                                .outer_position()
                                .ok()
                                .map(|p| PhysicalPosition::new(p.x + step, p.y + step))
                        } else {
                            None
                        };
                        if let Some(w) = window_at(
                            target,
                            icon.clone(),
                            LogicalSize::new(1060.0, 780.0),
                            places.get(&tab).copied(),
                            at,
                        ) {
                            let page = format!("{origin}?w={tab}#{token}");
                            if let Some(v) =
                                view(&w, &page, origin.clone(), Some((titles.clone(), w.id())))
                            {
                                w.set_focus();
                                if !open.contains(&tab) {
                                    open.push(tab.clone());
                                }
                                write = true;
                                extras.insert(
                                    w.id(),
                                    Extra {
                                        _view: v,
                                        window: w,
                                        tab,
                                    },
                                );
                            }
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                Event::LoopDestroyed => {
                    if let Some(a) = &app {
                        a.quit.notify_one();
                        if let Some(w) = _keep.1.take() {
                            let _ = w.join();
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                Event::Reopen { .. } => {
                    let _ = titles.send_event(User::ShowMain);
                }
                Event::UserEvent(User::ShowMain) => {
                    closing = false;
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                }
                Event::UserEvent(User::HideMain) if closing => {
                    closing = false;
                    window.set_visible(false);
                    if extras.is_empty()
                        && let Some(a) = &app
                    {
                        quit_if_idle(a);
                    }
                }
                Event::UserEvent(User::HideMain) => {}
                Event::UserEvent(User::Title(id, title)) => {
                    let t: String = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(120)
                        .collect();
                    let t = if t.trim().is_empty() {
                        "Genoryn Krypton"
                    } else {
                        &t
                    };
                    if let Some(x) = extras.get(&id) {
                        x.window.set_title(t);
                    } else if id == main_id {
                        window.set_title(t);
                    }
                }
                Event::UserEvent(User::Quit) => {
                    note(&mut places, "main", &window);
                    for x in extras.values() {
                        note(&mut places, &x.tab, &x.window);
                    }
                    write = true;
                    *flow = ControlFlow::Exit;
                }
                _ => {}
            }
            if (write || (dirty && written.elapsed() >= FLUSH))
                && let Some(d) = &dir
            {
                super::save_windows(
                    d,
                    &Windows {
                        places: places.clone(),
                        open: open.clone(),
                    },
                );
                dirty = false;
                written = std::time::Instant::now();
            }
            if dirty && !matches!(*flow, ControlFlow::Exit) {
                *flow = ControlFlow::WaitUntil(written + FLUSH);
            }
        });
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn decode_icon() -> Option<(Vec<u8>, u32, u32)> {
        let mut dec = png::Decoder::new(&include_bytes!("../assets/mark.png")[..]);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
        let mut r = dec.read_info().ok()?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).ok()?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf
                .chunks(3)
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
            _ => return None,
        };
        Some((rgba, info.width, info.height))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn show(url: &str, _app: Option<Arc<App>>, server: Option<Server>) {
        fallback(url, server)
    }

    #[cfg(target_os = "macos")]
    fn fallback(_url: &str, _server: Option<Server>) {
        // Never hand a session URL to another process or to browser history.
        eprintln!("The native wallet window could not open.");
        std::process::exit(1);
    }

    #[cfg(not(target_os = "macos"))]
    fn fallback(url: &str, server: Option<Server>) {
        super::open_browser(url);
        if let Some(s) = server {
            let _ = s.join();
        }
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use std::collections::HashMap;

    const ONE: [Screen; 1] = [Screen {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    /// A second monitor to the left of the first, as Windows numbers it: negative x.
    const TWO: [Screen; 2] = [
        Screen {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        },
        Screen {
            x: -2560,
            y: -200,
            w: 2560,
            h: 1440,
        },
    ];

    /// A folder of this test alone, removed when the test ends.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Tmp {
            let d = std::env::temp_dir().join(format!(
                "gk-windows-test-{}-{:x}",
                std::process::id(),
                rand::random::<u64>()
            ));
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn geo(x: i32, y: i32, w: u32, h: u32) -> Geo {
        Geo {
            x,
            y,
            w,
            h,
            max: false,
        }
    }

    #[test]
    fn a_window_opens_where_it_was() {
        let g = geo(300, 120, 1060, 780);
        assert_eq!(g.on(&ONE), Some(g));
        // On the second monitor too, with its negative coordinates.
        let left = geo(-2000, 40, 1400, 900);
        assert_eq!(left.on(&TWO), Some(left));
        let max = Geo { max: true, ..g };
        assert_eq!(max.on(&ONE), Some(max));
    }

    #[test]
    fn a_window_of_a_monitor_that_is_gone_opens_in_the_default_place() {
        // It was on the left monitor; that monitor is no longer attached.
        assert_eq!(geo(-2000, 40, 1400, 900).on(&ONE), None);
        // Its title bar would be above or beside every monitor: nothing to take hold of.
        assert_eq!(geo(100, -40, 900, 700).on(&ONE), None);
        assert_eq!(geo(1900, 100, 900, 700).on(&ONE), None);
        assert_eq!(geo(100, 1075, 900, 700).on(&ONE), None);
        assert_eq!(geo(100, 100, 900, 700).on(&[]), None);
        // Numbers at the edge of what a file can hold do not overflow.
        assert_eq!(geo(i32::MAX, i32::MAX, u32::MAX, u32::MAX).on(&ONE), None);
        assert_eq!(geo(i32::MIN, i32::MIN, 900, 700).on(&TWO), None);
    }

    #[test]
    fn a_remembered_window_is_never_larger_than_its_monitor_nor_too_small_to_use() {
        let g = geo(10, 10, 5000, 4000).on(&ONE).expect("on the monitor");
        assert_eq!((g.x, g.y, g.w, g.h), (10, 10, 1920, 1080));
        assert_eq!(geo(10, 10, 100, 700).on(&ONE), None);
        assert_eq!(geo(10, 10, 700, 100).on(&ONE), None);
        assert_eq!(geo(10, 10, 0, 0).on(&ONE), None);
    }

    #[test]
    fn windows_are_written_and_read_and_only_known_windows_are_kept() {
        let dir = Tmp::new();
        assert_eq!(load_windows(dir.path()), Windows::default());
        let mut m = HashMap::new();
        m.insert("main".to_string(), geo(1, 2, 1280, 860));
        m.insert(
            "market".to_string(),
            Geo {
                max: true,
                ..geo(-1800, 30, 1000, 700)
            },
        );
        let w = Windows {
            places: m,
            open: vec!["market".to_string(), "swap".to_string()],
        };
        save_windows(dir.path(), &w);
        assert_eq!(load_windows(dir.path()), w);

        // A file from elsewhere: names that are no window of this wallet are dropped (a
        // place, or a section to open), a section is opened once however often it is
        // named, and a place without "max" is read as not maximized.
        std::fs::write(
            dir.path().join("windows.json"),
            br#"{"places":{"swap":{"x":5,"y":6,"w":900,"h":700},"../x":{"x":0,"y":0,"w":900,"h":700},"nope":{"x":0,"y":0,"w":900,"h":700}},"open":["swap","main","../x","market","swap","","nope","market"]}"#,
        )
        .unwrap();
        let got = load_windows(dir.path());
        assert_eq!(got.places.len(), 1);
        assert_eq!(got.places["swap"], geo(5, 6, 900, 700));
        assert_eq!(got.open, ["swap", "market"]);

        // Either part may be missing.
        std::fs::write(dir.path().join("windows.json"), br#"{"open":["about"]}"#).unwrap();
        let got = load_windows(dir.path());
        assert!(got.places.is_empty());
        assert_eq!(got.open, ["about"]);
        std::fs::write(dir.path().join("windows.json"), b"{}").unwrap();
        assert_eq!(load_windows(dir.path()), Windows::default());

        // Not JSON, the wrong shape, or far too large: nothing remembered, and no error.
        for bad in [
            &b"not json"[..],
            &br#"{"places":{"main":[1,2,3]}}"#[..],
            &br#"{"places":{"main":{"x":"a"}}}"#[..],
            &br#"{"open":"market"}"#[..],
            &br#"{"open":[1,2]}"#[..],
            &br#"[]"#[..],
        ] {
            std::fs::write(dir.path().join("windows.json"), bad).unwrap();
            assert_eq!(load_windows(dir.path()), Windows::default(), "{bad:?}");
        }
        let mut big = br#"{"open":["market"]"#.to_vec();
        big.extend(std::iter::repeat_n(b' ', 70 << 10));
        big.push(b'}');
        std::fs::write(dir.path().join("windows.json"), big).unwrap();
        assert_eq!(load_windows(dir.path()), Windows::default());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_has_market_and_no_local_mining_or_automatic_install() {
        for required in [
            "/api/board",
            "/api/quick/quote",
            "data-tab=\"market\"",
            "data-tab=\"swap\"",
        ] {
            assert!(UI.contains(required), "{required}");
        }
        for disallowed in [
            "/api/miner/",
            "/api/devices",
            "minerStart(",
            "/api/update/auto",
        ] {
            assert!(!UI.contains(disallowed), "{disallowed}");
        }
        assert!(!WINDOW_TABS.contains(&"mining"));
        assert!(project_link("https://genoryn.io/explorer"));
        assert!(!project_link("https://genoryn.io.example.org/"));
        assert!(!project_link("file:///tmp/page"));
    }

    #[test]
    fn community_is_an_external_link_and_updates_remain_a_tab() {
        let ui = UI;
        assert!(!WINDOW_TABS.contains(&"talks"));
        assert!(!WINDOW_TABS.contains(&"coins"));
        assert!(!ui.contains("/api/coin/"));
        assert!(ui.contains("openLink('chat')"));
        assert!(!ui.contains("/api/talks"));
        assert!(ui.contains("openLink('community')"));
        assert!(WINDOW_TABS.contains(&"news"));
        assert!(ui.contains(">Updates</span>"));
    }

    #[test]
    fn the_sections_a_window_can_show_are_the_tabs_of_the_page() {
        let ui = UI;
        let at = ui.find("const TABS=[").expect("the page's tabs") + "const TABS=[".len();
        let list = &ui[at..at + ui[at..].find(']').unwrap()];
        let tabs: Vec<&str> = list
            .split(',')
            .map(|t| t.trim().trim_matches('\''))
            .collect();
        assert_eq!(tabs, WINDOW_TABS);
        // Every one of them has a page and a button in the list of sections.
        for &t in WINDOW_TABS {
            assert!(ui.contains(&format!(r#"id="tab-{t}""#)), "{t} has no page");
            assert!(
                ui.contains(&format!(r#"data-tab="{t}""#)),
                "{t} is not in the list"
            );
            // The page accepts it as the name of a window ("?w=<section>").
            assert!(t.len() >= 3 && t.len() <= 10 && t.bytes().all(|b| b.is_ascii_lowercase()));
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_miners_progress_is_not_shown_as_the_reason_it_stopped() {
        for progress in [
            "krypton-miner 1.0.59 | cpu x4 | node http://127.0.0.1:30334",
            "preparing epoch 12 ...",
            "epoch 12 ready in 3.4s",
            "stopped",
        ] {
            assert!(miner_progress(progress), "{progress}");
        }
        for reason in [
            "waiting for node: connection refused",
            "the node's work is for epoch 9 while mining epoch 12: ignoring it",
            "no CUDA device found",
            "solution not accepted: {\"accepted\":false}",
            "submit failed: timed out",
            "epoch",
            "stopped by the driver",
        ] {
            assert!(!miner_progress(reason), "{reason}");
        }
        assert!(miner_progress(
            "temperature limit set but no card's temperature can be read (limit 85 °C)"
        ));
    }

    /// The miners this wallet starts never take their payout address or node from the
    /// environment (the miner reads exactly these two; see its own test).
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_miner_gets_no_address_or_node_from_the_environment() {
        let mut cmd = Command::new("krypton-miner");
        cmd.env("KRYPTON_MINER_ADDRESS", "gnr1thief");
        clear_miner_env(&mut cmd);
        let mut cleared: Vec<String> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        cleared.sort();
        assert_eq!(
            cleared,
            [
                "KRYPTON_CUDA_KERNEL",
                "KRYPTON_CUDA_LANES",
                "KRYPTON_MINER_ADDRESS",
                "KRYPTON_NODE"
            ]
        );
    }

    /// The miner's `start` line must name the short form of the address it was started
    /// for; anything else (another address, none, garbage) stops it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_miner_that_pays_someone_else_is_noticed() {
        use krypton_core::address::Address;
        let addr = |seed: u8| {
            let sk = krypton_crypto::kem::SecretKey::from_seed(&[seed; 96]);
            Address {
                network: Network::Devnet,
                owner: krypton_crypto::rescue::SpendKeys::from_sk(krypton_crypto::rescue::scalar(
                    seed as u64,
                ))
                .owner,
                kem: sk.public().clone(),
            }
        };
        let (me, thief) = (addr(1), addr(2));
        let start = |a: &str| json!({"event": "start", "address": a});
        assert!(miner_pays(&start(&me.short()), &me.encode()));
        assert!(!miner_pays(&start(&thief.short()), &me.encode()));
        assert!(!miner_pays(&start(""), &me.encode()));
        assert!(!miner_pays(&json!({"event": "start"}), &me.encode()));
        assert!(!miner_pays(&start(&me.short()), "not an address"));
    }

    /// The devices of the miner's status line, with temperature and power only where the
    /// miner read them; what is not a figure is left out.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_miners_devices_are_read_from_its_status_line() {
        let v = json!([
            {"index": 0, "name": "CUDA 0 RTX", "hashrate_hs": 51e6, "temp_c": 71.5, "power_w": 180.2, "paused": false},
            {"index": 1, "name": "OpenCL 0 RX", "hashrate_hs": 2e6, "temp_c": null, "power_w": null, "paused": false},
            {"index": 2, "name": "x".repeat(500), "hashrate_hs": "fast", "temp_c": -3.0, "paused": true}
        ]);
        let d = miner_devices(&v);
        assert_eq!(d.len(), 3);
        assert_eq!(
            (d[0].temp_c, d[0].power_w, d[0].paused),
            (Some(71.5), Some(180.2), false)
        );
        assert_eq!(
            (d[1].temp_c, d[1].power_w, d[1].hashrate),
            (None, None, 2e6)
        );
        assert_eq!(
            (d[2].name.len(), d[2].hashrate, d[2].temp_c, d[2].paused),
            (120, 0.0, None, true)
        );
        assert!(miner_devices(&json!(null)).is_empty());
        let many: Vec<Value> = (0..100).map(|i| json!({"index": i})).collect();
        assert_eq!(miner_devices(&json!(many)).len(), 64);
        assert!(MINER_TEMPS.contains(&MINER_MAX_TEMP));
    }

    /// A process that ends when it is given a line, as a miner does when it is told to stop.
    #[cfg(not(target_os = "macos"))]
    fn listener() -> Child {
        #[cfg(windows)]
        let mut c = {
            let mut c = Command::new("cmd");
            c.args(["/D", "/C", "set /p x="]);
            c
        };
        #[cfg(not(windows))]
        let mut c = {
            let mut c = Command::new("sh");
            c.args(["-c", "read x"]);
            c
        };
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("a process that reads a line")
    }

    /// A process that does not listen, as a miner from before this version.
    #[cfg(not(target_os = "macos"))]
    fn deaf(stdin: Stdio) -> Child {
        #[cfg(windows)]
        let mut c = {
            let mut c = Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut c = {
            let mut c = Command::new("sleep");
            c.arg("60");
            c
        };
        c.stdin(stdin)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("a process that waits")
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_miner_that_listens_ends_by_itself_and_one_that_does_not_is_ended() {
        use std::time::{Duration, Instant};
        // Asked, it ends by itself, well within the patience.
        let t = Instant::now();
        assert!(stop_miner_process(listener(), Duration::from_secs(20)));
        assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());

        // One that does not answer is ended once the patience is over, never left running.
        let c = deaf(Stdio::piped());
        let id = c.id();
        let t = Instant::now();
        assert!(!stop_miner_process(c, Duration::from_millis(400)));
        assert!(t.elapsed() >= Duration::from_millis(400));
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
        assert!(!alive(id), "the process is gone");

        // One that was started without a way to be asked is ended at once.
        let c = deaf(Stdio::null());
        let id = c.id();
        let t = Instant::now();
        assert!(!stop_miner_process(c, Duration::from_secs(30)));
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
        assert!(!alive(id), "the process is gone");
    }

    /// The reader of a miner's output can ask it to stop through its own copy of the
    /// miner's standard input (when the miner says it pays someone else).
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_output_reader_can_stop_the_miner() {
        use std::io::Write;
        use std::time::{Duration, Instant};
        let mut c = listener();
        let mut twin = c.stdin.as_ref().and_then(stdin_twin).expect("a copy");
        twin.write_all(b"stop\n")
            .and_then(|_| twin.flush())
            .unwrap();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) && c.try_wait().ok().flatten().is_none() {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(c.try_wait().ok().flatten().is_some(), "it ended by itself");
    }

    /// Whether a process of this id is still there. After `wait` the id is free, and the
    /// system does not hand it out again within a test's time.
    #[cfg(not(target_os = "macos"))]
    fn alive(id: u32) -> bool {
        #[cfg(windows)]
        {
            let out = Command::new("tasklist")
                .args(["/FI", &format!("PID eq {id}"), "/FO", "CSV", "/NH"])
                .output()
                .expect("tasklist");
            String::from_utf8_lossy(&out.stdout).contains(&format!("\"{id}\""))
        }
        #[cfg(not(windows))]
        {
            Command::new("kill")
                .args(["-0", &id.to_string()])
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }
    }
}
