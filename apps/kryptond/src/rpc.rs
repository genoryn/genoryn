//! Public node API: REST (`/v1/...`), JSON-RPC 2.0 (`POST /rpc`), WebSocket (`/v1/ws`).
//! Every endpoint is read-only except transaction submission, address publishing
//! and mining work submission, all of which are fully validated.

use crate::node::{Job, Node, USER_AGENT};
use axum::body::Bytes;
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use krypton_core::address::Address;
use krypton_core::emission::{self, subsidy};
use krypton_core::types::{Block, Transaction};
use krypton_core::{Hash32, reward};
use krypton_crypto::field::digest_to_bytes;
use krypton_store::Outcome;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

type S = State<Arc<Node>>;

struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}
fn bad(m: impl ToString) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, m.to_string())
}
fn nf(m: impl ToString) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, m.to_string())
}
/// An internal failure: the details go to the node's log, never to the client (they can
/// name files, servers or storage state).
fn ise(e: impl std::fmt::Display) -> ApiError {
    tracing::warn!("internal error: {e}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal error; try again later".into(),
    )
}
type R<T> = std::result::Result<T, ApiError>;

fn binary(v: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream")], v).into_response()
}

/// Browsers send simple POSTs (plain text, forms) to any site without asking it first, and
/// such a request always carries the sending page's `Origin`. Writes are taken from
/// programs (which send no `Origin`), from genoryn.io's own pages and from pages served by
/// this computer; another website cannot make its visitors submit anything here.
async fn same_site_posts(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if req.method() == axum::http::Method::POST
        && let Some(o) = req.headers().get(header::ORIGIN)
        && !origin_ok(o.as_bytes())
        && !extension_request(&req, o.as_bytes())
    {
        return ApiError(
            StatusCode::FORBIDDEN,
            "requests from other websites are refused".into(),
        )
        .into_response();
    }
    next.run(req).await
}

/// A request that reaches the API directly on this computer (not through the site's proxy,
/// which names the client in `X-Real-IP`) comes from this computer's own software. Pages of
/// other websites in this computer's browser may not read it (the mempool, the event
/// stream), and a name that only points here (DNS rebinding) does not count as this
/// computer: such requests carry a foreign `Origin` or `Host` and are refused.
async fn local_only_for_local(
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let direct = peer.ip().to_canonical().is_loopback() && !req.headers().contains_key("x-real-ip");
    if direct {
        let host_ok = req
            .headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .is_none_or(loopback_host);
        let origin_ok = req
            .headers()
            .get(header::ORIGIN)
            .is_none_or(|o| loopback_origin(o.as_bytes()) || extension_request(&req, o.as_bytes()));
        if !host_ok || !origin_ok {
            return ApiError(
                StatusCode::FORBIDDEN,
                "this node answers only programs and pages of this computer".into(),
            )
            .into_response();
        }
    }
    next.run(req).await
}

/// Host names given with `--api-host`.
pub static API_HOSTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// `127.0.0.1`, `localhost`, `[::1]` or a name given with `--api-host`, with or without a
/// port.
fn loopback_host(h: &str) -> bool {
    let host = match h.rsplit_once(':') {
        Some((x, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => x,
        _ => h,
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
        || API_HOSTS
            .get()
            .is_some_and(|l| l.iter().any(|x| x.eq_ignore_ascii_case(host)))
}

fn loopback_origin(o: &[u8]) -> bool {
    std::str::from_utf8(o)
        .ok()
        .and_then(|o| o.strip_prefix("http://"))
        .is_some_and(loopback_host)
}

/// The extension id of a `chrome-extension://` origin: exactly 32 letters `a` to `p`, nothing
/// after. Chromium-based browsers send it as the `Origin` of their extensions' requests (the
/// Genoryn Krypton extension's wallet engine, 1.0.69); no website can.
pub(crate) fn extension_id(o: &[u8]) -> Option<&str> {
    o.strip_prefix(b"chrome-extension://")
        .filter(|id| id.len() == 32 && id.iter().all(|b| (b'a'..=b'p').contains(b)))
        .and_then(|id| std::str::from_utf8(id).ok())
}

/// Which browser extensions may use the API (`--api-extension`, `KRYPTON_API_EXTENSIONS`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Extensions {
    /// None named: any extension (the store's build works with a node on this computer).
    Any,
    /// Only these extension ids.
    Only(Vec<String>),
    /// `none`: no extension at all.
    Refused,
}

impl Extensions {
    pub fn parse(given: &[String]) -> Result<Self, String> {
        let ids: Vec<String> = given
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            return Ok(Extensions::Any);
        }
        if ids.iter().any(|s| s == "none") {
            return if ids.len() == 1 {
                Ok(Extensions::Refused)
            } else {
                Err("--api-extension: `none` cannot be given with extension ids".into())
            };
        }
        for id in &ids {
            if extension_id(format!("chrome-extension://{id}").as_bytes()).is_none() {
                return Err(format!(
                    "--api-extension: `{id}` is not an extension id (32 letters a to p)"
                ));
            }
        }
        Ok(Extensions::Only(ids))
    }

    fn admits(&self, origin: &[u8]) -> bool {
        match (self, extension_id(origin)) {
            (_, None) | (Extensions::Refused, _) => false,
            (Extensions::Any, Some(_)) => true,
            (Extensions::Only(l), Some(id)) => l.iter().any(|x| x == id),
        }
    }
}

/// The operator's choice (`--api-extension`); any extension when not set.
pub static API_EXTENSIONS: std::sync::OnceLock<Extensions> = std::sync::OnceLock::new();

/// What a browser extension's wallet posts: a transaction, its short address, the swap
/// board's writes, a swap handed to the watcher. Nothing that steers or reveals the node
/// itself, and nothing the extension does not send.
const EXTENSION_POSTS: [&str; 11] = [
    "/v1/tx",
    "/v1/address",
    "/v1/swap/offers",
    "/v1/swap/offers/cancel",
    "/v1/swap/offers/ping",
    "/v1/swap/progress",
    "/v1/swap/inbox",
    "/v1/swap/trade",
    "/v1/swap/promise",
    "/v1/swap/promise/release",
    "/v1/swap/watch",
];

/// What a browser extension's wallet reads: the public data every public node serves (a
/// trailing `*` is one path segment). Not the node's own state (`/v1/node/self`, reach).
const EXTENSION_READS: [&str; 23] = [
    "/v1/info",
    "/v1/supply",
    "/v1/header/*",
    "/v1/rawblock/*",
    "/v1/blocks",
    "/v1/compact",
    "/v1/frontier/*",
    "/v1/subtree/*",
    "/v1/mmrproof",
    "/v1/flyclient",
    "/v1/nullifier/*",
    "/v1/tx/*",
    "/v1/mempool",
    "/v1/fee",
    "/v1/rawtx/*",
    "/v1/peers",
    "/v1/address/*",
    "/v1/stats",
    "/v1/swap/offers",
    "/v1/swap/inbox/*",
    "/v1/swap/market",
    "/v1/swap/history",
    "/v1/swap/history/summary",
];

fn listed(path: &str, list: &[&str]) -> bool {
    list.iter().any(|p| match p.strip_suffix('*') {
        Some(pre) => path
            .strip_prefix(pre)
            .is_some_and(|s| !s.is_empty() && !s.contains('/')),
        None => path == *p,
    })
}

/// A POST to one of [`EXTENSION_POSTS`] or a GET of one of [`EXTENSION_READS`] from a
/// browser extension the operator admits ([`API_EXTENSIONS`]). Everything else stays as it
/// is for an extension's `Origin` (refused like a foreign site's). Through the site's proxy
/// these requests count against their client's budget like any other; directly on this
/// computer, where this computer's own software is not limited, they draw on a budget of
/// their own, per extension (`guard::limit`).
fn extension_request(req: &axum::extract::Request, origin: &[u8]) -> bool {
    extension_request_with(
        req,
        origin,
        API_EXTENSIONS.get().unwrap_or(&Extensions::Any),
    )
}

fn extension_request_with(
    req: &axum::extract::Request,
    origin: &[u8],
    admitted: &Extensions,
) -> bool {
    let path = req.uri().path();
    admitted.admits(origin)
        && match *req.method() {
            axum::http::Method::POST => listed(path, &EXTENSION_POSTS),
            axum::http::Method::GET => listed(path, &EXTENSION_READS),
            _ => false,
        }
}

fn origin_ok(o: &[u8]) -> bool {
    let Ok(o) = std::str::from_utf8(o) else {
        return false;
    };
    if matches!(o, "https://genoryn.io" | "https://www.genoryn.io") {
        return true;
    }
    let Some(rest) = o.strip_prefix("http://") else {
        return false;
    };
    let host = match rest.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => rest,
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// `GET /v1/node/self` (1.0.65), for this computer's own software only (the wallet): how many
/// nodes this node knows, whether it listens, and what the router did with its port. Not in
/// the public map: how a node sits behind its router is nobody else's business.
async fn node_self(
    State(node): State<Arc<Node>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    h: axum::http::HeaderMap,
) -> Response {
    if !peer.ip().to_canonical().is_loopback() || h.contains_key("x-real-ip") {
        return ApiError(StatusCode::NOT_FOUND, "not found".into()).into_response();
    }
    Json(json!({
        "known": node.net.known(),
        "listening": node.net.listening(),
        "portmap": crate::portmap::status(),
    }))
    .into_response()
}

fn parse_hash(s: &str) -> R<Hash32> {
    hex::decode(s)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| bad("expected 64 hex characters"))
}

/// Who may send what from a browser (see [`same_site_posts`], [`local_only_for_local`]).
/// Outside the per-client guard, which counts every request that passes.
fn with_origin_policy(api: Router) -> Router {
    api.layer(axum::middleware::from_fn(same_site_posts))
        .layer(axum::middleware::from_fn(local_only_for_local))
}

pub fn router(node: Arc<Node>) -> Router {
    let api = Router::new()
        .route("/v1/info", get(info))
        .route("/v1/supply", get(supply))
        .route("/v1/assets", get(assets_list))
        .route("/v1/asset/{id}", get(asset_one))
        .route("/v1/header/{height}", get(header_at))
        .route("/v1/block/{id}", get(block_json))
        .route("/v1/rawblock/{height}", get(raw_block))
        .route("/v1/blocks", get(blocks_list))
        .route("/v1/compact", get(compact))
        .route("/v1/frontier/{height}", get(frontier))
        .route("/v1/witness/{pos}", get(witness))
        .route("/v1/subtree/{chunk}", get(subtree))
        .route("/v1/mmrproof", get(mmr_proof))
        .route("/v1/flyclient", get(flyclient))
        .route("/v1/nullifier/{nf}", get(nullifier))
        .route("/v1/tx/{txid}", get(tx_lookup))
        .route("/v1/tx", post(submit_tx))
        .route("/v1/mempool", get(mempool))
        .route("/v1/fee", get(fee_estimate))
        .route("/v1/rawtx/{txid}", get(raw_pending_tx))
        .route("/v1/peers", get(peers))
        .route("/v1/netmap", get(crate::netmap::netmap))
        .route("/v1/reach", get(crate::reach::reach))
        .route("/v1/node/self", get(node_self))
        .route("/v1/address", post(publish_address))
        .route("/v1/address/{short}", get(resolve_address))
        .route("/v1/validate/{address}", get(validate_address))
        .route("/v1/mining/template", post(mining_template))
        .route("/v1/mining/submit", post(mining_submit))
        .route("/v1/miner/{id}", get(miner_account))
        .route("/v1/shares", get(shares_pool))
        .route("/v1/stats", get(stats))
        .route("/v1/address-info/{addr}", get(address_info))
        .route("/v1/verify-payment", post(verify_payment))
        .route("/v1/ws", get(ws))
        .route(
            "/v1/swap/offers",
            get(crate::swapboard::offers).post(crate::swapboard::post_offer),
        )
        .route(
            "/v1/swap/offers/cancel",
            post(crate::swapboard::cancel_offer),
        )
        .route("/v1/swap/offer/{code}", get(crate::swapboard::offer))
        .route("/v1/swap/progress", post(crate::swapboard::post_progress))
        .route("/v1/swap/watch", post(crate::watcher::post_watch))
        .route("/v1/swap/offers/ping", post(crate::swapboard::ping))
        .route("/v1/swap/inbox", post(crate::swapboard::post_message))
        .route("/v1/swap/inbox/{id}", get(crate::swapboard::inbox))
        .route("/v1/swap/trade", post(crate::swapboard::post_trade))
        .route("/v1/swap/market", get(crate::swapboard::market))
        .route("/v1/swap/price-inputs", get(crate::swapboard::price_inputs))
        .route("/v1/swap/history", get(crate::swapboard::history))
        .route(
            "/v1/swap/history/summary",
            get(crate::swapboard::history_summary),
        )
        .route("/v1/swap/promise", post(crate::swapboard::post_promise))
        .route(
            "/v1/swap/promise/release",
            post(crate::swapboard::release_promise),
        )
        .route(
            "/v1/swap/coins",
            get(crate::swapboard::coin_offers).post(crate::swapboard::post_coin_offer),
        )
        .route(
            "/v1/swap/coin-trade",
            post(crate::swapboard::post_coin_trade),
        )
        .route("/rpc", post(json_rpc))
        .with_state(node.clone())
        .layer(tower_http::limit::RequestBodyLimitLayer::new(1024 * 1024))
        .layer(tower_http::timeout::TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(30),
        ))
        .layer(axum::middleware::from_fn_with_state(
            node.guard.clone(),
            crate::guard::limit,
        ));
    with_origin_policy(api)
        // Other sites may read public data, but never drive writes from a visitor's browser.
        .layer(
            tower_http::cors::CorsLayer::new()
                .allow_origin(tower_http::cors::Any)
                .allow_methods([axum::http::Method::GET]),
        )
}

/// Network hashrate over the last 60 blocks, estimated from the shares they credit
/// (about SHARE_RATIO samples per block, far less noisy than block times). Cached per tip.
fn hashrate(node: &Node) -> f64 {
    let tip = node.chain.tip();
    if let Some((h, v)) = *node.hashrate_cache.lock()
        && h == tip.hash
    {
        return v;
    }
    // One computation per block: concurrent requests wait for it instead of each reading
    // 60 blocks, and the reading happens off the async runtime.
    let _one = node.hashrate_calc.lock();
    if let Some((h, v)) = *node.hashrate_cache.lock()
        && h == tip.hash
    {
        return v;
    }
    let v = tokio::task::block_in_place(|| estimate_hashrate(node, tip.height()));
    *node.hashrate_cache.lock() = Some((tip.hash, v));
    v
}

/// Every credited share, the block's own header included, stands for `share_difficulty`
/// hashes on average.
fn estimate_hashrate(node: &Node, tip: u64) -> f64 {
    if tip < 2 {
        return 0.0;
    }
    let from = tip.saturating_sub(60).max(1);
    let (Ok(Some(a)), Ok(Some(b))) = (node.chain.header_at(from), node.chain.header_at(tip)) else {
        return 0.0;
    };
    let mut work = 0f64;
    for h in from + 1..=tip {
        if let Ok(Some(x)) = node.chain.block_at(h) {
            let share_work = reward::share_difficulty(x.header.difficulty) as f64;
            work += share_work * (x.shares.len() + 1) as f64;
        }
    }
    let dt = b.timestamp.saturating_sub(a.timestamp).max(1);
    work / dt as f64
}

fn info_value(node: &Node) -> Value {
    let tip = node.chain.tip();
    let p = &node.chain.params;
    json!({
        "network": p.network.as_str(),
        "name": p.name,
        "chain_id": p.chain_id,
        "version": USER_AGENT,
        "height": tip.height(),
        "tip": hex::encode(tip.hash),
        "genesis": hex::encode(node.chain.genesis.hash()),
        "difficulty": tip.header.difficulty.to_string(),
        "cumulative_work": tip.work.to_string(),
        "timestamp": tip.header.timestamp,
        "supply": node.chain.supply(),
        "max_supply": emission::MAX_SUPPLY,
        "next_subsidy": subsidy(tip.height() + 1),
        "note_count": tip.frontier.size,
        "note_root": hex::encode(tip.header.note_root),
        "peers": node.net.ready_peers().len(),
        "best_peer_height": node.best_peer_height(),
        "mempool": node.mempool.lock().txs.len(),
        "hashrate": hashrate(node),
        "reward_pool": node.chain.pool().unwrap_or(0),
        "stats": node.stats_summary.lock().clone(),
        "shares_pending": node.shares.lock().shares.len(),
        "share_ratio": krypton_core::params::SHARE_RATIO as u64,
        "share_difficulty": reward::share_difficulty(tip.header.difficulty).to_string(),
        "payout_interval": p.payout_interval,
        "coinbase_maturity": p.coinbase_maturity,
        "assets_height": (p.assets_height != u64::MAX).then_some(p.assets_height),
        "uptime": node.started.elapsed().as_secs(),
        "launch_anchor": p.launch_anchor.map(|a| json!({"bitcoin_height": a.bitcoin_height, "bitcoin_hash": a.bitcoin_hash})),
        "crypto": {
            "spend_proofs": "zk-STARK (Winterfell, Rescue-Prime, SHA3 commitments)",
            "note_encryption": "X25519 + ML-KEM-1024 (FIPS 203), XChaCha20-Poly1305",
            "p2p": "X25519 + ML-KEM-768, ChaCha20-Poly1305",
            "pow": "KryptoHash v1",
        }
    })
}

async fn info(State(n): S) -> Json<Value> {
    Json(info_value(&n))
}

async fn supply(State(n): S) -> Json<Value> {
    let h = n.chain.tip().height();
    Json(json!({
        "height": h,
        "issued": n.chain.supply(),
        "issued_gnr": emission::format_amount(n.chain.supply()),
        "max_supply": emission::MAX_SUPPLY,
        "subsidy": subsidy(h + 1),
        "halving_interval": emission::HALVING_INTERVAL,
        "next_halving_height": (h / emission::HALVING_INTERVAL + 1) * emission::HALVING_INTERVAL + 1,
    }))
}

/// A Krypton coin as the explorer and wallets show it: its manifest, supply and the
/// risk labels generated from the manifest (verification is a separate, signed list).
fn asset_json(id: &krypton_core::asset::AssetId, s: &krypton_core::asset::AssetState) -> Value {
    let m = &s.manifest;
    json!({
        "id": id,
        "name": m.name,
        "ticker": m.ticker,
        "decimals": m.decimals,
        "supply": m.supply,
        "cap": m.cap,
        "burn": m.burn,
        "pause": m.pause,
        "backing": m.backing,
        "origin": m.origin,
        "reserves": m.reserves,
        "website": m.website,
        "terms": m.terms,
        "logo": m.logo.map(hex::encode),
        "issuer": hex::encode(krypton_core::asset::issuer_fingerprint(&m.issuer)),
        "issued": s.issued,
        "burned": s.burned,
        "outstanding": s.outstanding(),
        "paused": s.paused,
        "height": s.height,
        "risks": m.risk_labels(false),
    })
}

async fn assets_list(State(n): S) -> R<Json<Value>> {
    let list = n.chain.assets().map_err(ise)?;
    let tip = n.chain.tip().height();
    let active_from = n.chain.params.assets_height;
    Ok(Json(json!({
        "active": tip + 1 >= active_from,
        "assets_height": (active_from != u64::MAX).then_some(active_from),
        "deploy_fee": krypton_core::asset::DEPLOY_FEE,
        "assets": list.iter().map(|(id, s)| asset_json(id, s)).collect::<Vec<_>>(),
    })))
}

/// One coin by id (hex) or ticker, with its canonical manifest.
async fn asset_one(State(n): S, Path(x): Path<String>) -> R<Json<Value>> {
    let id = match krypton_core::asset::AssetId::from_hex(&x) {
        Some(id) => id,
        None => n
            .chain
            .asset_by_ticker(&x)
            .map_err(ise)?
            .ok_or_else(|| nf("no such coin"))?,
    };
    let s = n
        .chain
        .asset(&id)
        .map_err(ise)?
        .ok_or_else(|| nf("no such coin"))?;
    let mut v = asset_json(&id, &s);
    v["manifest"] = json!(s.manifest.canonical());
    v["issuer_key"] = json!(hex::encode(&s.manifest.issuer));
    Ok(Json(v))
}

async fn header_at(State(n): S, Path(h): Path<u64>) -> R<Json<Value>> {
    let hd = n
        .chain
        .header_at(h)
        .map_err(ise)?
        .ok_or_else(|| nf("no such height"))?;
    let mut v = serde_json::to_value(&hd).map_err(ise)?;
    v["hash"] = json!(hex::encode(hd.hash()));
    Ok(Json(v))
}

fn fees(b: &Block) -> u64 {
    b.txs.iter().map(|t| t.total_fee()).sum()
}

/// The public part of a coin operation (hidden transfers show no coin).
fn coin_action(a: &krypton_core::asset::AssetPart, mint: u64) -> Value {
    let manifest = a
        .manifest
        .as_deref()
        .and_then(|m| krypton_core::asset::Manifest::parse(m).ok());
    json!({
        "op": a.op.as_str(),
        "coin": a.coin.or_else(|| manifest.as_ref().map(|m| m.id())),
        "burn": a.burn,
        "issue": mint,
        "ticker": manifest.as_ref().map(|m| m.ticker.clone()),
    })
}

fn block_summary(b: &Block, payouts: &[reward::Payout], confirmations: u64) -> Value {
    let txs: Vec<Value> = b
        .txs
        .iter()
        .map(|t| {
            json!({
                "txid": hex::encode(t.txid()),
                "kind": t.kind,
                "fee": t.total_fee(),
                "size": t.size(),
                "nullifiers": t.all_nullifiers().iter().map(hex::encode).collect::<Vec<_>>(),
                "commitments": t.all_outputs().iter().map(|o| hex::encode(o.cm)).collect::<Vec<_>>(),
                "proof_bytes": t.proof.len(),
                "coin": t.asset.as_ref().map(|a| coin_action(a, t.mint)),
            })
        })
        .collect();
    json!({
        "hash": hex::encode(b.hash()),
        "header": b.header,
        "size": b.to_bytes().len(),
        "confirmations": confirmations,
        "subsidy": subsidy(b.header.height),
        "fees": fees(b),
        "miner": hex::encode(b.header.miner),
        "shares": b.shares.iter().map(|s| json!({"hash": hex::encode(s.hash()), "height": s.height, "miner": hex::encode(s.miner)})).collect::<Vec<_>>(),
        "payouts": payouts,
        "txs": txs,
    })
}

async fn block_json(State(n): S, Path(id): Path<String>) -> R<Json<Value>> {
    let b = if id.len() == 64 {
        n.chain.block(&parse_hash(&id)?).map_err(ise)?
    } else {
        n.chain.block_at(id.parse().map_err(bad)?).map_err(ise)?
    }
    .ok_or_else(|| nf("block not found"))?;
    let tip = n.chain.tip().height();
    let main = n.chain.is_main(&b.hash()).map_err(ise)?;
    let conf = if main {
        (tip + 1).saturating_sub(b.header.height)
    } else {
        0
    };
    let payouts = if main {
        n.chain.payouts_at(b.header.height).map_err(ise)?
    } else {
        vec![]
    };
    Ok(Json(block_summary(&b, &payouts, conf)))
}

async fn raw_block(State(n): S, Path(h): Path<u64>) -> R<Response> {
    let b = n
        .chain
        .block_at(h)
        .map_err(ise)?
        .ok_or_else(|| nf("no such height"))?;
    Ok(binary(b.to_bytes()))
}

#[derive(Deserialize)]
struct Range {
    from: Option<u64>,
    count: Option<u32>,
}

async fn blocks_list(State(n): S, Query(q): Query<Range>) -> R<Json<Value>> {
    let tip = n.chain.tip().height();
    let count = q.count.unwrap_or(20).min(100) as u64;
    let from = q.from.unwrap_or(tip);
    let chain = n.chain.clone();
    let v = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<Value>> {
        let mut v = Vec::new();
        let mut h = from.min(tip) as i64;
        while h >= 0 && (v.len() as u64) < count {
            if let Some((b, size)) = chain.block_and_size_at(h as u64)? {
                v.push(json!({
                    "height": b.header.height,
                    "hash": hex::encode(b.hash()),
                    "timestamp": b.header.timestamp,
                    "difficulty": b.header.difficulty.to_string(),
                    "txs": b.txs.len(),
                    "shares": b.shares.len(),
                    "size": size,
                    "subsidy": subsidy(b.header.height),
                    "fees": fees(&b),
                    "miner": hex::encode(b.header.miner),
                }));
            }
            h -= 1;
        }
        Ok(v)
    })
    .await
    .map_err(ise)?
    .map_err(ise)?;
    Ok(Json(json!(v)))
}

async fn compact(State(n): S, Query(q): Query<Range>) -> R<Response> {
    let from = q.from.ok_or_else(|| bad("from required"))?;
    let count = q.count.unwrap_or(50).min(200) as u64;
    let chain = n.chain.clone();
    let list = tokio::task::spawn_blocking(
        move || -> anyhow::Result<Vec<krypton_light::CompactBlock>> {
            // Bounded response: wallets continue from the last block they received.
            const MAX_BYTES: usize = 16 * 1024 * 1024;
            let mut v = Vec::new();
            let mut bytes = 0usize;
            for h in from..from.saturating_add(count) {
                if bytes >= MAX_BYTES {
                    break;
                }
                match chain.compact_block(h)? {
                    Some(b) => {
                        bytes += b.outputs.len() * (36 + krypton_core::types::NOTE_CIPHERTEXT_LEN)
                            + b.nullifiers.len() * 32
                            + 512;
                        v.push(b);
                    }
                    None => break,
                }
            }
            Ok(v)
        },
    )
    .await
    .map_err(ise)?
    .map_err(ise)?;
    Ok(binary(krypton_light::encode_compact_list(&list)))
}

async fn frontier(State(n): S, Path(h): Path<u64>) -> R<Response> {
    let f = n
        .chain
        .frontier_at(h)
        .map_err(ise)?
        .ok_or_else(|| nf("frontiers are kept every 64 blocks and at the tip"))?;
    Ok(binary(f.to_bytes()))
}

async fn witness(State(n): S, Path(pos): Path<u64>) -> R<Json<Value>> {
    let (path, root) = n.chain.auth_path(pos).map_err(bad)?;
    Ok(Json(json!({
        "path": path.iter().map(|d| hex::encode(digest_to_bytes(d))).collect::<Vec<_>>(),
        "root": hex::encode(digest_to_bytes(&root)),
    })))
}

async fn subtree(State(n): S, Path(chunk): Path<u64>) -> R<Json<Value>> {
    const L: u8 = 12;
    let size = n.chain.tip().frontier.size;
    // Compare chunk counts, not shifted indices: `chunk << L` wraps for huge chunks.
    if chunk >= size.div_ceil(1 << L) {
        return Err(nf("chunk beyond the tree"));
    }
    let chain = n.chain.clone();
    let (leaves, upper, root) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let leaves = chain.leaves(chunk << L, 1 << L)?;
        let mut upper = Vec::new();
        for level in L..krypton_zk::layout::DEPTH as u8 {
            let idx = (chunk >> (level - L)) ^ 1;
            upper.push(hex::encode(digest_to_bytes(&chain.tree_node(level, idx)?)));
        }
        Ok((leaves, upper, chain.note_root_digest()))
    })
    .await
    .map_err(ise)?
    .map_err(ise)?;
    Ok(Json(json!({
        "leaves": leaves.iter().map(hex::encode).collect::<Vec<_>>(),
        "upper": upper,
        "root": hex::encode(digest_to_bytes(&root)),
    })))
}

#[derive(Deserialize)]
struct MmrQ {
    leaf: u64,
    at: Option<u64>,
}

async fn mmr_proof(State(n): S, Query(q): Query<MmrQ>) -> R<Json<Value>> {
    let tip = n.chain.tip().height();
    let at = q.at.unwrap_or(tip);
    if at > tip {
        return Err(nf("leaf not committed at that height"));
    }
    let chain = n.chain.clone();
    let p = tokio::task::spawn_blocking(move || chain.mmr_proof(q.leaf, at))
        .await
        .map_err(ise)?
        .map_err(ise)?
        .ok_or_else(|| nf("leaf not committed at that height"))?;
    Ok(Json(serde_json::to_value(p).map_err(ise)?))
}

#[derive(Deserialize)]
struct FlyQ {
    heights: Option<String>,
}

async fn flyclient(State(n): S, Query(q): Query<FlyQ>) -> R<Json<Value>> {
    let tip = n.chain.tip();
    let heights: Vec<u64> = q
        .heights
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().map_err(bad))
        .collect::<R<_>>()?;
    if heights.len() > 200 {
        return Err(bad("at most 200 samples"));
    }
    let chain = n.chain.clone();
    let fp = tokio::task::spawn_blocking(move || -> R<krypton_light::FlyProof> {
        let mut samples = Vec::new();
        for h in heights {
            if h >= tip.height() {
                continue;
            }
            let header = chain
                .header_at(h)
                .map_err(ise)?
                .ok_or_else(|| nf("height"))?;
            let proof = chain
                .mmr_proof(h, tip.height())
                .map_err(ise)?
                .ok_or_else(|| nf("proof"))?;
            samples.push(krypton_light::FlySample { header, proof });
        }
        let mut recent = Vec::new();
        let start = tip
            .height()
            .saturating_sub(krypton_core::difficulty::WINDOW as u64 + 10);
        for h in start..tip.height() {
            recent.push(
                chain
                    .header_at(h)
                    .map_err(ise)?
                    .ok_or_else(|| nf("height"))?,
            );
        }
        Ok(krypton_light::FlyProof {
            tip: tip.header.clone(),
            recent,
            samples,
        })
    })
    .await
    .map_err(ise)??;
    Ok(Json(serde_json::to_value(fp).map_err(ise)?))
}

async fn nullifier(State(n): S, Path(x): Path<String>) -> R<Json<Value>> {
    let h = parse_hash(&x)?;
    Ok(Json(
        json!({ "spent_height": n.chain.nullifier_height(&h).map_err(ise)? }),
    ))
}

async fn tx_lookup(State(n): S, Path(x): Path<String>) -> R<Json<Value>> {
    let id = parse_hash(&x)?;
    if let Some(e) = n.mempool.lock().txs.get(&id) {
        return Ok(Json(
            json!({"txid": x, "status": "pending", "fee": e.tx.total_fee(), "size": e.size}),
        ));
    }
    let h = n
        .chain
        .tx_height(&id)
        .map_err(ise)?
        .ok_or_else(|| nf("transaction not found"))?;
    let tip = n.chain.tip().height();
    Ok(Json(
        json!({"txid": x, "status": "confirmed", "height": h, "confirmations": (tip + 1).saturating_sub(h)}),
    ))
}

async fn submit_tx(State(n): S, body: Bytes) -> R<Json<Value>> {
    let tx = Transaction::from_bytes(&body).map_err(bad)?;
    let busy = || {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "busy verifying transactions; retry in a moment".into(),
        )
    };
    let _verifying = tokio::time::timeout(Duration::from_secs(10), n.tx_verify.acquire())
        .await
        .map_err(|_| busy())?
        .map_err(|_| busy())?;
    let id = n.accept_tx(tx).await.map_err(bad)?;
    n.relay_local(id);
    Ok(Json(json!({ "txid": hex::encode(id) })))
}

/// A pending (mempool) transaction in its binary encoding, so wallets can see incoming
/// payments and check payment proofs before the next block. Confirmed transactions are
/// part of their block (`/v1/rawblock`).
async fn raw_pending_tx(State(n): S, Path(x): Path<String>) -> R<Response> {
    let id = parse_hash(&x)?;
    let bytes = n
        .mempool
        .lock()
        .txs
        .get(&id)
        .map(|e| e.tx.to_bytes())
        .ok_or_else(|| nf("not in the mempool"))?;
    Ok(binary(bytes))
}

/// Fee suggestions per KB (a transfer is about 100 KB): mined within about 1, 3 and 12
/// blocks given the current backlog. Fees are a market; these are only estimates.
async fn fee_estimate(State(n): S) -> Json<Value> {
    use krypton_core::params::{FEE_ESTIMATE_KB, MAX_BLOCK_BYTES, MIN_FEE_PER_KB};
    let room = MAX_BLOCK_BYTES - 512 * 1024;
    let mp = n.mempool.lock();
    let (fast, normal, economy) = (
        mp.fee_per_kb_within(1, room),
        mp.fee_per_kb_within(3, room),
        mp.fee_per_kb_within(12, room),
    );
    Json(json!({
        "min_per_kb": MIN_FEE_PER_KB,
        "economy_per_kb": economy,
        "normal_per_kb": normal,
        "fast_per_kb": fast,
        "transfer_kb": FEE_ESTIMATE_KB,
        "mempool_bytes": mp.bytes(),
        "mempool_txs": mp.txs.len(),
    }))
}

async fn mempool(State(n): S) -> Json<Value> {
    let mp = n.mempool.lock();
    let txs: Vec<Value> = mp
        .txs
        .iter()
        .take(500)
        .map(|(id, e)| json!({"txid": hex::encode(id), "fee": e.tx.total_fee(), "size": e.size, "added": e.added}))
        .collect();
    Json(json!({"count": mp.txs.len(), "bytes": mp.bytes(), "txs": txs}))
}

async fn peers(State(n): S) -> Json<Value> {
    let v: Vec<Value> = n
        .net
        .peers()
        .iter()
        .filter_map(|p| {
            let h = p.hello.as_ref()?;
            // To the hour (1.0.63): exact seconds would let anyone who reads several nodes
            // match the two ends of a connection.
            Some(json!({"inbound": p.inbound, "height": h.height, "agent": h.user_agent, "since": p.since - p.since % 3600}))
        })
        .collect();
    Json(json!(v))
}

async fn publish_address(
    State(n): S,
    client: Option<axum::extract::Extension<crate::guard::ClientKey>>,
    body: String,
) -> R<Json<Value>> {
    let a = Address::decode(&body).map_err(bad)?;
    if a.network != n.chain.params.network {
        return Err(bad("address is for another network"));
    }
    let id = a.short_id();
    let chain = n.chain.clone();
    let known = tokio::task::spawn_blocking(move || chain.get_address(&id))
        .await
        .map_err(ise)?
        .map_err(ise)?
        .is_some();
    if !known {
        // Entries are content-addressed and permanent: bound how fast anyone can add them,
        // each client by the day, and everyone together by the minute and by the day.
        {
            let now = Instant::now();
            if let Some(c) = client {
                let mut each = n.address_each.lock();
                let day = Duration::from_secs(86_400);
                if each.len() >= 100_000 {
                    each.retain(|_, v| v.last().is_some_and(|t| now.duration_since(*t) < day));
                }
                let v = each.entry(c.quota).or_default();
                v.retain(|t| now.duration_since(*t) < day);
                if v.len() >= ADDRESSES_A_DAY_EACH {
                    return Err(ApiError(
                        StatusCode::TOO_MANY_REQUESTS,
                        "too many new addresses from your address today; try again tomorrow".into(),
                    ));
                }
                v.push(now);
            }
            let mut b = n.address_budget.lock();
            b.retain(|t| now.duration_since(*t) < Duration::from_secs(86_400));
            let minute = b
                .iter()
                .rev()
                .take_while(|t| now.duration_since(**t) < Duration::from_secs(60))
                .count();
            if minute >= 600 || b.len() >= ADDRESSES_A_DAY {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "address directory is busy; try again later".into(),
                ));
            }
            b.push(now);
        }
        let chain = n.chain.clone();
        let enc = a.encode();
        tokio::task::spawn_blocking(move || chain.put_address(&id, enc.as_bytes()))
            .await
            .map_err(ise)?
            .map_err(ise)?;
    }
    Ok(Json(json!({"short": a.short()})))
}

/// New directory entries one client may add in a day (a wallet publishes one, a rig none).
const ADDRESSES_A_DAY_EACH: usize = 20;
/// New directory entries everyone together may add in a day (about 50 MB).
const ADDRESSES_A_DAY: usize = 20_000;
/// New templates one client may have built in a minute (a payout address costs about six).
const TEMPLATES_A_MINUTE_EACH: usize = 60;

async fn resolve_address(State(n): S, Path(short): Path<String>) -> R<Json<Value>> {
    let (_, id) = Address::parse_short(&short).map_err(bad)?;
    let full = n
        .chain
        .get_address(&id)
        .map_err(ise)?
        .ok_or_else(|| nf("unknown short address"))?;
    let s = String::from_utf8(full).map_err(ise)?;
    // Content-addressed: verify before returning.
    let a = Address::decode(&s).map_err(ise)?;
    if a.short_id() != id {
        return Err(ise("directory entry mismatch"));
    }
    Ok(Json(json!({"address": s})))
}

async fn validate_address(State(n): S, Path(a): Path<String>) -> Json<Value> {
    match Address::decode(&a) {
        Ok(x) => Json(
            json!({"valid": x.network == n.chain.params.network, "network": x.network.as_str(), "short": x.short()}),
        ),
        Err(e) => Json(json!({"valid": false, "error": e.to_string()})),
    }
}

#[derive(Deserialize)]
struct TemplateReq {
    address: String,
}

async fn template_for(n: &Arc<Node>, address: &str, client: Option<std::net::IpAddr>) -> R<Value> {
    let addr = Address::decode(address).map_err(bad)?;
    if addr.network != n.chain.params.network {
        return Err(bad("payout address is for another network"));
    }
    let owner = digest_to_bytes(&addr.owner);
    let key = hex::encode(owner);
    let tip = n.chain.tip();
    let rev = n.mempool.lock().revision ^ (n.shares.lock().revision << 32);
    if let Some((hash, r, at, job)) = n.templates.lock().get(&key).copied()
        && hash == tip.hash
        && (r == rev || at.elapsed() < Duration::from_secs(10))
        && let Some(v) = job_json(n, job)
    {
        return Ok(v);
    }
    {
        // Bound template building on public endpoints: each client's share, and a high
        // ceiling for everyone together.
        let now = Instant::now();
        let minute = Duration::from_secs(60);
        if let Some(ip) = client {
            let mut each = n.template_each.lock();
            if each.len() >= 100_000 {
                each.retain(|_, v| v.last().is_some_and(|t| now.duration_since(*t) < minute));
            }
            let v = each.entry(ip).or_default();
            v.retain(|t| now.duration_since(*t) < minute);
            if v.len() >= TEMPLATES_A_MINUTE_EACH {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "template rate limit; reuse your payout address".into(),
                ));
            }
            v.push(now);
        }
        let mut b = n.template_budget.lock();
        b.retain(|t| now.duration_since(*t) < minute);
        if b.len() >= 6_000 {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "the node is building many templates; try again shortly".into(),
            ));
        }
        b.push(now);
    }
    let txs = n
        .mempool
        .lock()
        .select(krypton_core::params::MAX_BLOCK_BYTES - 512 * 1024);
    let shares = n.shares.lock().for_template();
    let chain = n.chain.clone();
    let block = tokio::task::spawn_blocking(move || -> anyhow::Result<Block> {
        chain.template(owner, shares, txs, krypton_core::now())
    })
    .await
    .map_err(ise)?
    .map_err(ise)?;
    let id: u64 = rand::random::<u64>() >> 12;
    {
        // Every job holds a full block: bound their memory (oldest go first; miners
        // refresh their template every few seconds).
        const MAX_JOB_BYTES: usize = 256 * 1024 * 1024;
        let size = block.to_bytes().len();
        let mut jobs = n.jobs.lock();
        let mut bytes: usize = jobs.values().map(|j| j.bytes).sum::<usize>() + size;
        while bytes > MAX_JOB_BYTES || jobs.len() >= 20_000 {
            let Some(oldest) = jobs.iter().min_by_key(|(_, j)| j.created).map(|(k, _)| *k) else {
                break;
            };
            if let Some(j) = jobs.remove(&oldest) {
                bytes -= j.bytes;
            }
        }
        jobs.insert(
            id,
            Job {
                block,
                created: Instant::now(),
                bytes: size,
            },
        );
    }
    {
        let mut t = n.templates.lock();
        // Entries for older tips can never be reused.
        t.retain(|_, e| e.0 == tip.hash);
        t.insert(key, (tip.hash, rev, Instant::now(), id));
    }
    job_json(n, id).ok_or_else(|| ise("job expired"))
}

fn job_json(n: &Node, id: u64) -> Option<Value> {
    let jobs = n.jobs.lock();
    let b = &jobs.get(&id)?.block;
    let h = &b.header;
    let target = krypton_pow::target_from_difficulty(h.difficulty);
    let share_difficulty = reward::share_difficulty(h.difficulty);
    let share_target = krypton_pow::target_from_difficulty(share_difficulty);
    let epoch = krypton_pow::epoch_of(h.height);
    let hex_target = |t: &[u64; 4]| t.iter().map(|l| format!("{l:016x}")).collect::<Vec<_>>();
    Some(json!({
        "job_id": id,
        "height": h.height,
        "pow_hash": hex::encode(h.pow_hash()),
        // The whole header (nonce 0): miners check that it pays them before working on it.
        "header": hex::encode(h.to_bytes()),
        "difficulty": h.difficulty.to_string(),
        "target": hex_target(&target),
        "share_difficulty": share_difficulty.to_string(),
        "share_target": hex_target(&share_target),
        "epoch": epoch,
        "chain_seed": hex::encode(n.chain.genesis.hash()),
        "network": n.chain.params.network.as_str(),
        "subsidy": subsidy(h.height),
        "shares": b.shares.len(),
        "txs": b.txs.len(),
    }))
}

async fn mining_template(
    State(n): S,
    client: Option<axum::extract::Extension<crate::guard::ClientKey>>,
    Json(r): Json<TemplateReq>,
) -> R<Json<Value>> {
    Ok(Json(
        template_for(&n, &r.address, client.map(|c| c.ip)).await?,
    ))
}

#[derive(Deserialize)]
struct SubmitReq {
    job_id: u64,
    nonce: u64,
}

/// Accepts a solution for a job: a full block when it meets the block target,
/// otherwise a share when it meets the share target.
async fn mining_submit(State(n): S, Json(r): Json<SubmitReq>) -> R<Json<Value>> {
    // Only the header is copied here; the (up to 4 MiB) body only for a real block.
    let mut h = n
        .jobs
        .lock()
        .get(&r.job_id)
        .map(|j| j.block.header.clone())
        .ok_or_else(|| nf("unknown or expired job"))?;
    h.nonce = r.nonce;
    let ph = h.pow_hash();
    let busy = || {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "busy checking work; retry in a moment".into(),
        )
    };
    let _checking = tokio::time::timeout(Duration::from_secs(5), n.pow_checks.acquire())
        .await
        .map_err(|_| busy())?
        .map_err(|_| busy())?;
    let (meets_block, meets_share) = {
        let (chain, height, diff, nonce) = (n.chain.clone(), h.height, h.difficulty, r.nonce);
        tokio::task::spawn_blocking(move || {
            let v = chain.pow.pow_hash(height, &ph, nonce);
            (
                krypton_pow::meets_difficulty(&v, diff),
                krypton_pow::meets_difficulty(&v, reward::share_difficulty(diff)),
            )
        })
        .await
        .map_err(ise)?
    };
    drop(_checking);
    // Its work was checked just above.
    let as_share = |n: Arc<Node>, h: krypton_core::BlockHeader| async move {
        match n.accept_share(h.clone(), None, true).await {
            Ok(_) => Ok(Json(json!({
                "accepted": true, "kind": "share", "height": h.height, "hash": hex::encode(h.hash()),
            }))),
            Err(e) => Ok(Json(
                json!({"accepted": false, "kind": "share", "reason": e.to_string()}),
            )),
        }
    };
    if meets_block {
        let mut block = n
            .jobs
            .lock()
            .get(&r.job_id)
            .map(|j| j.block.clone())
            .ok_or_else(|| nf("unknown or expired job"))?;
        block.header.nonce = r.nonce;
        return match n.submit_block(block.clone()).await {
            Ok(Outcome::Connected { .. }) => {
                tracing::info!(height = h.height, "mined block accepted");
                Ok(Json(json!({
                    "accepted": true, "kind": "block", "height": h.height, "hash": hex::encode(block.hash()),
                })))
            }
            // A block that lost a race still earns as a share.
            Ok(_) => as_share(n.clone(), h).await,
            Err(e) => Err(bad(e)),
        };
    }
    if !meets_share {
        return Err(bad("solution does not meet the share target"));
    }
    as_share(n.clone(), h).await
}

/// Owner bytes from a full address or a 64-hex owner.
fn parse_owner(n: &Node, s: &str) -> R<Hash32> {
    if s.len() == 64 {
        return parse_hash(s);
    }
    let a = Address::decode(s).map_err(bad)?;
    if a.network != n.chain.params.network {
        return Err(bad("address is for another network"));
    }
    Ok(digest_to_bytes(&a.owner))
}

/// Unpaid mining rewards of an owner and its recent shares.
async fn miner_account(State(n): S, Path(id): Path<String>) -> R<Json<Value>> {
    let owner = parse_owner(&n, &id)?;
    let chain = n.chain.clone();
    let tip = chain.tip();
    let interval = chain.params.payout_interval;
    let account = chain.account(&owner).map_err(ise)?;
    let cached = n
        .recent_shares
        .lock()
        .as_ref()
        .filter(|(h, _, _)| *h == tip.hash)
        .map(|(_, m, b)| (m.get(&owner).copied().unwrap_or(0), *b));
    let (recent, blocks_seen) = match cached {
        Some(x) => x,
        None => {
            let height = tip.height();
            let counts = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                let from = height.saturating_sub(59).max(1);
                let mut m: std::collections::HashMap<Hash32, u64> = Default::default();
                for h in from..=height {
                    if let Some(b) = chain.block_at(h)? {
                        *m.entry(b.header.miner).or_default() += 1;
                        for s in &b.shares {
                            *m.entry(s.miner).or_default() += 1;
                        }
                    }
                }
                Ok((m, height + 1 - from.min(height + 1)))
            })
            .await
            .map_err(ise)?
            .map_err(ise)?;
            let r = (counts.0.get(&owner).copied().unwrap_or(0), counts.1);
            *n.recent_shares.lock() = Some((tip.hash, counts.0, counts.1));
            r
        }
    };
    let tip = tip.height();
    let pending = n
        .shares
        .lock()
        .shares
        .values()
        .filter(|(s, _)| s.miner == owner)
        .count();
    Ok(Json(json!({
        "owner": hex::encode(owner),
        "unpaid": account.map(|a| a.amount).unwrap_or(0),
        "since": account.map(|a| a.since),
        "next_payout_height": account.map(|a| a.due_height(interval)),
        "payout_interval": interval,
        "shares_recent": recent,
        "shares_recent_blocks": blocks_seen,
        "shares_pending": pending,
        "network_shares_per_block": krypton_core::params::SHARE_RATIO as u64,
        "height": tip,
    })))
}

/// Everything public about an address: validity, short form, directory entry and
/// mining activity. Transfers are shielded and never appear here.
async fn address_info(State(n): S, Path(a): Path<String>) -> R<Json<Value>> {
    let a = a.trim().to_string();
    let net = &n.chain.params;
    let (full, short, published) = if a.contains("s1") && a.len() < 120 {
        let (network, id) = Address::parse_short(&a).map_err(bad)?;
        if network != net.network {
            return Err(bad(format!("short address for {}", network.as_str())));
        }
        match n.chain.get_address(&id).map_err(ise)? {
            Some(f) => (Some(String::from_utf8(f).map_err(ise)?), a.clone(), true),
            None => (None, a.clone(), false),
        }
    } else {
        let addr = Address::decode(&a).map_err(bad)?;
        if addr.network != net.network {
            return Err(bad(format!("address for {}", addr.network.as_str())));
        }
        let published = n
            .chain
            .get_address(&addr.short_id())
            .map_err(ise)?
            .is_some();
        (Some(a.clone()), addr.short(), published)
    };
    let Some(full) = full else {
        return Ok(Json(json!({
            "valid": true, "network": net.network.as_str(), "kind": "short", "short": short,
            "published": false,
        })));
    };
    let addr = Address::decode(&full).map_err(ise)?;
    let owner = digest_to_bytes(&addr.owner);
    let account = n.chain.account(&owner).map_err(ise)?;
    let (chain, st) = (n.chain.clone(), n.stats.clone());
    let activity = tokio::task::spawn_blocking(move || {
        let mut s = st.lock();
        s.refresh(&chain);
        s.activity(&owner)
    })
    .await
    .map_err(ise)?;
    Ok(Json(json!({
        "valid": true,
        "network": net.network.as_str(),
        "kind": "full",
        "short": short,
        "published": published,
        "owner": hex::encode(owner),
        "crypto": "ML-KEM-1024 + X25519 key, 128-bit checksum",
        "height": n.chain.tip().height(),
        "mining": {
            "unpaid": account.map(|x| x.amount).unwrap_or(0),
            "next_payout_height": account.map(|x| x.due_height(net.payout_interval)),
            "maturity": net.coinbase_maturity,
            "activity": activity,
        },
    })))
}

/// The node's own chain as a proof source (it validated every block itself), plus the
/// transaction from its mempool when the proof is about a pending payment.
struct ChainProof(Arc<krypton_store::Chain>, Option<Transaction>);
impl krypton_wallet_core::proof::ProofSource for ChainProof {
    fn tx_height(&self, txid: &Hash32) -> anyhow::Result<Option<u64>> {
        self.0.tx_height(txid)
    }
    fn raw_block(&self, height: u64) -> anyhow::Result<Block> {
        self.0
            .block_at(height)?
            .ok_or_else(|| anyhow::anyhow!("no block"))
    }
    fn proven_header(
        &self,
        height: u64,
        _: &krypton_core::ChainParams,
        _: &krypton_pow::Verifier,
    ) -> anyhow::Result<(krypton_core::BlockHeader, u64)> {
        let h = self
            .0
            .header_at(height)?
            .ok_or_else(|| anyhow::anyhow!("no header"))?;
        Ok((h, self.0.tip().height()))
    }
    fn tip_height(&self) -> anyhow::Result<u64> {
        Ok(self.0.tip().height())
    }
    fn pending_tx(&self, txid: &Hash32) -> anyhow::Result<Option<Transaction>> {
        Ok(self.1.clone().filter(|t| t.txid() == *txid))
    }
    fn nullifier_spent(&self, nf: &Hash32) -> anyhow::Result<Option<u64>> {
        self.0.nullifier_height(nf)
    }
    fn resolve_recipient(&self, short: &str) -> anyhow::Result<Option<String>> {
        let (_, id) = Address::parse_short(short)?;
        Ok(self
            .0
            .get_address(&id)?
            .and_then(|b| String::from_utf8(b).ok()))
    }
}

#[derive(Deserialize)]
struct ProofReq {
    proof: String,
    address: Option<String>,
}

/// Checks a payment proof (`gnrpay1…`) against this node's chain.
async fn verify_payment(State(n): S, Json(r): Json<ProofReq>) -> R<Json<Value>> {
    let p = krypton_wallet_core::proof::PaymentProof::decode(&r.proof).map_err(bad)?;
    if p.network != n.chain.params.network {
        return Err(bad("proof is for another network"));
    }
    let recipient = match r
        .address
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(a) => Some(Address::decode(a).map_err(bad)?),
        None => None,
    };
    let chain = n.chain.clone();
    let pending = n.mempool.lock().txs.get(&p.txid).map(|e| e.tx.clone());
    let rep = tokio::task::spawn_blocking(move || {
        krypton_wallet_core::proof::verify(
            &p,
            &ChainProof(chain.clone(), pending),
            recipient.as_ref(),
            &chain.pow,
        )
    })
    .await
    .map_err(ise)?
    .map_err(bad)?;
    Ok(Json(serde_json::to_value(rep).map_err(ise)?))
}

#[derive(Deserialize)]
struct StatsQ {
    range: Option<String>,
}

/// Time series for charts: `range` = 1h, 6h, 24h, 7d, 30d or all.
async fn stats(State(n): S, Query(q): Query<StatsQ>) -> R<Json<Value>> {
    let range = q.range.unwrap_or_else(|| "24h".into());
    let seconds = match range.as_str() {
        "1h" => 3_600,
        "6h" => 21_600,
        "24h" => 86_400,
        "7d" => 604_800,
        "30d" => 2_592_000,
        "all" => 0,
        _ => return Err(bad("range must be 1h, 6h, 24h, 7d, 30d or all")),
    };
    let (chain, st) = (n.chain.clone(), n.stats.clone());
    let v = tokio::task::spawn_blocking(move || {
        let mut s = st.lock();
        s.refresh(&chain);
        json!({ "range": range, "summary": s.summary(), "points": s.series(seconds) })
    })
    .await
    .map_err(ise)?;
    Ok(Json(v))
}

async fn shares_pool(State(n): S) -> Json<Value> {
    let sp = n.shares.lock();
    let recent: Vec<Value> = sp
        .recent(50)
        .iter()
        .map(|s| json!({"hash": hex::encode(s.hash()), "height": s.height, "miner": hex::encode(s.miner)}))
        .collect();
    Json(json!({
        "pending": sp.shares.len(),
        "revision": sp.revision,
        "share_ratio": krypton_core::params::SHARE_RATIO as u64,
        "share_window": krypton_core::params::SHARE_WINDOW,
        "recent": recent,
    }))
}

async fn ws(
    State(n): S,
    client: Option<axum::extract::Extension<crate::guard::ClientKey>>,
    up: WebSocketUpgrade,
) -> Response {
    let mine = match client {
        Some(c) => match n.guard.ws_slot(c.ip) {
            Some(s) => Some(s),
            None => {
                return ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many subscriptions from your address".into(),
                )
                .into_response();
            }
        },
        None => None,
    };
    let Ok(permit) = n.guard.ws.clone().try_acquire_owned() else {
        return ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "too many subscribers".into(),
        )
        .into_response();
    };
    // Subscribers only receive; anything they send is tiny.
    up.max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |s| async move {
            ws_loop(n, s).await;
            drop(permit);
            drop(mine);
        })
}

async fn ws_loop(n: Arc<Node>, mut s: WebSocket) {
    // A subscriber that stops reading is dropped instead of holding a task forever.
    const SEND: Duration = Duration::from_secs(10);
    let mut rx = n.events.subscribe();
    let first = WsMessage::Text(info_value(&n).to_string().into());
    if !matches!(tokio::time::timeout(SEND, s.send(first)).await, Ok(Ok(()))) {
        return;
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(e) => if !matches!(tokio::time::timeout(SEND, s.send(WsMessage::Text(e.into()))).await, Ok(Ok(()))) { break },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            m = s.recv() => if m.is_none() { break },
        }
    }
}

/// JSON-RPC 2.0 facade over the same handlers (familiar names for integrators).
async fn json_rpc(
    State(n): S,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Json(req): Json<Value>,
) -> Json<Value> {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if let (Some(class), Some(ip)) = (
        crate::guard::Class::rpc_method(method),
        crate::guard::client(peer, &h),
    ) && !n.guard.allow(ip, class)
    {
        return Json(
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32005, "message": "too many requests from your address; slow down"}}),
        );
    }
    let params = req.get("params").cloned().unwrap_or(json!([]));
    let p0 = params.get(0).cloned().unwrap_or(Value::Null);
    let result: R<Value> = async {
        Ok(match method {
            "getinfo" | "getblockchaininfo" => info_value(&n),
            "getblockcount" => json!(n.chain.tip().height()),
            "getbestblockhash" => json!(hex::encode(n.chain.tip().hash)),
            "getblockhash" => {
                let h = p0.as_u64().ok_or_else(|| bad("height"))?;
                json!(n.chain.main_hash(h).map_err(ise)?.map(hex::encode))
            }
            "getblock" => {
                let s = p0
                    .as_str()
                    .map(|s| s.to_string())
                    .or_else(|| p0.as_u64().map(|h| h.to_string()))
                    .ok_or_else(|| bad("id"))?;
                block_json(State(n.clone()), Path(s)).await?.0
            }
            "getblockheader" => {
                header_at(
                    State(n.clone()),
                    Path(p0.as_u64().ok_or_else(|| bad("height"))?),
                )
                .await?
                .0
            }
            "getsupply" => supply(State(n.clone())).await.0,
            "getmempoolinfo" => mempool(State(n.clone())).await.0,
            "getpeerinfo" => peers(State(n.clone())).await.0,
            "getnetworkhashps" => json!(hashrate(&n)),
            "sendrawtransaction" => {
                let raw = hex::decode(p0.as_str().ok_or_else(|| bad("hex tx"))?).map_err(bad)?;
                submit_tx(State(n.clone()), Bytes::from(raw)).await?.0
            }
            "gettransaction" => {
                tx_lookup(
                    State(n.clone()),
                    Path(p0.as_str().unwrap_or("").to_string()),
                )
                .await?
                .0
            }
            "validateaddress" => {
                validate_address(
                    State(n.clone()),
                    Path(p0.as_str().unwrap_or("").to_string()),
                )
                .await
                .0
            }
            "resolveaddress" => {
                resolve_address(
                    State(n.clone()),
                    Path(p0.as_str().unwrap_or("").to_string()),
                )
                .await?
                .0
            }
            "getblocktemplate" => {
                template_for(
                    &n,
                    p0.as_str().ok_or_else(|| bad("payout address"))?,
                    crate::guard::client(peer, &h),
                )
                .await?
            }
            "submitwork" => {
                let job_id = params
                    .get(0)
                    .and_then(|v| v.as_u64())
                    .ok_or_else(|| bad("job_id"))?;
                let nonce = params
                    .get(1)
                    .and_then(|v| v.as_u64())
                    .ok_or_else(|| bad("nonce"))?;
                mining_submit(State(n.clone()), Json(SubmitReq { job_id, nonce }))
                    .await?
                    .0
            }
            _ => {
                return Err(ApiError(
                    StatusCode::NOT_FOUND,
                    format!("unknown method {method}"),
                ));
            }
        })
    }
    .await;
    Json(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(ApiError(c, m)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -(c.as_u16() as i64), "message": m}})
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{Extensions, extension_id, loopback_host, loopback_origin, origin_ok};

    fn extension_origin(o: &[u8]) -> bool {
        extension_id(o).is_some()
    }

    const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";

    #[test]
    fn a_browser_extension_is_known_by_its_id() {
        assert!(extension_origin(EXT.as_bytes()));
        assert!(extension_origin(
            b"chrome-extension://pppppppppppppppppppppppppppppppp"
        ));
        for no in [
            "chrome-extension://abcdefghijklmnopabcdefghijklmno",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnopa",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnoq",
            "chrome-extension://ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop:80",
            "moz-extension://abcdefghijklmnopabcdefghijklmnop",
            "https://abcdefghijklmnopabcdefghijklmnop",
            "chrome-extension://",
            " chrome-extension://abcdefghijklmnopabcdefghijklmnop",
            "",
        ] {
            assert!(!extension_origin(no.as_bytes()), "{no}");
        }
        // An extension is not a page that may post everywhere, nor this computer.
        assert!(!origin_ok(EXT.as_bytes()) && !loopback_origin(EXT.as_bytes()));
    }

    /// The origin policy as the node serves it: the status of `method path` with `origin`,
    /// sent directly on this computer (`direct`) or through the site's proxy.
    async fn status(
        at: std::net::SocketAddr,
        method: &str,
        path: &str,
        origin: Option<&str>,
        direct: bool,
    ) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(at).await.unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: 0\r\n"
        );
        if let Some(o) = origin {
            req += &format!("Origin: {o}\r\n");
        }
        if !direct {
            req += "X-Real-IP: 203.0.113.5\r\n";
        }
        req += "\r\n";
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    #[tokio::test]
    async fn an_extension_may_post_and_read_what_its_wallet_does_and_nothing_else() {
        use axum::routing::{get, post};
        let ok = || async { "ok" };
        let mut api = axum::Router::new();
        for p in super::EXTENSION_POSTS {
            api = api.route(p, post(ok));
        }
        for p in [
            "/v1/mining/submit",
            "/v1/mining/template",
            "/rpc",
            "/v1/swap/coins",
            "/v1/swap/coin-trade",
            "/v1/verify-payment",
        ] {
            api = api.route(p, post(ok));
        }
        let one = |p: &str| p.replace('*', "{x}");
        for p in super::EXTENSION_READS {
            api = api.route(&one(p), get(ok));
        }
        for p in REFUSED_READS {
            api = api.route(p, get(ok));
        }
        let app = super::with_origin_policy(api);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                l,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        // On this computer (the local node) and through genoryn.io's proxy (the public node).
        for direct in [true, false] {
            for p in super::EXTENSION_POSTS {
                assert_eq!(
                    status(at, "POST", p, Some(EXT), direct).await,
                    200,
                    "{p} {direct}"
                );
            }
            for p in [
                "/v1/mining/submit",
                "/v1/mining/template",
                "/rpc",
                "/v1/swap/coins",
                "/v1/swap/coin-trade",
                "/v1/verify-payment",
            ] {
                assert_eq!(
                    status(at, "POST", p, Some(EXT), direct).await,
                    403,
                    "{p} {direct}"
                );
            }
            assert_eq!(
                status(at, "POST", "/v1/verify-payment", None, direct).await,
                200,
                "programs still check payments"
            );
            // Malformed or other extensions, and websites, as before.
            for o in [
                "chrome-extension://abcdefghijklmnopabcdefghijklmnoq",
                "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x",
                "moz-extension://abcdefghijklmnopabcdefghijklmnop",
                "https://evil.example",
            ] {
                assert_eq!(
                    status(at, "POST", "/v1/tx", Some(o), direct).await,
                    403,
                    "{o}"
                );
            }
            assert_eq!(status(at, "POST", "/v1/tx", None, direct).await, 200);
            assert_eq!(
                status(at, "POST", "/v1/tx", Some("https://genoryn.io"), direct).await,
                if direct { 403 } else { 200 }
            );
        }
        // Reads of the local node: the extension reads the public data it uses; the node's
        // own state and everything else stay for this computer's own pages and programs.
        let path = |p: &str| p.replace('*', "7");
        for p in super::EXTENSION_READS {
            assert_eq!(
                status(at, "GET", &path(p), Some(EXT), true).await,
                200,
                "{p}"
            );
            assert_eq!(status(at, "GET", &path(p), None, true).await, 200, "{p}");
            for o in [
                "chrome-extension://abcdefghijklmnopabcdefghijklmnoq",
                "chrome-extension://abcdefghijklmnopabcdefghijklmno",
                "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x",
                "moz-extension://abcdefghijklmnopabcdefghijklmnop",
                "https://evil.example",
            ] {
                assert_eq!(
                    status(at, "GET", &path(p), Some(o), true).await,
                    403,
                    "{p} {o}"
                );
            }
        }
        assert_eq!(
            status(at, "GET", "/v1/mempool?limit=5", Some(EXT), true).await,
            200
        );
        for p in REFUSED_READS {
            let p = p.replace("{x}", "7").replace("{y}", "8");
            assert_eq!(status(at, "GET", &p, Some(EXT), true).await, 403, "{p}");
            assert_eq!(status(at, "GET", &p, None, true).await, 200, "{p}");
        }
        // A POST path is not a read, nor a read path a POST.
        assert_eq!(status(at, "POST", "/v1/info", Some(EXT), true).await, 403);
    }

    fn request(method: &str, path: &str) -> axum::extract::Request {
        axum::http::Request::builder()
            .method(method)
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    #[test]
    fn the_operator_chooses_which_extensions_may_come() {
        let other = "chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba";
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Not set: any extension, as the store's build needs with a node on this computer.
        let any = Extensions::parse(&[]).unwrap();
        assert_eq!(any, Extensions::Any);
        assert_eq!(Extensions::parse(&s(&[" ", ""])).unwrap(), Extensions::Any);
        // A list: only those.
        let only = Extensions::parse(&s(&["ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP"])).unwrap();
        assert_eq!(
            only,
            Extensions::Only(vec!["abcdefghijklmnopabcdefghijklmnop".into()])
        );
        // `none`: no extension.
        let none = Extensions::parse(&s(&["none"])).unwrap();
        assert_eq!(none, Extensions::Refused);
        for bad in [
            &["none", "abcdefghijklmnopabcdefghijklmnop"][..],
            &["abcdefghijklmnopabcdefghijklmnoq"][..],
            &["abc"][..],
            &["chrome-extension://abcdefghijklmnopabcdefghijklmnop"][..],
        ] {
            assert!(Extensions::parse(&s(bad)).is_err(), "{bad:?}");
        }
        let tx = request("POST", "/v1/tx");
        let read = request("GET", "/v1/info");
        for r in [&tx, &read] {
            assert!(super::extension_request_with(r, EXT.as_bytes(), &any));
            assert!(super::extension_request_with(r, other.as_bytes(), &any));
            assert!(super::extension_request_with(r, EXT.as_bytes(), &only));
            assert!(!super::extension_request_with(r, other.as_bytes(), &only));
            assert!(!super::extension_request_with(r, EXT.as_bytes(), &none));
            for m in [
                "moz-extension://abcdefghijklmnopabcdefghijklmnop",
                "https://evil.example",
                "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x",
            ] {
                assert!(!super::extension_request_with(r, m.as_bytes(), &any), "{m}");
            }
        }
        assert!(!super::extension_request_with(
            &request("POST", "/v1/verify-payment"),
            EXT.as_bytes(),
            &any
        ));
    }

    /// Statuses of `n` POSTs of `/v1/address` from `origin`, direct or through the proxy.
    async fn posts(
        at: std::net::SocketAddr,
        n: usize,
        origin: Option<&str>,
        direct: bool,
    ) -> Vec<u16> {
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(status(at, "POST", "/v1/address", origin, direct).await);
        }
        v
    }

    #[tokio::test]
    async fn an_extension_on_this_computer_has_a_budget_its_programs_do_not() {
        use axum::routing::post;
        let ok = || async { "ok" };
        let guard = std::sync::Arc::new(crate::guard::Guard::default());
        let api = axum::Router::new().route("/v1/address", post(ok)).layer(
            axum::middleware::from_fn_with_state(guard, crate::guard::limit),
        );
        let app = super::with_origin_policy(api);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                l,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        // An extension: the Address burst, eight clients' worth (5 each), then 429.
        let v = posts(at, 41, Some(EXT), true).await;
        assert!(v[..40].iter().all(|s| *s == 200), "{v:?}");
        assert_eq!(v[40], 429);
        // Another extension has a budget of its own.
        let other = "chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba";
        assert_eq!(posts(at, 1, Some(other), true).await, [200]);
        // This computer's own software sends no Origin and is not limited, as before.
        let v = posts(at, 60, None, true).await;
        assert!(v.iter().all(|s| *s == 200), "{v:?}");
        // Through the proxy the client's own budget counts, as before (5, then 429).
        let v = posts(at, 6, Some(EXT), false).await;
        assert_eq!(v, [200, 200, 200, 200, 200, 429]);
        // Websites and other browsers' extensions are still refused before any budget.
        for o in [
            "https://evil.example",
            "moz-extension://abcdefghijklmnopabcdefghijklmnop",
        ] {
            assert_eq!(posts(at, 1, Some(o), true).await, [403], "{o}");
        }
    }

    /// Reads the extension does not use: the node's own state, and public data it has no
    /// need of (one route with a second segment, to show `*` is one segment only).
    const REFUSED_READS: [&str; 10] = [
        "/v1/node/self",
        "/v1/reach",
        "/v1/netmap",
        "/v1/miner/{x}",
        "/v1/address-info/{x}",
        "/v1/witness/{x}",
        "/v1/block/{x}",
        "/v1/swap/price-inputs",
        "/v1/header/{x}/{y}",
        "/v1/ws",
    ];

    #[test]
    fn the_local_node_knows_this_computer_by_name() {
        for ok in ["127.0.0.1:30334", "localhost", "[::1]:30334", "127.0.0.1"] {
            assert!(loopback_host(ok), "{ok}");
        }
        for no in [
            "evil.example",
            "127.0.0.1.evil.example",
            "localhost.evil.example:80",
            "genoryn.io",
            "",
        ] {
            assert!(!loopback_host(no), "{no}");
        }
        assert!(loopback_origin(b"http://127.0.0.1:47951"));
        assert!(
            !loopback_origin(b"https://genoryn.io") && !loopback_origin(b"http://evil.example")
        );
    }

    #[test]
    fn only_genoryn_and_this_computer_may_post_from_a_browser() {
        for ok in [
            "https://genoryn.io",
            "https://www.genoryn.io",
            "http://127.0.0.1:47951",
            "http://localhost",
            "http://[::1]:8765",
        ] {
            assert!(origin_ok(ok.as_bytes()), "{ok}");
        }
        for no in [
            "https://evil.example",
            "http://genoryn.io",
            "https://genoryn.io.evil.example",
            "http://127.0.0.1.evil.example",
            "http://localhost:80@evil.example",
            "http://localhost.:80",
            "null",
            "",
        ] {
            assert!(!origin_ok(no.as_bytes()), "{no}");
        }
    }
}
