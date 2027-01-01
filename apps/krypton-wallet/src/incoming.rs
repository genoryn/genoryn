//! Responsive receipt previews for the existing verified wallet.
//!
//! Only a loopback node can wake the scanner. Ordinary network routes retain
//! their normal polling budget. An event never creates a receipt or a credit.
use super::*;
use futures::StreamExt;
use krypton_core::{Hash32, Transaction};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const FALLBACK: Duration = Duration::from_secs(4);
const WINDOW: usize = 16;
const MAX_IDS: usize = 2000;
const MAX_BYTES: usize = 64 << 20;

#[derive(Default)]
pub(super) struct Monitor {
    cache: Mutex<Cache>,
    last: Mutex<Option<Reading>>,
    wake: tokio::sync::Notify,
    hints: Mutex<VecDeque<(u64, SocketAddr, Hash32)>>,
}

struct Reading {
    path: PathBuf,
    fp: String,
    at: Instant,
    generation: u64,
    local: bool,
    partial: bool,
    incoming: Value,
    balance: Value,
    height: Option<u64>,
}

impl Reading {
    fn age(&self, open_for: Duration) -> Option<Duration> {
        let age = self.at.elapsed();
        // An observation from before the most recent unlock cannot be reused.
        (age <= open_for).then_some(age)
    }

    fn fresh(&self, age: Duration) -> bool {
        self.generation == proxy::generation()
            && age < Duration::from_secs(if self.local { 20 } else { 60 })
    }
}

pub(super) async fn status(State(a): S, h: HeaderMap) -> Response {
    if let Err(r) = check(&a, &h) {
        return r;
    }
    // Pure reads. Never ask a node, scan notes or wait for a wallet sync.
    let Some(reg) = a.vault.reg.try_lock() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let id = &reg.active;
    let expired = vault::expired(&a, id);
    #[cfg(target_os = "macos")]
    let expired = expired || vault::lock_pending();
    // Keep the same unlock record while serializing. No access to wallet files.
    let sessions = a.vault.unlocked.lock();
    let unlocked = sessions.get(id).copied().filter(|_| !expired);
    let last = a.incoming.last.lock();
    let current = last.as_ref().and_then(|r| {
        let e = reg.get(id)?;
        if e.fp.is_empty() || r.fp != e.fp || r.path != a.dir.join(&e.file) {
            return None;
        }
        Some((r, r.age(unlocked?.elapsed())?))
    });
    let fresh = current.filter(|(r, age)| r.fresh(*age));
    let body = json!({
        "network":a.network.as_str(), "active":{"id":id},
        "unlocked":unlocked.is_some(), "ready":fresh.is_some(),
        "stale":current.is_some() && fresh.is_none(),
        "mode":if current.is_some_and(|(r,_)| r.local) {"local"} else {"standard"},
        "partial":current.is_some_and(|(r,_)|r.partial),
        "age_ms":current.map(|(_,age)|age.as_millis() as u64),
        "incoming":fresh.map_or_else(||json!([]), |(r,_)|r.incoming.clone()),
        "balance":fresh.map(|(r,_)|&r.balance),
        "synced_height":fresh.and_then(|(r,_)|r.height),
    });
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(super) struct Batch {
    pub pool: Pool,
    generation: u64,
    at: Instant,
    partial: bool,
}

impl Batch {
    pub fn observe(&self, a: &App, w: &mut Wallet, local: bool, synced: bool) -> bool {
        if self.generation != proxy::generation() {
            return false;
        }
        // Both callers hold the active wallet lock. Discard an older batch
        // before touching the wallet if the other scanner already applied one.
        if a.incoming
            .last
            .lock()
            .as_ref()
            .is_some_and(|r| r.at > self.at)
        {
            return false;
        }
        let (txs, live) = &self.pool;
        let before = w.incoming().len();
        let changed = w.scan_mempool(txs, live) > 0 || w.incoming().len() != before;
        // A pool read alone must not renew the displayed balance on sync failure.
        if !synced {
            return changed;
        }
        // Keep this wakeup endpoint small. /api/state retains the full view.
        const MAX_ROWS: usize = 32;
        let rows: Vec<_> = w
            .incoming()
            .iter()
            .rev()
            .filter(|i| i.coin.is_none())
            .take(MAX_ROWS)
            .map(|i| json!({"txid": i.txid, "value": i.value, "seen": i.seen}))
            .collect();
        let reading = Reading {
            path: w.path().to_path_buf(),
            fp: vault::fingerprint(w),
            at: self.at,
            generation: self.generation,
            local,
            partial: self.partial || w.incoming().len() > MAX_ROWS,
            incoming: Value::Array(rows.into_iter().rev().collect()),
            balance: json!(w.balance()),
            height: w.synced_height(),
        };
        *a.incoming.last.lock() = Some(reading);
        changed
    }
}

struct Listing {
    ids: Vec<Hash32>,
    partial: bool,
}

impl Listing {
    fn parse(v: &Value) -> Option<Self> {
        let count = v["count"].as_u64()?;
        let rows = v["txs"].as_array()?;
        if rows.len() as u64 > count || rows.len() > MAX_IDS {
            return None;
        }
        let mut seen = HashSet::new();
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let id = txid(&row["txid"])?;
            if !seen.insert(id) {
                return None;
            }
            ids.push(id);
        }
        Some(Self {
            ids,
            partial: count != rows.len() as u64,
        })
    }
}

fn txid(v: &Value) -> Option<Hash32> {
    let mut out = [0; 32];
    hex::decode_to_slice(v.as_str()?, &mut out).ok()?;
    Some(out)
}

/// The node lists at most 500 IDs. A truncated response cannot evict
/// previously seen receipts just because they fell outside that sample.
#[derive(Default)]
struct Cache {
    source: String,
    generation: u64,
    known: HashMap<Hash32, Instant>,
    raw: VecDeque<(Hash32, Transaction)>,
    bytes: usize,
    cursor: usize,
    rotation: usize,
}

impl Cache {
    fn update(&mut self, listing: &Listing, now: Instant) {
        if listing.partial {
            let listed: HashSet<_> = listing.ids.iter().collect();
            self.known.retain(|id, t| {
                !listed.contains(id) && now.saturating_duration_since(*t) < Duration::from_secs(120)
            });
            if self.known.len() + listing.ids.len() > MAX_IDS {
                let mut oldest: Vec<_> = self.known.iter().map(|(k, t)| (*k, *t)).collect();
                oldest.sort_unstable_by_key(|(_, t)| *t);
                for (k, _) in oldest
                    .into_iter()
                    .take(self.known.len() + listing.ids.len() - MAX_IDS)
                {
                    self.known.remove(&k);
                }
            }
        } else {
            self.known.clear();
        }
        self.known.extend(listing.ids.iter().map(|id| (*id, now)));
        self.raw.retain(|(id, tx)| {
            if self.known.contains_key(id) {
                return true;
            }
            self.bytes -= tx.size();
            false
        });
    }

    fn work(&mut self, list: &Listing, hints: &[Hash32], limit: usize) -> Vec<Hash32> {
        let mut seen: HashSet<Hash32> = self.raw.iter().map(|(id, _)| *id).collect();
        let mut todo: Vec<_> = hints
            .iter()
            .filter(|id| (list.partial || self.known.contains_key(*id)) && seen.insert(**id))
            .take(limit / 2)
            .copied()
            .collect();
        // Advance even on a failed fetch, so a few missing txs cannot starve the rest.
        for _ in 0..list.ids.len() {
            let i = self.cursor % list.ids.len();
            self.cursor = i + 1;
            let id = list.ids[i];
            if seen.insert(id) {
                todo.push(id);
            }
            if todo.len() == limit {
                break;
            }
        }
        todo
    }

    fn add(&mut self, id: Hash32, tx: Transaction, now: Instant) {
        let size = tx.size();
        while self.bytes + size > MAX_BYTES {
            let Some((_, old)) = self.raw.pop_front() else {
                return;
            };
            self.bytes -= old.size();
        }
        if self.known.len() >= MAX_IDS && !self.known.contains_key(&id) {
            return;
        }
        self.known.insert(id, now);
        self.bytes += size;
        self.raw.push_back((id, tx));
    }
}

/// Scan every listing in the same order regardless of wallet contents.
/// Failed/incomplete reads never become authoritative empty snapshots.
pub(super) fn fetch(a: &App, c: &NodeClient, socket: Option<SocketAddr>) -> Option<Batch> {
    let fast = socket.is_some();
    let generation = proxy::generation();
    // An opportunistic refresh must yield to the ordinary round used by
    // background wallets and swaps. The observer has a short deadline.
    let mut cache = if fast {
        a.incoming.cache.try_lock()?
    } else {
        a.incoming.cache.lock()
    };
    if generation != proxy::generation() {
        return None;
    }
    let list = Listing::parse(&c.mempool().ok()?)?;
    let at = Instant::now();
    if cache.source != c.base || cache.generation != generation {
        *cache = Cache {
            source: c.base.clone(),
            generation,
            ..Default::default()
        };
    }
    cache.update(&list, at);
    let mut partial = list.partial;
    let mut hints = Vec::new();
    if fast {
        let mut q = a.incoming.hints.lock();
        let n = q.len().min(WINDOW / 2);
        hints.extend(
            q.drain(..n).filter_map(|(g, addr, id)| {
                (g == generation && Some(addr) == socket).then_some(id)
            }),
        );
    }
    if fast && !a.incoming.hints.lock().is_empty() {
        a.incoming.wake.notify_one();
    }
    let todo = cache.work(&list, &hints, if fast { WINDOW } else { 40 });
    let mut txs = Vec::new();
    let mut included = HashSet::new();
    for id in todo {
        if generation != proxy::generation() {
            return None;
        }
        if fast && (at.elapsed() > Duration::from_secs(1) || proxy::active()) {
            partial = true;
            break;
        }
        match c.pending_tx(&id) {
            Ok(Some(tx)) => {
                // NodeClient validates both the decoding and the requested txid.
                if fast && tx.lock.is_none() && tx.asset.is_none() {
                    included.insert(id);
                    txs.push(tx.clone());
                }
                cache.add(id, tx, at);
            }
            _ => partial = true,
        }
    }
    if fast {
        // Rotate through cached data too, including after a switch or a busy wallet.
        if !cache.raw.is_empty() {
            for _ in 0..cache.raw.len().min(WINDOW - txs.len()) {
                let i = cache.rotation % cache.raw.len();
                cache.rotation = i + 1;
                let (id, tx) = &cache.raw[i];
                if tx.lock.is_none() && tx.asset.is_none() && included.insert(*id) {
                    txs.push(tx.clone());
                }
            }
        }
    } else {
        txs.extend(cache.raw.iter().map(|(_, tx)| tx.clone()));
    }
    partial |= cache.raw.len() < cache.known.len() || (fast && cache.raw.len() > WINDOW);
    if generation != proxy::generation() {
        return None;
    }
    Some(Batch {
        generation,
        pool: (txs, cache.known.keys().copied().collect()),
        partial,
        at,
    })
}

fn loopback(base: &str) -> Option<SocketAddr> {
    let url = base.trim_end_matches('/');
    let addr = url.strip_prefix("http://")?.parse::<SocketAddr>().ok()?;
    (addr.ip().is_loopback() && addr.port() != 0 && format!("http://{addr}") == url).then_some(addr)
}

pub(super) fn endpoint(a: &App) -> Option<SocketAddr> {
    let s = a.settings.try_lock()?.clone();
    if proxied(&s) {
        return None;
    }
    if s.mode == "full" && node::synced() {
        #[cfg(target_os = "macos")]
        if !handoff::eligible(a, &node::own()) {
            return None;
        }
        return loopback(&a.local_node());
    }
    configured(&s, a.network.params().rpc_port)
}

fn configured(s: &Settings, _port: u16) -> Option<SocketAddr> {
    if proxied(s) || !matches!(s.mode.as_str(), "full" | "light") {
        return None;
    }
    let [base] = s.nodes.as_slice() else {
        return None;
    };
    #[cfg(target_os = "macos")]
    if node::is_local(base, _port) {
        return None;
    }
    loopback(base)
}

fn active(a: &App) -> Option<(String, PathBuf)> {
    let reg = a.vault.reg.try_lock()?;
    let e = reg.get(&reg.active)?;
    let open = a.vault.unlocked.lock().contains_key(&e.id);
    if !open || vault::expired(a, &e.id) {
        return None;
    }
    Some((e.id.clone(), a.dir.join(&e.file)))
}

// Verified sync only. Even the normal wallet's automatic re-broadcast cannot
// run here because this source never supplies a complete relay pool.
struct Observer(NodeClient);
impl ChainSource for Observer {
    fn tip_height(&self) -> Result<u64> {
        ChainSource::tip_height(&self.0)
    }
    fn header(&self, h: u64) -> Result<krypton_core::BlockHeader> {
        ChainSource::header(&self.0, h)
    }
    fn compact_blocks(&self, f: u64, c: u32) -> Result<Vec<krypton_light::CompactBlock>> {
        #[cfg(target_os = "macos")]
        anyhow::ensure!(!vault::lock_pending(), "wallet locking");
        ChainSource::compact_blocks(&self.0, f, c)
    }
    fn frontier(&self, h: u64) -> Result<krypton_core::tree::Frontier> {
        ChainSource::frontier(&self.0, h)
    }
    fn witness(&self, p: u64) -> Result<(Vec<krypton_crypto::Digest>, krypton_crypto::Digest)> {
        ChainSource::witness(&self.0, p)
    }
    fn submit(&self, _: &Transaction) -> Result<Hash32> {
        anyhow::bail!("read-only node observer")
    }
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&krypton_core::BlockHeader>,
    ) -> Result<Option<krypton_core::BlockHeader>> {
        ChainSource::verified_tip(&self.0, params, pow, known)
    }
    fn header_in(
        &self,
        h: &krypton_core::BlockHeader,
        tip: &krypton_core::BlockHeader,
    ) -> Result<bool> {
        ChainSource::header_in(&self.0, h, tip)
    }
    fn tip_work(&self, tip: &krypton_core::BlockHeader) -> Result<Option<u128>> {
        ChainSource::tip_work(&self.0, tip)
    }
}

fn near_extension(height: u64, tip: u64) -> bool {
    (1..=16).contains(&tip.saturating_sub(height))
}

fn refresh(a: &App, addr: SocketAddr) -> Result<()> {
    let Some((id, path)) = active(a) else {
        return Ok(());
    };
    if endpoint(a) != Some(addr) {
        return Ok(());
    }
    let generation = proxy::generation();
    let c = NodeClient::loopback(addr)?
        .guard_route(move || !proxy::active() && proxy::generation() == generation);
    let info = c.info()?;
    anyhow::ensure!(
        info.network == a.network.as_str()
            && info.chain_id == a.network.params().chain_id
            && info.genesis
                == hex::encode(krypton_core::consensus::genesis_block(&a.network.params()).hash()),
        "wrong network"
    );
    #[cfg(target_os = "macos")]
    if a.settings.lock().mode == "full" && node::synced() {
        let own = node::own();
        if !own
            .anchor
            .is_some_and(|anchor| handoff::agrees(a.network, &c, &info, anchor, &own))
        {
            return Ok(());
        }
    }
    let batch = fetch(a, &c, Some(addr)).context("pool unavailable")?;
    if endpoint(a) != Some(addr) || active(a).as_ref() != Some(&(id.clone(), path.clone())) {
        return Ok(());
    }
    let Some(mut g) = a.wallet.try_lock() else {
        return Ok(());
    };
    let Some(w) = g.as_mut().filter(|w| w.path() == path) else {
        return Ok(());
    };
    // Keep fork recovery and long catch-up on ordinary sync. A received
    // block is only a hint to ask whether our verified tip is still present.
    let anchor = w.verified_anchor();
    if anchor.is_none_or(|(h, hash)| h != info.height || hex::encode(hash) != info.tip) {
        if let Some((height, hash)) = anchor {
            if !near_extension(height, info.height) || c.header(height)?.hash() != hash {
                return Ok(());
            }
        } else if info.height > 16 {
            return Ok(());
        }
        w.sync(&Observer(c), |_, _| {})?;
    }
    if generation != proxy::generation() || proxy::active() || vault::expired(a, &id) {
        return Ok(());
    }
    let synced = w
        .verified_anchor()
        .is_some_and(|(h, hash)| h == info.height && hex::encode(hash) == info.tip);
    let changed = batch.observe(a, w, true, synced);
    if changed || anchor != w.verified_anchor() {
        a.vault.note(&id, w);
        snapshot(w);
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Hint {
    Block,
    Tx(Hash32),
}
fn hint(text: &str) -> Option<Hint> {
    let data: Value = serde_json::from_str(text).ok()?;
    match data["type"].as_str()? {
        "block" => Some(Hint::Block),
        "tx" => Some(Hint::Tx(txid(&data["txid"])?)),
        _ => None,
    }
}

async fn listen(a: &App, addr: SocketAddr) -> Result<()> {
    let generation = proxy::generation();
    if proxy::active() || endpoint(a) != Some(addr) {
        return Ok(());
    }
    let cfg = WebSocketConfig::default()
        .max_frame_size(Some(8192))
        .max_message_size(Some(8192));
    // Literal loopback socket. No DNS, proxy, redirect, or wallet identifiers.
    let (mut ws, _) = timeout(Duration::from_secs(2), async {
        let tcp = tokio::net::TcpStream::connect(addr).await?;
        tokio_tungstenite::client_async_with_config(format!("ws://{addr}/v1/ws"), tcp, Some(cfg))
            .await
    })
    .await??;
    let m = &a.incoming;
    m.wake.notify_one();
    while generation == proxy::generation() && endpoint(a) == Some(addr) && active(a).is_some() {
        match timeout(Duration::from_secs(2), ws.next()).await {
            Err(_) => continue,
            Ok(Some(Ok(Message::Text(t)))) => {
                let Some(event) = hint(t.as_str()) else {
                    continue;
                };
                if let Hint::Tx(id) = event {
                    let mut hints = m.hints.lock();
                    if hints.len() == WINDOW {
                        hints.pop_front();
                    }
                    hints.push_back((generation, addr, id));
                }
                m.wake.notify_one();
            }
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => break,
            _ => {}
        }
    }
    Ok(())
}

pub(super) async fn run(a: Arc<App>) {
    let listener = async {
        let mut delay = 1;
        loop {
            if let Some(addr) = endpoint(&a).filter(|_| active(&a).is_some()) {
                let _ = listen(&a, addr).await;
                a.incoming.hints.lock().clear();
                sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(8);
            } else {
                delay = 1;
                sleep(Duration::from_secs(1)).await;
            }
        }
    };
    let scanner = async {
        loop {
            let _ = timeout(FALLBACK, a.incoming.wake.notified()).await;
            sleep(Duration::from_millis(300)).await;
            if let Some(addr) = endpoint(&a).filter(|_| active(&a).is_some()) {
                let app = a.clone();
                let _ = blocking(move || refresh(&app, addr)).await;
            }
        }
    };
    tokio::join!(listener, scanner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observer_has_only_one_literal_direct_local_endpoint() {
        let mut s: Settings =
            serde_json::from_value(json!({"mode":"light","nodes":["http://127.0.0.1:41010/"]}))
                .unwrap();
        assert_eq!(
            configured(&s, 30334),
            Some("127.0.0.1:41010".parse().unwrap())
        );
        assert!(loopback("http://[::1]:41010").is_some());
        for invalid in [
            "https://127.0.0.1:41010",
            "http://127.0.0.1:41010/extra",
            "http://127.0.0.1:41010?x",
            "http://127.0.0.1:41010@192.0.2.1:80",
            "http://localhost:41010",
            "http://127.0.0.1:0",
            "http://[::]:41010",
            "http://192.0.2.1:41010",
            "",
        ] {
            assert!(loopback(invalid).is_none());
        }
        s.proxy = Some("socks5h://127.0.0.1:9050".into());
        assert!(configured(&s, 30334).is_none());
        s.proxy = None;
        s.nodes.push("https://example.invalid".into());
        assert!(configured(&s, 30334).is_none());
    }

    #[test]
    fn short_observer_does_not_drive_rollbacks_or_catchup() {
        assert!(!near_extension(100, 99));
        assert!(!near_extension(100, 100));
        assert!(near_extension(100, 101));
        assert!(near_extension(100, 116));
        assert!(!near_extension(100, 117));
        assert!(!near_extension(100, u64::MAX));
    }

    #[test]
    fn a_push_never_supplies_an_amount_or_confirmation() {
        let event = json!({"type":"tx","txid":hex::encode([3u8;32]),"amount":999,"confirmed":true});
        assert_eq!(hint(&event.to_string()), Some(Hint::Tx([3; 32])));
        assert_eq!(hint(r#"{"type":"block","height":100}"#), Some(Hint::Block));
        for invalid in [
            r#"{"type":"share"}"#,
            r#"{"type":"tx","txid":"abcd"}"#,
            r#"{"type":"balance","value":999}"#,
            "ignored",
        ] {
            assert_eq!(hint(invalid), None);
        }
    }

    #[test]
    fn invalid_data_does_not_imply_an_empty_pool() {
        let row = json!({"txid":hex::encode([1u8;32])});
        for invalid in [
            Value::Null,
            json!({}),
            json!({"txs":[]}),
            json!({"count":0,"txs":[row]}),
            json!({"count":1,"txs":[{"txid":"1234"}]}),
            json!({"count":2,"txs":[row,row]}),
        ] {
            assert!(Listing::parse(&invalid).is_none());
        }
        let empty = Listing::parse(&json!({"count":0,"txs":[]})).unwrap();
        assert!(!empty.partial);
        assert!(empty.ids.is_empty());
    }

    #[test]
    fn truncated_samples_keep_known_ids_and_probe_only_local_hints() {
        let mut c = Cache::default();
        let first = Listing {
            ids: vec![[1; 32]],
            partial: false,
        };
        let now = Instant::now();
        c.update(&first, now);
        assert_eq!(c.work(&first, &[[9; 32]], WINDOW), vec![[1; 32]]);
        let partial =
            Listing::parse(&json!({"count":501,"txs":[{"txid":hex::encode([2u8;32])}]})).unwrap();
        c.update(&partial, now);
        assert!(c.known.contains_key(&[1; 32]));
        assert_eq!(
            c.work(&partial, &[[9; 32], [9; 32]], WINDOW),
            vec![[9; 32], [2; 32]]
        );
        assert!(!c.known.contains_key(&[9; 32]));
        c.update(&partial, now + Duration::from_secs(121));
        assert!(!c.known.contains_key(&[1; 32]));
        c.update(
            &Listing {
                ids: vec![],
                partial: false,
            },
            now + Duration::from_secs(122),
        );
        assert!(c.known.is_empty());
    }

    #[test]
    fn overlapping_samples_do_not_evict_unlisted_receipts() {
        let mut cache = Cache::default();
        let now = Instant::now();
        let ids: Vec<_> = (0..MAX_IDS)
            .map(|i| {
                let mut id = [0; 32];
                id[..8].copy_from_slice(&(i as u64).to_le_bytes());
                id
            })
            .collect();
        cache.update(
            &Listing {
                ids: ids.clone(),
                partial: false,
            },
            now,
        );
        cache.update(
            &Listing {
                ids: ids[..500].to_vec(),
                partial: true,
            },
            now,
        );
        assert_eq!(cache.known.len(), MAX_IDS);
    }

    #[test]
    fn failed_first_page_does_not_starve_later_ids() {
        let mut c = Cache::default();
        let list = Listing {
            ids: (0..500u32)
                .map(|n| {
                    let mut id = [0; 32];
                    id[..4].copy_from_slice(&n.to_le_bytes());
                    id
                })
                .collect(),
            partial: false,
        };
        c.update(&list, Instant::now());
        let mut requested = HashSet::new();
        for _ in 0..13 {
            let todo = c.work(&list, &[], 40);
            assert_eq!(todo.len(), 40);
            requested.extend(todo);
        }
        assert_eq!(requested.len(), 500);
    }

    #[test]
    fn stale_or_previous_session_readings_must_not_populate_the_wallet() {
        let mut r = Reading {
            path: "temporary".into(),
            fp: "temp".into(),
            at: Instant::now() - Duration::from_secs(3),
            generation: proxy::generation(),
            local: true,
            partial: false,
            incoming: json!([]),
            balance: Value::Null,
            height: None,
        };
        assert!(r.age(Duration::from_secs(2)).is_none());
        assert!(r.age(Duration::from_secs(10)).is_some());
        assert!(r.fresh(Duration::from_secs(19)));
        assert!(!r.fresh(Duration::from_secs(20)));
        r.local = false;
        assert!(r.fresh(Duration::from_secs(59)));
        assert!(!r.fresh(Duration::from_secs(60)));
        r.generation = r.generation.wrapping_add(1);
        assert!(!r.fresh(Duration::ZERO));
    }
}
