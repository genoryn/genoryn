//! The Privacy Center and the Developer Center.
//!
//! The Privacy Center reads what the wallet already knows about its own connections (the
//! settings, the own node, the proxy) and asks nobody: the one outside request is the test
//! the owner presses, the same `/v1/info` the wallet asks its nodes anyway. The Developer
//! Center is a read-only window onto the API of the node on this computer: GET calls on a
//! fixed list of paths, never forwarded anywhere else, never with the wallet's token.

use crate::{App, PUBLIC_NODE, S, blocking, check, err, node, proxy};
use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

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
fn on_this_computer(url: &str) -> bool {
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
    Json(json!({
        "network": app.network.as_str(),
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

/// `POST /api/privacy/test`: one `/v1/info` from a node this wallet reads anyway, through
/// the proxy when one is in use, and whether the proxy's port answers. Changes nothing.
pub async fn privacy_test(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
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
            .filter(|p| !p.trim().is_empty())
            .map(|p| proxy_answers(p.trim()));
        // Built here, so it takes the proxy from the environment as every client does.
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!("GenorynKryptonWallet/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let t = Instant::now();
        let r = client
            .get(format!("{}/v1/info", target.trim_end_matches('/')))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json::<Value>());
        let ms = t.elapsed().as_millis() as u64;
        Ok(match r {
            Ok(v) => json!({
                "ok": v["network"].as_str() == Some(a.network.as_str()),
                "ms": ms,
                "host": host_of(&target),
                "local": local,
                "through_proxy": proxy::active() && !local,
                "proxy_port_open": port_open,
                "height": v["height"].as_u64(),
                "network": v["network"].as_str(),
            }),
            Err(_) => json!({
                "ok": false,
                "ms": ms,
                "host": host_of(&target),
                "local": local,
                "through_proxy": proxy::active() && !local,
                "proxy_port_open": port_open,
            }),
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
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
