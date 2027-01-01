//! Several wallets side by side.
//!
//! A registry (`wallets.json`) lists the wallet files; each file is encrypted with its
//! own password. One wallet is *active* (it sends, receives and is shown on the Wallet
//! tab); others may be unlocked too so the app can show a total. Every unlock lasts the
//! time the owner chose (24 hours unless changed), then the wallet locks and needs its
//! password again. Locking never stops a running miner, which only needs a public address.

use super::*;
use anyhow::{bail, ensure};
use krypton_wallet_core::Balance;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// How long an unlock lasts unless the owner chose otherwise under Security.
pub const UNLOCK_TTL: Duration = Duration::from_secs(24 * 3600);
/// What the owner may choose, in hours: 1 hour, 24 hours, 1 week, or 0 (never: the wallet
/// stays unlocked until it is locked by hand or the app ends).
pub const LOCK_CHOICES: [u64; 4] = [1, 24, 168, 0];
/// The longest a wallet stays unlocked past its time because coins of it are in a swap
/// contract that only it can claim or refund (locked, it could lose them).
pub const STAKE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// The chosen time of an unlock in seconds, 0 for never.
static LOCK_SECS: AtomicU64 = AtomicU64::new(UNLOCK_TTL.as_secs());

/// How long an unlock lasts now; `None` when wallets never lock by themselves.
pub fn unlock_ttl() -> Option<Duration> {
    match LOCK_SECS.load(Ordering::Relaxed) {
        0 => None,
        s => Some(Duration::from_secs(s)),
    }
}

/// The chosen time of an unlock in hours, 0 for never.
pub fn unlock_hours() -> u64 {
    LOCK_SECS.load(Ordering::Relaxed) / 3600
}

/// The hours the plain settings file asks for: 1 or 24 only (anything else: 24). Any program
/// of this user can write that file, so a longer time is never taken from it: see
/// [`long_choice`].
pub fn lock_choice(h: Option<u64>) -> u64 {
    h.filter(|h| *h == 1).unwrap_or(UNLOCK_TTL.as_secs() / 3600)
}

/// Where a longer time (1 week, or never) is kept: in the encrypted file of the wallet whose
/// password confirmed it, so it applies only while that wallet is the active one and open.
pub const LONG_LOCK_KEY: &str = "auto_lock_hours";

/// A longer time a wallet file holds: 168 or 0, nothing else.
pub fn long_choice(v: Option<&serde_json::Value>) -> Option<u64> {
    v.and_then(|v| v.as_u64()).filter(|h| *h == 168 || *h == 0)
}

/// Applies the time that counts now: the longer one kept in the active wallet's file while
/// that wallet is open (`active`), otherwise the one of the settings file.
pub fn apply_lock_choice(app: &App, active: Option<&Wallet>) {
    let short = lock_choice(app.settings.lock().lock_hours);
    let long = active.and_then(|w| long_choice(w.app_data(LONG_LOCK_KEY)));
    set_unlock_hours(app, long.unwrap_or(short));
}

/// [`apply_lock_choice`] with whatever wallet is active and open now (waiting a moment for a
/// sync that holds it; if it stays busy, the settings file's time counts until the next look).
pub fn reapply_lock_choice(app: &App) {
    match app.wallet.try_lock_for(Duration::from_secs(2)) {
        Some(g) => apply_lock_choice(app, g.as_ref()),
        None => apply_lock_choice(app, None),
    }
}

/// How long a wallet may stay unlocked in all with `base` as the chosen time: past it while
/// a swap of it holds the lock back, up to [`STAKE_TTL`].
fn ttl_with(base: Option<Duration>, held: bool) -> Option<Duration> {
    let base = base?;
    Some(if held { base.max(STAKE_TTL) } else { base })
}

/// When a wallet was unlocked. The monotonic clock may stop while the computer sleeps,
/// so the wall clock is kept too and whichever shows more time wins.
#[derive(Clone, Copy, PartialEq)]
pub struct Since {
    mono: Instant,
    wall: SystemTime,
}

impl Since {
    pub fn now() -> Self {
        Since {
            mono: Instant::now(),
            wall: SystemTime::now(),
        }
    }
    pub fn elapsed(&self) -> Duration {
        let wall = self.wall.elapsed().unwrap_or(Duration::ZERO);
        self.mono.elapsed().max(wall)
    }
    /// As if unlocked `d` ago.
    fn ago(d: Duration) -> Self {
        Since {
            mono: Instant::now().checked_sub(d).unwrap_or_else(Instant::now),
            wall: SystemTime::now()
                .checked_sub(d)
                .unwrap_or_else(SystemTime::now),
        }
    }
}
const REGISTRY: &str = "wallets.json";

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// Path relative to the network directory.
    pub file: String,
    #[serde(default)]
    pub created: u64,
    /// Truncated hash of the address, so a phrase is not added twice even while its
    /// wallet is locked.
    #[serde(default)]
    pub fp: String,
    /// The wallet's public receiving address, so payments between this app's own wallets
    /// work even while the recipient is locked and its short form is unpublished.
    #[serde(default)]
    pub addr: String,
    /// All outstanding work, including passive watches. Automatic updates wait for this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work: bool,
    /// Last observation while open. Older registries cannot distinguish active swaps
    /// from background work. Never use this display hint for a safety decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    swap_attention: Option<bool>,
}

#[derive(Clone, Copy)]
struct ObservedWork {
    any: bool,
    swap_attention: bool,
}

impl Entry {
    pub fn swap_attention(&self) -> Option<bool> {
        if self.work {
            self.swap_attention
        } else {
            Some(false)
        }
    }

    fn record_work(&mut self, observed: ObservedWork) -> bool {
        let hint = observed.any.then_some(observed.swap_attention);
        if self.work == observed.any && self.swap_attention == hint {
            return false;
        }
        self.work = observed.any;
        self.swap_attention = hint;
        true
    }
}

/// Stores the public address of the registered wallet with fingerprint `fp`.
pub fn remember_addr(app: &App, fp: &str, addr: &str) {
    let mut reg = app.vault.reg.lock();
    if let Some(e) = reg.wallets.iter_mut().find(|e| e.fp == fp)
        && e.addr != addr
    {
        e.addr = addr.to_string();
        let _ = reg.save(&app.dir);
    }
}

/// The full address of one of this app's wallets whose short form has id `id`.
pub fn own_address(app: &App, id: &[u8]) -> Option<String> {
    let reg = app.vault.reg.lock().clone();
    reg.wallets
        .iter()
        .filter(|e| !e.addr.is_empty())
        .find(|e| Address::decode(&e.addr).is_ok_and(|a| a.short_id().as_slice() == id))
        .map(|e| e.addr.clone())
}

pub fn fingerprint(w: &Wallet) -> String {
    address_fingerprint(&w.address().encode())
}

fn address_fingerprint(encoded: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(format!("Krypton/wallet-fingerprint/{}", encoded.trim()));
    hex::encode(&h[..12])
}

/// Name of the registered wallet with this encoded address, if known. For display only:
/// `wallets.json` is a plain file another program can write (see `resume`).
#[cfg(not(target_os = "macos"))]
pub fn name_for_address(app: &App, encoded: &str) -> Option<String> {
    registered(&app.vault.reg.lock(), encoded).map(|e| e.name.clone())
}

#[cfg(any(test, not(target_os = "macos")))]
fn registered<'a>(reg: &'a Registry, encoded: &str) -> Option<&'a Entry> {
    let fp = address_fingerprint(encoded);
    reg.wallets.iter().find(|e| !e.fp.is_empty() && e.fp == fp)
}

/// Records the fingerprint and public address of a wallet that predates them
/// (e.g. a migrated one).
pub fn remember_fp(app: &App, id: &str, w: &Wallet) {
    let fp = fingerprint(w);
    let addr = w.address().encode();
    let mut reg = app.vault.reg.lock();
    if let Some(e) = reg.wallets.iter_mut().find(|e| e.id == id)
        && (e.fp != fp || e.addr != addr)
    {
        e.fp = fp;
        e.addr = addr;
        let _ = reg.save(&app.dir);
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Registry {
    pub active: String,
    pub wallets: Vec<Entry>,
}

impl Registry {
    /// Loads the registry; an installation from before multi-wallet support becomes a
    /// registry with its single wallet, unchanged on disk.
    pub fn load(dir: &Path) -> Self {
        if let Ok(b) = std::fs::read(dir.join(REGISTRY))
            && let Ok(r) = serde_json::from_slice::<Registry>(&b)
        {
            return r;
        }
        if dir.join("wallet.krypton").exists() {
            return Registry {
                active: "main".into(),
                wallets: vec![Entry {
                    id: "main".into(),
                    name: "Main wallet".into(),
                    file: "wallet.krypton".into(),
                    created: 0,
                    fp: String::new(),
                    addr: String::new(),
                    work: false,
                    swap_attention: None,
                }],
            };
        }
        Registry::default()
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        let tmp = dir.join(format!("{REGISTRY}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, dir.join(REGISTRY))?;
        Ok(())
    }
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.wallets.iter().find(|e| e.id == id)
    }
}

#[derive(Clone, Serialize)]
pub struct Cached {
    pub balance: Balance,
    pub short: String,
    pub synced: Option<u64>,
    /// Payments to this wallet waiting in the mempool.
    pub incoming: u64,
}

#[derive(Default)]
pub struct Vault {
    pub reg: Mutex<Registry>,
    /// Unlocked wallets other than the active one.
    pub others: Mutex<HashMap<String, Wallet>>,
    /// When each unlocked wallet (active included) was unlocked.
    pub unlocked: Mutex<HashMap<String, Since>>,
    /// Last known balance of every wallet seen unlocked during this session.
    pub cache: Mutex<HashMap<String, Cached>>,
    /// Wallets temporarily taken out of `others` by the background sync.
    pub syncing: Mutex<HashSet<String>>,
    /// Wallets with a swap in progress or an open offer (closing the window keeps the app
    /// running for them).
    pub hold: Mutex<HashSet<String>>,
    /// Wallets with coins in a swap contract that only they can finish: the automatic lock
    /// waits for the swap (up to [`STAKE_TTL`]).
    pub stake: Mutex<HashSet<String>>,
    /// Save the broad work flag and the display hint from the same observation.
    work: Mutex<HashMap<String, ObservedWork>>,
}

impl Vault {
    pub fn new(dir: &Path) -> Self {
        Vault {
            reg: Mutex::new(Registry::load(dir)),
            ..Default::default()
        }
    }
    pub fn path(&self, dir: &Path, id: &str) -> Option<PathBuf> {
        self.reg.lock().get(id).map(|e| dir.join(&e.file))
    }
    pub fn active_id(&self) -> String {
        self.reg.lock().active.clone()
    }
    pub fn note(&self, id: &str, w: &Wallet) {
        self.cache.lock().insert(
            id.to_string(),
            Cached {
                balance: w.balance(),
                short: w.address().short(),
                synced: w.synced_height(),
                incoming: w.incoming().iter().map(|i| i.value).sum(),
            },
        );
    }
    pub fn set_hold(&self, id: &str, busy: bool) {
        let mut h = self.hold.lock();
        if busy {
            h.insert(id.to_string());
        } else {
            h.remove(id);
        }
    }
    /// Records what a wallet has going on after a round of its swaps and offers.
    pub fn note_work(&self, id: &str, w: &Wallet) {
        let busy = crate::swaps::busy(w);
        self.set_hold(id, busy);
        let stake = crate::swaps::at_stake(w);
        let observed = ObservedWork {
            any: crate::swaps::has_work(w),
            // A finished stage can still owe a claim or refund. Keep these visible
            // even when there are no unfinished swaps, unlike an idle board watch.
            swap_attention: stake || (busy && crate::swaps::active_count(w) > 0),
        };
        self.work.lock().insert(id.to_string(), observed);
        let mut s = self.stake.lock();
        if stake {
            s.insert(id.to_string());
        } else {
            s.remove(id);
        }
    }
    /// Whether the automatic lock of `id` is waiting for one of its swaps.
    pub fn held(&self, id: &str) -> bool {
        self.stake.lock().contains(id)
    }
    /// How long `id` may stay unlocked in all; `None`: until it is locked by hand.
    fn ttl(&self, id: &str) -> Option<Duration> {
        ttl_with(unlock_ttl(), self.held(id))
    }
    /// Seconds until `id` locks itself, `u64::MAX` when it never does; `None` while locked.
    pub fn locks_in(&self, id: &str) -> Option<u64> {
        let since = self.unlocked.lock().get(id).copied()?;
        let Some(base) = unlock_ttl() else {
            return Some(u64::MAX);
        };
        let e = since.elapsed();
        let ttl = if e < base { Some(base) } else { self.ttl(id) };
        Some(ttl.map_or(u64::MAX, |t| t.saturating_sub(e).as_secs()))
    }
}

/// Sets how long an unlock lasts (one of [`LOCK_CHOICES`]) for every wallet, the open ones
/// included. A shorter time never gives an open wallet more time than it had left; a longer
/// one counts from when each was unlocked.
fn set_unlock_hours(app: &App, hours: u64) {
    let hours = if LOCK_CHOICES.contains(&hours) {
        hours
    } else {
        UNLOCK_TTL.as_secs() / 3600
    };
    let before = unlock_ttl();
    LOCK_SECS.store(hours * 3600, Ordering::Relaxed);
    let after = unlock_ttl();
    let held: HashSet<String> = app.vault.stake.lock().clone();
    let mut open = app.vault.unlocked.lock();
    for (id, since) in open.iter_mut() {
        let h = held.contains(id);
        let Some(new) = ttl_with(after, h) else {
            continue;
        };
        let old = ttl_with(before, h);
        if old.is_none_or(|old| new < old) {
            let e = since.elapsed();
            let left = old.map_or(new, |old| old.saturating_sub(e).min(new));
            *since = Since::ago(new - left);
        }
    }
}

fn valid_name(n: &str) -> Result<String> {
    let n = n.trim();
    ensure!(!n.is_empty(), "give the wallet a name");
    ensure!(
        n.chars().count() <= 40,
        "use at most 40 characters for the name"
    );
    ensure!(
        !n.chars().any(|c| c.is_control()),
        "the name contains invalid characters"
    );
    Ok(n.to_string())
}

/// Writes down which wallets have swap work ([`Entry::work`]), where it changed. Called
/// with no wallet lock held (the registry comes first in the lock order).
pub fn save_work(app: &App) {
    let seen: Vec<_> = app.vault.work.lock().drain().collect();
    if seen.is_empty() {
        return;
    }
    let mut reg = app.vault.reg.lock();
    let mut changed = false;
    for (id, work) in seen {
        if let Some(e) = reg.wallets.iter_mut().find(|e| e.id == id) {
            changed |= e.record_work(work);
        }
    }
    if changed {
        let _ = reg.save(&app.dir);
    }
}

/// Whether any wallet of this app, open or locked, has a swap or offer not finished.
pub fn any_work(app: &App) -> bool {
    app.vault.reg.lock().wallets.iter().any(|e| e.work)
        || app.vault.work.lock().values().any(|w| w.any)
}

// A first sync can take many minutes. Let a lock request interrupt the scan
// between batches instead of keeping the wallet unlocked until the tip.
// Count simultaneous requests so an earlier completion can't clear a later one.
#[cfg(target_os = "macos")]
mod locking {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    pub struct Request;
    impl Request {
        pub fn start() -> Self {
            WAITING.fetch_add(1, Ordering::AcqRel);
            Self
        }
    }
    impl Drop for Request {
        fn drop(&mut self) {
            WAITING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    pub fn pending() -> bool {
        WAITING.load(Ordering::Acquire) != 0
    }
    #[test]
    fn overlapping_requests_keep_sync_paused() {
        let a = Request::start();
        let b = Request::start();
        drop(a);
        assert!(pending());
        drop(b);
        assert!(!pending());
    }
}
#[cfg(target_os = "macos")]
pub use locking::pending as lock_pending;

/// Locks one wallet (active or not). The miner keeps running.
pub fn lock_wallet(app: &App, id: &str) {
    #[cfg(target_os = "macos")]
    let _request = locking::Request::start();
    crate::locks::forget_words();
    if app.vault.active_id() == id {
        // Clear the wallet before dropping its unlock record, so `expired` keeps
        // refusing it while we wait for a running sync to let go of it.
        crate::board::stop::clear();
        *app.wallet.lock() = None;
        crate::board::stop::clear();
        *app.account.lock() = None;
        app.vault.unlocked.lock().remove(id);
        app.vault.set_hold(id, false);
        app.vault.stake.lock().remove(id);
        // A longer time kept in its file no longer counts for the wallets still open.
        apply_lock_choice(app, None);
    } else {
        // `put_back` checks the record, so it goes first here.
        app.vault.unlocked.lock().remove(id);
        app.vault.others.lock().remove(id);
        app.vault.set_hold(id, false);
        app.vault.stake.lock().remove(id);
    }
}

/// Makes `id` the active wallet (it may be locked).
pub fn activate(app: &App, id: &str) -> Result<()> {
    let mut reg = app.vault.reg.lock();
    ensure!(reg.get(id).is_some(), "no such wallet");
    if reg.active == id {
        return Ok(());
    }
    let mut active = app
        .wallet
        .try_lock_for(std::time::Duration::from_secs(3))
        .context("the wallet is busy syncing; try again in a few seconds")?;
    let mut others = app.vault.others.lock();
    crate::board::stop::clear();
    if let Some(w) = active.take() {
        others.insert(reg.active.clone(), w);
    }
    *active = others.remove(id);
    reg.active = id.to_string();
    reg.save(&app.dir)?;
    *app.account.lock() = None;
    crate::locks::forget_words();
    Ok(())
}

/// Returns a wallet the background sync took out of `others`, unless it was locked,
/// removed or made active meanwhile.
pub fn put_back(app: &App, id: &str, w: Wallet) {
    app.vault.syncing.lock().remove(id);
    if !app.vault.unlocked.lock().contains_key(id) || app.vault.reg.lock().get(id).is_none() {
        return;
    }
    if app.vault.active_id() == id {
        let mut a = app.wallet.lock();
        if a.is_none() {
            *a = Some(w);
        }
    } else {
        app.vault.others.lock().insert(id.to_string(), w);
    }
}

/// Whether `id` was unlocked longer ago than the chosen time (it must not be used any
/// more, even before the background task gets to lock it), or longer than [`STAKE_TTL`]
/// while a swap of it holds the lock back.
pub fn expired(app: &App, id: &str) -> bool {
    let since = app.vault.unlocked.lock().get(id).copied();
    since.is_some_and(|t| app.vault.ttl(id).is_some_and(|ttl| t.elapsed() >= ttl))
}

/// Locks every wallet whose time is over, unless coins of it are in a swap contract only
/// it can finish (then when the swap is, or after [`STAKE_TTL`]).
pub fn expire(app: &App) {
    let open: Vec<(String, Since)> = app
        .vault
        .unlocked
        .lock()
        .iter()
        .map(|(id, t)| (id.clone(), *t))
        .collect();
    let due: Vec<String> = open
        .into_iter()
        .filter(|(id, t)| app.vault.ttl(id).is_some_and(|ttl| t.elapsed() >= ttl))
        .map(|(id, _)| id)
        .collect();
    for id in due {
        lock_wallet(app, &id);
    }
}

/// Syncs the unlocked non-active wallets, one at a time, without holding locks the UI needs.
pub fn sync_others(app: &App, src: &Multi, pool: Option<&Pool>) {
    let Ok(tip) = src.tip_height() else { return };
    // Pending incoming payments are checked every round; a full sync only after a block.
    if let Some((txs, live)) = pool {
        for (id, w) in app.vault.others.lock().iter_mut() {
            w.scan_mempool(txs, live);
            app.vault.note(id, w);
            crate::snapshot(w);
        }
    }
    let ids: Vec<String> = app
        .vault
        .others
        .lock()
        .iter()
        .filter(|(_, w)| w.synced_height().is_none_or(|h| h < tip))
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        let Some(mut w) = app.vault.others.lock().remove(&id) else {
            continue;
        };
        app.vault.syncing.lock().insert(id.clone());
        let _ = w.sync(src, |_, _| {});
        app.vault.note_work(&id, &w);
        app.vault.note(&id, &w);
        remember_fp(app, &id, &w);
        crate::snapshot(&w);
        put_back(app, &id, w);
    }
    // Swaps and offers of every unlocked wallet advance too, not only the active one's
    // (so two wallets of this computer can even trade with each other).
    let txs = pool.map(|p| p.0.as_slice()).unwrap_or(&[]);
    let busy: Vec<String> = app
        .vault
        .others
        .lock()
        .iter()
        .filter(|(_, w)| crate::swaps::has_work(w))
        .map(|(id, _)| id.clone())
        .collect();
    for id in busy {
        let Some(mut w) = app.vault.others.lock().remove(&id) else {
            continue;
        };
        app.vault.syncing.lock().insert(id.clone());
        crate::swaps::tick(app, &mut w, src, txs);
        app.vault.note_work(&id, &w);
        crate::snapshot(&w);
        put_back(app, &id, w);
    }
    save_work(app);
}

/// The quick board round for the other unlocked wallets.
pub fn quick_others(app: &App, src: &Multi) {
    let busy: Vec<String> = app
        .vault
        .others
        .lock()
        .iter()
        .filter(|(_, w)| crate::board::quick_work(w))
        .map(|(id, _)| id.clone())
        .collect();
    for id in busy {
        let Some(mut w) = app.vault.others.lock().remove(&id) else {
            continue;
        };
        app.vault.syncing.lock().insert(id.clone());
        crate::swaps::quick(app, &mut w, src);
        crate::snapshot(&w);
        put_back(app, &id, w);
    }
}

// ---- HTTP handlers ----

pub async fn list(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let reg = app.vault.reg.lock().clone();
    let cache = app.vault.cache.lock().clone();
    let unlocked = app.vault.unlocked.lock().clone();
    let mut total = Balance::default();
    let mut counted = 0;
    let wallets: Vec<Value> = reg
        .wallets
        .iter()
        .map(|e| {
            let c = cache.get(&e.id);
            if let Some(c) = c {
                total.spendable += c.balance.spendable;
                total.pending += c.balance.pending;
                total.immature += c.balance.immature;
                total.total += c.balance.total;
                counted += 1;
            }
            let open = unlocked.contains_key(&e.id);
            json!({
                "id": e.id,
                "name": e.name,
                "active": e.id == reg.active,
                "unlocked": open,
                "locks_in": app.vault.locks_in(&e.id),
                "held": open && app.vault.held(&e.id),
                "balance": c.map(|c| c.balance),
                "balance_is_last_known": c.is_some() && !open,
                "short": c.map(|c| c.short.clone()),
                "synced": c.and_then(|c| c.synced),
                "incoming": c.map(|c| c.incoming).unwrap_or(0),
            })
        })
        .collect();
    Json(json!({
        "active": reg.active,
        "wallets": wallets,
        "total": total,
        "counted": counted,
        "unknown": reg.wallets.len() - counted,
        "unlock_hours": unlock_hours(),
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct AddReq {
    pub name: String,
    pub password: String,
    pub mnemonic: Option<String>,
    pub birthday: Option<u64>,
    /// The open wallet's password, once there is a wallet (see [`add`]).
    #[serde(default)]
    pub owner_password: String,
}

/// Adds a wallet (new or restored) with its own password. The first wallet becomes
/// the active "main" wallet at the classic path. Once there is a wallet, adding another
/// is confirmed with the open wallet's password: a wallet added here can be made the one
/// that receives payments and mining rewards, so the session token alone must not do it.
pub async fn add(State(app): S, h: HeaderMap, Json(r): Json<AddReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        if !a.vault.reg.lock().wallets.is_empty() {
            ensure!(
                a.wallet.lock().is_some(),
                "unlock your wallet first: adding a wallet is confirmed with its password"
            );
            crate::confirm_password(&a, &r.owner_password)?;
        }
        let name = valid_name(&r.name)?;
        // The file opens with this password alone: a stolen file can only be attacked by
        // guessing it, so new wallets need a strong one.
        let st = krypton_wallet_core::password::strength(&r.password);
        ensure!(st.ok, "{}", st.hint);
        let restoring = r.mnemonic.as_deref().is_some_and(|m| !m.trim().is_empty());
        let legacy = restoring && keys::is_legacy(r.mnemonic.as_deref().unwrap_or_default());
        let m = if restoring {
            let m = r.mnemonic.as_deref().unwrap_or_default();
            keys::validate_mnemonic(m)?;
            keys::normalize(m)?
        } else {
            keys::new_mnemonic()
        };
        let birthday = if restoring {
            r.birthday.unwrap_or(0)
        } else {
            Multi(a.sources()?).tip_height().unwrap_or(0)
        };
        let first = a.vault.reg.lock().wallets.is_empty();
        let (id, file) = if first {
            ("main".to_string(), "wallet.krypton".to_string())
        } else {
            let reg = a.vault.reg.lock();
            let mut id = hex::encode(rand::random::<[u8; 4]>());
            while reg.get(&id).is_some() {
                id = hex::encode(rand::random::<[u8; 4]>());
            }
            let file = format!("wallets/{id}.krypton");
            (id, file)
        };
        let path = a.dir.join(&file);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let w = Wallet::create(
            &path,
            &r.password,
            &m,
            "",
            a.network,
            birthday,
            Argon2Params::STRONG,
        )?;
        let me = w.address();
        let fp = fingerprint(&w);
        let duplicate = a.vault.reg.lock().wallets.iter().any(|e| e.fp == fp)
            || a.wallet.lock().iter().any(|o| o.address() == me)
            || a.vault.others.lock().values().any(|o| o.address() == me);
        if duplicate {
            let _ = std::fs::remove_file(&path);
            bail!("this recovery phrase is already open as another wallet");
        }
        a.vault.note(&id, &w);
        {
            let mut reg = a.vault.reg.lock();
            reg.wallets.push(Entry {
                id: id.clone(),
                name,
                file,
                created: krypton_core::now(),
                fp,
                addr: me.encode(),
                work: false,
                swap_attention: None,
            });
            if first {
                reg.active = id.clone();
            }
            reg.save(&a.dir)?;
        }
        a.vault.unlocked.lock().insert(id.clone(), Since::now());
        if first {
            *a.wallet.lock() = Some(w);
        } else {
            a.vault.others.lock().insert(id.clone(), w);
        }
        Ok(if restoring {
            json!({"id": id, "legacy": legacy})
        } else {
            json!({"id": id, "mnemonic": m.as_str()})
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct IdReq {
    id: String,
    password: Option<String>,
    name: Option<String>,
}

// Secrets from requests are wiped from memory once handled.
impl Drop for AddReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
        self.owner_password.zeroize();
        if let Some(m) = self.mnemonic.as_mut() {
            m.zeroize();
        }
    }
}
impl Drop for IdReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        if let Some(p) = self.password.as_mut() {
            p.zeroize();
        }
    }
}

pub async fn unlock_one(State(app): S, h: HeaderMap, Json(r): Json<IdReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let path = a.vault.path(&a.dir, &r.id).context("no such wallet")?;
        let pw = r.password.as_deref().unwrap_or("");
        let w = crate::password_check(|| Wallet::open(&path, pw))?;
        let weak = !krypton_wallet_core::password::strength(pw).ok;
        remember_fp(&a, &r.id, &w);
        a.vault.note(&r.id, &w);
        a.vault.unlocked.lock().insert(r.id.clone(), Since::now());
        if a.vault.active_id() == r.id {
            apply_lock_choice(&a, Some(&w));
            *a.wallet.lock() = Some(w);
        } else {
            a.vault.others.lock().insert(r.id.clone(), w);
        }
        Ok(weak)
    })
    .await
    {
        Ok(weak) => Json(json!({"ok": true, "weak_password": weak})).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct PasswordReq {
    id: String,
    old: String,
    new: String,
}

impl Drop for PasswordReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.old.zeroize();
        self.new.zeroize();
    }
}

/// Changes a wallet's password: checks the old one against the file, then re-encrypts
/// the file under the new one with a fresh salt. Works for open and locked wallets.
pub async fn change_password(State(app): S, h: HeaderMap, Json(r): Json<PasswordReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let st = krypton_wallet_core::password::strength(&r.new);
        ensure!(st.ok, "{}", st.hint);
        ensure!(
            r.new != r.old,
            "the new password is the same as the old one"
        );
        let path = a.vault.path(&a.dir, &r.id).context("no such wallet")?;
        // The old password must open the file as it is on disk.
        crate::password_check(|| krypton_wallet_core::file::FileKey::open(&path, &r.old)).map_err(
            |e| {
                if format!("{e:#}").contains("wrong password") {
                    anyhow::anyhow!("the current password is wrong")
                } else {
                    e
                }
            },
        )?;
        // Change the open copy if there is one: it would otherwise save under the old key.
        {
            let mut g = a.wallet.lock();
            if let Some(w) = g.as_mut()
                && w.path() == path.as_path()
            {
                crate::board::stop::clear();
                return w.change_password(&r.new, Argon2Params::STRONG);
            }
        }
        if let Some(w) = a.vault.others.lock().get_mut(&r.id)
            && w.path() == path.as_path()
        {
            return w.change_password(&r.new, Argon2Params::STRONG);
        }
        anyhow::ensure!(
            !a.vault.syncing.lock().contains(&r.id),
            "the wallet is busy syncing; try again in a few seconds"
        );
        let mut w = Wallet::open(&path, &r.old)?;
        w.change_password(&r.new, Argon2Params::STRONG)
    })
    .await
    {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct StrengthReq {
    password: String,
}

impl Drop for StrengthReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// Strength of a candidate password (for the meter while typing; nothing is stored).
pub async fn password_strength(
    State(app): S,
    h: HeaderMap,
    Json(r): Json<StrengthReq>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    Json(krypton_wallet_core::password::strength(&r.password)).into_response()
}

pub async fn lock_one(State(app): S, h: HeaderMap, Json(r): Json<IdReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let _ = tokio::task::spawn_blocking(move || lock_wallet(&a, &r.id)).await;
    Json(json!({"ok": true})).into_response()
}

pub async fn lock_all(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let ids: Vec<String> = a.vault.unlocked.lock().keys().cloned().collect();
        for id in ids {
            lock_wallet(&a, &id);
        }
    })
    .await;
    Json(json!({"ok": true})).into_response()
}

pub async fn use_wallet(State(app): S, h: HeaderMap, Json(r): Json<IdReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    match activate(&app, &r.id) {
        Ok(()) => {
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || reapply_lock_choice(&a)).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => err(e),
    }
}

pub async fn rename(State(app): S, h: HeaderMap, Json(r): Json<IdReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let res = (|| -> Result<()> {
        let name = valid_name(r.name.as_deref().unwrap_or(""))?;
        let mut reg = app.vault.reg.lock();
        let e = reg
            .wallets
            .iter_mut()
            .find(|e| e.id == r.id)
            .context("no such wallet")?;
        e.name = name;
        reg.save(&app.dir)
    })();
    match res {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct RemoveReq {
    id: String,
    password: String,
    /// Overwrite and delete the file (and earlier removed copies of it) instead of
    /// moving it to `removed/`.
    #[serde(default)]
    permanent: bool,
}

impl Drop for RemoveReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// Whether removing wallet `id` would leave something only its file can finish: a swap
/// in progress, an open offer, a deposit to send back or a lock to refund.
fn unfinished(app: &App, id: &str, path: &Path, on_disk: &Wallet) -> Result<bool> {
    if crate::swaps::has_work(on_disk) {
        return Ok(true);
    }
    if app.vault.active_id() == id {
        let g = app
            .wallet
            .try_lock_for(Duration::from_secs(3))
            .context("the wallet is busy; try again in a few seconds")?;
        if let Some(w) = g.as_ref()
            && w.path() == path
        {
            return Ok(crate::swaps::has_work(w));
        }
    }
    Ok(app
        .vault
        .others
        .lock()
        .get(id)
        .is_some_and(crate::swaps::has_work))
}

/// Overwrites a file with zeros before deleting it, so its bytes do not linger on disk
/// in the clear sectors of an ordinary delete (the file is encrypted either way).
fn destroy(path: &Path) -> Result<()> {
    use std::io::Write;
    let len = std::fs::metadata(path)?.len();
    {
        let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
        let zeros = vec![0u8; 64 * 1024];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            f.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        f.sync_all()?;
    }
    std::fs::remove_file(path)?;
    Ok(())
}

/// Removes a wallet from this computer. Its password must open its file, and a wallet with
/// a swap in progress or an offer on the board is refused: only its own file can finish
/// those, refunds included. By default the file moves to `removed/` (the coins stay on the
/// chain, and that file or the 24 words bring the wallet back); `permanent` overwrites and
/// deletes it together with every earlier removed copy, refused while the miner pays it.
pub async fn remove(State(app): S, h: HeaderMap, Json(r): Json<RemoveReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    let res = blocking(move || -> Result<()> {
        let entry = a
            .vault
            .reg
            .lock()
            .get(&r.id)
            .cloned()
            .context("no such wallet")?;
        ensure!(
            !a.vault.syncing.lock().contains(&r.id),
            "the wallet is busy syncing; try again in a few seconds"
        );
        let src = a.dir.join(&entry.file);
        if src.exists() {
            let w = crate::password_check(|| Wallet::open(&src, &r.password)).map_err(|e| {
                if format!("{e:#}").contains("wrong password") {
                    anyhow::anyhow!("the password is wrong")
                } else {
                    e
                }
            })?;
            ensure!(
                !unfinished(&a, &r.id, &src, &w)?,
                "this wallet has a swap in progress or an offer on the board: finish or cancel them first, and wait for any refund. Only this wallet can take its coins back from them"
            );
            #[cfg(not(target_os = "macos"))]
            if r.permanent {
                let mining = a.miner.lock().as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none())
                    && std::fs::read_to_string(a.dir.join("miner-address.txt"))
                        .is_ok_and(|m| m.trim() == w.address().encode());
                ensure!(
                    !mining,
                    "the miner pays this wallet: stop the miner, or start it for another wallet, first"
                );
            }
        }
        lock_wallet(&a, &r.id);
        a.vault.cache.lock().remove(&r.id);
        let bin = a.dir.join("removed");
        if r.permanent {
            if src.exists() {
                destroy(&src)?;
            }
            if let Ok(rd) = std::fs::read_dir(&bin) {
                let prefix = format!("{}-", entry.id);
                for f in rd.flatten() {
                    if f.file_name().to_string_lossy().starts_with(&prefix) {
                        destroy(&f.path())?;
                    }
                }
            }
        } else if src.exists() {
            std::fs::create_dir_all(&bin)?;
            let dst = bin.join(format!(
                "{}-{}-{}.krypton",
                entry.id,
                krypton_core::now(),
                sanitize(&entry.name)
            ));
            std::fs::rename(&src, &dst)?;
        }
        let mut reg = a.vault.reg.lock();
        reg.wallets.retain(|e| e.id != r.id);
        if reg.active == r.id {
            reg.active = reg
                .wallets
                .first()
                .map(|e| e.id.clone())
                .unwrap_or_default();
            let next = reg.active.clone();
            drop(reg);
            let w = a.vault.others.lock().remove(&next);
            apply_lock_choice(&a, w.as_ref());
            *a.wallet.lock() = w;
            crate::board::stop::clear();
            a.vault.reg.lock().save(&a.dir)?;
        } else {
            reg.save(&a.dir)?;
        }
        Ok(())
    })
    .await;
    match res {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct RevealReq {
    id: String,
    password: String,
}

impl Drop for RevealReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// The 24 words of one wallet, open or locked, for its own password.
pub async fn reveal_one(State(app): S, h: HeaderMap, Json(r): Json<RevealReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let path = a.vault.path(&a.dir, &r.id).context("no such wallet")?;
        let w = crate::password_check(|| Wallet::open(&path, &r.password)).map_err(|e| {
            if format!("{e:#}").contains("wrong password") {
                anyhow::anyhow!("the password is wrong")
            } else {
                e
            }
        })?;
        Ok(w.mnemonic())
    })
    .await
    {
        Ok(m) => Json(json!({"mnemonic": m.as_str()})).into_response(),
        Err(e) => err(e),
    }
}

/// The most a backup file may hold (a wallet file with years of notes and history).
pub const MAX_BACKUP: usize = 64 << 20;

#[derive(Deserialize)]
pub struct ExportReq {
    id: String,
    password: String,
    /// The password the backup file is encrypted with (may be the wallet's own).
    backup_password: String,
}

impl Drop for ExportReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
        self.backup_password.zeroize();
    }
}

/// A backup of one wallet: its file as it is on disk, encrypted again in the same format
/// under a password the owner chooses. It is written to `backups/` next to the wallets and
/// handed to the page to be saved as a download; it opens like any wallet file.
pub async fn export(State(app): S, h: HeaderMap, Json(r): Json<ExportReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let st = krypton_wallet_core::password::strength(&r.backup_password);
        ensure!(st.ok, "{}", st.hint);
        let entry = a
            .vault
            .reg
            .lock()
            .get(&r.id)
            .cloned()
            .context("no such wallet")?;
        let src = a.dir.join(&entry.file);
        let (_, plain) =
            crate::password_check(|| krypton_wallet_core::file::FileKey::open(&src, &r.password))
                .map_err(|e| {
                if format!("{e:#}").contains("wrong password") {
                    anyhow::anyhow!("the password is wrong")
                } else {
                    e
                }
            })?;
        let dir = a.dir.join("backups");
        std::fs::create_dir_all(&dir)?;
        let name = backup_name(
            a.network.as_str(),
            &entry,
            krypton_core::now(),
            rand::random(),
        );
        let dst = dir.join(&name);
        reserve(&dst)?;
        let saved =
            krypton_wallet_core::file::FileKey::new(&r.backup_password, Argon2Params::STRONG)
                .and_then(|k| k.save(&dst, &plain));
        drop(plain);
        if let Err(e) = saved {
            let _ = std::fs::remove_file(&dst);
            return Err(e);
        }
        // The copy must open with the password just chosen before it is called a backup.
        if let Err(e) = krypton_wallet_core::file::FileKey::open(&dst, &r.backup_password) {
            let _ = std::fs::remove_file(&dst);
            return Err(e.context("the backup could not be read back"));
        }
        let data = std::fs::read_to_string(&dst)?;
        Ok(json!({"name": name, "file": dst.display().to_string(), "data": data}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// The file name of a backup: network, wallet name and id, time, and a random part, so two
/// backups never get one name.
fn backup_name(network: &str, e: &Entry, now: u64, salt: [u8; 4]) -> String {
    format!(
        "genoryn-{network}-{}-{}-{now}-{}.krypton",
        sanitize(&e.name),
        sanitize(&e.id),
        hex::encode(salt)
    )
}

/// Takes `path` for a new file, refusing one that is already there (a backup is never
/// written over another).
fn reserve(path: &Path) -> Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
        .with_context(|| format!("{} is already there", path.display()))
}

#[derive(Deserialize)]
pub struct ImportReq {
    name: String,
    /// The backup file's contents.
    data: String,
    backup_password: String,
    /// The password the wallet gets on this computer.
    password: String,
    #[serde(default)]
    owner_password: String,
}

impl Drop for ImportReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.backup_password.zeroize();
        self.password.zeroize();
        self.owner_password.zeroize();
    }
}

/// Adds a wallet from a backup file (or any wallet file of this network). Like [`add`],
/// once there is a wallet this is confirmed with the open wallet's password. The file is
/// encrypted again under the wallet's new password, with a fresh salt.
pub async fn import(State(app): S, h: HeaderMap, Json(r): Json<ImportReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        if !a.vault.reg.lock().wallets.is_empty() {
            ensure!(
                a.wallet.lock().is_some(),
                "unlock your wallet first: adding a wallet is confirmed with its password"
            );
            crate::confirm_password(&a, &r.owner_password)?;
        }
        let name = valid_name(&r.name)?;
        let st = krypton_wallet_core::password::strength(&r.password);
        ensure!(st.ok, "{}", st.hint);
        ensure!(
            !r.data.is_empty() && r.data.len() <= MAX_BACKUP,
            "this is not a Genoryn Krypton wallet file"
        );
        let first = a.vault.reg.lock().wallets.is_empty();
        let (id, file) = if first {
            ("main".to_string(), "wallet.krypton".to_string())
        } else {
            let reg = a.vault.reg.lock();
            let mut id = hex::encode(rand::random::<[u8; 4]>());
            while reg.get(&id).is_some() {
                id = hex::encode(rand::random::<[u8; 4]>());
            }
            (id.clone(), format!("wallets/{id}.krypton"))
        };
        let path = a.dir.join(&file);
        ensure!(!path.exists(), "a wallet file is already there; try again");
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&path, r.data.as_bytes())?;
        let opened = crate::password_check(|| Wallet::open(&path, &r.backup_password))
            .map_err(|e| {
                if format!("{e:#}").contains("wrong password") {
                    anyhow::anyhow!("the password of the backup is wrong")
                } else {
                    anyhow::anyhow!("this is not a Genoryn Krypton wallet file, or it is damaged")
                }
            })
            .and_then(|w| {
                ensure!(
                    w.network() == a.network,
                    "this backup is of a {} wallet, not {}",
                    w.network().as_str(),
                    a.network.as_str()
                );
                let me = w.address();
                let fp = fingerprint(&w);
                let duplicate = a.vault.reg.lock().wallets.iter().any(|e| e.fp == fp)
                    || a.wallet.lock().iter().any(|o| o.address() == me)
                    || a.vault.others.lock().values().any(|o| o.address() == me);
                ensure!(!duplicate, "this wallet is already on this computer");
                Ok((w, fp))
            });
        let (mut w, fp) = match opened {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        if let Err(e) = w.change_password(&r.password, Argon2Params::STRONG) {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        a.vault.note(&id, &w);
        {
            let mut reg = a.vault.reg.lock();
            reg.wallets.push(Entry {
                id: id.clone(),
                name,
                file,
                created: krypton_core::now(),
                fp,
                addr: w.address().encode(),
                work: false,
                swap_attention: None,
            });
            if first {
                reg.active = id.clone();
            }
            reg.save(&a.dir)?;
        }
        a.vault.unlocked.lock().insert(id.clone(), Since::now());
        if first {
            *a.wallet.lock() = Some(w);
        } else {
            a.vault.others.lock().insert(id.clone(), w);
        }
        Ok(json!({"id": id}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

fn sanitize(n: &str) -> String {
    n.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(24)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_migrates_and_roundtrips() {
        let d = tempdir();
        assert!(Registry::load(&d).wallets.is_empty());
        std::fs::write(d.join("wallet.krypton"), b"x").unwrap();
        let r = Registry::load(&d);
        assert_eq!(r.active, "main");
        assert_eq!(r.wallets[0].file, "wallet.krypton");
        let mut r2 = r.clone();
        r2.wallets.push(Entry {
            id: "abcd".into(),
            name: "Savings".into(),
            file: "wallets/abcd.krypton".into(),
            created: 1,
            fp: String::new(),
            addr: String::new(),
            work: true,
            swap_attention: None,
        });
        r2.save(&d).unwrap();
        let r3 = Registry::load(&d);
        assert_eq!(r3.wallets.len(), 2);
        assert_eq!(r3.get("abcd").unwrap().name, "Savings");
        assert!(r3.get("abcd").unwrap().work);
        assert!(!r3.get("main").unwrap().work);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn legacy_work_stays_unknown_until_an_open_wallet_reports_it() {
        let mut e: Entry = serde_json::from_value(json!({
            "id": "main", "file": "wallet.krypton", "name": "Main", "work": true
        }))
        .unwrap();
        assert_eq!(e.swap_attention(), None);
        let mut observed = ObservedWork {
            any: true,
            swap_attention: false,
        };
        assert!(e.record_work(observed), "persist the first observation");
        assert!(!e.record_work(observed), "do not rewrite it every round");
        assert!(e.work, "updates must still wait for background work");
        assert_eq!(e.swap_attention(), Some(false));
        observed.swap_attention = true;
        assert!(e.record_work(observed));
        let saved = serde_json::to_value(&e).unwrap();
        let mut reopened: Entry = serde_json::from_value(saved).unwrap();
        assert_eq!(reopened.swap_attention(), Some(true));
        observed.swap_attention = false;
        assert!(
            reopened.record_work(observed),
            "the broad flag did not change"
        );
        assert!(reopened.work);
        assert_eq!(reopened.swap_attention(), Some(false));
        observed.any = false;
        assert!(reopened.record_work(observed));
        assert!(!reopened.work);
        assert_eq!(reopened.swap_attention(), Some(false));
        assert!(
            serde_json::to_value(&reopened)
                .unwrap()
                .get("swap_attention")
                .is_none()
        );
    }

    #[test]
    fn locked_swap_hint_distinguishes_board_maintenance_from_real_obligations() {
        let d = tempdir();
        let mut w = Wallet::create(
            &d.join("w.krypton"),
            "a long test password 1",
            &keys::new_mnemonic(),
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        let vault = Vault::default();
        // A retained board link keeps the housekeeping loop running by itself.
        w.set_app_data(
            "board",
            json!({
                "next": 1, "offers": [], "takes": [], "seen": [], "reported": [],
                "links": [{"swap_id":"s1", "offer":"old", "n":1, "peer":"peer", "sent":[]}]
            }),
        )
        .unwrap();
        let observe = |wallet: &Wallet| {
            vault.note_work("main", wallet);
            let work = vault.work.lock()["main"];
            assert!(work.any);
            work.swap_attention
        };
        assert!(!observe(&w));
        let zero = "00".repeat(32);
        let mut row = json!({
            "id": "s1", "index": 1, "role": "gnr_seller", "flow": krypton_swap::engine::FLOW_GNR_FIRST,
            "gnr_network": Network::Devnet, "btc_network": "regtest",
            "gnr": 100_000_000u64, "sats": 31_820, "hash": zero,
            "claim_fee": 1000, "claim_outputs": [zero, zero],
            "btc_refund_pub": "", "btc_address": "", "stage": "accepted",
            "status": "", "log": [], "created": 0
        });
        let mut observe_swap = |s: &Value| {
            w.set_app_data("swaps", json!([s])).unwrap();
            assert_eq!(krypton_swap::engine::load(&w).len(), 1);
            observe(&w)
        };
        assert!(observe_swap(&row), "unfinished but still cancellable");
        row["stage"] = json!("locked");
        assert!(observe_swap(&row));
        assert!(vault.stake.lock().contains("main"));
        row["stage"] = json!("done");
        assert!(!observe_swap(&row));
        assert!(!vault.stake.lock().contains("main"));
        row["deposit"] = json!({"txid": zero, "vout": 0, "sats": 31_820});
        row["btc_refunds"] = json!(["pending"]);
        assert!(observe_swap(&row), "a refund still needs protection");
        assert!(vault.stake.lock().contains("main"));
        row["btc_refunds_done"] = json!(true);
        assert!(!observe_swap(&row));
        drop(w);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_lock_time_is_one_of_the_choices() {
        assert_eq!(lock_choice(None), 24);
        assert_eq!(lock_choice(Some(5)), 24);
        assert_eq!(lock_choice(Some(1)), 1);
        assert_eq!(lock_choice(Some(24)), 24);
        // A settings file another program wrote cannot turn the lock off or make it a week.
        assert_eq!(lock_choice(Some(0)), 24);
        assert_eq!(lock_choice(Some(168)), 24);
        assert_eq!(long_choice(Some(&json!(0))), Some(0));
        assert_eq!(long_choice(Some(&json!(168))), Some(168));
        for bad in [json!(1), json!(24), json!(5), json!("0"), json!(null)] {
            assert_eq!(long_choice(Some(&bad)), None, "{bad}");
        }
        assert_eq!(long_choice(None), None);
        let hour = Duration::from_secs(3600);
        assert_eq!(ttl_with(None, false), None, "never");
        assert_eq!(ttl_with(None, true), None, "never, swap or not");
        assert_eq!(ttl_with(Some(hour), false), Some(hour));
        assert_eq!(
            ttl_with(Some(hour), true),
            Some(STAKE_TTL),
            "a swap holds it open"
        );
        let month = Duration::from_secs(30 * 24 * 3600);
        assert_eq!(ttl_with(Some(month), true), Some(month));
    }
    #[test]
    fn a_long_lock_time_lives_in_the_encrypted_wallet_file() {
        let d = tempdir();
        let path = d.join("w.krypton");
        let m = keys::new_mnemonic();
        let mut w = Wallet::create(
            &path,
            "a long test password 1",
            &m,
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        assert_eq!(long_choice(w.app_data(LONG_LOCK_KEY)), None);
        w.set_app_data(LONG_LOCK_KEY, json!(0)).unwrap();
        drop(w);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(LONG_LOCK_KEY), "kept encrypted");
        let w = Wallet::open(&path, "a long test password 1").unwrap();
        assert_eq!(long_choice(w.app_data(LONG_LOCK_KEY)), Some(0));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_wallet_is_named_by_its_registered_address() {
        let mut reg = Registry::default();
        reg.wallets.push(Entry {
            id: "main".into(),
            name: "Main".into(),
            file: "wallet.krypton".into(),
            created: 0,
            fp: address_fingerprint("gnr1mine"),
            addr: String::new(),
            work: false,
            swap_attention: None,
        });
        assert_eq!(
            registered(&reg, " gnr1mine\n").map(|e| e.id.as_str()),
            Some("main")
        );
        assert!(registered(&reg, "gnr1someoneelse").is_none());
        reg.wallets[0].fp.clear();
        assert!(registered(&reg, "").is_none());
    }
    #[test]
    fn a_backup_never_replaces_another() {
        let e = Entry {
            id: "ab12cd34".into(),
            name: "Savings".into(),
            file: String::new(),
            created: 0,
            fp: String::new(),
            addr: String::new(),
            work: false,
            swap_attention: None,
        };
        let a = backup_name("devnet", &e, 1_800_000_000, [1, 2, 3, 4]);
        let b = backup_name("devnet", &e, 1_800_000_000, [1, 2, 3, 5]);
        assert_ne!(a, b, "same second, other random part");
        assert!(a.contains("ab12cd34") && a.contains("Savings") && a.ends_with(".krypton"));
        let d = tempdir();
        let p = d.join(&a);
        reserve(&p).unwrap();
        std::fs::write(&p, b"first backup").unwrap();
        assert!(reserve(&p).is_err(), "taken");
        assert_eq!(std::fs::read(&p).unwrap(), b"first backup");
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn an_unlock_can_be_dated_back() {
        let s = Since::ago(Duration::from_secs(7200));
        let e = s.elapsed().as_secs();
        assert!((7200..7210).contains(&e), "{e}");
    }
    #[test]
    fn names_are_checked() {
        assert!(valid_name("  ").is_err());
        assert!(valid_name(&"x".repeat(41)).is_err());
        assert_eq!(valid_name("  Mining rig 2 ").unwrap(), "Mining rig 2");
    }
    fn tempdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "gk-vault-{}",
            hex::encode(rand::random::<[u8; 6]>())
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
