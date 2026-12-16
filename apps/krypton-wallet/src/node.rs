//! The wallet's own full node: whether it runs, how far it has synced, whom it is connected
//! to, and when the wallet may read from it.
//!
//! A new node needs a while (about a quarter of an hour on mainnet) to download and check the
//! chain. Until it has caught up, a wallet in full-node mode reads from its light-mode nodes
//! (genoryn.io by default) and switches to its own node by itself once that one is at the
//! tip; a node that stops is started again while the owner wants it to run.

use crate::{App, S, check, err};
use anyhow::Context;
use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use krypton_light::client::NodeClient;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// How close to the network's tip the node must be before the wallet reads from it.
const NEAR_TIP: u64 = 3;
/// How often the node is looked at.
const EVERY: Duration = Duration::from_secs(10);
/// The first line identifies the node in the signed desktop packages. The
/// packager verifies the remaining lines against the actual node binaries.
#[cfg(target_os = "macos")]
const BUNDLED_NODE: &str = env!("CARGO_PKG_VERSION");
#[cfg(not(target_os = "macos"))]
const BUNDLED_NODE: &str = include_str!("../bundled-node.txt");

/// The owner wants the node to run (full-node mode, or started by hand): it is started again
/// if it stops. Off once the owner stops it.
pub static WANTED: AtomicBool = AtomicBool::new(false);

/// Free disk the chain needs room in before the wallet turns its own node on by itself (the
/// chain is about 1 GB and grows).
pub const MIN_FREE_DISK: u64 = 5 << 30;
/// What the page tells once after 1.0.65 decided about the node: nothing, the node is now on,
/// or there was not room for it.
pub static NOTICE: AtomicU8 = AtomicU8::new(0);
pub const NOTICE_FULL: u8 = 1;
pub const NOTICE_NO_ROOM: u8 = 2;
/// How often the node asks whether the internet can reach it, after an answer of any kind;
/// sooner after a busy moment; and how long an answer stands.
const REACH_EVERY: Duration = Duration::from_secs(15 * 60);
const REACH_SOON: Duration = Duration::from_secs(3 * 60);
const REACH_STANDS: Duration = Duration::from_secs(60 * 60);
/// A node that keeps ending is started again after 10 s, then less and less often (at most
/// every 5 minutes) until it runs for 2 minutes.
const RESTART_FIRST: Duration = Duration::from_secs(10);
const RESTART_MOST: Duration = Duration::from_secs(5 * 60);
const RAN_LONG: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Default)]
pub struct Own {
    /// The process runs.
    pub running: bool,
    /// Its API answers.
    pub answers: bool,
    pub height: u64,
    pub agent: String,
    pub inbound: usize,
    pub outbound: usize,
    /// The network's tip, as the light-mode nodes report it.
    pub network: Option<u64>,
    /// Caught up: the wallet reads from it.
    pub synced: bool,
    #[cfg(target_os = "macos")]
    pub anchor: Option<crate::handoff::Anchor>,
    #[cfg(target_os = "macos")]
    pub reference: Option<crate::handoff::Anchor>,
    pub since: Option<Instant>,
    pub checked: Option<Instant>,
    /// What a public node found when it tried to connect back: reachable, and when.
    pub reach: Option<(bool, Instant)>,
    /// When it was last asked, and how soon to ask again.
    pub reach_asked: Option<(Instant, Duration)>,
    /// How many nodes it knows, whether it listens, how its port is opened.
    pub known: u64,
    pub listening: bool,
    pub portmap: Value,
}

pub static OWN: Mutex<Option<Own>> = Mutex::new(None);

pub fn own() -> Own {
    OWN.lock().clone().unwrap_or_default()
}

/// Whether the wallet reads from its own node now.
pub fn synced() -> bool {
    OWN.lock().as_ref().is_some_and(|o| o.synced)
}

/// The node was stopped, or the wallet went back to light mode: it no longer reads from it,
/// from this moment on rather than at the next look.
pub fn forget() {
    if let Some(o) = OWN.lock().as_mut() {
        o.synced = false;
        o.answers = false;
    }
}

/// `url` is this computer's own node (as `127.0.0.1`, `localhost` or `[::1]`).
pub fn is_local(url: &str, rpc_port: u16) -> bool {
    let rest = url.trim().trim_end_matches('/');
    let Some(host) = rest.strip_prefix("http://") else {
        return false;
    };
    let Some((name, port)) = host.rsplit_once(':') else {
        return false;
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "[::1]"
    ) && port.parse::<u16>() == Ok(rpc_port)
}

pub(crate) fn running(app: &App) -> bool {
    app.node
        .lock()
        .as_mut()
        .is_some_and(|c| c.try_wait().ok().flatten().is_none())
}

/// The wallet may read from its node: it answers, is past this release's checkpoint, and is
/// within a few blocks of a known tip.
fn caught_up(answers: bool, height: u64, checkpoint: u64, tip: Option<u64>) -> bool {
    answers && height >= checkpoint && tip.is_some_and(|n| height.saturating_add(NEAR_TIP) >= n)
}

/// The network's tip for `caught_up`: what a light-mode node of this network says now; when
/// none answers, the last tip known; with none ever known, the node's own height, so a
/// wallet whose light-mode nodes are all away still reads from its own node rather than from
/// nothing. Peers' heights from their handshake are not used: any node could claim any.
fn tip(light: Option<u64>, last: Option<u64>, own: Option<u64>) -> Option<u64> {
    light.or(last).or(own)
}

/// One look at the node and at the network's tip.
fn look(app: &App) -> Own {
    let mut o = own();
    o.running = running(app);
    o.checked = Some(Instant::now());
    let rpc_port = app.network.params().rpc_port;
    let local = NodeClient::quick(&app.local_node()).ok();
    let local_info = local.as_ref().and_then(|c| c.info().ok());
    match local_info.as_ref() {
        Some(i) => {
            o.answers = true;
            o.height = i.height;
            o.agent.clone_from(&i.version);
        }
        _ => {
            o.answers = false;
        }
    }
    if o.answers {
        let peers = local
            .as_ref()
            .and_then(|c| c.peers().ok())
            .unwrap_or(Value::Null);
        let list = peers.as_array().cloned().unwrap_or_default();
        o.inbound = list
            .iter()
            .filter(|p| p["inbound"].as_bool() == Some(true))
            .count();
        o.outbound = list.len() - o.inbound;
        // Before 1.0.65 a node does not tell.
        let me = local
            .as_ref()
            .and_then(|c| c.node_self().ok())
            .unwrap_or(Value::Null);
        o.known = me["known"].as_u64().unwrap_or(0);
        o.listening = me["listening"].as_bool().unwrap_or(false);
        o.portmap = me["portmap"].clone();
    } else {
        o.inbound = 0;
        o.outbound = 0;
        o.listening = false;
    }
    // A node nobody wants and that does not run needs nobody asked about the network.
    if !WANTED.load(Ordering::Relaxed) && !o.running && !o.answers {
        o.synced = false;
        o.reach = None;
        o.since = None;
        return o;
    }
    let nodes = app.settings.lock().nodes.clone();
    let mut asked = None;
    let light = nodes
        .iter()
        .filter(|u| !is_local(u, rpc_port))
        .find_map(|u| {
            let c = NodeClient::quick(u).ok()?;
            #[cfg(target_os = "macos")]
            let c = crate::handoff::public(c);
            let i = c.info().ok()?;
            #[cfg(target_os = "macos")]
            if !crate::handoff::valid_network(app.network, &i) {
                return None;
            }
            (i.network == app.network.as_str()).then(|| {
                asked.get_or_insert(u.clone());
                #[cfg(target_os = "macos")]
                {
                    o.reference = hex::decode(i.tip)
                        .ok()
                        .and_then(|b| b.try_into().ok())
                        .map(|hash| (i.height, hash));
                }
                i.height
            })
        });
    o.network = tip(light, o.network, o.answers.then_some(o.height));
    let checkpoint = app
        .network
        .params()
        .checkpoint
        .as_ref()
        .map_or(0, |c| c.height);
    o.synced = caught_up(o.answers, o.height, checkpoint, o.network);
    #[cfg(target_os = "macos")]
    {
        let a = crate::handoff::anchor(app);
        let s = app.settings.lock().clone();
        o.anchor = a;
        o.synced =
            o.synced
                && o.running
                && !crate::proxied(&s)
                && s.mode == "full"
                && (app.network == krypton_core::Network::Devnet || o.inbound + o.outbound > 0)
                && local.as_ref().zip(local_info.as_ref()).zip(a).is_some_and(
                    |((c, i), anchor)| crate::handoff::agrees(app.network, c, i, anchor, &o),
                );
    }
    // Whether the internet can reach the node: asked of a public light-mode node of this
    // network now and then, once the node listens (never behind a proxy: the answer would be
    // the proxy's). Every answer, or none, waits its time before the next question.
    let due = o.reach_asked.is_none_or(|(t, wait)| t.elapsed() >= wait);
    if o.answers && o.listening && due && !crate::proxied(&app.settings.lock()) {
        let url = asked.filter(|u| u.starts_with("https://"));
        let r = url.and_then(|u| NodeClient::new(&u).ok()?.reach().ok());
        let port = app.network.params().p2p_port;
        let wait = match &r {
            Some(r)
                if r["checked"].as_bool() == Some(true)
                    && r["port"].as_u64() == Some(u64::from(port)) =>
            {
                o.reach = Some((r["reachable"].as_bool() == Some(true), Instant::now()));
                REACH_EVERY
            }
            Some(r) if r["why"].as_str().is_some_and(|w| w.starts_with("busy")) => REACH_SOON,
            _ => REACH_EVERY,
        };
        o.reach_asked = Some((Instant::now(), wait));
    }
    if !o.listening || o.reach.is_some_and(|(_, t)| t.elapsed() >= REACH_STANDS) {
        o.reach = None;
    }
    if o.running && o.since.is_none() {
        o.since = Some(Instant::now());
    }
    if !o.running {
        o.since = None;
    }
    o
}

/// How long to wait before starting the node again after it ended `quick` times in a row
/// within [`RAN_LONG`] of its start.
fn restart_after(quick: u32) -> Duration {
    RESTART_FIRST
        .saturating_mul(1u32 << quick.min(5))
        .min(RESTART_MOST)
}

/// Looks at the node every few seconds, and starts it again while the owner wants it.
pub async fn watch(app: Arc<App>) {
    let mut started: Option<Instant> = None;
    let mut quick = 0u32;
    let mut not_before = Instant::now();
    loop {
        // It ended: a node that keeps ending (its port taken, its database damaged) is not
        // started every few seconds forever.
        if WANTED.load(Ordering::Relaxed)
            && !running(&app)
            && let Some(t) = started.take()
        {
            quick = if t.elapsed() < RAN_LONG {
                quick.saturating_add(1)
            } else {
                0
            };
            if quick > 0 {
                not_before = Instant::now() + restart_after(quick - 1);
            }
        }
        let may_start = Instant::now() >= not_before;
        let a = app.clone();
        let (spawned, o) = tokio::task::spawn_blocking(move || {
            // Stopped for an update of the programs: the update starts it again itself.
            let spawned = may_start
                && !crate::PROGRAMS_UPDATING.load(Ordering::Acquire)
                && WANTED.load(Ordering::Relaxed)
                && !running(&a)
                && crate::spawn_node(&a).is_ok()
                && running(&a);
            (spawned, look(&a))
        })
        .await
        .unwrap_or_default();
        if spawned || (started.is_none() && running(&app)) {
            started = Some(Instant::now());
        }
        *OWN.lock() = Some(o);
        tokio::time::sleep(EVERY).await;
    }
}

/// `GET /api/node`: the node as the Node section shows it.
pub async fn status(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let s = app.settings.lock().clone();
    let o = own();
    #[cfg(target_os = "macos")]
    let o = Own {
        synced: crate::handoff::eligible(&app, &o),
        ..o
    };
    let checkpoint = app
        .network
        .params()
        .checkpoint
        .as_ref()
        .map_or(0, |c| c.height);
    let state = if !o.running && !o.answers {
        "off"
    } else if !o.answers {
        "starting"
    } else if o.synced {
        "synced"
    } else if o.inbound + o.outbound == 0 {
        "connecting"
    } else {
        "syncing"
    };
    let reading = if s.mode == "full" && o.synced && !crate::proxied(&s) {
        app.node_label(&app.local_node())
    } else {
        s.nodes
            .first()
            .map(|u| app.node_label(u))
            .unwrap_or_default()
    };
    Json(json!({
        "mode": s.mode,
        "wanted": WANTED.load(Ordering::Relaxed),
        "state": state,
        "running": o.running,
        "height": o.height,
        "network": o.network,
        "checkpoint": checkpoint,
        "synced": o.synced,
        "inbound": o.inbound,
        "outbound": o.outbound,
        "agent": o.agent,
        "accept_peers": s.accept_peers.unwrap_or(crate::helps(app.network)),
        "proxied": crate::proxied(&s),
        "portmap_on": s.portmap.unwrap_or(crate::helps(app.network)),
        "portmap": o.portmap,
        "known": o.known,
        "listening": o.listening,
        "reachable": o.reach.map(|(r, _)| r),
        "notice": NOTICE.load(Ordering::Relaxed),
        "port": app.network.params().p2p_port,
        "reading": reading,
        "up_secs": o.since.map(|t| t.elapsed().as_secs()),
        // A wallet-only update can leave the bundled node several versions behind.
        "release": env!("CARGO_PKG_VERSION"),
        "node_release": BUNDLED_NODE.lines().next(),
    }))
    .into_response()
}

/// `POST /api/node/notice`: the page has told the owner what 1.0.65 did with the node.
pub async fn notice_seen(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    NOTICE.store(0, Ordering::Relaxed);
    Json(json!({"ok": true})).into_response()
}

/// `GET /api/node/peers`: who the node is connected to (never their addresses).
pub async fn peers(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match tokio::task::spawn_blocking(move || NodeClient::new(&a.local_node())?.peers()).await {
        Ok(Ok(Value::Array(list))) => Json(
            list.iter()
                .map(|p| {
                    json!({
                        "inbound": p["inbound"].as_bool() == Some(true),
                        "height": p["height"].as_u64().unwrap_or(0),
                        "agent": agent(p["agent"].as_str().unwrap_or("")),
                        "since": p["since"].as_u64(),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        _ => Json(json!([])).into_response(),
    }
}

/// A peer's program and version as it names itself, kept to what an honest one sends.
fn agent(a: &str) -> String {
    let ok = a.len() <= 40
        && a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"./-_".contains(&b));
    if ok && !a.is_empty() {
        a.to_string()
    } else {
        "other".into()
    }
}

#[derive(serde::Deserialize)]
pub struct MapQuery {
    /// `network`: the map of the first light-mode node (genoryn.io by default), whose peers
    /// are the nodes that joined through it; otherwise the own node's.
    #[serde(default)]
    scope: String,
}

/// `GET /api/node/netmap`: the map as the own node (or, for the whole network, the public
/// node) sees it, with this wallet marked.
pub async fn netmap(
    axum::extract::State(app): S,
    axum::extract::Query(q): axum::extract::Query<MapQuery>,
    h: HeaderMap,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let public = q.scope == "network";
    let r = tokio::task::spawn_blocking(move || {
        let url = if public {
            let nodes = a.settings.lock().nodes.clone();
            let port = a.network.params().rpc_port;
            nodes
                .into_iter()
                .find(|u| !is_local(u, port))
                .context("no light-mode node is set")?
        } else {
            a.local_node()
        };
        let mut v = NodeClient::new(&url)?.netmap()?;
        anyhow::ensure!(v.is_object(), "not a network map");
        let owner = a.wallet.try_lock_for(Duration::from_secs(2)).and_then(|g| {
            g.as_ref().map(|w| {
                hex::encode(krypton_crypto::field::digest_to_bytes(&w.address().owner))[..12]
                    .to_string()
            })
        });
        let label = if public {
            a.node_label(&url)
        } else {
            "your node".to_string()
        };
        v["me"] = json!({"owner": owner, "node_label": label});
        Ok::<_, anyhow::Error>(v)
    })
    .await;
    match r {
        Ok(Ok(v)) => Json(v).into_response(),
        _ if public => err("the network map could not be loaded"),
        _ => err("your node is not running yet"),
    }
}

#[cfg(test)]
mod tests {
    use super::caught_up;

    #[test]
    fn the_tip_comes_from_light_nodes_never_from_peers() {
        use super::tip;
        assert_eq!(tip(Some(40_000), Some(39_000), Some(100)), Some(40_000));
        assert_eq!(
            tip(None, Some(39_000), Some(100)),
            Some(39_000),
            "the last one known"
        );
        assert_eq!(
            tip(None, None, Some(40_000)),
            Some(40_000),
            "the own node, rather than nothing"
        );
        assert_eq!(tip(None, None, None), None);
    }

    #[test]
    fn localhost_is_the_own_node_too() {
        use super::is_local;
        assert!(is_local("http://127.0.0.1:30334", 30334));
        assert!(is_local("http://localhost:30334/", 30334));
        assert!(is_local("http://[::1]:30334", 30334));
        assert!(!is_local("http://127.0.0.1:30335", 30334));
        assert!(!is_local("https://genoryn.io", 30334));
        assert!(!is_local("http://localhost.example.com:30334", 30334));
    }

    #[test]
    fn a_node_that_keeps_ending_is_started_less_often() {
        use super::{RESTART_FIRST, RESTART_MOST, restart_after};
        assert_eq!(restart_after(0), RESTART_FIRST);
        assert_eq!(restart_after(1), RESTART_FIRST * 2);
        assert_eq!(restart_after(3), RESTART_FIRST * 8);
        assert_eq!(restart_after(20), RESTART_MOST);
    }

    #[test]
    fn peers_name_themselves_within_limits() {
        use super::agent;
        assert_eq!(agent("kryptond/1.0.65"), "kryptond/1.0.65");
        assert_eq!(agent("<img src=x>"), "other");
        assert_eq!(agent(&"a".repeat(41)), "other");
        assert_eq!(agent(""), "other");
    }

    #[test]
    fn the_wallet_reads_from_its_node_only_at_a_known_tip() {
        assert!(caught_up(true, 40_000, 31_000, Some(40_002)));
        assert!(
            !caught_up(true, 39_000, 31_000, Some(40_000)),
            "behind the tip"
        );
        assert!(
            !caught_up(true, 30_000, 31_000, Some(30_001)),
            "before the checkpoint"
        );
        assert!(!caught_up(true, 40_000, 31_000, None), "tip unknown");
        assert!(
            !caught_up(false, 40_000, 31_000, Some(40_000)),
            "not answering"
        );
    }
}
