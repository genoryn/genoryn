//! The service: the exchange's wallet, its own node and the database, tied together.
//!
//! One background cycle (every `deposits.poll_secs`) syncs the wallet with light-client
//! verification (FlyClient tip, compact blocks checked against their headers), records new
//! payments, re-checks recent deposits' blocks, credits what has its confirmations and
//! works on withdrawals. The only network peer is the configured node.

use crate::challenge::{self, Challenge};
use crate::config::Config;
use crate::db::{
    ChallengeRecord, CheckReport, Deposit, DepositStatus, Mark, Store, Withdrawal, WithdrawalStatus,
};
use crate::deposits::{self, BlockCheck, GateInput};
use crate::node::{Node, REFUSED, SendVia};
use crate::secrets::{ExchangeKeys, read_secret};
use anyhow::{Context, Result, ensure};
use krypton_core::address::Address;
use krypton_core::types::{Block, BlockHeader, Transaction, tx_root};
use krypton_core::{Hash32, Network};
use krypton_wallet_core::proof::{self, PaymentProof};
use krypton_wallet_core::{OwnedNote, Wallet};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the wallet file keeps its record of this database ([`Mark`]).
const MARK_KEY: &str = "genoryn_exchange_sdk_mark";

#[derive(Clone, Debug, Default, Serialize)]
pub struct Health {
    /// The last cycle completed.
    pub ok: bool,
    /// Deposits may be credited now (every fail-closed check passed in the last cycle).
    pub crediting: bool,
    pub reason: Option<String>,
    pub network: String,
    pub node_height: Option<u64>,
    pub best_peer_height: Option<u64>,
    pub peer_median_height: Option<u64>,
    pub peers: Option<usize>,
    pub proven_height: Option<u64>,
    pub synced_height: Option<u64>,
    pub last_cycle: Option<u64>,
    pub last_ok: Option<u64>,
    pub version: &'static str,
    pub status: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CycleReport {
    pub synced_height: u64,
    pub new_deposits: usize,
    pub credited: usize,
    pub reversed: usize,
    pub orphaned: usize,
    pub withdrawals_sent: usize,
    pub crediting: bool,
    pub gate: Option<String>,
}

pub struct Service {
    pub cfg: Config,
    pub store: Store,
    wallet: Mutex<Wallet>,
    node: Node,
    pow: krypton_pow::Verifier,
    network: Network,
    address: Address,
    keys: ExchangeKeys,
    health: Mutex<Health>,
    /// Serialises cycles and operator actions: they never interleave.
    cycle_lock: Mutex<()>,
    /// Why nothing is sent or credited until an operator accepts the database.
    locked: Mutex<Option<String>>,
    /// The proven height and when it last moved.
    tip_moved: Mutex<Option<(u64, u64)>>,
    /// Nullifiers of the wallet's notes, by (commitment, position).
    nullifiers: Mutex<HashMap<(Hash32, u64), Hash32>>,
    _lock: std::fs::File,
}

/// A short, single-line error for health and logs (never a secret: errors carry none).
pub fn brief(e: &anyhow::Error) -> String {
    let s = format!("{e:#}");
    let s: String = s.chars().filter(|c| !c.is_control()).take(300).collect();
    s
}

fn wallet_mark(w: &Wallet) -> Option<Mark> {
    w.app_data(MARK_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

impl Service {
    pub fn open(cfg: Config) -> Result<Self> {
        cfg.validate()?;
        let network = cfg.network()?;
        let proxies =
            crate::config::proxy_vars(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        if !proxies.is_empty() {
            ensure!(
                cfg.allow_proxy_env,
                "the environment sets {}: the connection to the node would go through that proxy server; unset it, or set allow_proxy_env = true if the proxy is your own",
                proxies.join(", ")
            );
            tracing::warn!(
                "node traffic goes through the proxy named in {}",
                proxies.join(", ")
            );
        }
        let fresh_dir = !cfg.data_dir.exists();
        std::fs::create_dir_all(&cfg.data_dir)
            .with_context(|| format!("cannot create {}", cfg.data_dir.display()))?;
        if fresh_dir || cfg!(unix) {
            crate::perms::restrict(&cfg.data_dir, true)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(cfg.data_dir.join("genoryn-exchange.lock"))?;
        lock.try_lock().map_err(|_| {
            anyhow::anyhow!(
                "another genoryn-exchange already uses {}",
                cfg.data_dir.display()
            )
        })?;
        let secret = read_secret(
            &cfg.secret_env,
            cfg.secret_file.as_deref(),
            "exchange secret",
        )?;
        let keys = ExchangeKeys::from_secret(&secret)?;
        drop(secret);
        let wallet = {
            let pw = read_secret(
                &cfg.wallet_password_env,
                cfg.wallet_password_file.as_deref(),
                "wallet password",
            )?;
            Wallet::open(&cfg.wallet_file, &pw)
                .context("cannot open the wallet (wrong password, or not a wallet file)")?
        };
        ensure!(
            wallet.network() == network,
            "the wallet is for {}, the config says {}",
            wallet.network().as_str(),
            network.as_str()
        );
        let node = Node::new(&cfg.node_url)?;
        let p = network.params();
        let pow =
            krypton_pow::Verifier::new(p.pow, krypton_core::consensus::genesis_block(&p).hash());
        let address = wallet.address();
        let db_path = cfg.data_dir.join("exchange.redb");
        let store = Store::open(&db_path)?;
        if cfg!(unix) {
            crate::perms::restrict(&db_path, false)?;
        }
        crate::perms::warn_if_readable(&[
            ("the data folder", cfg.data_dir.as_path()),
            ("the database", db_path.as_path()),
            ("the wallet file", cfg.wallet_file.as_path()),
        ]);
        let fp = hex::encode(&blake3::hash(address.encode().as_bytes()).as_bytes()[..16]);
        store.bind(network.as_str(), &fp, &cfg.exchange_id)?;
        let locked = match wallet_mark(&wallet) {
            Some(m) => store.mark()?.behind(&m),
            None => None,
        };
        if let Some(why) = &locked {
            tracing::error!(
                "{why}. Nothing is sent or credited until an operator checks the database and accepts it (POST /admin/accept-database)"
            );
        }
        Ok(Self {
            store,
            wallet: Mutex::new(wallet),
            node,
            pow,
            network,
            address,
            keys,
            health: Mutex::new(Health {
                network: network.as_str().into(),
                version: VERSION,
                status: "starting",
                ..Default::default()
            }),
            cycle_lock: Mutex::new(()),
            locked: Mutex::new(locked),
            tip_moved: Mutex::new(None),
            nullifiers: Mutex::new(HashMap::new()),
            _lock: lock,
            cfg,
        })
    }

    /// Checks (and repairs) the database and settles withdrawals interrupted by a stop.
    /// Run once at start.
    pub fn recover(&self) -> Result<CheckReport> {
        let _one = self.cycle_lock.lock();
        let rep = self.store.check(true)?;
        for x in self.store.withdrawals_in(&[WithdrawalStatus::Sending])? {
            let w = self.wallet.lock();
            match self.find_sent(&w, &x)? {
                Some(txid) => self.finish_sent(&w, &x.id, txid, &[WithdrawalStatus::Sending])?,
                None => {
                    self.store
                        .transition_withdrawal(&x.id, &[WithdrawalStatus::Sending], |y| {
                            y.status = WithdrawalStatus::NeedsReview;
                            y.updated = krypton_core::now();
                            y.last_error = Some("the service stopped while sending this withdrawal and the wallet has no record of it: it may have been paid".into());
                        })?;
                }
            }
        }
        self.save_mark()?;
        Ok(rep)
    }

    /// Writes the database's mark into the wallet file (not while the database is in doubt).
    fn save_mark(&self) -> Result<()> {
        if self.locked.lock().is_some() {
            return Ok(());
        }
        let now = self.store.mark()?;
        let mut w = self.wallet.lock();
        if wallet_mark(&w).as_ref() != Some(&now) {
            w.set_app_data(MARK_KEY, serde_json::to_value(&now)?)?;
        }
        Ok(())
    }

    /// The operator checked the database (e.g. after a restore) and accepts it: sending and
    /// crediting resume, and the wallet remembers this database from now on.
    pub fn accept_database(&self, operator: &str) -> Result<Value> {
        ensure_operator(operator)?;
        let _one = self.cycle_lock.lock();
        let was = self.locked.lock().take();
        let now = self.store.mark()?;
        self.wallet
            .lock()
            .set_app_data(MARK_KEY, serde_json::to_value(&now)?)?;
        tracing::warn!(
            "the database {} was accepted by {}",
            now.db_id,
            deposits::clean_memo(operator).0
        );
        Ok(json!({ "accepted": true, "was_locked": was, "db_id": now.db_id }))
    }

    pub fn address(&self) -> &Address {
        &self.address
    }

    pub fn network(&self) -> Network {
        self.network
    }

    pub fn db_id(&self) -> Result<String> {
        self.store.db_id()
    }

    pub fn health(&self) -> Result<Value> {
        let h = self.health.lock().clone();
        let mut v = serde_json::to_value(h)?;
        v["db_id"] = json!(self.store.db_id()?);
        v["database_locked"] = json!(self.locked.lock().clone());
        v["confirmations_required"] = json!(self.cfg.deposits.confirmations);
        v["pending_deposits"] = json!(self.store.count_deposits(DepositStatus::Pending)?);
        v["unknown_deposits"] = json!(self.store.count_deposits(DepositStatus::Unknown)?);
        v["reversed_deposits"] = json!(self.store.count_deposits(DepositStatus::Reversed)?);
        v["withdrawals_needing_review"] = json!(
            self.store
                .withdrawals_in(&[WithdrawalStatus::NeedsReview])?
                .len()
        );
        v["deposit_address"] = json!(self.address.encode());
        Ok(v)
    }

    // ---- the cycle ----

    pub fn cycle(&self) -> Result<CycleReport> {
        let _one = self.cycle_lock.lock();
        let now = krypton_core::now();
        let r = self.cycle_inner(now);
        let mut h = self.health.lock();
        h.last_cycle = Some(now);
        match &r {
            Ok(rep) => {
                h.ok = true;
                h.last_ok = Some(now);
                h.crediting = rep.crediting;
                h.reason = rep.gate.clone();
                h.status = if rep.crediting { "ok" } else { "degraded" };
            }
            Err(e) => {
                h.ok = false;
                h.crediting = false;
                h.reason = Some(brief(e));
                h.status = "failing";
            }
        }
        r
    }

    /// What one look at the node and the wallet says: the proven tip, the notes, the
    /// wallet's change and own nullifiers, and the fail-closed gate.
    fn observe(&self, now: u64) -> Result<Observed> {
        let info = self.node.info()?;
        let node_net = info["network"].as_str().unwrap_or_default();
        ensure!(
            node_net == self.network.as_str(),
            "the node is on {node_net}, the wallet on {}",
            self.network.as_str()
        );
        let node_height = info["height"]
            .as_u64()
            .context("the node did not say its height")?;
        let best_peer_height = info["best_peer_height"].as_u64();
        let peers = info["peers"].as_u64().unwrap_or(0) as usize;
        let peer_median = crate::node::median3(&self.node.peer_heights().unwrap_or_default());
        {
            let mut h = self.health.lock();
            h.node_height = Some(node_height);
            h.best_peer_height = best_peer_height;
            h.peer_median_height = peer_median;
            h.peers = Some(peers);
        }
        let (vtip, synced, notes, change, nk) = {
            let mut w = self.wallet.lock();
            w.sync(&self.node.client, |_, _| {})
                .context("the wallet could not sync with the node")?;
            let vtip = w
                .verify_tip(&self.node.client)?
                .context("the node's tip is not proven")?;
            let change: HashSet<String> = w
                .history()
                .iter()
                .filter_map(|h| h.change_cm.clone())
                .collect();
            (
                vtip,
                w.synced_height(),
                w.notes().to_vec(),
                change,
                w.keys.spend.nk,
            )
        };
        let own_nf = {
            let mut cache = self.nullifiers.lock();
            let mut set = HashSet::new();
            for n in &notes {
                if let Some(p) = n.position {
                    let nf = *cache.entry((n.cm, p)).or_insert_with(|| {
                        krypton_crypto::field::digest_to_bytes(&krypton_crypto::rescue::nullifier(
                            &nk, p,
                        ))
                    });
                    set.insert(nf);
                }
            }
            set
        };
        let stalled = {
            let mut t = self.tip_moved.lock();
            match *t {
                Some((h, at)) if h >= vtip.height => now.saturating_sub(at),
                _ => {
                    *t = Some((vtip.height, now));
                    0
                }
            }
        };
        {
            let mut h = self.health.lock();
            h.proven_height = Some(vtip.height);
            h.synced_height = synced;
        }
        let mut gate = deposits::gate(
            &GateInput {
                node_height,
                best_peer_height,
                peer_median,
                peers,
                stalled_secs: stalled,
                proven_height: vtip.height,
                proven_time: vtip.timestamp,
                synced,
                now,
            },
            &self.cfg.deposits,
        );
        if let Some(why) = self.locked.lock().clone() {
            gate = Err(format!("database in doubt: {why}"));
        }
        Ok(Observed {
            vtip,
            synced,
            notes,
            change,
            own_nf,
            gate,
        })
    }

    fn cycle_inner(&self, now: u64) -> Result<CycleReport> {
        let o = self.observe(now)?;
        let mut rep = CycleReport {
            synced_height: o.synced.unwrap_or(0),
            crediting: o.gate.is_ok(),
            gate: o.gate.clone().err(),
            ..Default::default()
        };
        let mut blocks = HashMap::new();
        self.discover(&o, now, &mut blocks, &mut rep)?;
        if o.gate.is_ok() {
            self.recheck_and_credit(&o.vtip, now, &mut rep)?;
            self.withdrawals_step(&o, now, &mut rep)?;
        }
        self.save_mark()?;
        Ok(rep)
    }

    /// Read-only look for `genoryn-exchange check`: the database checked without repairs,
    /// the node and the gate, and how many payments the wallet holds that are not on record
    /// yet. Nothing is credited, sent, recovered or written to the database (the wallet's
    /// own sync updates its file, as any sync does).
    pub fn inspect(&self) -> Result<Value> {
        let _one = self.cycle_lock.lock();
        let db = self.store.check(false)?;
        let o = self.observe(krypton_core::now())?;
        let mut unrecorded = 0usize;
        for n in &o.notes {
            let cm = hex::encode(n.cm);
            if !n.coinbase
                && n.value > 0
                && !o.change.contains(&cm)
                && self.store.deposit_key_by_cm(&cm)?.is_none()
            {
                unrecorded += 1;
            }
        }
        Ok(json!({
            "db_id": self.store.db_id()?,
            "database": db,
            "database_locked": self.locked.lock().clone(),
            "synced_height": o.synced,
            "proven_height": o.vtip.height,
            "crediting": o.gate.is_ok(),
            "gate": o.gate.err(),
            "payments_not_yet_recorded": unrecorded,
            "queued_withdrawals": self.store.withdrawals_in(&[WithdrawalStatus::Queued, WithdrawalStatus::Merging])?.len(),
        }))
    }

    /// A block from the node, accepted only if it is part of the proven chain and its
    /// transactions match its header.
    fn verified_block(
        &self,
        height: u64,
        vtip: &BlockHeader,
        cache: &mut HashMap<u64, (Block, String)>,
    ) -> Result<(Block, String)> {
        if let Some(b) = cache.get(&height) {
            return Ok(b.clone());
        }
        let b = self.node.client.raw_block(height)?;
        ensure!(
            b.header.height == height && tx_root(&b.txs) == b.header.tx_root,
            "the node's block {height} does not match its header"
        );
        ensure!(
            self.node.client.header_in(&b.header, vtip)?,
            "the node's block {height} is not part of the chain proven by proof of work"
        );
        let hash = hex::encode(b.header.hash());
        cache.insert(height, (b.clone(), hash.clone()));
        Ok((b, hash))
    }

    fn is_our_challenge(&self, memo: &str) -> bool {
        Challenge::decode(memo, &self.keys, &self.cfg.exchange_id)
            .ok()
            .and_then(|c| self.store.challenge(&c.nonce_hex()).ok().flatten())
            .is_some_and(|r| r.text == memo)
    }

    fn discover(
        &self,
        o: &Observed,
        now: u64,
        blocks: &mut HashMap<u64, (Block, String)>,
        rep: &mut CycleReport,
    ) -> Result<()> {
        let c = &self.cfg.deposits;
        let vtip = &o.vtip;
        let mut batch: Vec<Deposit> = Vec::new();
        for n in &o.notes {
            let cm = hex::encode(n.cm);
            if n.coinbase || n.value == 0 || o.change.contains(&cm) || n.height > vtip.height {
                continue;
            }
            if let Some(key) = self.store.deposit_key_by_cm(&cm)? {
                let mut d = self
                    .store
                    .deposit(&key)?
                    .context("deposit index is damaged")?;
                let check = d.height != n.height
                    || d.status == DepositStatus::Orphaned
                    || (d.status == DepositStatus::Reversed && d.seen_again_height.is_none());
                if check {
                    let (_, hash) = self.verified_block(n.height, vtip, blocks)?;
                    if deposits::on_seen(&mut d, n.height, &hash, now) {
                        batch.push(d);
                    }
                }
                continue;
            }
            if rep.new_deposits >= c.max_new_per_cycle {
                continue;
            }
            let (block, hash) = self.verified_block(n.height, vtip, blocks)?;
            let (tx, output) = find_output(&block, &n.cm)
                .with_context(|| format!("payment not found in its block {}", n.height))?;
            let own = tx.nullifiers.iter().any(|nf| o.own_nf.contains(&nf.0));
            let (memo, memo_flagged) = deposits::clean_memo(&n.memo);
            let (status, reference, account) = deposits::classify(
                &memo,
                n.value,
                n.coin.is_none(),
                own,
                c,
                |m| self.is_our_challenge(m),
                |r| self.store.account_of(r).ok().flatten(),
            );
            let txid = hex::encode(tx.txid());
            batch.push(Deposit {
                key: Deposit::key_of(&txid, output),
                txid,
                output,
                cm,
                amount: n.value,
                memo,
                memo_flagged,
                reference,
                account,
                height: n.height,
                block_hash: hash,
                confirmations: deposits::confirmations(n.height, vtip.height),
                status,
                prev_status: None,
                first_seen: now,
                updated: now,
                credited_at: None,
                reversed_at: None,
                assigned_by: None,
                seen_again_height: None,
                seq: 0,
            });
            rep.new_deposits += 1;
        }
        self.store.save_deposits(&mut batch)
    }

    /// Whether the deposit's block is still in the proven chain. A node whose header at that
    /// height is not in its own proven chain is misbehaving: an error, never a reversal.
    fn block_check(
        &self,
        height: u64,
        hash: &str,
        vtip: &BlockHeader,
        cache: &mut HashMap<u64, BlockCheck>,
    ) -> Result<BlockCheck> {
        if let Some(c) = cache.get(&height) {
            return Ok(*c);
        }
        let c = if height > vtip.height {
            BlockCheck::Gone
        } else {
            let h = self.node.client.header(height)?;
            ensure!(
                h.height == height && self.node.client.header_in(&h, vtip)?,
                "the node's header {height} is not part of its proven chain"
            );
            if hex::encode(h.hash()) == hash {
                BlockCheck::Same
            } else {
                BlockCheck::Gone
            }
        };
        cache.insert(height, c);
        Ok(c)
    }

    fn recheck_and_credit(
        &self,
        vtip: &BlockHeader,
        now: u64,
        rep: &mut CycleReport,
    ) -> Result<()> {
        let c = &self.cfg.deposits;
        let mut cache = HashMap::new();
        let mut batch = Vec::new();
        for mut d in self.store.open_deposits()? {
            if !deposits::watched(&d, vtip.height, c) {
                continue;
            }
            let before = d.clone();
            let chk = self.block_check(d.height, &d.block_hash, vtip, &mut cache)?;
            if deposits::on_block_check(&mut d, chk, vtip.height, now) {
                match d.status {
                    DepositStatus::Reversed => {
                        rep.reversed += 1;
                        tracing::error!(
                            deposit = %d.key,
                            "a credited deposit's block left the chain: the credit is reversed, review it"
                        );
                    }
                    DepositStatus::Orphaned => rep.orphaned += 1,
                    _ => {}
                }
            }
            if deposits::try_credit(&mut d, c, now) {
                rep.credited += 1;
            }
            if d != before {
                batch.push(d);
            }
        }
        self.store.save_deposits(&mut batch)
    }

    // ---- withdrawals ----

    fn fee(&self) -> u64 {
        use krypton_wallet_core::{DEFAULT_FEE, MAX_FEE, MIN_FEE, transfer_fee};
        if self.cfg.withdrawals.fee > 0 {
            return self.cfg.withdrawals.fee;
        }
        match self.node.client.fee_rates() {
            Ok(Some(r)) => transfer_fee(r.normal_per_kb).clamp(MIN_FEE, MAX_FEE),
            _ => DEFAULT_FEE,
        }
    }

    /// Wallet payments with the withdrawal's details (address, amount, memo) that no
    /// withdrawal claims and no operator declared foreign: a database restored from an older
    /// backup, or replaced, would otherwise pay them again.
    fn unowned_sends(&self, w: &Wallet, x: &Withdrawal) -> Result<Vec<String>> {
        let claimed = self.store.withdrawal_txids()?;
        let mut out = Vec::new();
        for h in w.history() {
            let paid = u64::try_from(-h.amount)
                .ok()
                .map(|a| a.saturating_sub(h.fee));
            if h.disclosure.is_some()
                && h.to_full.as_deref() == Some(x.address.as_str())
                && h.memo == x.memo
                && paid == Some(x.amount)
                && !claimed.contains(&h.txid)
                && !self.store.acknowledged(&h.txid)?
            {
                out.push(h.txid.clone());
            }
        }
        Ok(out)
    }

    /// The wallet's record of a payment this withdrawal made, if any (after an error or a
    /// stop while sending).
    fn find_sent(&self, w: &Wallet, x: &Withdrawal) -> Result<Option<Hash32>> {
        let Some(started) = x.started_at else {
            return Ok(None);
        };
        let claimed = self.store.withdrawal_txids()?;
        let found = w.history().iter().find(|h| {
            let paid = u64::try_from(-h.amount)
                .ok()
                .map(|a| a.saturating_sub(h.fee));
            h.disclosure.is_some()
                && h.to_full.as_deref() == Some(x.address.as_str())
                && paid == Some(x.amount)
                && h.memo == x.memo
                && h.time + 5 >= started
                && !claimed.contains(&h.txid)
        });
        Ok(match found {
            Some(h) => Some(
                hex::decode(&h.txid)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("bad txid in wallet history"))?,
            ),
            None => None,
        })
    }

    fn finish_sent(
        &self,
        w: &Wallet,
        id: &str,
        txid: Hash32,
        from: &[WithdrawalStatus],
    ) -> Result<()> {
        let tid = hex::encode(txid);
        let proof = w.payment_proof(&tid).ok();
        let note = crate::node::unacknowledged(w, &txid).map(|r| format!("{UNACKNOWLEDGED}{r}"));
        let h = w.history().iter().find(|h| h.txid == tid);
        let expiry = h.and_then(|h| h.expiry);
        let fee = h.map(|h| h.fee);
        let raw = self
            .node
            .client
            .pending_tx(&txid)
            .ok()
            .flatten()
            .map(|t| hex::encode(t.to_bytes()));
        self.store.transition_withdrawal(id, from, |y| {
            y.status = WithdrawalStatus::Submitted;
            y.txid = Some(tid.clone());
            y.proof = proof;
            y.expiry = expiry;
            y.fee = y.fee.or(fee);
            if raw.is_some() {
                y.raw_tx = raw;
            }
            y.last_error = note;
            y.candidates.clear();
            y.updated = krypton_core::now();
        })?;
        tracing::info!(withdrawal = %id, txid = %tid, "withdrawal submitted");
        Ok(())
    }

    fn withdrawals_step(&self, o: &Observed, now: u64, rep: &mut CycleReport) -> Result<()> {
        self.track_submitted(&o.vtip, now)?;
        let queue = self
            .store
            .withdrawals_in(&[WithdrawalStatus::Queued, WithdrawalStatus::Merging])?;
        for x in queue.into_iter().take(self.cfg.withdrawals.max_per_cycle) {
            match self.process_withdrawal(&x, now)? {
                Step::Sent => rep.withdrawals_sent += 1,
                Step::Next => {}
                Step::WalletBusy => break,
            }
        }
        Ok(())
    }

    fn track_submitted(&self, vtip: &BlockHeader, now: u64) -> Result<()> {
        let c = &self.cfg.deposits;
        let horizon = c.confirmations + c.reorg_watch_blocks;
        let active = self
            .store
            .withdrawals_in(&[WithdrawalStatus::Submitted, WithdrawalStatus::Confirmed])?;
        for x in active {
            if x.status == WithdrawalStatus::Confirmed && x.confirmations >= horizon {
                continue;
            }
            let Some(tid) = x.txid.clone() else { continue };
            let txid: Hash32 = match hex::decode(&tid).ok().and_then(|v| v.try_into().ok()) {
                Some(t) => t,
                None => continue,
            };
            let (entry, unack) = {
                let w = self.wallet.lock();
                (
                    w.history().iter().find(|h| h.txid == tid).cloned(),
                    crate::node::unacknowledged(&w, &txid),
                )
            };
            let mined = match &entry {
                Some(h) => h.height,
                // Freed by the wallet, or its history was rebuilt: ask the own node.
                None => self.node.client.tx_height(&txid).unwrap_or(None),
            };
            let mut y = x.clone();
            match unack {
                Some(r) if mined.is_none() => y.last_error = Some(format!("{UNACKNOWLEDGED}{r}")),
                _ if y
                    .last_error
                    .as_deref()
                    .is_some_and(|e| e.starts_with(UNACKNOWLEDGED)) =>
                {
                    y.last_error = None
                }
                _ => {}
            }
            match mined {
                Some(h) => {
                    y.status = WithdrawalStatus::Confirmed;
                    y.height = Some(h);
                    y.confirmations = deposits::confirmations(h, vtip.height);
                }
                None => {
                    y.height = None;
                    y.confirmations = 0;
                    match y.expiry {
                        Some(e) if deposits::expired(e, vtip.height, c.reorg_watch_blocks) => {
                            y.status = WithdrawalStatus::Expired;
                        }
                        e => {
                            y.status = WithdrawalStatus::Submitted;
                            if e.is_none_or(|e| vtip.height <= e)
                                && let Some(raw) = y.raw_tx.clone()
                            {
                                self.rebroadcast(&txid, &raw, &mut y);
                            }
                        }
                    }
                }
            }
            if y != x {
                y.updated = now;
                if y.status == WithdrawalStatus::Expired {
                    tracing::warn!(withdrawal = %y.id, "withdrawal expired without being mined; the coins are back in the wallet");
                }
                self.store.save_withdrawal(&y)?;
            }
        }
        Ok(())
    }

    /// Sends the signed transaction again if the node no longer has it (it is the same
    /// transaction: it can be mined once at most, and never after its expiry height).
    fn rebroadcast(&self, txid: &Hash32, raw: &str, y: &mut Withdrawal) {
        if !matches!(self.node.client.pending_tx(txid), Ok(None)) {
            return;
        }
        let Some(tx) = hex::decode(raw)
            .ok()
            .and_then(|b| Transaction::from_bytes(&b).ok())
            .filter(|t| t.txid() == *txid)
        else {
            return;
        };
        match self.node.submit(&tx) {
            Ok(_) => {
                y.rebroadcasts += 1;
                tracing::info!(withdrawal = %y.id, "withdrawal rebroadcast to the node");
            }
            Err(e) => y.last_error = Some(format!("rebroadcast: {}", brief(&e))),
        }
    }

    fn process_withdrawal(&self, x: &Withdrawal, now: u64) -> Result<Step> {
        let addr = match Address::decode(&x.address) {
            Ok(a) if a.network == self.network => a,
            _ => {
                self.store.transition_withdrawal(&x.id, &[x.status], |y| {
                    y.status = WithdrawalStatus::Cancelled;
                    y.last_error = Some("invalid address".into());
                    y.updated = now;
                })?;
                return Ok(Step::Next);
            }
        };
        let fee = self.fee();
        let mut w = self.wallet.lock();
        let candidates = self.unowned_sends(&w, x)?;
        if !candidates.is_empty() {
            self.store.transition_withdrawal(&x.id, &[x.status], |y| {
                y.status = WithdrawalStatus::NeedsReview;
                y.candidates = candidates.clone();
                y.last_error = Some("the wallet already shows a payment with these details that no withdrawal claims (database restored or replaced?): resolve it with paid_by or not_paid_by".into());
                y.updated = now;
            })?;
            tracing::error!(withdrawal = %x.id, "a matching payment is already in the wallet: not sent, review it");
            return Ok(Step::Next);
        }
        let bal = w.balance();
        if w.needs_consolidation(x.amount, fee) {
            if bal.pending > 0 {
                return Ok(Step::WalletBusy);
            }
            match w.consolidate(&SendVia(&self.node), fee, 64) {
                Ok(ids) => {
                    tracing::info!(withdrawal = %x.id, merges = ids.len(), "merging notes before a withdrawal");
                    self.store.transition_withdrawal(&x.id, &[x.status], |y| {
                        y.status = WithdrawalStatus::Merging;
                        y.last_error = None;
                        y.updated = now;
                    })?;
                }
                Err(e) => self.note_error(x, &format!("merging notes: {}", brief(&e)), now)?,
            }
            return Ok(Step::WalletBusy);
        }
        let need = x.amount.saturating_add(fee);
        if bal.spendable < need {
            let msg = format!(
                "insufficient spendable funds: {} spendable, {} needed (coins being sent or not yet confirmed come back)",
                krypton_core::emission::format_amount(bal.spendable),
                krypton_core::emission::format_amount(need)
            );
            self.note_error(x, &msg, now)?;
            return Ok(Step::Next);
        }
        let started_height = w.synced_height();
        let x = self.store.transition_withdrawal(&x.id, &[x.status], |y| {
            y.status = WithdrawalStatus::Sending;
            y.started_at = Some(now);
            y.started_height = started_height;
            y.fee = Some(fee);
            y.updated = now;
        })?;
        match w.send(&SendVia(&self.node), &addr, x.amount, fee, &x.memo) {
            Ok(txid) => {
                self.finish_sent(&w, &x.id, txid, &[WithdrawalStatus::Sending])?;
                Ok(Step::Sent)
            }
            Err(e) => {
                let refused = crate::node::is_refusal(&e);
                // A refusal means the node took nothing; on 1.0.68 the wallet may still list
                // the send only if it was taken, so this looks only for other outcomes.
                if !refused && let Some(txid) = self.find_sent(&w, &x)? {
                    self.finish_sent(&w, &x.id, txid, &[WithdrawalStatus::Sending])?;
                    return Ok(Step::Sent);
                }
                let msg = brief(&e);
                let status = if refused {
                    after_refusal(x.refusals + 1)
                } else if safe_send_error(&msg) {
                    WithdrawalStatus::Queued
                } else {
                    WithdrawalStatus::NeedsReview
                };
                let reason = if refused {
                    format!("refused by the node: {}", crate::node::refusal_reason(&e))
                } else {
                    msg
                };
                self.store
                    .transition_withdrawal(&x.id, &[WithdrawalStatus::Sending], |y| {
                        y.status = status;
                        y.refusals += u32::from(refused);
                        y.last_error = Some(reason.clone());
                        y.updated = now;
                    })?;
                match status {
                    WithdrawalStatus::NeedsReview => {
                        tracing::error!(withdrawal = %x.id, "sending failed in a way that may have paid: review it")
                    }
                    WithdrawalStatus::Failed => {
                        tracing::warn!(withdrawal = %x.id, "the node refused this withdrawal {} times; not tried again", MAX_REFUSALS)
                    }
                    _ => {}
                }
                Ok(Step::Next)
            }
        }
    }

    fn note_error(&self, x: &Withdrawal, msg: &str, now: u64) -> Result<()> {
        if x.last_error.as_deref() != Some(msg) {
            self.store.transition_withdrawal(&x.id, &[x.status], |y| {
                y.last_error = Some(msg.to_string());
                y.updated = now;
            })?;
        }
        Ok(())
    }

    // ---- requests from the API ----

    pub fn deposits(
        &self,
        since: u64,
        limit: usize,
        status: Option<DepositStatus>,
    ) -> Result<Vec<Deposit>> {
        self.store
            .deposits_since(since, limit.clamp(1, 1000), status)
    }

    /// The manual queue: payments with a memo that names no reference, and Krypton coins.
    pub fn unknown_deposits(&self, limit: usize) -> Result<Vec<Deposit>> {
        let limit = limit.clamp(1, 1000);
        let mut v = self
            .store
            .deposits_since(0, limit, Some(DepositStatus::Unknown))?;
        v.extend(
            self.store
                .deposits_since(0, limit, Some(DepositStatus::NotGnr))?,
        );
        v.sort_by_key(|d| d.seq);
        v.truncate(limit);
        Ok(v)
    }

    /// The operator's decision to credit an unknown deposit to `account`. It needs the
    /// customer's payment proof for exactly that output, checked on the node now: the
    /// exchange's own change or merges (whose proofs nobody else can make) can never be
    /// given away this way.
    pub fn assign_deposit(
        &self,
        txid: &str,
        output: u8,
        account: &str,
        operator: &str,
        proof_text: &str,
    ) -> Result<Deposit> {
        ensure!(
            crate::reference::valid_account(account),
            "INVALID: account: 1 to 64 letters, digits or _.:@-"
        );
        ensure_operator(operator)?;
        let txid = txid.trim().to_ascii_lowercase();
        let (p, r) = self.verify(proof_text.trim())?;
        ensure!(
            r.txid == txid && p.output == output,
            "REJECTED: the proof is for {}:{}, not for this deposit",
            r.txid,
            p.output
        );
        ensure!(
            r.recipient_confirmed == Some(true),
            "REJECTED: the proof does not show a payment to this exchange"
        );
        ensure!(!r.pending, "NOT_YET: the payment is not in a block yet");
        let _one = self.cycle_lock.lock();
        let d = self.store.assign_deposit(
            &Deposit::key_of(&txid, output),
            account,
            &deposits::clean_memo(operator).0,
            krypton_core::now(),
        )?;
        tracing::info!(deposit = %d.key, "deposit assigned by an operator");
        Ok(d)
    }

    pub fn reference(&self, account: &str) -> Result<(String, bool)> {
        ensure!(
            crate::reference::valid_account(account),
            "INVALID: account: 1 to 64 letters, digits or _.:@-"
        );
        self.store
            .reference_for(account, &self.cfg.deposits.reference_prefix)
    }

    pub fn request_withdrawal(
        &self,
        id: &str,
        address: &str,
        amount: u64,
        memo: &str,
    ) -> Result<(Withdrawal, bool)> {
        ensure!(
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)),
            "INVALID: id: 1 to 64 letters, digits or _.:-"
        );
        let a = Address::decode(address.trim())
            .map_err(|e| anyhow::anyhow!("INVALID: address: {e}"))?;
        ensure!(
            a.network == self.network,
            "INVALID: the address is for {}",
            a.network.as_str()
        );
        ensure!(
            a.owner != self.address.owner,
            "INVALID: that is this exchange's own address"
        );
        ensure!(amount > 0, "INVALID: amount must be positive (krypton)");
        let max = self.cfg.withdrawals.max_amount;
        ensure!(
            max == 0 || amount <= max,
            "INVALID: amount above withdrawals.max_amount ({max})"
        );
        ensure!(
            memo.len() <= krypton_core::types::MEMO_LEN,
            "INVALID: memo: at most {} bytes",
            krypton_core::types::MEMO_LEN
        );
        ensure!(
            !memo.chars().any(|c| c.is_control()),
            "INVALID: memo: no control characters"
        );
        let now = krypton_core::now();
        let w = Withdrawal {
            id: id.to_string(),
            address: a.encode(),
            amount,
            memo: memo.to_string(),
            status: WithdrawalStatus::Queued,
            fee: None,
            txid: None,
            proof: None,
            expiry: None,
            height: None,
            confirmations: 0,
            created: now,
            updated: now,
            started_at: None,
            started_height: None,
            candidates: vec![],
            rebroadcasts: 0,
            refusals: 0,
            last_error: None,
            raw_tx: None,
        };
        self.store
            .insert_withdrawal(&w, self.cfg.withdrawals.max_queue)
    }

    pub fn withdrawal(&self, id: &str) -> Result<Withdrawal> {
        self.store
            .withdrawal(id)?
            .context("NOT_FOUND: no such withdrawal")
    }

    /// Cancels a withdrawal; it is never sent afterwards. A queued one at once. One under
    /// review whose sending was uncertain only when no transaction made then can still be
    /// mined and the wallet shows no spend that nothing explains
    /// ([`deposits::may_cancel_uncertain`]).
    pub fn cancel_withdrawal(&self, id: &str, operator: &str) -> Result<Withdrawal> {
        ensure_operator(operator)?;
        let op = deposits::clean_memo(operator).0;
        let _one = self.cycle_lock.lock();
        let x = self.withdrawal(id)?;
        if x.status == WithdrawalStatus::NeedsReview && x.started_at.is_some() {
            let started = x.started_height.context(
                "CONFLICT: no start height is recorded for this withdrawal, so it cannot be shown unpaid; resolve it with paid_by",
            )?;
            let w = self.wallet.lock();
            let synced = w.synced_height().unwrap_or(0);
            let sends: HashSet<u64> = w
                .history()
                .iter()
                .filter(|h| h.amount < 0)
                .filter_map(|h| h.height)
                .collect();
            let unexplained = deposits::unexplained_spend(
                w.notes().iter().filter_map(|n| n.spent_height),
                &sends,
                started,
            );
            deposits::may_cancel_uncertain(
                started,
                synced,
                self.cfg.deposits.reorg_watch_blocks,
                unexplained,
            )
            .map_err(|e| anyhow::anyhow!(e))?;
        }
        self.store.transition_withdrawal(
            id,
            &[WithdrawalStatus::Queued, WithdrawalStatus::NeedsReview],
            |y| {
                y.status = WithdrawalStatus::Cancelled;
                y.last_error = Some(format!("cancelled by {op}"));
                y.updated = krypton_core::now();
            },
        )
    }

    /// Settles a withdrawal under review: `paid_by` links it to the wallet payment that paid
    /// it; `not_paid_by` declares the matching wallet payments foreign (they are remembered,
    /// and the withdrawal is queued again). The latter only for one never sent by this
    /// database (an uncertain send is settled with `paid_by` or a guarded cancel).
    pub fn resolve_withdrawal(
        &self,
        id: &str,
        operator: &str,
        paid_by: Option<&str>,
        not_paid_by: Option<&[String]>,
    ) -> Result<Withdrawal> {
        ensure_operator(operator)?;
        let op = deposits::clean_memo(operator).0;
        let _one = self.cycle_lock.lock();
        let x = self.withdrawal(id)?;
        ensure!(
            x.status == WithdrawalStatus::NeedsReview,
            "CONFLICT: withdrawal {id} is {:?}, not under review",
            x.status
        );
        match (paid_by, not_paid_by) {
            (Some(t), None) => {
                let t = t.trim().to_ascii_lowercase();
                let w = self.wallet.lock();
                let h = w
                    .history()
                    .iter()
                    .find(|h| h.txid == t)
                    .context("INVALID: the wallet has no payment with that txid")?;
                ensure!(
                    h.to_full.as_deref() == Some(x.address.as_str()),
                    "INVALID: that payment went to another address"
                );
                ensure!(
                    !self.store.withdrawal_txids()?.contains(&t),
                    "CONFLICT: another withdrawal already claims that payment"
                );
                let txid: Hash32 = hex::decode(&t)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("INVALID: txid"))?;
                self.finish_sent(&w, id, txid, &[WithdrawalStatus::NeedsReview])?;
                drop(w);
                tracing::warn!(withdrawal = %id, "resolved by {op}: paid by {t}");
                self.withdrawal(id)
            }
            (None, Some(list)) => {
                ensure!(
                    x.started_at.is_none(),
                    "CONFLICT: this withdrawal's own sending was uncertain; resolve it with paid_by, or cancel it once that is safe"
                );
                let list: Vec<String> =
                    list.iter().map(|t| t.trim().to_ascii_lowercase()).collect();
                ensure!(
                    x.candidates.iter().all(|c| list.contains(c)),
                    "INVALID: not_paid_by must name every matching payment: {}",
                    x.candidates.join(", ")
                );
                self.store.acknowledge_sends(&x.candidates, &op)?;
                let y = self.store.transition_withdrawal(
                    id,
                    &[WithdrawalStatus::NeedsReview],
                    |y| {
                        y.status = WithdrawalStatus::Queued;
                        y.last_error = Some(format!("{op} declared the matching payments foreign"));
                        y.candidates.clear();
                        y.updated = krypton_core::now();
                    },
                )?;
                tracing::warn!(withdrawal = %id, "resolved by {op}: matching payments declared foreign, queued again");
                Ok(y)
            }
            _ => anyhow::bail!("INVALID: give exactly one of paid_by or not_paid_by"),
        }
    }

    fn verify(&self, text: &str) -> Result<(PaymentProof, proof::PaymentReport)> {
        ensure!(text.len() <= 1024, "INVALID: not a payment proof");
        let p = PaymentProof::decode(text)
            .map_err(|e| anyhow::anyhow!("INVALID: not a payment proof: {e}"))?;
        ensure!(
            p.network == self.network,
            "INVALID: the proof is for {}",
            p.network.as_str()
        );
        let r = proof::verify_for(&p, &self.node.client, Some(&self.address), &self.pow)
            .map_err(|e| anyhow::anyhow!("REJECTED: {}", brief(&e)))?;
        Ok((p, r))
    }

    /// Checks a customer's payment proof on the exchange's own node. Nothing is credited:
    /// an unknown deposit goes to an account only through [`Self::assign_deposit`].
    pub fn verify_proof(&self, text: &str) -> Result<Value> {
        let (p, r) = self.verify(text.trim())?;
        let to_us = r.recipient_confirmed == Some(true);
        let key = Deposit::key_of(&r.txid, p.output);
        let deposit = if to_us {
            self.store.deposit(&key)?
        } else {
            None
        };
        let (memo, memo_flagged) = deposits::clean_memo(&r.memo);
        Ok(json!({
            "valid": true,
            "paid_to_this_exchange": to_us,
            "txid": r.txid,
            "output": p.output,
            "amount": r.value,
            "coin": r.coin,
            "memo": memo,
            "memo_flagged": memo_flagged,
            "height": r.height,
            "confirmations": r.confirmations,
            "pending": r.pending,
            "time": r.time,
            "deposit": deposit,
            "note": if !to_us {
                "the proof is valid but the payment did not go to this exchange"
            } else if deposit.is_none() {
                "paid to this exchange, but the wallet has not recorded it yet (wait for the next cycle)"
            } else {
                "paid to this exchange; see the deposit record"
            },
        }))
    }

    pub fn issue_challenge(&self, label: Option<&str>) -> Result<Value> {
        self.issue_challenge_ttl(label, self.cfg.challenges.ttl_secs)
    }

    pub fn issue_challenge_ttl(&self, label: Option<&str>, ttl: u64) -> Result<Value> {
        let ch = &self.cfg.challenges;
        ensure!(
            ch.enabled,
            "NOT_FOUND: challenges are turned off in the config"
        );
        if let Some(l) = label {
            ensure!(
                crate::reference::valid_account(l),
                "INVALID: label: 1 to 64 letters, digits or _.:@-"
            );
        }
        let now = krypton_core::now();
        let c = Challenge::new(&self.cfg.exchange_id, now + ttl);
        let text = c.encode(&self.keys);
        self.store.insert_challenge(
            &ChallengeRecord {
                nonce: c.nonce_hex(),
                text: text.clone(),
                issued: now,
                expires_at: c.expires_at,
                label: label.map(str::to_string),
                used_by: None,
                used_at: None,
            },
            ch.max_open,
            now,
        )?;
        Ok(json!({
            "challenge": text,
            "expires_at": c.expires_at,
            "pay_to": self.address.encode(),
            "min_amount": ch.min_amount,
            "min_confirmations": ch.min_confirmations,
            "instructions": format!(
                "Pay at least {} GNR to the address, with exactly the challenge text as the memo, before it expires. Then hand over the payment proof (gnrpay1...) of that payment.",
                krypton_core::emission::format_amount(ch.min_amount)
            ),
            "statement": challenge::STATEMENT,
        }))
    }

    pub fn verify_challenge(&self, text: &str, proof_text: &str) -> Result<Value> {
        let ch = &self.cfg.challenges;
        ensure!(
            ch.enabled,
            "NOT_FOUND: challenges are turned off in the config"
        );
        let text = text.trim();
        let c = Challenge::decode(text, &self.keys, &self.cfg.exchange_id)
            .map_err(|e| anyhow::anyhow!("REJECTED: {e}"))?;
        let rec = self
            .store
            .challenge(&c.nonce_hex())?
            .context("REJECTED: this exchange has no record of that challenge")?;
        ensure!(
            rec.text == text,
            "REJECTED: challenge text differs from the one issued"
        );
        ensure!(
            rec.used_by.is_none(),
            "REPLAY: this challenge was already used"
        );
        let now = krypton_core::now();
        ensure!(
            now <= c.expires_at,
            "EXPIRED: this challenge expired at {} (unix time); ask for a new one",
            c.expires_at
        );
        let (p, r) = self.verify(proof_text.trim())?;
        ensure!(
            r.recipient_confirmed == Some(true),
            "REJECTED: the payment did not go to this exchange's address"
        );
        ensure!(r.coin.is_none(), "REJECTED: the payment must be in GNR");
        ensure!(
            !r.pending && r.confirmations >= ch.min_confirmations,
            "NOT_YET: the payment needs {} confirmation(s), it has {}",
            ch.min_confirmations,
            r.confirmations
        );
        ensure!(
            r.time <= c.expires_at,
            "EXPIRED: the payment was mined after the challenge expired"
        );
        ensure!(
            r.memo.trim() == rec.text,
            "REJECTED: the payment's memo is not this challenge"
        );
        ensure!(
            r.value >= ch.min_amount,
            "REJECTED: the payment is below the minimum of {} krypton",
            ch.min_amount
        );
        let key = Deposit::key_of(&r.txid, p.output);
        let used = self.store.use_challenge(&rec.nonce, &key, now)?;
        Ok(json!({
            "verified": true,
            "challenge": used.text,
            "label": used.label,
            "txid": r.txid,
            "output": p.output,
            "amount": r.value,
            "height": r.height,
            "confirmations": r.confirmations,
            "statement": challenge::STATEMENT,
        }))
    }
}

struct Observed {
    vtip: BlockHeader,
    synced: Option<u64>,
    notes: Vec<OwnedNote>,
    change: HashSet<String>,
    own_nf: HashSet<Hash32>,
    gate: Result<(), String>,
}

enum Step {
    Sent,
    Next,
    WalletBusy,
}

fn ensure_operator(op: &str) -> Result<()> {
    ensure!(
        !op.trim().is_empty() && op.len() <= 64,
        "INVALID: operator: say who decided (1 to 64 characters)"
    );
    Ok(())
}

/// Wallet errors raised before anything is submitted, and the node's explicit refusal:
/// retrying is safe. Everything else (a timeout, a proxy's 502/504, an unreadable answer,
/// a failure to save) may have paid.
const SAFE_SEND_ERRORS: &[&str] = &[
    REFUSED,
    "insufficient spendable funds",
    "NEEDS_CONSOLIDATION",
    "sync the wallet first",
    "recipient address is for",
    "amount must be positive",
    "the fee must be between",
];

pub fn safe_send_error(msg: &str) -> bool {
    SAFE_SEND_ERRORS.iter().any(|p| msg.starts_with(p))
}

/// Explicit refusals by the node after which a withdrawal is given up (`failed`).
pub const MAX_REFUSALS: u32 = 3;

/// A withdrawal the node explicitly refused for the `n`th time: tried again (the wallet
/// may resync, a fee estimate may change) up to [`MAX_REFUSALS`] times, then failed.
pub fn after_refusal(n: u32) -> WithdrawalStatus {
    if n >= MAX_REFUSALS {
        WithdrawalStatus::Failed
    } else {
        WithdrawalStatus::Queued
    }
}

/// What a withdrawal says while no node has confirmed taking its transaction.
const UNACKNOWLEDGED: &str = "sent, but no node has confirmed taking it yet: ";

/// The transaction and output index that created the note `cm` in `block`.
pub fn find_output<'a>(block: &'a Block, cm: &Hash32) -> Option<(&'a Transaction, u8)> {
    for tx in &block.txs {
        for (i, o) in tx.all_outputs().into_iter().enumerate() {
            if o.cm == *cm {
                return Some((tx, u8::try_from(i).ok()?));
            }
        }
    }
    None
}

/// Runs the background cycle until `stop` is set.
pub fn run_loop(svc: &Service, stop: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
    let every = std::time::Duration::from_secs(svc.cfg.deposits.poll_secs);
    let mut last_err = String::new();
    while !stop.load(Ordering::Relaxed) {
        match svc.cycle() {
            Ok(r) => {
                if !last_err.is_empty() {
                    tracing::info!("the cycle works again");
                    last_err.clear();
                }
                if let Some(g) = &r.gate {
                    tracing::warn!("not crediting: {g}");
                }
                if r.new_deposits + r.credited + r.reversed + r.withdrawals_sent > 0 {
                    tracing::info!(
                        height = r.synced_height,
                        new = r.new_deposits,
                        credited = r.credited,
                        reversed = r.reversed,
                        withdrawals = r.withdrawals_sent,
                        "cycle"
                    );
                }
            }
            Err(e) => {
                let m = brief(&e);
                if m != last_err {
                    tracing::warn!("cycle failed, nothing credited: {m}");
                    last_err = m;
                }
            }
        }
        let until = std::time::Instant::now() + every;
        while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

/// The error code a message starts with (`CODE: text`), for the API.
pub fn error_code(msg: &str) -> (&'static str, &str) {
    for code in [
        "INVALID",
        "NOT_FOUND",
        "CONFLICT",
        "BUSY",
        "REPLAY",
        "EXPIRED",
        "REJECTED",
        "NOT_YET",
    ] {
        if let Some(rest) = msg.strip_prefix(code).and_then(|r| r.strip_prefix(": ")) {
            return (code, rest);
        }
    }
    ("INTERNAL", msg)
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service")
            .field("network", &self.network.as_str())
            .field("node_url", &self.cfg.node_url)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes() {
        assert_eq!(error_code("CONFLICT: x y"), ("CONFLICT", "x y"));
        assert_eq!(error_code("REPLAY: used"), ("REPLAY", "used"));
        assert_eq!(error_code("plain failure"), ("INTERNAL", "plain failure"));
        assert_eq!(error_code("CONFLICTING: x"), ("INTERNAL", "CONFLICTING: x"));
    }

    #[test]
    fn brief_errors_are_one_line() {
        let e = anyhow::anyhow!("line one\nline two\u{1b}[0m");
        assert_eq!(brief(&e), "line oneline two[0m");
    }

    #[test]
    fn refused_withdrawals_are_retried_then_failed() {
        assert_eq!(after_refusal(1), WithdrawalStatus::Queued);
        assert_eq!(after_refusal(MAX_REFUSALS - 1), WithdrawalStatus::Queued);
        assert_eq!(after_refusal(MAX_REFUSALS), WithdrawalStatus::Failed);
        let e = anyhow::anyhow!("{REFUSED}fee too low");
        assert!(crate::node::is_refusal(&e));
        assert_eq!(crate::node::refusal_reason(&e), "fee too low");
        #[cfg(krypton_refused)]
        {
            let e: anyhow::Error = krypton_light::Refused("anchor too old".into()).into();
            assert!(crate::node::is_refusal(&e));
            assert_eq!(crate::node::refusal_reason(&e), "anchor too old");
        }
    }

    #[test]
    fn only_refusals_and_pre_submit_errors_are_safe_to_retry() {
        assert!(safe_send_error("REFUSED: double spend"));
        assert!(safe_send_error(
            "insufficient spendable funds: have 1, need 2"
        ));
        for unsafe_ in [
            "UNCERTAIN: the node answered HTTP 502",
            "UNCERTAIN: the node answered HTTP 504",
            "UNCERTAIN: the node did not confirm the transaction: timed out",
            "transaction rejected: 502 Bad Gateway",
            "replace wallet file: disk full",
        ] {
            assert!(!safe_send_error(unsafe_), "{unsafe_}");
        }
    }
}
