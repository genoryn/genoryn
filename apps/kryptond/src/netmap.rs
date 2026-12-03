//! The network map (`GET /v1/netmap`, 1.0.63): what this node sees of the network, for the
//! live graph on genoryn.io and in the wallet.
//!
//! One snapshot a minute, the same for everyone, so any number of viewers costs one build a
//! minute. It holds this node's peers without their addresses (each is named by a keyed hash
//! that changes when the node restarts), the miners of the last blocks by the first digits
//! of their owner (as the explorer shows them), and who the latest block paid. Nothing in it
//! is not public already, except that peers exist and run some version, and how many
//! addresses' nodes this node has met in the last 24 hours (the number only).

use crate::node::{Node, USER_AGENT};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use krypton_core::Hash32;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// How old a snapshot may be.
pub const EVERY: Duration = Duration::from_secs(60);
/// Blocks looked at for the miners.
const WINDOW: u64 = 60;
/// The most of each kind in one snapshot (the rest is counted, not listed): at most about
/// 1,000 points in all, so a phone draws it as easily as a desktop.
const MAX_PEERS: usize = 400;
const MAX_MINERS: usize = 300;
const MAX_PAYOUTS: usize = 200;
const RECENT_BLOCKS: u64 = 12;
/// Hex digits an owner is shown by.
pub const OWNER_DIGITS: usize = 12;

static SNAP: LazyLock<Mutex<Option<(Instant, Bytes)>>> = LazyLock::new(|| Mutex::new(None));
/// Held while a snapshot is built: one build at a time.
static BUILDING: Mutex<()> = Mutex::new(());
/// Names peers in the snapshot; new at every start, so a name says nothing over restarts.
static KEY: LazyLock<[u8; 32]> = LazyLock::new(rand::random);

pub async fn netmap(State(node): State<Arc<Node>>) -> Response {
    let body = tokio::task::spawn_blocking(move || cached(&node))
        .await
        .ok()
        .flatten();
    let Some(body) = body else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            [(header::CACHE_CONTROL, "no-store")],
            "the network map is not ready; try again in a moment",
        )
            .into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "public, max-age=30"),
        ],
        body,
    )
        .into_response()
}

/// The snapshot, built at most once a minute. While one request builds it, the others are
/// answered with the last one, so nobody waits for the blocks to be read.
fn cached(node: &Node) -> Option<Bytes> {
    {
        let s = SNAP.lock();
        if let Some((at, b)) = s.as_ref()
            && at.elapsed() < EVERY
        {
            return Some(b.clone());
        }
    }
    let Some(_building) = BUILDING.try_lock() else {
        return SNAP.lock().as_ref().map(|(_, b)| b.clone());
    };
    // Built by another request while this one waited for the first lock.
    if let Some((at, b)) = SNAP.lock().as_ref()
        && at.elapsed() < EVERY
    {
        return Some(b.clone());
    }
    let b = Bytes::from(serde_json::to_vec(&build(node)).ok()?);
    *SNAP.lock() = Some((Instant::now(), b.clone()));
    Some(b)
}

pub fn owner_id(o: &Hash32) -> String {
    hex::encode(o)[..OWNER_DIGITS].to_string()
}

/// A peer's name in the snapshot: a keyed hash of its address, never the address.
fn peer_id(addr: &str) -> String {
    let h = krypton_crypto::hash::tagged_parts("Krypton/netmap/peer/v1", &[&*KEY, addr.as_bytes()]);
    hex::encode(&h[..4])
}

/// A peer's software as it says, when that looks like a program and its version
/// (`kryptond/1.0.63`); anything else is "other", so no sentence of a peer's is shown.
fn agent(a: &str) -> String {
    let ok = a.split_once('/').is_some_and(|(name, v)| {
        (1..=24).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            && v.split('.').count() == 3
            && v.split('.')
                .all(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    });
    if ok {
        a.to_string()
    } else {
        "other".to_string()
    }
}

/// When a connection started, to the hour: exact seconds would let anyone who reads the
/// map of several nodes match the two ends of a connection.
fn hour(t: u64) -> u64 {
    t - t % 3600
}

fn build(node: &Node) -> Value {
    let tip = node.chain.tip();
    let height = tip.height();
    let mut peers: Vec<Value> = node
        .net
        .peers()
        .iter()
        .filter_map(|p| {
            let h = p.hello.as_ref()?;
            Some(json!({
                "id": peer_id(&p.addr.to_string()),
                "agent": agent(&h.user_agent),
                "inbound": p.inbound,
                "height": h.height,
                "since": hour(p.since),
            }))
        })
        .collect();
    let peers_total = peers.len();
    peers.sort_by_key(|p| std::cmp::Reverse(p["height"].as_u64()));
    peers.truncate(MAX_PEERS);

    // Miners of the last blocks: the shares each sent and the blocks it found.
    let mut miners: HashMap<Hash32, (u64, u64, u64)> = HashMap::new();
    let mut blocks = Vec::new();
    let mut last = None;
    for h in (height.saturating_sub(WINDOW - 1)..=height).rev() {
        let Ok(Some(b)) = node.chain.block_at(h) else {
            continue;
        };
        let m = miners.entry(b.header.miner).or_insert((0, 0, h));
        m.1 += 1;
        m.2 = m.2.max(h);
        for s in &b.shares {
            let m = miners.entry(s.miner).or_insert((0, 0, h));
            m.0 += 1;
            m.2 = m.2.max(h);
        }
        if h + RECENT_BLOCKS > height {
            let payouts = node.chain.payouts_at(h).unwrap_or_default();
            blocks.push(json!({
                "height": h,
                "time": b.header.timestamp,
                "miner": owner_id(&b.header.miner),
                "shares": b.shares.len(),
                "payouts": payouts.len(),
                "txs": b.txs.len(),
            }));
            if last.is_none() {
                let mut by: HashMap<Hash32, u64> = HashMap::new();
                for s in &b.shares {
                    *by.entry(s.miner).or_default() += 1;
                }
                let mut shares: Vec<(Hash32, u64)> = by.into_iter().collect();
                shares.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                last = Some(json!({
                    "height": h,
                    "hash": hex::encode(b.hash()),
                    "time": b.header.timestamp,
                    "miner": owner_id(&b.header.miner),
                    "shares": shares.iter().take(MAX_MINERS).map(|(o, n)| json!({"miner": owner_id(o), "n": n})).collect::<Vec<_>>(),
                    "payouts": payouts.iter().take(MAX_PAYOUTS).map(|p| json!({"to": owner_id(&p.owner), "value": p.value})).collect::<Vec<_>>(),
                    "payouts_total": payouts.len(),
                    "txs": b.txs.len(),
                }));
            }
        }
    }
    let miners_total = miners.len();
    let mut list: Vec<(Hash32, (u64, u64, u64))> = miners.into_iter().collect();
    list.sort_by_key(|(_, (s, b, _))| std::cmp::Reverse(s + 32 * b));
    list.truncate(MAX_MINERS);
    let inbound = node.net.peers().iter().filter(|p| p.inbound).count();
    // How many nodes there are, as far as this node has met them: the addresses whose nodes
    // introduced themselves in the last 24 hours (or since this node started, if later).
    let (met, counting) = node.net.seen_nodes(krypton_p2p::SEEN_FOR);
    json!({
        "at": krypton_core::now(),
        "every_secs": EVERY.as_secs(),
        "network": node.chain.params.network.as_str(),
        "node": {"agent": USER_AGENT, "height": height, "peers": peers_total, "inbound": inbound},
        "peers": peers,
        "peers_total": peers_total,
        "nodes_24h": met,
        "nodes_hours": counting.div_ceil(3600).clamp(1, 24),
        "miners": list.iter().map(|(o, (s, b, at))| json!({"id": owner_id(o), "shares": s, "blocks": b, "last": at})).collect::<Vec<_>>(),
        "miners_total": miners_total,
        "window": WINDOW,
        "blocks": blocks,
        "tip": last,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_are_named_without_their_address() {
        let a = peer_id("203.0.113.7:30333");
        assert_eq!(a.len(), 8);
        assert_eq!(
            a,
            peer_id("203.0.113.7:30333"),
            "the same peer keeps its name"
        );
        assert_ne!(a, peer_id("203.0.113.8:30333"));
        assert!(!a.contains("203"));
        assert_eq!(agent("kryptond/1.0.63"), "kryptond/1.0.63");
        assert_eq!(agent("krypton-light/1.0.62"), "krypton-light/1.0.62");
        for bad in [
            "kryptond/1.0.63<script>",
            "kryptond 1.0.99 fix at evil.io",
            "",
            "x/1.0",
            &"x".repeat(100),
        ] {
            assert_eq!(agent(bad), "other", "{bad}");
        }
        assert_eq!(hour(1_796_085_612), 1_796_083_200);
        assert_eq!(owner_id(&[0xab; 32]), "abababababab");
    }
}
