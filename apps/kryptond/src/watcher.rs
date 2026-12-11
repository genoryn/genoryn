//! Swaps this node watches for wallets that may be away (`POST /v1/swap/watch`, 1.0.62).
//!
//! Both wallets of a swap hand their nodes what finishes it ([`Watch`]). Once a round this
//! node does what either wallet would have done: it claims the GNR for the buyer when the
//! seller's bitcoin claim revealed the secret, sends the buyer's own signed bitcoin refund
//! once the bitcoin lock has ended, and refunds the GNR to the seller when its lock ended
//! and no secret appeared. Every spend pays only what the chains fix (the lock's outputs,
//! the address the buyer signed); the node holds no key of either side.
//!
//! Only a node with a Bitcoin server (`KRYPTON_BTC_API`) watches: without one it cannot
//! see the secret, and it says so. Watches are kept on disk (`swap-watch.json`) and never
//! shown to anyone: they name the addresses the swap pays.

use crate::guard::ClientKey;
use crate::node::Node;
use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use krypton_core::lock::LockMode;
use krypton_core::types::Transaction;
use krypton_swap::bitcoin;
use krypton_swap::btc::BtcChain;
use krypton_swap::watch::{BtcWatch, MAX_REFUNDS, Watch};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The most swaps one node watches.
const MAX_WATCHES: usize = 5_000;
/// The most watches in one request.
const MAX_POST: usize = 8;
/// Requests a client may make an hour.
const POSTS_AN_HOUR_EACH: u32 = 240;
/// Payments into one swap's contract that are followed.
const MAX_PAID: usize = 4;
/// A lock may end at most this many blocks ahead (the longest swap is a week).
const MAX_AHEAD: u64 = 20_000;
/// Blocks after its lock ended that a watch is kept (about two weeks), and the same on the
/// Bitcoin chain.
const KEEP_BLOCKS: u64 = 20_160;
const KEEP_BTC_BLOCKS: u32 = 2_016;
/// Blocks after the lock ended before this node refunds the seller: both wallets go
/// first (the seller's at once, the buyer's 10 blocks later).
const REFUND_DELAY: u64 = 20;
/// Blocks before the lock ends that a claim is no longer sent (it could not be mined).
const CLAIM_MARGIN: u64 = 3;
/// How often a GNR spend of one watch is built at most (each takes a proof).
const MAX_GNR_TRIES: u8 = 24;
/// Bitcoin blocks between two sends of a signed refund (each next one pays more).
const RESEND_BTC_BLOCKS: u32 = 6;
/// Bitcoin lookups in one round at most, and seconds between two looks at one watch (the
/// Bitcoin server is shared with the offer board, and may be a public one).
const BTC_LOOKUPS_A_ROUND: usize = 300;
const LOOK_SECS: u64 = 60;
/// Bitcoin blocks before a contract's refund height the spend of its payment is looked for
/// (the payment is made at most a few hours before the bitcoin lock starts).
const SCAN_BACK: u32 = 300;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Paid {
    w: BtcWatch,
    /// Bitcoin block of the last send of a signed refund, and how many there were.
    #[serde(default)]
    sent: Option<u32>,
    #[serde(default)]
    tries: u8,
    /// The payment is spent (by its claim or a refund, in a block).
    #[serde(default)]
    done: bool,
    /// What spent it was looked at and shows no secret.
    #[serde(default)]
    no_secret: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    /// The lock and the helps (its `btc` is kept in `paid`).
    watch: Watch,
    #[serde(default)]
    paid: Vec<Paid>,
    added: u64,
    /// The secret, once a bitcoin claim showed it (hex).
    #[serde(default)]
    secret: Option<String>,
    /// The GNR spend this node sent last (txid hex, GNR height then), and how many.
    #[serde(default)]
    sent: Option<(String, u64)>,
    #[serde(default)]
    tries: u8,
    /// When its bitcoin side was last looked at (Unix time).
    #[serde(default)]
    looked: u64,
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    list: HashMap<String, Entry>,
    /// Per client: (hour, requests).
    quota: HashMap<IpAddr, (u64, u32)>,
}

struct Watcher {
    inner: Mutex<Inner>,
    path: Mutex<Option<PathBuf>>,
}

static WATCHER: std::sync::LazyLock<Watcher> = std::sync::LazyLock::new(|| Watcher {
    inner: Mutex::new(Inner::default()),
    path: Mutex::new(None),
});

/// Where the watches are kept (`swap-watch.json` in the data directory).
pub fn set_path(p: PathBuf) {
    *WATCHER.path.lock() = Some(p);
}

fn btc_api() -> Option<String> {
    std::env::var("KRYPTON_BTC_API")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn now() -> u64 {
    krypton_core::now()
}

fn load(i: &mut Inner) {
    if i.loaded {
        return;
    }
    i.loaded = true;
    let Some(p) = WATCHER.path.lock().clone() else {
        return;
    };
    let Ok(b) = std::fs::read(&p) else { return };
    match serde_json::from_slice::<Vec<Entry>>(&b) {
        Ok(v) => {
            i.list = v.into_iter().map(|e| (e.watch.key(), e)).collect();
        }
        Err(e) => {
            // Moved aside, never written over: it may be all a swap has left.
            let aside = p.with_extension(format!("unreadable-{}", now()));
            tracing::error!(
                "{} cannot be read ({e}); kept as {}",
                p.display(),
                aside.display()
            );
            let _ = std::fs::rename(&p, &aside);
        }
    }
}

fn save(i: &Inner) {
    use std::io::Write;
    let Some(p) = WATCHER.path.lock().clone() else {
        return;
    };
    let v: Vec<&Entry> = i.list.values().collect();
    let Ok(b) = serde_json::to_vec(&v) else {
        return;
    };
    let tmp = p.with_extension("tmp");
    let ok = std::fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(&b).and_then(|()| f.sync_all()))
        .is_ok();
    if ok {
        let _ = std::fs::rename(tmp, p);
    }
}

fn err(code: StatusCode, m: impl ToString) -> Response {
    (code, Json(json!({"error": m.to_string()}))).into_response()
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum WatchPost {
    One(Box<Watch>),
    Many(Vec<Watch>),
}

pub async fn post_watch(
    State(node): State<Arc<Node>>,
    client: Option<Extension<ClientKey>>,
    Json(p): Json<WatchPost>,
) -> Response {
    let client = client.map(|Extension(k)| k.quota);
    let list = match p {
        WatchPost::One(w) => vec![*w],
        WatchPost::Many(v) => v,
    };
    match tokio::task::spawn_blocking(move || add(&node, client, list)).await {
        Ok(r) => r,
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// The payment `b` names, as the Bitcoin chain has it: it must pay the contract of `hash`,
/// and its amount is taken from there. A payment the server shows neither as a transaction
/// nor among the contract's unspent outputs is not taken (a Bitcoin Core without a
/// transaction index finds a payment in a block only that way).
fn paid_on_chain(
    btc: &dyn BtcChain,
    network: bitcoin::Network,
    hash: [u8; 32],
    b: &mut BtcWatch,
) -> Result<(), String> {
    let htlc = b.htlc(hash).map_err(|e| e.to_string())?;
    let f = b.funding().map_err(|e| e.to_string())?;
    let value = match btc.tx(&f.outpoint.txid) {
        Ok(Some(tx)) => Some(
            tx.output
                .get(f.outpoint.vout as usize)
                .filter(|o| o.script_pubkey == htlc.script_pubkey())
                .ok_or("this payment does not pay the swap's contract")?
                .value,
        ),
        _ => None,
    };
    let value = match value {
        Some(v) => v,
        None => {
            btc.outputs(&htlc.address(network))
                .map_err(|e| format!("the Bitcoin server did not answer: {e}"))?
                .into_iter()
                .find(|u| u.outpoint == f.outpoint)
                .ok_or("the Bitcoin chain does not show this payment unspent")?
                .value
        }
    };
    b.sats = value.to_sat();
    b.refund_txs(&htlc).map_err(|e| e.to_string())?;
    Ok(())
}

fn add(node: &Arc<Node>, client: Option<IpAddr>, list: Vec<Watch>) -> Response {
    let Some(api) = btc_api() else {
        return err(
            StatusCode::SERVICE_UNAVAILABLE,
            "this node does not watch swaps (it has no Bitcoin server)",
        );
    };
    if list.is_empty() || list.len() > MAX_POST {
        return err(StatusCode::BAD_REQUEST, "send 1 to 8 watches");
    }
    if let Some(c) = client {
        let mut i = WATCHER.inner.lock();
        let hour = now() / 3600;
        let q = i.quota.entry(c).or_insert((hour, 0));
        if q.0 != hour {
            *q = (hour, 0);
        }
        if q.1 >= POSTS_AN_HOUR_EACH {
            return err(StatusCode::TOO_MANY_REQUESTS, "too many watches from here");
        }
        q.1 += 1;
        if i.quota.len() > 50_000 {
            i.quota.retain(|_, q| q.0 == hour);
        }
    }
    let btc = match krypton_swap::btc::connect(&api) {
        Ok(b) => b,
        Err(e) => return err(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    // A payment this node has already found is not looked up again (the other side hands
    // over the same one): its amount is known.
    let known: HashMap<(String, String, u32), u64> = {
        let mut i = WATCHER.inner.lock();
        load(&mut i);
        i.list
            .iter()
            .flat_map(|(k, e)| {
                e.paid
                    .iter()
                    .map(move |p| ((k.clone(), p.w.txid.clone(), p.w.vout), p.w.sats))
            })
            .collect()
    };
    let chain = &node.chain;
    let tip = chain.tip().height();
    let mut checked = Vec::new();
    // The bitcoin side of a watch that cannot be checked now is left out (its wallet hands it
    // over again later); the rest is kept.
    let mut without_bitcoin = 0;
    for mut w in list {
        let key = w.key();
        if w.network != chain.params.network {
            return err(StatusCode::BAD_REQUEST, "a watch for another network");
        }
        if w.terms.refund_height > tip + MAX_AHEAD || w.terms.refund_height + KEEP_BLOCKS < tip {
            return err(StatusCode::BAD_REQUEST, "a lock that ends too far from now");
        }
        if chain.leaves(w.pos, 1).ok().as_deref() != Some(&[w.terms.commitment(w.value)]) {
            return err(StatusCode::BAD_REQUEST, "no such lock on the chain");
        }
        if let Some(b) = w.btc.as_mut() {
            let checked = match known.get(&(key.clone(), b.txid.clone(), b.vout)) {
                Some(sats) => {
                    b.sats = *sats;
                    Ok(())
                }
                None => match bitcoin::Network::from_core_arg(&b.network)
                    .or_else(|_| b.network.parse::<bitcoin::Network>())
                {
                    Ok(n) => paid_on_chain(btc.as_ref(), n, w.terms.hash, b),
                    Err(_) => Err("bad Bitcoin network".into()),
                },
            };
            if let Err(e) = checked {
                tracing::debug!("swap watch {}: bitcoin side left out: {e}", &key[..12]);
                w.btc = None;
                without_bitcoin += 1;
            }
        }
        if let Err(e) = w.check() {
            return err(StatusCode::BAD_REQUEST, e);
        }
        checked.push((key, w));
    }
    let mut i = WATCHER.inner.lock();
    load(&mut i);
    let mut n = 0;
    for (key, mut w) in checked {
        let b = w.btc.take();
        let e = match i.list.get_mut(&key) {
            Some(e) => e,
            None => {
                if i.list.len() >= MAX_WATCHES {
                    return err(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "this node watches all it can",
                    );
                }
                i.list.entry(key).or_insert(Entry {
                    watch: w.clone(),
                    paid: vec![],
                    added: now(),
                    secret: None,
                    sent: None,
                    tries: 0,
                    looked: 0,
                })
            }
        };
        e.watch.merge(w);
        if let Some(b) = b {
            let full = e.paid.len() >= MAX_PAID;
            match e
                .paid
                .iter_mut()
                .find(|p| p.w.txid == b.txid && p.w.vout == b.vout)
            {
                Some(p) => {
                    for r in b.refunds {
                        if p.w.refunds.len() < MAX_REFUNDS && !p.w.refunds.contains(&r) {
                            p.w.refunds.push(r);
                        }
                    }
                }
                None if !full => e.paid.push(Paid {
                    w: b,
                    sent: None,
                    tries: 0,
                    done: false,
                    no_secret: false,
                }),
                None => {}
            }
        }
        n += 1;
    }
    save(&i);
    Json(json!({"watching": n, "without_bitcoin": without_bitcoin})).into_response()
}

/// Watches, one round every half minute (seconds on a test chain).
pub async fn run(node: Arc<Node>) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let every = if node.chain.params.network == krypton_core::Network::Devnet {
        5
    } else {
        30
    };
    loop {
        tokio::time::sleep(Duration::from_secs(every)).await;
        if btc_api().is_none() || RUNNING.swap(true, Ordering::AcqRel) {
            continue;
        }
        let n = node.clone();
        let txs = tokio::task::spawn_blocking(move || round(&n))
            .await
            .unwrap_or_default();
        RUNNING.store(false, Ordering::Release);
        for (key, tx) in txs {
            match node.accept_tx(tx).await {
                Ok(id) => {
                    node.relay_local(id);
                    tracing::info!("swap watch {}: sent {}", &key[..12], hex::encode(id));
                }
                Err(e) => tracing::debug!("swap watch {}: not sent: {e:?}", &key[..12]),
            }
        }
    }
}

/// One round over every watch: what it learned is kept, the GNR spends it built are
/// returned to be sent.
/// Whether the GNR lock was taken by its claim: the rules of the chain let a claim in only
/// before the refund height and a refund only from it on.
fn gnr_claimed(spent_at: Option<u64>, refund_height: u64) -> bool {
    spent_at.is_some_and(|h| h < refund_height)
}

fn round(node: &Arc<Node>) -> Vec<(String, Transaction)> {
    let Some(api) = btc_api() else { return vec![] };
    let Ok(btc) = krypton_swap::btc::connect(&api) else {
        return vec![];
    };
    let Ok(btc_tip) = btc.tip() else {
        return vec![];
    };
    let mut list: Vec<(String, Entry)> = {
        let mut i = WATCHER.inner.lock();
        load(&mut i);
        i.list.iter().map(|(k, e)| (k.clone(), e.clone())).collect()
    };
    // The longest unlooked-at first, as far as the round's lookups go.
    list.sort_by_key(|(_, e)| e.looked);
    let mut budget = BTC_LOOKUPS_A_ROUND;
    let every = if node.chain.params.network == krypton_core::Network::Devnet {
        0
    } else {
        LOOK_SECS
    };
    if list.is_empty() {
        return vec![];
    }
    let chain = &node.chain;
    let tip = chain.tip().height();
    let mut out = Vec::new();
    let mut updated = Vec::new();
    let mut gone = Vec::new();
    for (key, mut e) in list {
        let terms = e.watch.terms.clone();
        let spent_at = chain
            .nullifier_height(&terms.nullifier(e.watch.pos))
            .ok()
            .flatten();
        let spent = spent_at.is_some();
        // A lock spent before its refund height was claimed with the secret: the buyer has
        // the GNR, so the bitcoin is the seller's even if its claim is not mined yet.
        let gnr_claimed = gnr_claimed(spent_at, terms.refund_height);
        let cost = 2 * e.paid.len();
        let look = cost > 0 && budget >= cost && now() >= e.looked + every;
        if look {
            budget -= cost;
            e.looked = now();
        }
        // The secret, from a bitcoin claim of any payment into the contract.
        if look && e.secret.is_none() && !spent {
            let hash = e.watch.terms.hash;
            for p in e.paid.iter_mut().filter(|p| !p.no_secret) {
                let (Ok(htlc), Ok(f)) = (p.w.htlc(hash), p.w.funding()) else {
                    continue;
                };
                if !matches!(btc.is_spent(&f.outpoint), Ok(true)) {
                    continue;
                }
                let Ok(Some(tx)) =
                    btc.spender(&f.outpoint, p.w.refund_height.saturating_sub(SCAN_BACK))
                else {
                    continue;
                };
                match htlc.find_secret(&tx) {
                    Some(s) => {
                        e.secret = Some(hex::encode(s.as_bytes()));
                        break;
                    }
                    None => p.no_secret = true,
                }
            }
        }
        // The GNR: claimed for the buyer with the secret, or back to the seller without.
        let waiting = e.sent.as_ref().is_some_and(|(id, at)| {
            tip < at + 2
                || hex::decode(id)
                    .ok()
                    .and_then(|b| <[u8; 32]>::try_from(b).ok())
                    .is_some_and(|id| node.mempool.lock().contains(&id))
        });
        if !spent && !waiting && e.tries < MAX_GNR_TRIES {
            let secret = e
                .secret
                .as_ref()
                .and_then(|s| hex::decode(s).ok())
                .and_then(|b| <[u8; 32]>::try_from(b).ok());
            let job = match (secret, &e.watch.claim, &e.watch.refund) {
                (Some(secret), Some(h), _) if tip + CLAIM_MARGIN < terms.refund_height => {
                    Some((LockMode::Claim { secret }, h.clone()))
                }
                (None, _, Some(h)) if tip + 1 >= terms.refund_height + REFUND_DELAY => {
                    Some((LockMode::Refund, h.clone()))
                }
                _ => None,
            };
            if let Some((mode, help)) = job
                && let Ok((path, root)) = chain.auth_path(e.watch.pos)
            {
                match krypton_wallet_core::swap::build_lock_spend(
                    &terms,
                    e.watch.value,
                    e.watch.pos,
                    path,
                    root,
                    mode,
                    &help,
                    tip,
                    "swap: finished by a node",
                ) {
                    Ok(tx) => {
                        e.sent = Some((hex::encode(tx.txid()), tip));
                        out.push((key.clone(), tx));
                    }
                    Err(x) => tracing::debug!("swap watch {}: {x}", &key[..12]),
                }
                e.tries = e.tries.saturating_add(1);
            }
        }
        // The bitcoin: the buyer's own refund once its lock ended and nobody took it.
        for p in e.paid.iter_mut().filter(|_| look) {
            if p.done || p.w.refunds.is_empty() || btc_tip < p.w.refund_height {
                continue;
            }
            if gnr_claimed {
                p.done = true;
                continue;
            }
            let Ok(f) = p.w.funding() else {
                p.done = true;
                continue;
            };
            let Ok(spent) = btc.is_spent(&f.outpoint) else {
                continue;
            };
            if spent {
                let Ok(Some(tx)) =
                    btc.spender(&f.outpoint, p.w.refund_height.saturating_sub(SCAN_BACK))
                else {
                    continue;
                };
                let id = tx.compute_txid();
                let ours = p.w.refunds.iter().any(|h| {
                    bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(h)
                        .is_ok_and(|t| t.compute_txid() == id)
                });
                if !ours || !matches!(btc.unconfirmed(&id), Ok(Some(_))) {
                    p.done = true;
                    continue;
                }
                if usize::from(p.tries) >= p.w.refunds.len() {
                    continue;
                }
            }
            if p.sent
                .is_some_and(|h| btc_tip < h.saturating_add(RESEND_BTC_BLOCKS))
            {
                continue;
            }
            let pick = usize::from(p.tries).min(p.w.refunds.len() - 1);
            let Ok(tx) = bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(
                &p.w.refunds[pick],
            ) else {
                p.done = true;
                continue;
            };
            p.sent = Some(btc_tip);
            p.tries = p.tries.saturating_add(1);
            match btc.broadcast(&tx) {
                Ok(id) => tracing::info!("swap watch {}: sent the buyer's refund {id}", &key[..12]),
                Err(x) => tracing::debug!("swap watch {}: refund not sent: {x}", &key[..12]),
            }
        }
        let gnr_over = spent || tip > terms.refund_height + KEEP_BLOCKS;
        let btc_over = e.paid.iter().all(|p| {
            p.done || p.w.refunds.is_empty() || btc_tip > p.w.refund_height + KEEP_BTC_BLOCKS
        });
        if (gnr_over && btc_over) || e.added + 40 * 86_400 < now() {
            gone.push(key);
        } else {
            updated.push((key, e));
        }
    }
    let mut i = WATCHER.inner.lock();
    for k in gone {
        i.list.remove(&k);
    }
    for (k, e) in updated {
        // Kept with what a request added meanwhile.
        if let Some(x) = i.list.get_mut(&k) {
            x.secret = e.secret;
            x.sent = e.sent;
            x.tries = e.tries;
            x.looked = e.looked;
            for p in e.paid {
                if let Some(q) = x
                    .paid
                    .iter_mut()
                    .find(|q| q.w.txid == p.w.txid && q.w.vout == p.w.vout)
                {
                    q.sent = p.sent;
                    q.tries = p.tries;
                    q.done = p.done;
                    q.no_secret = p.no_secret;
                }
            }
        }
    }
    save(&i);
    out
}

#[cfg(test)]
mod tests {
    use super::gnr_claimed;

    #[test]
    fn a_lock_spent_before_its_refund_height_was_claimed() {
        assert!(
            gnr_claimed(Some(999), 1_000),
            "a claim: no bitcoin refund for the buyer"
        );
        assert!(
            !gnr_claimed(Some(1_000), 1_000),
            "the seller's refund: the buyer's goes too"
        );
        assert!(!gnr_claimed(Some(1_200), 1_000));
        assert!(!gnr_claimed(None, 1_000), "not spent yet");
    }
}
