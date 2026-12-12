//! The Privacy Center and the Developer Center.
//!
//! The Privacy Center turns privacy on with one click: a private mode sends every connection
//! of the wallet through Tor (found on this computer, or started by the wallet: see
//! [`crate::tor`]), and "Fully private" also turns the own node off. Otherwise it reads what
//! the wallet already knows about its own connections (the settings, the own node, Tor) and
//! asks nobody: the one outside request is the test the owner presses, the same `/v1/info`
//! the wallet asks its nodes anyway, and in a private mode Tor's own check of its exit.
//!
//! The Developer Center is a read-only window onto the API of the node on this computer: GET
//! calls on a fixed list of paths, never forwarded anywhere else, never with the wallet's
//! token.

use crate::proxy::Privacy;
use crate::{App, PUBLIC_NODE, S, blocking, check, err, node, proxy};
use anyhow::Result;
use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Tor's own check of a connection: whether it arrived from a Tor exit, and from which.
const TOR_CHECK: &str = "https://check.torproject.org/api/ip";

/// The node settings a privacy mode decides.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NodeSet {
    pub mode: String,
    pub accept_peers: Option<bool>,
    pub portmap: Option<bool>,
}

/// The privacy mode, and the node settings it replaced (put back when privacy goes off).
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Saved {
    #[serde(default)]
    pub mode: Privacy,
    #[serde(default)]
    pub before: Option<NodeSet>,
}

/// The node settings that a change to `to` puts in place. Fully private: no own node.
/// Private with my node: the own node runs, lets nobody in and asks the router for nothing.
/// Off: what was there before the first private mode.
pub(crate) fn plan(cur: &NodeSet, saved: &mut Saved, to: Privacy) -> NodeSet {
    if saved.mode == Privacy::Off && to != Privacy::Off {
        saved.before = Some(cur.clone());
    }
    let closed = |mode: &str| NodeSet {
        mode: mode.into(),
        accept_peers: Some(false),
        portmap: Some(false),
    };
    let next = match to {
        Privacy::Private => closed("light"),
        Privacy::PrivateNode => closed("full"),
        Privacy::Off => saved.before.take().unwrap_or_else(|| cur.clone()),
    };
    saved.mode = to;
    next
}

/// A change that gives something away (a lower mode) is confirmed with the password.
pub(crate) fn lowers(from: Privacy, to: Privacy) -> bool {
    to.rank() < from.rank()
}

/// The privacy shown at the top of the page: what is in effect now, not only what was chosen.
/// Without the gate a private mode cannot be in effect.
pub(crate) fn effective(
    mode: Privacy,
    gate_ok: bool,
    tor_ready: bool,
    node_on: bool,
    own_proxy: bool,
) -> &'static str {
    match mode {
        Privacy::Off if own_proxy => "proxy",
        Privacy::Off => "off",
        _ if !gate_ok || !tor_ready => "waiting",
        _ if node_on => "private_node",
        _ => "private",
    }
}

/// Host and port of a URL, without any user name or password in it.
fn host_of(url: &str) -> String {
    let Ok(u) = reqwest::Url::parse(url.trim()) else {
        return String::new();
    };
    match (u.host_str(), u.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => String::new(),
    }
}

/// Whether a URL names this computer.
pub(crate) fn on_this_computer(url: &str) -> bool {
    reqwest::Url::parse(url.trim()).is_ok_and(|u| {
        matches!(
            u.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        )
    })
}

/// The Bitcoin connection as the page may show it: kind, host, whether it is on this
/// computer. A Bitcoin Core address carries a user name and password; they never leave here.
fn btc_source(spec: &str) -> Value {
    let (kind, url) = match spec.split_once(':') {
        Some(("rpc", u)) => ("rpc", u),
        Some(("esplora", u)) => ("esplora", u),
        _ => ("esplora", spec),
    };
    json!({"kind": kind, "host": host_of(url), "local": on_this_computer(url)})
}

/// `GET /api/privacy`: what the Privacy Center shows. Nothing here asks anybody.
pub async fn privacy(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let s = app.settings.lock().clone();
    let o = node::own();
    let proxy_set = s.proxy.as_deref().map(str::trim).unwrap_or("").to_string();
    // A proxy on this computer is looked at (a connection to its port, nothing sent); one
    // elsewhere only when the owner presses the test.
    let proxy_answers = if !proxy_set.is_empty() && on_this_computer(&proxy_set) {
        let p = proxy_set.clone();
        blocking(move || Ok(proxy_answers(&p))).await.ok()
    } else {
        None
    };
    let proxy_set = proxy_set.as_str();
    let helps = crate::helps(app.network);
    let sources: Vec<Value> = s
        .nodes
        .iter()
        .map(|u| json!({"host": host_of(u), "https": u.trim().starts_with("https://"), "local": on_this_computer(u)}))
        .collect();
    let btc = btc_source(&crate::swaps::backend_spec(&app));
    let board = crate::board::board_url(&app);
    let mode = proxy::mode();
    let node_on = o.running || node::WANTED.load(Ordering::Relaxed);
    let status = effective(
        mode,
        proxy::gate_ok(),
        crate::tor::socks().is_some(),
        node_on,
        !proxy_set.is_empty(),
    );
    let room =
        s.mode == "full" || fs4::available_space(&app.dir).is_ok_and(|r| r >= node::MIN_FREE_DISK);
    Json(json!({
        "network": app.network.as_str(),
        "mode": mode.name(),
        "status": status,
        "tor": crate::tor::status(),
        "gate": {"ok": proxy::gate_ok(), "counts": proxy::stats()},
        "lower_needs_password": !app.vault.reg.lock().wallets.is_empty(),
        "room_for_node": room,
        "proxy": {
            "set": !proxy_set.is_empty(),
            "host": host_of(proxy_set),
            "active": proxy::active(),
            "answers": proxy_answers,
        },
        "node": {
            "mode": s.mode,
            "running": o.running,
            "answers": o.answers,
            "listening": o.listening,
            "accept_peers": s.accept_peers.unwrap_or(helps),
            "portmap_on": s.portmap.unwrap_or(helps),
            "mapped": o.portmap["mapped"].as_bool() == Some(true),
            "reachable": o.reach.map(|(r, _)| r),
            "peers": o.inbound + o.outbound,
            "port": app.network.params().p2p_port,
        },
        "sources": sources,
        "board": {"host": host_of(&board), "local": on_this_computer(&board)},
        "btc": btc,
        "updates": {"auto": s.auto_update || !s.auto_update_chosen},
        "talks": {"linked": crate::talks::linked(&app).is_some()},
        "share_prices": s.share_prices.unwrap_or(true),
    }))
    .into_response()
}

/// `POST /api/privacy/test`: one `/v1/info` from a node this wallet reads anyway, the way
/// every connection of the wallet goes now (through Tor, the owner's proxy or straight), and
/// behind Tor or a proxy Tor's own check of where the connection came out. In a private mode
/// without a working Tor nothing is sent. Changes nothing.
pub async fn privacy_test(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let private = proxy::private();
        if private && crate::tor::socks().is_none() {
            return Ok(
                json!({"ok": false, "blocked": true, "private": true, "tor": crate::tor::status()}),
            );
        }
        let s = a.settings.lock().clone();
        let target = s
            .nodes
            .iter()
            .find(|u| !on_this_computer(u))
            .cloned()
            .or_else(|| s.nodes.first().cloned())
            .unwrap_or_else(|| PUBLIC_NODE.to_string());
        let local = on_this_computer(&target);
        let port_open = s
            .proxy
            .as_deref()
            .filter(|p| !p.trim().is_empty() && !private)
            .map(|p| proxy_answers(p.trim()));
        let tor_before = proxy::stats()["tor"].as_u64().unwrap_or(0);
        // Built here, so it takes the gate from the environment as every client does.
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!("GenorynKryptonWallet/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(if proxy::active() { 45 } else { 20 }))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let t = Instant::now();
        let r = client
            .get(format!("{}/v1/info", target.trim_end_matches('/')))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json::<Value>());
        let ms = t.elapsed().as_millis() as u64;
        // Without Tor or a proxy this would show this computer's address to torproject.org.
        // Asked twice at most: a Tor exit now and then drops a new connection.
        let exit = proxy::active().then(|| {
            let t = Instant::now();
            let ask = || {
                client
                    .get(TOR_CHECK)
                    .send()
                    .and_then(|r| r.error_for_status())
                    .and_then(|r| r.json::<Value>())
            };
            let r = ask().or_else(|_| ask());
            let ms = t.elapsed().as_millis() as u64;
            match r {
                Ok(v) => json!({
                    "ok": true,
                    "ms": ms,
                    "is_tor": v["IsTor"].as_bool() == Some(true),
                    "ip": v["IP"].as_str().map(|ip| ip.chars().take(45).collect::<String>()),
                }),
                Err(e) => json!({"ok": false, "ms": ms, "why": failure(&e)}),
            }
        });
        let via_tor = proxy::stats()["tor"].as_u64().unwrap_or(0) > tor_before;
        let mut v = match r {
            Ok(v) => json!({
                "ok": v["network"].as_str() == Some(a.network.as_str()),
                "height": v["height"].as_u64(),
                "network": v["network"].as_str(),
            }),
            Err(e) => json!({"ok": false, "why": failure(&e)}),
        };
        v["ms"] = json!(ms);
        v["host"] = json!(host_of(&target));
        v["local"] = json!(local);
        v["through_proxy"] = json!(proxy::active() && !local);
        v["proxy_port_open"] = json!(port_open);
        v["private"] = json!(private);
        v["exit"] = json!(exit);
        v["via_tor"] = json!(via_tor);
        Ok(v)
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// What the wallet says instead of syncing while a private mode waits for Tor: nothing goes
/// out until Tor carries it, and nodes on this computer need no Tor. `None`: go ahead.
pub(crate) fn tor_wait(nodes: &[String]) -> Option<&'static str> {
    let phase = crate::tor::status()["phase"]
        .as_str()
        .unwrap_or("")
        .to_string();
    waiting(
        proxy::private(),
        crate::tor::socks().is_some(),
        &phase,
        nodes.iter().all(|u| on_this_computer(u)),
    )
}

/// A wait for Tor that is over is no longer said (the sync it held back follows within
/// seconds).
pub(crate) fn wait_over(said: &mut String, now: Option<&str>) {
    let was = [
        waiting(true, false, "starting", false),
        waiting(true, false, "unavailable", false),
    ];
    if now.is_none() && was.contains(&Some(said.as_str())) {
        said.clear();
    }
}

pub(crate) fn waiting(
    private: bool,
    tor_ready: bool,
    phase: &str,
    all_local: bool,
) -> Option<&'static str> {
    if !private || tor_ready || all_local {
        return None;
    }
    Some(if phase == "unavailable" {
        "Tor is not available, so this private mode sends nothing. See the Privacy Center."
    } else {
        "Connecting through Tor…"
    })
}

/// A sync that failed, as the balance card says it: what went wrong and that it is tried
/// again, not the bare request. A node's own answer (its words and HTTP status) is kept.
pub(crate) fn sync_problem(e: &anyhow::Error, private: bool, host: &str) -> String {
    let late = e.chain().any(|c| {
        c.downcast_ref::<krypton_light::client::Deadline>()
            .is_some()
    });
    let timeout = match e.chain().find_map(|c| c.downcast_ref::<reqwest::Error>()) {
        _ if late => true,
        Some(r) if r.status().is_none() => r.is_timeout(),
        _ => return format!("sync: {e}"),
    };
    match (private, timeout) {
        (true, true) => format!("Through Tor, {host} did not answer in time. Trying again."),
        (true, false) => format!("Through Tor, the connection to {host} failed. Trying again."),
        (false, true) => format!("{host} did not answer in time. Trying again."),
        (false, false) => format!("Cannot reach {host}. Trying again."),
    }
}

/// Why a request of the test failed, in a word the page can show.
fn failure(e: &reqwest::Error) -> String {
    if let Some(s) = e.status() {
        format!("HTTP {}", s.as_u16())
    } else if e.is_timeout() {
        "timeout".into()
    } else if e.is_connect() {
        "connect".into()
    } else if e.is_decode() {
        "answer".into()
    } else {
        "request".into()
    }
}

#[derive(Deserialize)]
pub struct ModeReq {
    mode: Privacy,
    /// Needed for a change to a lower mode (see [`lowers`]).
    #[serde(default)]
    password: String,
}

impl Drop for ModeReq {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
    }
}

/// `POST /api/privacy/mode`: one of the three modes, in effect at once. A higher mode takes
/// one click; a lower one gives something away and takes the open wallet's password.
pub async fn privacy_mode(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ModeReq>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let to = r.mode;
    let (a, password) = (app.clone(), zeroize::Zeroizing::new(r.password.clone()));
    match blocking(move || set_privacy(&a, to, &password)).await {
        Ok(()) => Json(json!({"ok": true, "mode": to.name()})).into_response(),
        Err(e) => err(e),
    }
}

/// The node of the running miner (`--node`), or empty.
pub(crate) static MINER_NODE: Mutex<String> = Mutex::new(String::new());

/// Why a private mode cannot be turned on now: without the gate it would not be in effect,
/// and a miner that mines with another computer's node keeps connecting from this
/// computer's address.
pub(crate) fn private_blocked(gate_ok: bool, miner_node: Option<&str>) -> Option<String> {
    if !gate_ok {
        return Some("the wallet could not open its connection gate, so a private mode would not be in effect: restart the wallet".into());
    }
    let node = miner_node.filter(|n| !on_this_computer(n))?;
    Some(format!(
        "the miner mines with {} from this computer's address, outside Tor: stop the miner first (in a private mode it mines only with a node on this computer)",
        host_of(node)
    ))
}

/// Puts a privacy mode in place: saved first (a wallet that stops halfway starts in it),
/// then the settings, the gate, Tor and the own node. Under one lock from the check to the
/// end, so the mode compared with is the one that is replaced.
fn set_privacy(app: &App, to: Privacy, password: &str) -> Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    if lowers(proxy::mode(), to) && !app.vault.reg.lock().wallets.is_empty() {
        anyhow::ensure!(
            app.wallet.lock().is_some(),
            "unlock the wallet to make it less private"
        );
        crate::confirm_password(app, password)?;
    }
    if to != Privacy::Off {
        let miner = app
            .miner_running()
            .then(|| MINER_NODE.lock().clone())
            .filter(|n| !n.is_empty());
        if let Some(why) = private_blocked(proxy::gate_ok(), miner.as_deref()) {
            anyhow::bail!(why);
        }
    }
    let path = app.dir.join(proxy::PRIVACY_FILE);
    let mut saved: Saved = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    saved.mode = proxy::mode();
    let (cur, was_proxied) = {
        let s = app.settings.lock();
        let cur = NodeSet {
            mode: s.mode.clone(),
            accept_peers: s.accept_peers,
            portmap: s.portmap,
        };
        (cur, crate::proxied(&s))
    };
    let next = plan(&cur, &mut saved, to);
    if next.mode == "full" && cur.mode != "full" {
        let room = fs4::available_space(&app.dir).unwrap_or(0);
        anyhow::ensure!(
            room >= node::MIN_FREE_DISK,
            "your own node needs at least 5 GB of free disk space; choose Fully private, or free some space"
        );
    }
    crate::write_settings(&path, &serde_json::to_vec_pretty(&saved)?)?;
    {
        let mut s = app.settings.lock();
        s.mode = next.mode.clone();
        s.accept_peers = next.accept_peers;
        s.portmap = next.portmap;
    }
    app.save_settings()?;
    proxy::set_mode(to);
    crate::tor::want(&app.dir, to != Privacy::Off);
    // As the settings form does: light mode stops the node, full-node mode starts it, and a
    // running node starts again when who may connect to it changed.
    let (full, was_full) = (next.mode == "full", cur.mode == "full");
    let listen_changed = was_proxied != crate::proxied(&app.settings.lock())
        || cur.accept_peers != next.accept_peers
        || cur.portmap != next.portmap;
    if full != was_full {
        node::WANTED.store(full, Ordering::Relaxed);
        if !full {
            node::forget();
            if let Some(mut c) = app.node.lock().take() {
                let _ = c.kill();
            }
        }
    }
    if full
        && listen_changed
        && let Some(mut c) = app.node.lock().take()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
    if full {
        let _ = crate::spawn_node(app);
    }
    Ok(())
}

/// Whether something answers on the proxy's host and port.
fn proxy_answers(p: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(u) = reqwest::Url::parse(p) else {
        return false;
    };
    let (Some(host), Some(port)) = (u.host_str(), u.port()) else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (host, port).to_socket_addrs().is_ok_and(|mut a| {
        a.any(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_secs(3)).is_ok())
    })
}

/// The node on this computer the Developer Center talks to: the wallet's own node when it
/// answers, otherwise a node on this computer among the ones the wallet reads. Never
/// another computer.
fn local_target(app: &App) -> Option<String> {
    if node::own().answers {
        return Some(app.local_node());
    }
    app.settings
        .lock()
        .nodes
        .iter()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .find(|u| u.starts_with("http://") && on_this_computer(u))
}

fn local_client() -> reqwest::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

/// `GET /api/dev`: where the node on this computer answers, and what it says about itself.
pub async fn dev(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let v = blocking(move || {
        let target = local_target(&a);
        let info = target.as_ref().and_then(|t| {
            local_client()
                .ok()?
                .get(format!("{t}/v1/info"))
                .send()
                .ok()?
                .json::<Value>()
                .ok()
        });
        Ok(json!({
            "network": a.network.as_str(),
            "own_rpc": a.local_node(),
            "own_node": node::own().answers,
            "target": target,
            "answers": info.is_some(),
            "info": info.map(|i| json!({
                "network": i["network"].as_str(),
                "height": i["height"].as_u64(),
                "version": i["version"].as_str(),
                "peers": i["peers"].as_u64(),
            })),
            "public": PUBLIC_NODE,
        }))
    })
    .await;
    match v {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// The paths the Developer Center may ask the local node for: read-only JSON, nothing that
/// sends, publishes or spends.
fn allowed(p: &str) -> bool {
    if p.len() > 3000
        || !p.starts_with("/v1/")
        || p.contains("..")
        || p.contains("//")
        || p.contains('#')
        || p.contains('%')
    {
        return false;
    }
    let (path, query) = p.split_once('?').unwrap_or((p, ""));
    let seg: Vec<&str> = path[1..].split('/').collect();
    let hex64 = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let num = |s: &str| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit());
    let none = query.is_empty();
    let only = |keys: &[&str]| {
        none || query.split('&').all(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            keys.contains(&k) && v.len() <= 16 && v.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    };
    match seg.as_slice() {
        [
            "v1",
            "info" | "supply" | "mempool" | "fee" | "peers" | "netmap" | "assets",
        ] => none,
        ["v1", "stats"] => only(&["range"]),
        ["v1", "blocks"] => only(&["count", "from"]),
        ["v1", "block", id] => none && (num(id) || hex64(id)),
        ["v1", "header", h] => none && num(h),
        ["v1", "tx" | "nullifier", t] => none && hex64(t),
        ["v1", "validate", a] => {
            none && !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric())
        }
        ["v1", "swap", "market" | "offers"] => none,
        ["v1", "swap", "history"] => only(&["offset", "limit", "since", "verified"]),
        _ => false,
    }
}

#[derive(Deserialize)]
pub struct CallQuery {
    path: String,
}

/// The most of an answer the page is shown.
const MAX_ANSWER: u64 = 2 << 20;

/// `GET /api/dev/call?path=/v1/...`: one allowed GET to the node on this computer, as the
/// node answers it (status, time, JSON). The request carries nothing of the wallet's.
pub async fn dev_call(
    axum::extract::State(app): S,
    axum::extract::Query(q): axum::extract::Query<CallQuery>,
    h: HeaderMap,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if !allowed(&q.path) {
        return err(
            "this path is not one the Developer Center may call: read-only GET paths under /v1/ only",
        );
    }
    let a = app.clone();
    let res = blocking(move || {
        let t = local_target(&a).ok_or_else(|| {
            anyhow::anyhow!(
                "no node answers on this computer: start your node, or add one on 127.0.0.1"
            )
        })?;
        let url = format!("{t}{}", q.path);
        let started = Instant::now();
        let r = local_client()?.get(&url).send()?;
        let status = r.status().as_u16();
        use std::io::Read;
        let mut b = Vec::new();
        r.take(MAX_ANSWER + 1).read_to_end(&mut b)?;
        let ms = started.elapsed().as_millis() as u64;
        let cut = b.len() as u64 > MAX_ANSWER;
        b.truncate(MAX_ANSWER as usize);
        let body = serde_json::from_slice::<Value>(&b).unwrap_or_else(|_| {
            Value::String(String::from_utf8_lossy(&b).chars().take(4000).collect())
        });
        Ok(json!({"status": status, "ms": ms, "url": url, "cut": cut, "body": body}))
    })
    .await;
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_read_only_paths_are_called() {
        let h = "ab".repeat(32);
        for ok in [
            "/v1/info".to_string(),
            "/v1/blocks?count=5".into(),
            "/v1/blocks?count=5&from=100".into(),
            "/v1/block/12".into(),
            format!("/v1/block/{h}"),
            format!("/v1/tx/{h}"),
            "/v1/stats?range=24h".into(),
            "/v1/fee".into(),
            "/v1/swap/market".into(),
            "/v1/swap/history?limit=5".into(),
            "/v1/validate/dgnrs1abc".into(),
        ] {
            assert!(allowed(&ok), "{ok}");
        }
        for bad in [
            "/v1/tx",
            "/v1/address",
            "/v1/mining/template",
            "/v1/mining/submit",
            "/v1/swap/offers/cancel",
            "/v1/swap/inbox/abc",
            "/v1/rawblock/5",
            "/v1/compact?from=0&count=9",
            "/v1/miner/abc",
            "/rpc",
            "/api/state",
            "/v1/info?x=1",
            "/v1/blocks?count=5&evil=1",
            "/v1/blocks?count=5%26x",
            "/v1/block/../../api/state",
            "/v1//info",
            "/v1/tx/xyz",
            "/v1/block/12#x",
            "http://evil.example/v1/info",
            "/v1/validate/a b",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
        assert!(!allowed(&format!("/v1/validate/{}", "a".repeat(3001))));
    }

    fn set(mode: &str, accept: Option<bool>, portmap: Option<bool>) -> NodeSet {
        NodeSet {
            mode: mode.into(),
            accept_peers: accept,
            portmap,
        }
    }

    #[test]
    fn each_mode_puts_its_node_settings_in_place_and_off_puts_back_the_old_ones() {
        use Privacy::*;
        let mine = set("full", None, Some(true));
        let mut saved = Saved::default();
        assert_eq!(
            plan(&mine, &mut saved, Private),
            set("light", Some(false), Some(false)),
            "fully private: no own node, nobody let in, the router asked for nothing"
        );
        assert_eq!(saved.mode, Private);
        assert_eq!(saved.before, Some(mine.clone()));
        let now = set("light", Some(false), Some(false));
        assert_eq!(
            plan(&now, &mut saved, PrivateNode),
            set("full", Some(false), Some(false)),
            "with my node: it runs, closed"
        );
        assert_eq!(
            saved.before,
            Some(mine.clone()),
            "a change between private modes keeps what was there before both"
        );
        assert_eq!(plan(&now, &mut saved, Off), mine, "off: back to normal");
        assert_eq!(saved.mode, Off);
        assert_eq!(saved.before, None);
        let mut lost = Saved {
            mode: Private,
            before: None,
        };
        assert_eq!(
            plan(&now, &mut lost, Off),
            now,
            "nothing saved: nothing changed"
        );
    }

    #[test]
    fn a_lower_mode_takes_the_password_a_higher_one_a_click() {
        use Privacy::*;
        for (from, to) in [(Private, PrivateNode), (Private, Off), (PrivateNode, Off)] {
            assert!(lowers(from, to), "{from:?} -> {to:?}");
        }
        for (from, to) in [
            (Off, Private),
            (Off, PrivateNode),
            (PrivateNode, Private),
            (Off, Off),
            (Private, Private),
        ] {
            assert!(!lowers(from, to), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn the_page_says_private_only_when_tor_carries_the_connections() {
        use Privacy::*;
        assert_eq!(effective(Private, true, false, false, false), "waiting");
        assert_eq!(effective(PrivateNode, true, false, true, false), "waiting");
        assert_eq!(effective(Private, true, true, false, false), "private");
        assert_eq!(
            effective(Private, false, true, false, false),
            "waiting",
            "without the gate nothing is private"
        );
        assert_eq!(
            effective(Private, true, true, true, false),
            "private_node",
            "a node started by hand gives this computer's address to its peers"
        );
        assert_eq!(
            effective(PrivateNode, true, true, true, true),
            "private_node"
        );
        assert_eq!(effective(Off, true, true, true, true), "proxy");
        assert_eq!(effective(Off, true, true, false, false), "off");
        assert_eq!(effective(Off, false, false, false, false), "off");
    }

    #[test]
    fn a_private_mode_waits_for_tor_instead_of_failing() {
        assert_eq!(waiting(false, false, "off", false), None, "off: no wait");
        assert_eq!(
            waiting(true, true, "running", false),
            None,
            "Tor carries it"
        );
        assert_eq!(
            waiting(true, false, "starting", true),
            None,
            "only nodes here"
        );
        for phase in ["looking", "starting", ""] {
            assert_eq!(
                waiting(true, false, phase, false),
                Some("Connecting through Tor…")
            );
        }
        assert!(
            waiting(true, false, "unavailable", false)
                .is_some_and(|w| w.contains("Privacy Center"))
        );
        let mut said = "Connecting through Tor…".to_string();
        wait_over(&mut said, Some("Connecting through Tor…"));
        assert_eq!(said, "Connecting through Tor…", "still waiting");
        wait_over(&mut said, None);
        assert_eq!(said, "", "Tor is ready");
        let mut said = "sync: something else".to_string();
        wait_over(&mut said, None);
        assert_eq!(said, "sync: something else", "other news stays");
    }

    #[test]
    fn a_failed_sync_says_what_happened_not_the_bare_request() {
        // A connection that cannot be made, and one that never answers.
        let refused = reqwest::blocking::Client::new()
            .get("http://127.0.0.1:1/v1/header/0")
            .send()
            .unwrap_err();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let silent = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap()
            .get(format!("http://{}/v1/header/0", l.local_addr().unwrap()))
            .send()
            .unwrap_err();
        let wrap = |e: reqwest::Error| anyhow::Error::new(e).context("GET /v1/header/0");
        let p = sync_problem(&wrap(refused), true, "genoryn.io");
        assert_eq!(
            p,
            "Through Tor, the connection to genoryn.io failed. Trying again."
        );
        let p = sync_problem(&wrap(silent), true, "genoryn.io");
        assert_eq!(
            p,
            "Through Tor, genoryn.io did not answer in time. Trying again."
        );
        let refused = reqwest::blocking::Client::new()
            .get("http://127.0.0.1:1/")
            .send()
            .unwrap_err();
        assert_eq!(
            sync_problem(&wrap(refused), false, "genoryn.io"),
            "Cannot reach genoryn.io. Trying again."
        );
        assert!(!p.contains("/v1/"), "{p}");
        let late = anyhow::Error::new(krypton_light::client::Deadline).context("GET /v1/compact");
        assert_eq!(
            sync_problem(&late, true, "genoryn.io"),
            "Through Tor, genoryn.io did not answer in time. Trying again.",
            "the round's time ran out"
        );
        let answered = anyhow::anyhow!("too many requests (HTTP 429, /v1/header/0)");
        assert_eq!(
            sync_problem(&answered, true, "genoryn.io"),
            "sync: too many requests (HTTP 429, /v1/header/0)",
            "the node's own words are kept"
        );
        drop(l);
    }

    #[test]
    fn no_private_mode_without_the_gate_or_with_a_miner_outside_tor() {
        assert!(private_blocked(true, None).is_none());
        assert!(private_blocked(false, None).is_some_and(|w| w.contains("gate")));
        for local in [
            "http://127.0.0.1:34301",
            "http://localhost:30334",
            "http://[::1]:30334",
        ] {
            assert!(private_blocked(true, Some(local)).is_none(), "{local}");
        }
        for remote in ["https://genoryn.io", "http://127.0.0.1.evil.example:1"] {
            assert!(
                private_blocked(true, Some(remote)).is_some_and(|w| w.contains("stop the miner")),
                "{remote}"
            );
        }
    }

    #[test]
    fn the_saved_mode_reads_back() {
        let s: Saved = serde_json::from_str(
            r#"{"mode":"private_node","before":{"mode":"full","accept_peers":null,"portmap":true}}"#,
        )
        .unwrap();
        assert_eq!(s.mode, Privacy::PrivateNode);
        assert_eq!(s.before, Some(set("full", None, Some(true))));
        let s: Saved = serde_json::from_str("{}").unwrap();
        assert_eq!(s.mode, Privacy::Off);
        assert!(serde_json::from_str::<Saved>(r#"{"mode":"tor"}"#).is_err());
    }

    #[test]
    fn hosts_are_shown_without_credentials() {
        assert_eq!(
            host_of("socks5h://user:secret@127.0.0.1:9050"),
            "127.0.0.1:9050"
        );
        assert_eq!(host_of("https://genoryn.io"), "genoryn.io");
        let b = btc_source("rpc:http://gk:hunter2@127.0.0.1:18443");
        assert_eq!(b["kind"], "rpc");
        assert_eq!(b["host"], "127.0.0.1:18443");
        assert_eq!(b["local"], true);
        assert!(!b.to_string().contains("hunter2"));
        let b = btc_source("esplora:https://mempool.space/api");
        assert_eq!(b["host"], "mempool.space");
        assert_eq!(b["local"], false);
        assert!(on_this_computer("http://localhost:33501"));
        assert!(!on_this_computer("http://127.0.0.1.evil.example:1"));
        assert!(!on_this_computer("https://genoryn.io"));
    }
}
