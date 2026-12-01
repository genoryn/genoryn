//! `GET /v1/reach` (1.0.65): can other nodes reach the asker's node? A node at home cannot see
//! that by itself, so it asks a public node, which tries to connect back to it.
//!
//! Only to the asker's own address (as the connection or this machine's proxy names it), only
//! to the network's P2P port, only a public IPv4 address, and only a node handshake: the
//! asker chooses nothing, so this can neither scan ports nor reach any other machine. One
//! check a minute or two per address, eight a minute per /24 and a few at a time in all.
//!
//! Off unless the node runs with `--reach`: a public node behind a proxy that names the
//! client in `X-Real-IP` (genoryn.io). A node at home has no proxy, and a page that reaches
//! its API through a name pointing here (DNS rebinding) must not make it dial anyone. Only
//! the wallet asks: a request without its header, or from another website's page, is refused.

use crate::node::Node;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// `--reach`: this node answers.
pub static ON: AtomicBool = AtomicBool::new(false);

const EVERY: Duration = Duration::from_secs(60);
const MAX_REMEMBERED: usize = 20_000;
/// Checks a minute toward one /24: a few machines cannot hold every slot.
const PER_NET: u32 = 8;

static RECENT: LazyLock<Mutex<Recent>> = LazyLock::new(|| Mutex::new(Recent::new(Instant::now())));
static AT_ONCE: Semaphore = Semaphore::const_new(16);

/// The addresses checked in this minute and the last, and the checks per /24 in this one:
/// constant work per request, and a full minute refuses new addresses until the next.
struct Recent {
    at: Instant,
    cur: HashSet<Ipv4Addr>,
    old: HashSet<Ipv4Addr>,
    nets: HashMap<[u8; 3], u32>,
}

impl Recent {
    fn new(at: Instant) -> Self {
        Recent {
            at,
            cur: HashSet::new(),
            old: HashSet::new(),
            nets: HashMap::new(),
        }
    }

    /// Whether `ip` may be checked now (and remembers that it is).
    fn may_check(&mut self, ip: Ipv4Addr, now: Instant) -> Result<(), &'static str> {
        if now.saturating_duration_since(self.at) >= EVERY {
            self.old = std::mem::take(&mut self.cur);
            self.nets.clear();
            self.at = now;
        }
        if self.cur.contains(&ip) || self.old.contains(&ip) {
            return Err("checked a moment ago; ask again in a minute");
        }
        let o = ip.octets();
        let net = self.nets.entry([o[0], o[1], o[2]]).or_insert(0);
        if *net >= PER_NET || self.cur.len() >= MAX_REMEMBERED {
            return Err("busy; ask again in a minute");
        }
        *net += 1;
        self.cur.insert(ip);
        Ok(())
    }
}

/// The asker's own address: the connection's, or the one this machine's proxy names (once).
fn asker(peer: SocketAddr, h: &HeaderMap) -> Option<IpAddr> {
    let ip = if peer.ip().to_canonical().is_loopback() {
        let mut v = h.get_all("x-real-ip").iter();
        let (Some(one), None) = (v.next(), v.next()) else {
            return None;
        };
        one.to_str().ok()?.trim().parse::<IpAddr>().ok()?
    } else {
        peer.ip()
    };
    Some(ip.to_canonical())
}

/// The wallet asks: its header, and no other website's page behind it.
fn from_a_wallet(h: &HeaderMap) -> bool {
    h.get("x-krypton-reach").is_some_and(|v| v == "1")
        && !h.contains_key(axum::http::header::ORIGIN)
        && h.get("sec-fetch-site")
            .is_none_or(|v| v == "same-origin" || v == "none")
}

pub async fn reach(
    State(node): State<Arc<Node>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
) -> Response {
    if !ON.load(Ordering::Relaxed) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "this node does not check whether others can reach a node"})),
        )
            .into_response();
    }
    if !from_a_wallet(&h) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "only the wallet asks this"})),
        )
            .into_response();
    }
    let port = node.chain.params.p2p_port;
    let Some(ip) = asker(peer, &h) else {
        return Json(json!({"checked": false, "why": "unknown address"})).into_response();
    };
    let IpAddr::V4(v4) = ip else {
        return Json(json!({"checked": false, "why": "only public IPv4 addresses are checked", "port": port})).into_response();
    };
    if !krypton_p2p::routable(ip) {
        return Json(json!({"checked": false, "why": "only public IPv4 addresses are checked", "port": port})).into_response();
    }
    // The slot first: a busy moment does not spend the asker's minute.
    let Ok(_slot) = AT_ONCE.try_acquire() else {
        return Json(json!({"checked": false, "why": "busy; ask again in a minute", "port": port}))
            .into_response();
    };
    if let Err(why) = RECENT.lock().may_check(v4, Instant::now()) {
        return Json(json!({"checked": false, "why": why, "port": port})).into_response();
    }
    let magic = node.chain.params.magic;
    let ok = async {
        let s = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::TcpStream::connect((ip, port)),
        )
        .await
        .ok()?
        .ok()?;
        tokio::time::timeout(
            Duration::from_secs(5),
            krypton_p2p::session::initiate(s, magic),
        )
        .await
        .ok()?
        .ok()
    }
    .await
    .is_some();
    Json(json!({"checked": true, "reachable": ok, "port": port})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_check_a_minute_or_two_per_address_and_few_per_network() {
        let t = Instant::now();
        let mut r = Recent::new(t);
        let ip: Ipv4Addr = "203.0.113.50".parse().unwrap();
        assert!(r.may_check(ip, t).is_ok());
        assert!(r.may_check(ip, t + Duration::from_secs(30)).is_err());
        assert!(
            r.may_check(ip, t + Duration::from_secs(61)).is_err(),
            "still in the last minute"
        );
        assert!(r.may_check(ip, t + Duration::from_secs(122)).is_ok());
        // Eight a minute toward one /24, then the next minute.
        let t = t + Duration::from_secs(200);
        for i in 1..=8u8 {
            assert!(r.may_check(Ipv4Addr::new(198, 51, 100, i), t).is_ok());
        }
        assert!(r.may_check(Ipv4Addr::new(198, 51, 100, 9), t).is_err());
        assert!(
            r.may_check(Ipv4Addr::new(198, 51, 101, 9), t).is_ok(),
            "another /24"
        );
        assert!(
            r.may_check(Ipv4Addr::new(198, 51, 100, 9), t + EVERY)
                .is_ok()
        );
    }

    #[test]
    fn a_full_minute_refuses_new_addresses_at_constant_cost() {
        let t = Instant::now();
        let mut r = Recent::new(t);
        for i in 0..MAX_REMEMBERED as u32 {
            let o = (i / 8).to_be_bytes();
            assert!(
                r.may_check(Ipv4Addr::new(o[1], o[2], o[3], (i % 8) as u8 + 1), t)
                    .is_ok()
            );
        }
        assert!(r.may_check(Ipv4Addr::new(9, 9, 9, 9), t).is_err());
        assert!(r.may_check(Ipv4Addr::new(9, 9, 9, 9), t + EVERY).is_ok());
    }

    #[test]
    fn the_asker_is_the_connection_or_the_proxys_client() {
        let mut h = HeaderMap::new();
        let direct: SocketAddr = "198.51.100.7:5000".parse().unwrap();
        h.insert("x-real-ip", "203.0.113.9".parse().unwrap());
        // A header from a remote client is never believed.
        assert_eq!(asker(direct, &h), Some("198.51.100.7".parse().unwrap()));
        let proxied: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        assert_eq!(asker(proxied, &h), Some("203.0.113.9".parse().unwrap()));
        assert_eq!(asker(proxied, &HeaderMap::new()), None);
        // A proxy that adds its header after the client's: neither is believed.
        h.append("x-real-ip", "198.51.100.1".parse().unwrap());
        assert_eq!(asker(proxied, &h), None);
    }

    #[test]
    fn only_the_wallet_asks() {
        let mut h = HeaderMap::new();
        assert!(!from_a_wallet(&h), "an image tag or a plain fetch");
        h.insert("x-krypton-reach", "1".parse().unwrap());
        assert!(from_a_wallet(&h));
        let mut page = h.clone();
        page.insert("origin", "https://example.com".parse().unwrap());
        assert!(!from_a_wallet(&page), "another website's page");
        let mut cross = h.clone();
        cross.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!from_a_wallet(&cross));
    }
}
