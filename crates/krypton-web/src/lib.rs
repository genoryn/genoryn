//! The wallet engine of the Genoryn Krypton browser extension.
//!
//! It answers the same `/api/...` requests, with the same JSON, as the desktop wallet's local
//! server, so the extension's pages can share the desktop wallet's interface. Keys, trial
//! decryption and proofs stay inside it; nodes are reached through [`host::Host`] and are
//! trusted only for availability (headers are proven by proof of work, blocks are checked
//! against them).
//!
//! Wallets are stored as the desktop wallet's encrypted files (Argon2id, XChaCha20-Poly1305)
//! under `<network>/wallet/<id>`; an unlocked wallet exists only in memory.

#![deny(unsafe_code)]

pub mod host;

#[allow(unsafe_code)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod big_alloc;
#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOC: big_alloc::Reuse = big_alloc::Reuse;

mod contacts;
#[cfg(feature = "exchange")]
pub mod exchange;
#[cfg(feature = "exchange")]
mod exchange_glue;
pub mod node;
mod send;
mod source;
mod sync;
mod util;
mod vaults;
mod views;
mod wallets;

pub use node::{request_ok, url_ok};
pub use source::{Need, Source, is_missing};

use anyhow::{Context, Result};
use host::Host;
use krypton_core::Network;
use krypton_wallet_core::Wallet;
use krypton_wallet_core::file::MemFile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;

/// The project's public mainnet node.
pub const PUBLIC_NODE: &str = "https://genoryn.io";

/// The settings, as the desktop wallet keeps them (`wallet-settings.json`); the extension
/// always reads from nodes (light mode). `currency` is the extension's own.
#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub mode: String,
    pub nodes: Vec<String>,
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default)]
    pub auto_update_chosen: bool,
    /// Bitcoin connection for swaps: `esplora:<url>`.
    #[serde(default)]
    pub btc_backend: Option<String>,
    #[serde(default)]
    pub btc_network: Option<String>,
    #[serde(default)]
    pub share_prices: Option<bool>,
    #[serde(default)]
    pub accept_peers: Option<bool>,
    #[serde(default)]
    pub portmap: Option<bool>,
    #[serde(default)]
    pub full_default_applied: bool,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub proxy: Option<String>,
    /// Minutes without use after which unlocked wallets lock ([`LOCK_MINUTES`]); None: the
    /// default. The desktop's `lock_hours` (and a wallet file's longer time) mean nothing
    /// here.
    #[serde(default)]
    pub lock_minutes: Option<u64>,
    #[serde(default)]
    pub miner_max_temp: Option<u32>,
    /// Currency prices are shown in ("USD", "EUR", ...; None: none).
    #[serde(default)]
    pub currency: Option<String>,
}

impl Settings {
    fn default_for(network: Network) -> Self {
        let node = match network {
            Network::Mainnet => PUBLIC_NODE.to_string(),
            n => format!("http://127.0.0.1:{}", n.params().rpc_port),
        };
        Settings {
            mode: "light".into(),
            nodes: vec![node],
            auto_update: false,
            auto_update_chosen: true,
            btc_backend: None,
            btc_network: None,
            share_prices: None,
            accept_peers: Some(false),
            portmap: Some(false),
            full_default_applied: true,
            language: None,
            proxy: None,
            lock_minutes: None,
            miner_max_temp: None,
            currency: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub fp: String,
    #[serde(default)]
    pub addr: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Registry {
    pub active: String,
    pub wallets: Vec<Entry>,
    /// Storage keys of removed wallets' files (kept until removed for good).
    #[serde(default)]
    pub removed: Vec<String>,
}

impl Registry {
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.wallets.iter().find(|e| e.id == id)
    }
}

/// An unlocked wallet.
pub struct Slot {
    pub wallet: Wallet,
    pub mem: MemFile,
    /// The file generation last stored.
    saved: u64,
    /// When the owner last used the extension while it was unlocked (ms).
    used_ms: u64,
    /// The blocks before its last one were fetched this session.
    seeded: bool,
    /// A payment of it is being made (no background round touches it meanwhile).
    pub busy: bool,
    /// Coins of it are in a swap contract only it can finish (the exchange says so). Shown,
    /// but it does not keep the wallet unlocked: the swap is handed to the watching nodes.
    pub held: bool,
}

#[derive(Clone, Serialize)]
pub struct Cached {
    pub balance: krypton_wallet_core::Balance,
    pub short: String,
    pub synced: Option<u64>,
    pub incoming: u64,
}

pub(crate) struct State {
    loaded: bool,
    pub settings: Settings,
    pub reg: Registry,
    pub open: HashMap<String, Slot>,
    pub cache: HashMap<String, Cached>,
    pub busy: String,
    pub progress: Option<krypton_wallet_core::SendProgress>,
    pub last_error: String,
    /// The node's `/v1/info`, scrubbed, and when it was fetched (ms).
    pub info: Option<(u64, Value)>,
    pub published: Option<(String, u64, Value)>,
    /// Wrong passwords in a row and when the last one was given (ms); kept in storage, so
    /// a worker started again does not forget them.
    fails: (u32, u64),
    fails_dirty: bool,
    /// Minutes without use after which unlocked wallets lock.
    pub lock_minutes: u64,
    ticking: bool,
    /// When the tip was last proven (ms), and the node that proved it.
    pub tip_at: u64,
    pub node: Option<String>,
    /// Pending transactions of the mempool (the whole pool, fetched once each).
    pub pool: HashMap<krypton_core::Hash32, krypton_core::types::Transaction>,
    pub pool_ids: Vec<krypton_core::Hash32>,
    /// Sends no node confirmed taking (a timeout, an unreadable answer), and why.
    pub unacknowledged: HashMap<krypton_core::Hash32, String>,
    /// A Bitcoin Core node's password for this session: (the masked connection, password).
    /// Kept in the active wallet's file too, never in the plain settings.
    #[cfg_attr(not(feature = "exchange"), allow(dead_code))]
    pub rpc_secret: Option<(String, zeroize::Zeroizing<String>)>,
}

/// The engine. `handle` answers one request; `tick` runs the background work (sync, swaps,
/// vaults) and is called by the extension every few seconds while it runs.
pub struct Engine<H: Host> {
    pub host: H,
    pub network: Network,
    pub(crate) st: RefCell<State>,
    pub(crate) chain: RefCell<Source>,
    pub(crate) vault: RefCell<vaults::Mem>,
    pow: std::cell::OnceCell<krypton_pow::Verifier>,
    /// Held by everything that builds transactions or rewrites a wallet across waits (a
    /// payment, a vault step, an Exchange request or round, a new password): one at a time.
    pub(crate) writes: futures::lock::Mutex<()>,
    /// Stores run one at a time, so an older copy of a wallet never lands after a newer.
    persisting: futures::lock::Mutex<()>,
}

/// Marks a wallet as making a payment while it lives (no background round touches it, and
/// no second payment starts); puts back what it was when dropped, however the payment
/// ended.
pub(crate) struct BusyGuard<'a, H: Host> {
    e: &'a Engine<H>,
    id: String,
    was: bool,
}

impl<H: Host> Drop for BusyGuard<'_, H> {
    fn drop(&mut self) {
        if let Some(s) = self.e.st.borrow_mut().open.get_mut(&self.id) {
            s.busy = self.was;
        }
    }
}

/// Minutes without use after which an unlocked wallet locks, as the owner may choose them.
/// A browser is shared and left open more than a desktop program: there is no "never".
pub const LOCK_MINUTES: [u64; 4] = [5, 15, 60, 240];
/// Unless the owner chose otherwise.
pub const LOCK_DEFAULT: u64 = 15;

/// The time a stored setting asks for: one of [`LOCK_MINUTES`], else the default.
pub fn lock_minutes(m: Option<u64>) -> u64 {
    m.filter(|m| LOCK_MINUTES.contains(m))
        .unwrap_or(LOCK_DEFAULT)
}

impl<H: Host> Engine<H> {
    /// An engine for mainnet.
    pub fn new(host: H) -> Self {
        Self::with_network(host, Network::Mainnet)
    }

    pub fn with_network(host: H, network: Network) -> Self {
        Self {
            host,
            network,
            st: RefCell::new(State {
                loaded: false,
                settings: Settings::default_for(network),
                reg: Registry::default(),
                open: HashMap::new(),
                cache: HashMap::new(),
                busy: String::new(),
                progress: None,
                last_error: String::new(),
                info: None,
                published: None,
                fails: (0, 0),
                fails_dirty: false,
                lock_minutes: LOCK_DEFAULT,
                ticking: false,
                tip_at: 0,
                node: None,
                pool: HashMap::new(),
                pool_ids: Vec::new(),
                unacknowledged: HashMap::new(),
                rpc_secret: None,
            }),
            chain: RefCell::new(Source::default()),
            vault: RefCell::new(vaults::Mem::default()),
            pow: std::cell::OnceCell::new(),
            writes: futures::lock::Mutex::new(()),
            persisting: futures::lock::Mutex::new(()),
        }
    }

    pub(crate) fn key(&self, what: &str) -> String {
        format!("{}/{what}", self.network.as_str())
    }

    pub(crate) fn now_ms(&self) -> u64 {
        self.host.now_ms()
    }

    pub(crate) fn now(&self) -> u64 {
        self.host.now_ms() / 1000
    }

    pub(crate) fn pow(&self) -> &krypton_pow::Verifier {
        self.pow.get_or_init(|| {
            let p = self.network.params();
            krypton_pow::Verifier::new(p.pow, krypton_core::consensus::genesis_block(&p).hash())
        })
    }

    /// The settings as they are now (a copy).
    pub fn settings(&self) -> Settings {
        self.st.borrow().settings.clone()
    }

    /// Reads the settings and the list of wallets once.
    async fn load(&self) -> Result<()> {
        if self.st.borrow().loaded {
            return Ok(());
        }
        let settings = self.host.get(&self.key("settings")).await?;
        let reg = self.host.get(&self.key("registry")).await?;
        let fails = self.host.get(&self.key("fails")).await?;
        if self.take_loaded(settings, reg, fails) {
            self.save_settings().await?;
        }
        Ok(())
    }

    /// Applies what was read from storage; true when the settings must be written again.
    fn take_loaded(
        &self,
        settings: Option<Vec<u8>>,
        reg: Option<Vec<u8>>,
        fails: Option<Vec<u8>>,
    ) -> bool {
        let mut st = self.st.borrow_mut();
        if st.loaded {
            return false;
        }
        if let Some(f) = fails.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            if let Ok(p) = serde_json::from_value::<(u32, u64)>(f["passwords"].clone()) {
                st.fails = p;
            }
            if let Ok(w) = serde_json::from_value::<(u32, u64)>(f["words"].clone()) {
                self.vault.borrow_mut().set_wrong(w);
            }
        }
        if let Some(b) = settings
            && let Ok(s) = serde_json::from_slice::<Settings>(&b)
        {
            let mut s = s;
            s.nodes.retain(|u| url_ok(u));
            if s.nodes.is_empty() {
                s.nodes = Settings::default_for(self.network).nodes;
            }
            s.mode = "light".into();
            st.settings = s;
        }
        if let Some(b) = reg
            && let Ok(r) = serde_json::from_slice::<Registry>(&b)
        {
            st.reg = r;
        }
        st.loaded = true;
        st.lock_minutes = lock_minutes(st.settings.lock_minutes);
        // A node's password written into the plain settings by an earlier version: taken out
        // (kept in memory, and in the wallet's file once one is open) and the settings
        // written again without it.
        #[cfg(feature = "exchange")]
        let moved = match st.settings.btc_backend.clone() {
            Some(b) => match exchange::split_secret(&b) {
                (m, Some(p)) if p != exchange::MASK => {
                    st.settings.btc_backend = Some(m.clone());
                    st.rpc_secret = Some((m, zeroize::Zeroizing::new(p)));
                    true
                }
                _ => false,
            },
            None => false,
        };
        #[cfg(not(feature = "exchange"))]
        let moved = false;
        moved
    }

    pub(crate) async fn save_registry(&self) -> Result<()> {
        let b = serde_json::to_vec(&self.st.borrow().reg)?;
        self.host.set(&self.key("registry"), &b).await
    }

    pub(crate) async fn save_settings(&self) -> Result<()> {
        let b = serde_json::to_vec(&self.st.borrow().settings)?;
        self.host.set(&self.key("settings"), &b).await
    }

    /// Stores every open wallet whose file changed since it was last stored, each read
    /// right before it is written (stores run one at a time), and the counts of wrong
    /// passwords and vault words.
    pub(crate) async fn persist(&self) -> Result<()> {
        let _one = self.persisting.lock().await;
        let ids: Vec<String> = self.st.borrow().open.keys().cloned().collect();
        for id in ids {
            let next = {
                let st = self.st.borrow();
                // A wallet locked or removed meanwhile is not written back.
                match st.open.get(&id) {
                    Some(s) if st.reg.get(&id).is_some() && s.mem.generation() != s.saved => {
                        Some((s.mem.generation(), s.mem.bytes()))
                    }
                    _ => None,
                }
            };
            let Some((generation, bytes)) = next else {
                continue;
            };
            self.host
                .set(&self.key(&format!("wallet/{id}")), &bytes)
                .await?;
            if let Some(s) = self.st.borrow_mut().open.get_mut(&id) {
                s.saved = generation;
            }
        }
        let fails = {
            let mut st = self.st.borrow_mut();
            let mut v = self.vault.borrow_mut();
            (std::mem::take(&mut st.fails_dirty) | v.take_wrong_dirty())
                .then(|| serde_json::json!({"passwords": st.fails, "words": v.wrong()}))
        };
        if let Some(f) = fails {
            self.host
                .set(&self.key("fails"), &serde_json::to_vec(&f)?)
                .await?;
        }
        Ok(())
    }

    /// Marks a wallet as making a payment until the guard is dropped.
    pub(crate) fn busy_guard(&self, id: &str) -> BusyGuard<'_, H> {
        let was = match self.st.borrow_mut().open.get_mut(id) {
            Some(s) => std::mem::replace(&mut s.busy, true),
            None => false,
        };
        BusyGuard {
            e: self,
            id: id.to_string(),
            was,
        }
    }

    /// Every check of a wallet password runs through here: after 5 wrong passwords, for
    /// any wallet, it refuses for 5 minutes.
    pub(crate) fn password_check<T>(&self, open: impl FnOnce() -> Result<T>) -> Result<T> {
        let now = self.now_ms();
        {
            let st = self.st.borrow();
            anyhow::ensure!(
                !(st.fails.0 >= 5 && now.saturating_sub(st.fails.1) < 300_000),
                "too many wrong passwords; try again in a few minutes"
            );
        }
        match open() {
            Ok(v) => {
                let mut st = self.st.borrow_mut();
                if st.fails != (0, 0) {
                    st.fails = (0, 0);
                    st.fails_dirty = true;
                }
                Ok(v)
            }
            Err(e) => {
                if util::wrong_password(&e) {
                    let mut st = self.st.borrow_mut();
                    st.fails.0 = if now.saturating_sub(st.fails.1) > 300_000 {
                        1
                    } else {
                        st.fails.0 + 1
                    };
                    st.fails.1 = now;
                    st.fails_dirty = true;
                }
                Err(e)
            }
        }
    }

    /// The stored file of a wallet.
    pub(crate) async fn file_of(&self, id: &str) -> Result<Vec<u8>> {
        if let Some(s) = self.st.borrow().open.get(id) {
            return Ok(s.mem.bytes());
        }
        anyhow::ensure!(self.st.borrow().reg.get(id).is_some(), "no such wallet");
        self.host
            .get(&self.key(&format!("wallet/{id}")))
            .await?
            .context("the wallet's file is missing")
    }

    /// Takes an unlocked wallet in.
    pub(crate) fn insert_open(&self, id: &str, wallet: Wallet, mem: MemFile, stored: bool) {
        let saved = if stored { mem.generation() } else { u64::MAX };
        let used_ms = self.now_ms();
        let mut st = self.st.borrow_mut();
        st.cache.insert(id.to_string(), cached(&wallet));
        st.open.insert(
            id.to_string(),
            Slot {
                wallet,
                mem,
                saved,
                used_ms,
                seeded: false,
                busy: false,
                held: false,
            },
        );
    }

    pub(crate) fn active_id(&self) -> String {
        self.st.borrow().reg.active.clone()
    }

    pub(crate) fn lock_minutes(&self) -> u64 {
        self.st.borrow().lock_minutes
    }

    /// Seconds until `id` locks itself unless used meanwhile; `None` while locked.
    pub(crate) fn locks_in(&self, id: &str) -> Option<u64> {
        let used = self.st.borrow().open.get(id)?.used_ms;
        let ttl = self.lock_minutes() * 60_000;
        Some(ttl.saturating_sub(self.now_ms().saturating_sub(used)) / 1000)
    }

    pub(crate) fn held(&self, id: &str) -> bool {
        self.st.borrow().open.get(id).is_some_and(|s| s.held)
    }

    /// Whether `id` was last used longer ago than the chosen time.
    pub(crate) fn expired(&self, id: &str) -> bool {
        let Some(used) = self.st.borrow().open.get(id).map(|s| s.used_ms) else {
            return false;
        };
        self.now_ms().saturating_sub(used) >= self.lock_minutes() * 60_000
    }

    /// The owner used the extension: the unlocked wallets' time counts again from now.
    /// (The background round does not count as use.)
    fn touch(&self) {
        let now = self.now_ms();
        for s in self.st.borrow_mut().open.values_mut() {
            s.used_ms = now;
        }
    }

    /// Locks one wallet: it is gone from memory (its file was stored with every change).
    pub(crate) fn lock_wallet(&self, id: &str) {
        self.vault.borrow_mut().forget_words();
        self.st.borrow_mut().open.remove(id);
    }

    /// Locks every wallet whose time is over.
    pub(crate) fn expire(&self) {
        let ids: Vec<String> = self.st.borrow().open.keys().cloned().collect();
        for id in ids {
            if self.expired(&id) {
                self.lock_wallet(&id);
            }
        }
    }

    /// Refuses a request for the active wallet once its time is over (and locks it).
    pub(crate) fn check_open(&self) -> Result<()> {
        let id = self.active_id();
        if self.expired(&id) {
            self.lock_wallet(&id);
            anyhow::bail!(
                "this wallet locked itself after the time chosen under Security; unlock it again"
            );
        }
        Ok(())
    }

    /// Runs `f` with the active, unlocked wallet.
    pub fn with_active<T>(&self, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
        let mut st = self.st.borrow_mut();
        let id = st.reg.active.clone();
        let s = st.open.get_mut(&id).context("unlock the wallet first")?;
        f(&mut s.wallet)
    }

    /// Runs `f` with the unlocked wallet `id`.
    pub fn with_wallet<T>(&self, id: &str, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
        let mut st = self.st.borrow_mut();
        let s = st.open.get_mut(id).context("unlock the wallet first")?;
        f(&mut s.wallet)
    }

    /// The ids of the unlocked wallets.
    pub fn open_ids(&self) -> Vec<String> {
        self.st.borrow().open.keys().cloned().collect()
    }

    /// Marks a wallet as having coins in a swap only it can finish. Shown only: the wallet
    /// still locks after its minutes without use (the swap is left to the watching nodes
    /// until it is unlocked again).
    pub fn set_held(&self, id: &str, held: bool) {
        if let Some(s) = self.st.borrow_mut().open.get_mut(id) {
            s.held = held;
        }
    }

    pub fn set_work(&self, id: &str, work: bool) -> bool {
        let mut st = self.st.borrow_mut();
        match st.reg.wallets.iter_mut().find(|e| e.id == id) {
            Some(e) if e.work != work => {
                e.work = work;
                true
            }
            _ => false,
        }
    }

    /// One request, as the desktop wallet's server answers it: `method` is GET or POST,
    /// `path` starts with `/api/` (with its query), `body` is the JSON body (null for GET).
    pub async fn handle(&self, method: &str, path: &str, body: Value) -> Result<Value> {
        krypton_light::clock::set(self.now());
        self.load().await?;
        // A wallet whose time ran out is locked before this request can count as use; a
        // request a page sends on a timer (`_poll=1`) never does.
        let (path, poll) = util::strip_poll(path);
        self.expire();
        if !poll {
            self.touch();
        }
        let r = self.route(method, &path, &body).await;
        util::wipe(body);
        let p = self.persist().await;
        let v = r?;
        p?;
        Ok(v)
    }

    async fn route(&self, method: &str, path: &str, body: &Value) -> Result<Value> {
        let (p, q) = util::split_path(path);
        // While a payment is being made the wallet may be put back as it was before it:
        // nothing else writes to it meanwhile.
        let writes = method == "POST"
            && (p.starts_with("/api/contacts/")
                || p.starts_with("/api/vaults/")
                || p.starts_with("/api/board")
                || p.starts_with("/api/quick")
                || p.starts_with("/api/btc/")
                || p.starts_with("/api/swap/")
                || p == "/api/auto-lock")
            && !p.ends_with("/word/check")
            && !p.ends_with("/word/suggest");
        if writes {
            let st = self.st.borrow();
            anyhow::ensure!(
                !st.open.get(&st.reg.active).is_some_and(|s| s.busy),
                "a payment of this wallet is being sent; try again in a moment"
            );
        }
        let exchange = [
            "/api/board",
            "/api/quick",
            "/api/refunds",
            "/api/btc",
            "/api/trades",
            "/api/swaps",
            "/api/swap/",
        ];
        if exchange.iter().any(|x| p.starts_with(x)) {
            let _writes = if method == "POST" {
                Some(self.writes.lock().await)
            } else {
                None
            };
            return xc::handle(self, method, path, body.clone())
                .await
                .unwrap_or_else(|| Err(util::not_found(&p)));
        }
        if p.starts_with("/api/vaults") {
            return vaults::handle(self, method, &p, &q, body).await;
        }
        match (method, p.as_str()) {
            ("GET", "/api/state") => self.state().await,
            ("POST", "/api/create") => self.create(body).await,
            ("POST", "/api/unlock") => self.unlock(body).await,
            ("GET", "/api/wallets") => Ok(self.wallets_list()),
            ("POST", "/api/wallets/add") => self.add(body).await,
            ("POST", "/api/wallets/unlock") => self.unlock_one(body).await,
            ("POST", "/api/wallets/lock") => {
                self.lock_wallet(&util::s(body, "id"));
                Ok(serde_json::json!({"ok": true}))
            }
            ("POST", "/api/wallets/lock-all") => {
                for id in self.open_ids() {
                    self.lock_wallet(&id);
                }
                Ok(serde_json::json!({"ok": true}))
            }
            ("POST", "/api/wallets/use") => self.use_wallet(body).await,
            ("POST", "/api/wallets/rename") => self.rename(body).await,
            ("POST", "/api/wallets/remove") => self.remove(body).await,
            ("POST", "/api/wallets/password") => self.change_password(body).await,
            ("POST", "/api/wallets/reveal") => self.reveal_one(body).await,
            ("POST", "/api/wallets/export") => self.export(body).await,
            ("POST", "/api/wallets/import") => self.import(body).await,
            ("POST", "/api/auto-lock") => self.auto_lock(body).await,
            ("POST", "/api/password/strength") => Ok(serde_json::to_value(
                krypton_wallet_core::password::strength(&util::secret(body, "password")),
            )?),
            ("POST", "/api/lock") => {
                self.lock_wallet(&self.active_id());
                Ok(serde_json::json!({"ok": true}))
            }
            ("POST", "/api/reveal") => self.reveal(body).await,
            ("POST", "/api/send") => self.send(body).await,
            ("GET", "/api/send-plan") => self.send_plan(&q),
            ("GET", "/api/send-progress") => {
                let st = self.st.borrow();
                Ok(serde_json::json!({"busy": st.busy, "progress": st.progress}))
            }
            ("GET", "/api/fees") => self.fees().await,
            ("GET", "/api/resolve") => self.resolve(&q).await,
            ("POST", "/api/address/check") => self.address_check_api(body).await,
            ("GET", "/api/qr") => views::qr(q.get("d").map(String::as_str).unwrap_or("")),
            ("GET", "/api/history") => self.history_page(&q),
            ("GET", "/api/contacts") => self.contacts_list(),
            ("POST", "/api/contacts/save") => self.contacts_save(body).await,
            ("POST", "/api/contacts/delete") => self.contacts_delete(body).await,
            ("POST", "/api/contacts/import") => self.contacts_import(body).await,
            ("POST", "/api/contacts/export") => self.contacts_export(body).await,
            ("POST", "/api/proof") => self.payment_proof(body),
            ("POST", "/api/verify-proof") => self.verify_proof(body).await,
            ("POST", "/api/settings") => self.save_settings_api(body).await,
            ("GET", "/api/chain") => self.chain_info(&q).await,
            ("GET", "/api/stats") => self.net_stats(&q).await,
            ("GET", "/api/blocks") => self.recent_blocks(&q).await,
            ("GET", "/api/published") => self.published().await,
            ("POST", "/api/publish") => self.publish().await,
            ("GET", "/api/ping") => Ok(Value::String("genoryn-krypton-wallet".into())),
            _ => Err(util::not_found(&p)),
        }
    }

    /// The background round: locks wallets whose time is over, syncs the unlocked ones,
    /// looks at the mempool for incoming payments, then runs the exchange's round.
    pub async fn tick(&self) -> Result<()> {
        krypton_light::clock::set(self.now());
        self.load().await?;
        {
            let mut st = self.st.borrow_mut();
            if st.ticking {
                return Ok(());
            }
            st.ticking = true;
        }
        let r = self.round().await;
        self.st.borrow_mut().ticking = false;
        let p = self.persist().await;
        r?;
        p
    }

    async fn round(&self) -> Result<()> {
        self.expire();
        if self.st.borrow().open.is_empty() {
            return Ok(());
        }
        let r = self.sync_all().await;
        match &r {
            Ok(()) => self.st.borrow_mut().last_error.clear(),
            Err(e) => self.st.borrow_mut().last_error = format!("sync: {e:#}"),
        }
        self.persist().await?;
        // Vault steps and the Exchange build transactions across waits: they run only when
        // nothing else does (a payment, a request of the Exchange), else next round.
        let busy = {
            let st = self.st.borrow();
            st.open.get(&st.reg.active).is_some_and(|s| s.busy)
        };
        if !busy && let Some(_writes) = self.writes.try_lock() {
            let _ = vaults::tick(self).await;
            if let Err(e) = xc::tick(self).await {
                self.st.borrow_mut().last_error = format!("swaps: {e:#}");
            }
        }
        // What the wallets have going on: whether coins of an open one are at stake in a
        // swap (shown; the wallet still locks on time), and whether a locked one has work
        // (it is not removed).
        let mut changed = false;
        for id in self.open_ids() {
            let (stake, work) = match self.with_wallet(&id, |w| Ok((xc::at_stake(w), xc::work(w))))
            {
                Ok(x) => x,
                Err(_) => continue,
            };
            self.set_held(&id, stake);
            changed |= self.set_work(&id, work);
        }
        if changed {
            self.save_registry().await?;
        }
        Ok(())
    }
}

/// The Exchange as the rest of the engine sees it (built without it: no exchange, and
/// what its records hold read from the wallet file directly).
mod xc {
    use super::*;

    #[cfg(feature = "exchange")]
    pub async fn handle<H: Host>(
        e: &Engine<H>,
        m: &str,
        p: &str,
        b: Value,
    ) -> Option<Result<Value>> {
        crate::exchange::handle(e, m, p, b).await
    }
    #[cfg(not(feature = "exchange"))]
    pub async fn handle<H: Host>(
        _e: &Engine<H>,
        _m: &str,
        _p: &str,
        _b: Value,
    ) -> Option<Result<Value>> {
        None
    }

    #[cfg(feature = "exchange")]
    pub async fn tick<H: Host>(e: &Engine<H>) -> Result<()> {
        crate::exchange::tick(e).await
    }
    #[cfg(not(feature = "exchange"))]
    pub async fn tick<H: Host>(_e: &Engine<H>) -> Result<()> {
        Ok(())
    }

    pub fn reserved(w: &Wallet) -> u64 {
        #[cfg(feature = "exchange")]
        return crate::exchange::reserved(w);
        #[cfg(not(feature = "exchange"))]
        offers_reserved(w)
    }

    pub fn held(w: &Wallet) -> (u64, Vec<(u64, u64)>) {
        #[cfg(feature = "exchange")]
        return crate::exchange::held(w);
        #[cfg(not(feature = "exchange"))]
        held_notes(w)
    }

    pub fn active_count(_w: &Wallet) -> usize {
        #[cfg(feature = "exchange")]
        return crate::exchange::active_count(_w);
        #[cfg(not(feature = "exchange"))]
        0
    }

    pub fn at_stake(_w: &Wallet) -> bool {
        #[cfg(feature = "exchange")]
        return crate::exchange::at_stake(_w);
        #[cfg(not(feature = "exchange"))]
        false
    }

    /// Swap work only this wallet can finish.
    pub fn work(w: &Wallet) -> bool {
        #[cfg(feature = "exchange")]
        if crate::exchange::busy(w) || crate::exchange::at_stake(w) {
            return true;
        }
        exchange_work(w)
    }
}

pub(crate) fn cached(w: &Wallet) -> Cached {
    Cached {
        balance: w.balance(),
        short: w.address().short(),
        synced: w.synced_height(),
        incoming: w.incoming().iter().map(|i| i.value).sum(),
    }
}

/// Whether a wallet file holds swap work only it can finish: a swap not over, an open offer
/// or take of the board, a link to a swap. Read from the records the desktop wallet and the
/// exchange keep in the file, so a wallet with such work is never removed.
pub(crate) fn exchange_work(w: &Wallet) -> bool {
    let now = krypton_light::clock::now();
    let swaps = w
        .app_data("swaps")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter().any(|s| {
                !matches!(
                    s["stage"].as_str(),
                    Some("done") | Some("refunded") | Some("failed")
                )
            })
        });
    let board = w.app_data("board").is_some_and(|b| {
        b["offers"].as_array().is_some_and(|a| {
            a.iter().any(|o| {
                !o["cancelled"].as_bool().unwrap_or(false)
                    && !o["taken"].as_bool().unwrap_or(false)
                    && o["offer"]["expires"].as_u64().unwrap_or(u64::MAX) > now
            })
        }) || b["takes"].as_array().is_some_and(|a| {
            a.iter()
                .any(|x| !x["gone"].as_bool().unwrap_or(false) && x["swap_id"].is_null())
        }) || b["links"].as_array().is_some_and(|a| !a.is_empty())
    });
    swaps || board
}

/// GNR held back for open sell offers without a note of their own (the desktop wallet's
/// `board::reserved`).
#[cfg_attr(feature = "exchange", allow(dead_code))]
pub(crate) fn offers_reserved(w: &Wallet) -> u64 {
    let now = krypton_light::clock::now();
    w.app_data("board")
        .and_then(|b| b["offers"].as_array())
        .map(|a| {
            a.iter()
                .filter(|m| m["reserve"].is_null())
                .filter(|m| {
                    m["offer"]["side"] == "sell_gnr"
                        && !m["taken"].as_bool().unwrap_or(false)
                        && !m["cancelled"].as_bool().unwrap_or(false)
                        && m["offer"]["expires"].as_u64().unwrap_or(0) > now
                })
                .map(|m| {
                    m["offer"]["gnr"]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_add(krypton_wallet_core::DEFAULT_FEE)
                })
                .fold(0u64, u64::saturating_add)
        })
        .unwrap_or(0)
}

/// GNR set aside in notes of their own: for open offers, and what is being released
/// with when (the desktop wallet's `board::held`).
#[cfg_attr(feature = "exchange", allow(dead_code))]
pub(crate) fn held_notes(w: &Wallet) -> (u64, Vec<(u64, u64)>) {
    let (mut open, mut cooling) = (0u64, Vec::new());
    for h in w.holds() {
        let Some(n) = w.note(&h.cm) else { continue };
        match h.until {
            None => open = open.saturating_add(n.value),
            Some(t) => cooling.push((n.value, t)),
        }
    }
    cooling.sort_by_key(|c| c.1);
    (open, cooling)
}

#[cfg(target_arch = "wasm32")]
mod wasm;
