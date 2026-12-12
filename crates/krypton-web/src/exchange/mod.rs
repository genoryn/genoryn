//! The Exchange of the browser extension: the offer board, Quick Swap, atomic swaps by codes,
//! the Bitcoin balance, Refunds and the trade history, answering the desktop wallet's
//! `/api/board`, `/api/quick`, `/api/swap(s)`, `/api/btc`, `/api/refunds` and `/api/trades`
//! requests with the same JSON.
//!
//! It is the desktop's code (`apps/krypton-wallet/src/board.rs`, `board/quick.rs`,
//! `board/refunds.rs`, `swaps.rs`, `trades.rs`) carried over to a world where nothing may
//! block: the board, the Bitcoin server and the node are asked through the host, and the
//! swap engine of `krypton_swap`, which reads synchronously, runs against prefetched answers
//! ([`replay`]). The records are the desktop's, in the wallet's own (encrypted) file, so a
//! swap survives the service worker being stopped at any moment and goes on where it was.
//!
//! What it needs from the wallet engine is [`ExchangeWallet`].

mod board;
mod btc;
mod http;
mod replay;
mod swaps;
mod trades;

pub use btc::Chain;
pub use replay::{BTC_OUTBOX, GNR_OUTBOX};

use crate::host::Host;
use anyhow::{Context, Result, anyhow, bail};
use krypton_core::types::Transaction;
use krypton_core::{Hash32, Network};
use krypton_crypto::field::Digest;
use krypton_swap::bitcoin::{self, Amount, Denomination};
use krypton_swap::engine::Engine;
use krypton_wallet_core::Wallet;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;

/// Why swaps cannot be used yet, if they cannot. `tip` is the wallet's synced height: before
/// the first sync it is unknown, which is not the same as a chain below the upgrade.
pub(crate) fn why_inactive(net: Network, tip: Option<u64>) -> Option<String> {
    let at = net.params().lock_height;
    if at == u64::MAX {
        return Some(format!(
            "Atomic swaps need a GNR network upgrade that has not been scheduled on {} yet. They already run on devnet for testing.",
            net.as_str()
        ));
    }
    match tip {
        _ if at <= 1 => None,
        None => Some(
            "The wallet is still syncing. Swaps start once it has caught up with the network."
                .into(),
        ),
        Some(tip) if tip.saturating_add(1) < at => {
            Some(format!("Atomic swaps activate at block {at}."))
        }
        Some(_) => None,
    }
}

/// What the Exchange needs from the wallet engine of the extension.
///
/// The engine runs on one thread; `with_wallet` hands out the active wallet for the length
/// of a synchronous closure only, so nothing holds it across a wait.
pub trait ExchangeWallet {
    type H: Host;
    fn host(&self) -> &Self::H;
    /// The GNR network of the extension.
    fn network(&self) -> Network;
    /// A name of the active, unlocked wallet that stays the same across restarts (`None`
    /// while no wallet is unlocked).
    fn wallet_id(&self) -> Option<String>;
    /// Whether the extension has any wallet at all (locked or not).
    fn has_wallets(&self) -> bool;
    /// Runs `f` with the active, unlocked wallet; "wallet locked" when there is none. The
    /// Exchange's records are the wallet's application data (`app_data`), so they are
    /// encrypted and saved with it.
    fn with_wallet<T>(&self, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T>;
    /// Writes the active wallet to storage now. Called after every step that changed its
    /// records, and always before a transaction it built is sent.
    fn save_wallet(&self) -> impl Future<Output = Result<()>>;
    /// Brings the active wallet up to the node's tip (the desktop syncs before it sets GNR
    /// aside for an offer).
    fn sync_wallet(&self) -> impl Future<Output = Result<()>>;
    /// Checks the active wallet's password (every action that commits or pays).
    fn confirm_password(&self, password: &str) -> impl Future<Output = Result<()>>;
    /// The nodes the wallet reads from, in the order it asks them. On a test network the
    /// first one is the offer board; swaps are handed to every one of them to watch.
    fn node_urls(&self) -> Vec<String>;
    /// The path of note `pos` in the note tree and the root it leads to, at the node's
    /// tip (the desktop's `NodeClient::subtree_witness`).
    fn gnr_witness(&self, pos: u64) -> impl Future<Output = Result<(Vec<Digest>, Digest)>>;
    /// Sends a transaction to the nodes; its id.
    fn gnr_submit(&self, tx: &Transaction) -> impl Future<Output = Result<Hash32>>;
    /// The transactions of block `height` (to read a swap secret from a claim).
    fn gnr_block_txs(&self, height: u64) -> impl Future<Output = Result<Vec<Transaction>>>;
    /// The transactions waiting in the node's mempool (claims there reveal secrets early).
    fn gnr_mempool(&self) -> impl Future<Output = Result<Vec<Transaction>>>;
    /// Waits `ms` milliseconds.
    fn sleep(&self, ms: u32) -> impl Future<Output = ()>;
    /// The Bitcoin settings: the engine's own settings (`btc_backend`, `btc_network`,
    /// `share_prices` of `<network>/settings`, the desktop's `wallet-settings.json` fields).
    fn exchange_settings(&self) -> impl Future<Output = Settings> {
        async move {
            self.host()
                .get(&settings_key(self.network()))
                .await
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        }
    }
    /// Writes the Bitcoin connection (`/api/swap/settings`) into those settings, leaving
    /// every other setting as it is. An engine that keeps its settings in memory as well
    /// updates them there too.
    fn set_exchange_settings(&self, s: &Settings) -> impl Future<Output = Result<()>> {
        async move {
            let key = settings_key(self.network());
            let mut v: Value = self
                .host()
                .get(&key)
                .await?
                .and_then(|b| serde_json::from_slice(&b).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| Value::Object(Default::default()));
            v["btc_backend"] = serde_json::to_value(&s.btc_backend)?;
            v["btc_network"] = serde_json::to_value(&s.btc_network)?;
            self.host()
                .set(&key, &serde_json::to_vec(&v)?)
                .await
                .context("saving the Bitcoin connection")
        }
    }
}

/// Where the engine keeps its settings (the desktop's `wallet-settings.json`).
fn settings_key(n: Network) -> String {
    format!("{}/settings", n.as_str())
}

/// The public node: the offer board of mainnet, and its BTC price.
pub const PUBLIC_NODE: &str = "https://genoryn.io";

/// The number of the extension's own Bitcoin balance. A desktop wallet restored from the
/// same 24 words keeps its balance at `deposit::BALANCE`; the extension keeps its own, so
/// two programs never count on, or pay from, the same coins.
pub const EXT_BALANCE: u32 = krypton_swap::deposit::BALANCE + 1;
/// The extension's deposit addresses for buy offers start here, far from the desktop's
/// (lanes of 64 counted from 0) and from the balance numbers.
pub use krypton_swap::deposit::EXT_DEPOSITS;

/// Exchange operations of one wallet run one at a time: a request and the background round
/// each read the records, wait on the network, and write them back.
static LOCK: futures::lock::Mutex<()> = futures::lock::Mutex::new(());

thread_local! {
    /// A [`Cx::w`] closure runs.
    static IN_WALLET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The Exchange's part of the engine's settings, the same for every wallet of the extension.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    /// `esplora:<url>` (or, on a test network, `rpc:` to a node on this computer); none:
    /// the default for the network.
    #[serde(default)]
    pub btc_backend: Option<String>,
    #[serde(default)]
    pub btc_network: Option<String>,
    /// Completed swaps are reported to the board for the market price.
    #[serde(default)]
    pub share_prices: Option<bool>,
}

async fn settings<X: ExchangeWallet>(x: &X) -> Settings {
    x.exchange_settings().await
}

/// The Bitcoin network paired with the GNR network.
fn btc_network(net: Network, s: &Settings) -> bitcoin::Network {
    use bitcoin::Network as B;
    // Real GNR only ever trades against real bitcoin, test GNR never does.
    if net == Network::Mainnet {
        return B::Bitcoin;
    }
    if let Some(n) = s.btc_network.as_deref()
        && let Ok(n) = B::from_core_arg(n)
        && n != B::Bitcoin
    {
        return n;
    }
    match net {
        Network::Mainnet => B::Bitcoin,
        Network::Testnet => B::Signet,
        Network::Devnet => B::Regtest,
    }
}

fn backend_spec(net: Network, s: &Settings) -> String {
    s.btc_backend
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| match btc_network(net, s) {
            bitcoin::Network::Regtest => "rpc:http://gk:gk@127.0.0.1:18443".into(),
            n => format!("esplora:{}", krypton_swap::btc::default_esplora(n)),
        })
}

/// What stands for a node's password wherever a Bitcoin connection is shown or kept in
/// the plain settings (the page writes the same).
pub const MASK: &str = "****";

/// A Bitcoin connection with the password of its URL taken out (`rpc:http://user:****@…`),
/// and that password (`None` when the URL has none).
pub fn split_secret(spec: &str) -> (String, Option<String>) {
    let Some((head, rest)) = spec.split_once("://") else {
        return (spec.to_string(), None);
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let (auth, path) = rest.split_at(end);
    let Some(at) = auth.rfind('@') else {
        return (spec.to_string(), None);
    };
    let (info, host) = auth.split_at(at);
    let Some((user, pass)) = info.split_once(':') else {
        return (spec.to_string(), None);
    };
    (
        format!("{head}://{user}:{MASK}{host}{path}"),
        Some(pass.to_string()),
    )
}

/// `spec` as it may be shown: its password, if any, as [`MASK`].
pub fn masked(spec: &str) -> String {
    split_secret(spec).0
}

/// A masked connection with its password put back.
pub fn with_secret(masked: &str, password: &str) -> String {
    masked.replacen(&format!(":{MASK}@"), &format!(":{password}@"), 1)
}

/// The board every wallet of a network meets on: genoryn.io on mainnet, otherwise the
/// first node the wallet reads from.
fn board_url<X: ExchangeWallet>(x: &X) -> String {
    if x.network() == Network::Mainnet {
        return PUBLIC_NODE.to_string();
    }
    x.node_urls()
        .first()
        .cloned()
        .unwrap_or_else(|| PUBLIC_NODE.to_string())
}

/// Every node a swap is handed to: the public node on mainnet and the wallet's nodes.
fn publish_targets<X: ExchangeWallet>(x: &X) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    if x.network() == Network::Mainnet {
        urls.push(PUBLIC_NODE.into());
    }
    urls.extend(
        x.node_urls()
            .iter()
            .map(|u| u.trim().trim_end_matches('/').to_string()),
    );
    let mut seen = std::collections::HashSet::new();
    urls.retain(|u| !u.is_empty() && seen.insert(u.clone()));
    urls
}

/// One exchange call: a request or a background round, with its Bitcoin backend and the
/// cache its engine calls share.
pub(crate) struct Cx<'a, X: ExchangeWallet> {
    pub x: &'a X,
    pub chain: Chain,
    pub rp: replay::Replay,
    pub net: bitcoin::Network,
    pub spec: String,
    pub base: String,
    pub settings: Settings,
}

impl<'a, X: ExchangeWallet> Cx<'a, X> {
    async fn new(x: &'a X) -> Result<Self> {
        let settings = settings(x).await;
        let net = btc_network(x.network(), &settings);
        let spec = backend_spec(x.network(), &settings);
        let chain = Chain::connect(&spec)?;
        let rp = replay::Replay::new(&chain);
        Ok(Self {
            x,
            chain,
            rp,
            net,
            spec,
            base: board_url(x),
            settings,
        })
    }

    /// The wallet for a synchronous closure. Nothing inside may call back into the engine
    /// (it holds the wallet borrowed): a nested call is refused here instead of panicking.
    fn w<T>(&self, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
        if IN_WALLET.with(|b| b.replace(true)) {
            bail!("the wallet is in use");
        }
        let r = self.x.with_wallet(f);
        IN_WALLET.with(|b| b.set(false));
        r
    }

    /// One call of the swap engine (see [`replay`]).
    async fn run<T>(
        &self,
        f: impl FnMut(&mut Engine<'_, replay::ReplayGnr<'_>>) -> Result<T>,
    ) -> Result<T> {
        replay::run(self.x, &self.chain, &self.rp, self.net, f).await
    }

    fn deposit_address(&self, n: u32) -> Result<bitcoin::Address> {
        let net = self.net;
        self.w(|w| Ok(krypton_swap::deposit::address(w.swap_seed(), n, net)))
    }

    fn balance_address(&self) -> Result<String> {
        Ok(self.deposit_address(EXT_BALANCE)?.to_string())
    }

    async fn get(&self, path: &str) -> Result<Value> {
        http::get(self.x, &self.base, path).await
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Result<Value> {
        http::post(self.x, &self.base, path, body).await
    }

    async fn save(&self) -> Result<()> {
        self.x.save_wallet().await
    }

    /// Why swaps cannot be used on this network yet, if they cannot.
    fn inactive(&self) -> Option<String> {
        let tip = self.w(|w| Ok(w.synced_height())).ok().flatten();
        why_inactive(self.x.network(), tip)
    }

    fn require_active(&self) -> Result<()> {
        match self.inactive() {
            Some(why) => bail!(why),
            None => Ok(()),
        }
    }
}

pub(crate) fn now() -> u64 {
    krypton_light::clock::now()
}

pub(crate) fn btc_text(sats: u64) -> String {
    Amount::from_sat(sats).to_string_in(Denomination::Bitcoin)
}

fn parse<T: serde::de::DeserializeOwned>(body: Value) -> Result<T> {
    serde_json::from_value(if body.is_null() {
        Value::Object(Default::default())
    } else {
        body
    })
    .map_err(|e| anyhow!("Failed to deserialize the JSON body into the target type: {e}"))
}

/// The value of `key` in the query of `path` (`?a=1&b=2`).
fn query(q: &str, key: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then(|| v.replace('+', " "))
    })
}

/// Answers a request the desktop wallet's Exchange answers; `None` for any other path.
pub async fn handle<X: ExchangeWallet>(
    x: &X,
    method: &str,
    path: &str,
    body: Value,
) -> Option<Result<Value>> {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let m = method.to_ascii_uppercase();
    let known = matches!(
        (m.as_str(), p),
        ("GET", "/api/board")
            | ("POST", "/api/board/publish")
            | ("POST", "/api/board/take")
            | ("POST", "/api/board/cancel")
            | ("POST", "/api/board/untake")
            | ("POST", "/api/board/recover-btc")
            | ("POST", "/api/quick/quote")
            | ("POST", "/api/quick/start")
            | ("GET", "/api/refunds")
            | ("POST", "/api/refunds/check")
            | ("GET", "/api/btc")
            | ("POST", "/api/btc/send")
            | ("POST", "/api/btc/speedup")
            | ("GET", "/api/swaps")
            | ("POST", "/api/swap/request")
            | ("POST", "/api/swap/accept")
            | ("POST", "/api/swap/receive")
            | ("POST", "/api/swap/decode")
            | ("POST", "/api/swap/cancel")
            | ("POST", "/api/swap/adopt")
            | ("POST", "/api/swap/settings")
            | ("GET", "/api/trades")
            | ("GET", "/api/trades/summary")
            | ("GET", "/api/trades/mine")
            | ("POST", "/api/trades/export")
    );
    if !known {
        return None;
    }
    Some(dispatch(x, &m, p, q, body).await)
}

async fn dispatch<X: ExchangeWallet>(
    x: &X,
    m: &str,
    p: &str,
    q: &str,
    body: Value,
) -> Result<Value> {
    // What only reads the wallet's records (or the board) does not wait for a round.
    match (m, p) {
        ("GET", "/api/swaps") => return swaps::list(x).await,
        ("POST", "/api/swap/decode") => return swaps::decode(parse(body)?),
        ("GET", "/api/trades") => return trades::page(x, q).await,
        ("GET", "/api/trades/summary") => return trades::summary(x).await,
        ("GET", "/api/trades/mine") => return trades::mine(x),
        ("POST", "/api/trades/export") => {
            // Every trade with its amounts and contracts: given only with the password.
            let password = crate::util::secret(&body, "password");
            x.confirm_password(&password).await?;
            return trades::export(x);
        }
        ("POST", "/api/refunds/check") => return board::refunds_check(x, parse(body)?).await,
        _ => {}
    }
    let _one = LOCK.lock().await;
    let cx = Cx::new(x).await?;
    match (m, p) {
        ("GET", "/api/board") => board::list(&cx).await,
        ("POST", "/api/board/publish") => board::publish(&cx, parse(body)?).await,
        ("POST", "/api/board/take") => board::take(&cx, parse(body)?).await,
        ("POST", "/api/board/cancel") => board::cancel(&cx, parse(body)?).await,
        ("POST", "/api/board/untake") => board::untake(&cx, parse(body)?).await,
        ("POST", "/api/board/recover-btc") => board::recover_btc(&cx, parse(body)?).await,
        ("POST", "/api/quick/quote") => board::quick_quote(&cx, parse(body)?).await,
        ("POST", "/api/quick/start") => board::quick_start(&cx, parse(body)?).await,
        ("GET", "/api/refunds") => {
            let fresh = query(q, "fresh")
                .and_then(|f| f.parse::<u8>().ok())
                .unwrap_or(0)
                > 0;
            board::refunds_list(&cx, fresh).await
        }
        ("GET", "/api/btc") => board::btc_info(&cx).await,
        ("POST", "/api/btc/send") => board::btc_send(&cx, parse(body)?).await,
        ("POST", "/api/btc/speedup") => board::btc_speedup(&cx, parse(body)?).await,
        ("POST", "/api/swap/request") => swaps::request(&cx, parse(body)?).await,
        ("POST", "/api/swap/accept") => swaps::accept(&cx, parse(body)?).await,
        ("POST", "/api/swap/receive") => swaps::receive(&cx, parse(body)?).await,
        ("POST", "/api/swap/cancel") => swaps::cancel(&cx, parse(body)?).await,
        ("POST", "/api/swap/adopt") => board::adopt(&cx, parse(body)?).await,
        ("POST", "/api/swap/settings") => swaps::settings(&cx, parse(body)?).await,
        _ => Err(anyhow!("{p} is not available in the extension")),
    }
}

thread_local! {
    /// When each wallet's last full round ran (unix seconds).
    static FULL_AT: std::cell::RefCell<std::collections::HashMap<String, u64>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Seconds between two full rounds; the calls in between only look at the board's
/// mailboxes (a buyer taking an offer is answered within seconds), as on the desktop.
const FULL_ROUND_SECS: u64 = 15;

/// The background work of the active wallet, called every few seconds while the
/// extension runs (after the wallet engine synced): sends what waits in the outboxes,
/// advances every swap, answers the board, and hands swaps to the watching nodes.
pub async fn tick<X: ExchangeWallet>(x: &X) -> Result<()> {
    let Some(id) = x.wallet_id() else {
        return Ok(());
    };
    let _one = LOCK.lock().await;
    let cx = Cx::new(x).await?;
    replay::flush(x, &cx.chain, false).await;
    let id = format!("{id}|{}", cx.w(|w| Ok(w.address().short()))?);
    let t = now();
    let full = FULL_AT.with(|m| {
        let mut m = m.borrow_mut();
        let due = m.get(&id).is_none_or(|at| at + FULL_ROUND_SECS <= t);
        if due {
            m.insert(id.clone(), t);
        }
        due
    });
    if full {
        let pool = x.gnr_mempool().await.unwrap_or_default();
        swaps::tick(&cx, &pool).await
    } else {
        swaps::quick(&cx).await
    }
}

/// GNR held back for this wallet's open sell offers (see the desktop's `board::reserved`);
/// for the wallet's state and its send checks.
pub fn reserved(w: &Wallet) -> u64 {
    board::reserved(w)
}

/// GNR set aside in notes of their own: for open sell offers, and what is being released
/// after cancelled ones, with when (value, unix seconds).
pub fn held(w: &Wallet) -> (u64, Vec<(u64, u64)>) {
    board::held(w)
}

/// Spendable GNR not reserved for open sell offers.
pub fn available(w: &Wallet) -> u64 {
    board::available(w)
}

/// Swaps of the wallet that are not finished and not failed (the wallet's state).
pub fn active_count(w: &Wallet) -> usize {
    swaps::active_count(w)
}

/// Whether the wallet must stay unlocked: a swap of its own is not finished, or one of its
/// offers is open.
pub fn busy(w: &Wallet) -> bool {
    swaps::busy(w)
}

/// Whether coins of this wallet are in a swap contract only it can claim or refund.
pub fn at_stake(w: &Wallet) -> bool {
    swaps::at_stake(w)
}

/// The last thing a background round of the Exchange could not do (the desktop shows it as
/// the wallet's last error); empty when there is none.
pub fn last_error() -> String {
    board::last_error()
}

/// The Exchange's settings (for a settings page and tests).
pub async fn load_settings<X: ExchangeWallet>(x: &X) -> Settings {
    settings(x).await
}

pub async fn save_settings<X: ExchangeWallet>(x: &X, s: &Settings) -> Result<()> {
    x.set_exchange_settings(s).await
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// The browser has no system clock: `SystemTime::now` and `Instant::now` panic there,
    /// and `krypton_core::now` reads the former. The Exchange and the swap engine read
    /// `krypton_light::clock` (set by the engine on every request and round); these may
    /// appear only in items built for tests or for the desktop's blocking backends (`net`).
    const WALL_CLOCKS: [&str; 3] = ["SystemTime::now", "Instant::now", "krypton_core::now("];

    /// The lines of `src` that read a wall clock outside an item gated on `test` or `net`.
    fn ungated(src: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let (mut depth, mut gated_at, mut next_gated) = (0i64, None::<i64>, false);
        for (i, line) in src.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("#[cfg(") && (t.contains("test") || t.contains("feature = \"net\"")) {
                next_gated = true;
            } else if next_gated && gated_at.is_none() && !t.starts_with("#[") && !t.is_empty() {
                gated_at = Some(depth);
                next_gated = false;
            }
            if gated_at.is_none()
                && WALL_CLOCKS.iter().any(|c| t.contains(c))
                && !t.starts_with("//")
            {
                out.push((i + 1, t.to_string()));
            }
            let code = code_of(t);
            depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
            if let Some(d) = gated_at
                && depth <= d
                && (t.ends_with('}') || t.ends_with("};") || t.ends_with(';'))
            {
                gated_at = None;
            }
        }
        out
    }

    /// A line without its string and character literals (their braces are not blocks).
    fn code_of(line: &str) -> String {
        let c: Vec<char> = line.chars().collect();
        let (mut out, mut i) = (String::new(), 0);
        while i < c.len() {
            match c[i] {
                '"' => {
                    i += 1;
                    while i < c.len() && c[i] != '"' {
                        i += if c[i] == '\\' { 2 } else { 1 };
                    }
                }
                // A character literal ('x' or '\x'); a lifetime has no closing quote.
                '\'' if c.get(i + 1) == Some(&'\\') && c.get(i + 3) == Some(&'\'') => i += 3,
                '\'' if c.get(i + 2) == Some(&'\'') => i += 2,
                x => out.push(x),
            }
            i += 1;
        }
        out
    }

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    #[test]
    fn the_extension_build_reads_no_wall_clock() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        rust_files(&root.join("src/exchange"), &mut files);
        rust_files(&root.join("../krypton-swap/src"), &mut files);
        assert!(files.len() > 10, "{files:?}");
        let mut found = Vec::new();
        for f in &files {
            if f.file_name().is_some_and(|n| n == "tests.rs") {
                continue;
            }
            for (n, l) in ungated(&std::fs::read_to_string(f).unwrap()) {
                found.push(format!("{}:{n}: {l}", f.display()));
            }
        }
        assert!(
            found.is_empty(),
            "wall clocks reachable in the browser:\n{}",
            found.join("\n")
        );
        // The scanner itself: an ungated read is found, a gated one is not.
        let sample = "fn a() {\n    let t = std::time::Instant::now();\n}\n#[cfg(feature = \"net\")]\nfn b() {\n    let t = std::time::Instant::now();\n}\n";
        assert_eq!(ungated(sample).len(), 1);
    }
}
