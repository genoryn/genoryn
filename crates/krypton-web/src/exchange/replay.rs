//! Runs the desktop's synchronous swap engine (`krypton_swap::engine`) where nothing may
//! block: every Bitcoin and node read the engine makes is answered from a cache that the
//! asynchronous side fills.
//!
//! One engine call is one *run*. A run reads from the cache; what is not there is noted as
//! a miss and answered with an error, and the run carries on so that it notes every miss it
//! can. A run with misses is thrown away: the wallet's swap records are put back as they
//! were before it, the misses are fetched, and the call runs again on the fuller cache,
//! until a run has none. The engine is built to be stopped at any point and run again (the
//! desktop program can be killed at any moment, and every server can fail at any read), so
//! a run thrown away is a run that met a server that did not answer, and one that writes
//! nothing it keeps.
//!
//! Writes:
//! * A Bitcoin broadcast is never made inside a run. A run that reaches one is thrown away
//!   like a run with a miss; the transaction is sent, and the next run, which builds the
//!   same transaction (Bitcoin signatures are deterministic, and every input of the build
//!   is in the cache), gets the server's real answer. So a refused broadcast is refused
//!   for the engine exactly as on the desktop, and a payment is never built twice from
//!   different coins: a second, different transaction spending what an accepted one
//!   spent is refused here before any server sees it.
//! * A GNR transaction cannot be built twice alike (its notes and proof are randomised),
//!   so it is accepted for the run at once and sent after it: the run is kept whatever
//!   comes after (it is *committed*), its later misses count as a node that did not answer,
//!   and the transaction is written into the wallet's own records (an outbox, saved with
//!   the wallet before anything is sent) and sent from there until its expiry height. On
//!   the desktop too a transaction the node took may never reach a block; the wallet frees
//!   its notes at the expiry and the engine carries on from what the chain shows.
//!
//! The rounds of one call are capped; the last one is committed from the start (misses are
//! a server that did not answer), so a call always ends.

use super::ExchangeWallet;
use super::btc::Chain;
use anyhow::{Result, anyhow};
use krypton_core::types::{BlockHeader, Transaction};
use krypton_core::{ChainParams, Hash32, tree::Frontier};
use krypton_crypto::field::Digest;
use krypton_light::CompactBlock;
use krypton_swap::bitcoin::{self, Address, FeeRate, OutPoint, Txid};
use krypton_swap::btc::{Away, BtcChain, Located, Unconfirmed, Utxo, away};
use krypton_swap::engine::Engine;
use krypton_wallet_core::{ChainSource, Wallet};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::str::FromStr;

/// Rounds of one engine call: the misses of a run are fetched together, so this many rounds
/// cover chains of reads this long.
pub const MAX_ROUNDS: usize = 12;

/// The wallet records an engine call may write and a run thrown away puts back.
const APP_KEYS: &[&str] = &["swaps", "btc_spent", "btc_own"];

/// Transactions waiting to be sent: GNR (to the node) and Bitcoin, saved with the wallet.
pub const GNR_OUTBOX: &str = "web_gnr_outbox";
pub const BTC_OUTBOX: &str = "web_btc_outbox";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Read {
    Tip,
    Outputs(String),
    IsSpent(OutPoint),
    Spender(OutPoint, u32),
    FeeRate,
    Tx(Txid),
    Unspent(String),
    UnspentWithin(String, usize),
    InBlock(Txid, u32),
    Unconfirmed(Txid),
    FeeEstimates,
    FindTx(Txid, Option<u32>),
    BlockTime(u32),
    Witness(u64),
    BlockTxs(u64),
}

#[derive(Clone, Debug)]
pub enum Answer {
    Height(u32),
    Utxos(Vec<Utxo>),
    Bool(bool),
    Tx(Option<bitcoin::Transaction>),
    Fee(FeeRate),
    Within(Option<Vec<Utxo>>, usize),
    InBlock(Option<bool>),
    Unconfirmed(Option<Unconfirmed>),
    Estimates(Vec<(u32, f64)>),
    Located(Option<Located>),
    Time(Option<u64>),
    Witness(Vec<Digest>, Digest),
    Txs(Vec<Transaction>),
}

/// An error a server gave, kept so a run sees it as it was: its text, and whether it said
/// that no server answered ([`Away`]).
#[derive(Clone, Debug)]
pub struct Failure {
    text: String,
    away: Option<String>,
}

impl Failure {
    fn of(e: &anyhow::Error) -> Self {
        Self {
            text: format!("{e:#}"),
            away: away(e).map(|a| a.0.clone()),
        }
    }
    fn error(&self) -> anyhow::Error {
        match &self.away {
            Some(names) if self.text == Away(names.clone()).to_string() => {
                Away(names.clone()).into()
            }
            Some(names) => anyhow::Error::from(Away(names.clone())).context(self.text.clone()),
            None => anyhow!("{}", self.text),
        }
    }
}

/// What a run met that it could not answer itself.
#[derive(Debug)]
pub struct Missing;

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not fetched yet")
    }
}

impl std::error::Error for Missing {}

/// The cache and the writes of one exchange call (a request or a background round).
#[derive(Default)]
pub struct Replay {
    cache: RefCell<HashMap<Read, Result<Answer, Failure>>>,
    misses: RefCell<Vec<Read>>,
    /// Broadcasts made in this call: their answers, by transaction.
    sent: RefCell<HashMap<Txid, Result<Txid, Failure>>>,
    /// What accepted broadcasts of this call spent.
    spent: RefCell<Vec<OutPoint>>,
    pending_btc: RefCell<Option<bitcoin::Transaction>>,
    committed: Cell<bool>,
    gnr_out: RefCell<Vec<Transaction>>,
    btc_out: RefCell<Vec<bitcoin::Transaction>>,
    lists_unconfirmed: Cell<bool>,
    spender_direct: Cell<bool>,
    /// A broadcast was accepted in this call: what was read before is stale once the call
    /// that needed it has its answer.
    stale: Cell<bool>,
    /// The Bitcoin servers by name, for a read the last round goes without.
    names: String,
}

impl Replay {
    pub fn new(chain: &Chain) -> Self {
        let r = Self {
            names: chain.names(),
            ..Self::default()
        };
        r.lists_unconfirmed.set(chain.lists_unconfirmed());
        r.spender_direct.set(chain.spender_direct());
        r
    }

    fn begin(&self, committed: bool) {
        self.misses.borrow_mut().clear();
        *self.pending_btc.borrow_mut() = None;
        self.committed.set(committed);
        self.gnr_out.borrow_mut().clear();
        self.btc_out.borrow_mut().clear();
    }

    fn read(&self, r: Read) -> Result<Answer> {
        if let Some(c) = self.cache.borrow().get(&r) {
            return c.clone().map_err(|f| f.error());
        }
        if self.committed.get() {
            return Err(Away(self.names.clone()).into());
        }
        let mut m = self.misses.borrow_mut();
        if !m.contains(&r) {
            m.push(r);
        }
        Err(Missing.into())
    }

    /// Whether the last run must be thrown away.
    fn incomplete(&self) -> bool {
        !self.committed.get()
            && (!self.misses.borrow().is_empty() || self.pending_btc.borrow().is_some())
    }

    /// Answers fetched elsewhere (tests, and reads made before a run).
    pub fn put(&self, r: Read, a: Result<Answer, Failure>) {
        self.cache.borrow_mut().insert(r, a);
    }

    pub fn forget(&self) {
        self.cache.borrow_mut().clear();
    }
}

fn bad_answer() -> anyhow::Error {
    anyhow!("unexpected answer")
}

/// The Bitcoin chain as the engine reads it, from a [`Replay`].
pub struct ReplayBtc<'a>(pub &'a Replay);

impl BtcChain for ReplayBtc<'_> {
    fn tip(&self) -> Result<u32> {
        match self.0.read(Read::Tip)? {
            Answer::Height(h) => Ok(h),
            _ => Err(bad_answer()),
        }
    }
    fn outputs(&self, address: &Address) -> Result<Vec<Utxo>> {
        match self.0.read(Read::Outputs(address.to_string()))? {
            Answer::Utxos(v) => Ok(v),
            _ => Err(bad_answer()),
        }
    }
    fn is_spent(&self, op: &OutPoint) -> Result<bool> {
        match self.0.read(Read::IsSpent(*op))? {
            Answer::Bool(b) => Ok(b),
            _ => Err(bad_answer()),
        }
    }
    fn spender(&self, op: &OutPoint, from: u32) -> Result<Option<bitcoin::Transaction>> {
        match self.0.read(Read::Spender(*op, from))? {
            Answer::Tx(t) => Ok(t),
            _ => Err(bad_answer()),
        }
    }
    fn broadcast(&self, tx: &bitcoin::Transaction) -> Result<Txid> {
        let r = self.0;
        let id = tx.compute_txid();
        if let Some(a) = r.sent.borrow().get(&id) {
            return a.clone().map_err(|f| f.error());
        }
        if r.committed.get() {
            r.btc_out.borrow_mut().push(tx.clone());
            return Ok(id);
        }
        if r.misses.borrow().is_empty() && r.pending_btc.borrow().is_none() {
            *r.pending_btc.borrow_mut() = Some(tx.clone());
        }
        Err(Missing.into())
    }
    fn fee_rate(&self) -> Result<FeeRate> {
        match self.0.read(Read::FeeRate)? {
            Answer::Fee(f) => Ok(f),
            _ => Err(bad_answer()),
        }
    }
    fn tx(&self, txid: &Txid) -> Result<Option<bitcoin::Transaction>> {
        match self.0.read(Read::Tx(*txid))? {
            Answer::Tx(t) => Ok(t),
            _ => Err(bad_answer()),
        }
    }
    fn unspent(&self, address: &Address) -> Result<Vec<Utxo>> {
        match self.0.read(Read::Unspent(address.to_string()))? {
            Answer::Utxos(v) => Ok(v),
            _ => Err(bad_answer()),
        }
    }
    fn unspent_within(&self, address: &Address, budget: &mut usize) -> Result<Option<Vec<Utxo>>> {
        match self
            .0
            .read(Read::UnspentWithin(address.to_string(), *budget))?
        {
            Answer::Within(v, left) => {
                *budget = left;
                Ok(v)
            }
            _ => Err(bad_answer()),
        }
    }
    fn lists_unconfirmed(&self) -> bool {
        self.0.lists_unconfirmed.get()
    }
    fn in_block(&self, txid: &Txid, height: u32) -> Result<Option<bool>> {
        match self.0.read(Read::InBlock(*txid, height))? {
            Answer::InBlock(b) => Ok(b),
            _ => Err(bad_answer()),
        }
    }
    fn unconfirmed(&self, txid: &Txid) -> Result<Option<Unconfirmed>> {
        match self.0.read(Read::Unconfirmed(*txid))? {
            Answer::Unconfirmed(u) => Ok(u),
            _ => Err(bad_answer()),
        }
    }
    fn fee_estimates(&self) -> Result<Vec<(u32, f64)>> {
        match self.0.read(Read::FeeEstimates)? {
            Answer::Estimates(v) => Ok(v),
            _ => Err(bad_answer()),
        }
    }
    fn find_tx(&self, txid: &Txid, hint: Option<u32>) -> Result<Option<Located>> {
        match self.0.read(Read::FindTx(*txid, hint))? {
            Answer::Located(l) => Ok(l),
            _ => Err(bad_answer()),
        }
    }
    fn block_time(&self, height: u32) -> Result<Option<u64>> {
        match self.0.read(Read::BlockTime(height))? {
            Answer::Time(t) => Ok(t),
            _ => Err(bad_answer()),
        }
    }
    fn spender_direct(&self) -> bool {
        self.0.spender_direct.get()
    }
}

/// The GNR node as the engine reads it: note witnesses from the cache, transactions into
/// the outbox. The wallet is synced before a call, outside of it.
pub struct ReplayGnr<'a>(pub &'a Replay);

impl ChainSource for ReplayGnr<'_> {
    fn tip_height(&self) -> Result<u64> {
        Err(anyhow!("not available while swapping"))
    }
    fn header(&self, _: u64) -> Result<BlockHeader> {
        Err(anyhow!("not available while swapping"))
    }
    fn compact_blocks(&self, _: u64, _: u32) -> Result<Vec<CompactBlock>> {
        Err(anyhow!("not available while swapping"))
    }
    fn frontier(&self, _: u64) -> Result<Frontier> {
        Err(anyhow!("not available while swapping"))
    }
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        match self.0.read(Read::Witness(pos))? {
            Answer::Witness(p, r) => Ok((p, r)),
            _ => Err(bad_answer()),
        }
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        let r = self.0;
        // A run that lacked something is thrown away and made again: what it would send is
        // refused, so the wallet undoes it at once (marks, kept copy, history) instead of
        // keeping it as perhaps relayed and sending it again outside of the run.
        if r.incomplete() {
            return Err(krypton_light::Refused("run incomplete".into()).into());
        }
        r.committed.set(true);
        r.gnr_out.borrow_mut().push(tx.clone());
        Ok(tx.txid())
    }
    fn verified_tip(
        &self,
        _: &ChainParams,
        _: &krypton_pow::Verifier,
        _: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        Err(anyhow!("not available while swapping"))
    }
    fn header_in(&self, _: &BlockHeader, _: &BlockHeader) -> Result<bool> {
        Err(anyhow!("not available while swapping"))
    }
}

/// Fetches what a run missed.
async fn fetch<X: ExchangeWallet>(x: &X, chain: &Chain, r: &Read) -> Result<Answer, Failure> {
    let a: Result<Answer> = async {
        Ok(match r {
            Read::Tip => Answer::Height(chain.tip(x).await?),
            Read::Outputs(a) => Answer::Utxos(chain.outputs(x, &addr(a)?).await?),
            Read::IsSpent(op) => Answer::Bool(chain.is_spent(x, op).await?),
            Read::Spender(op, from) => Answer::Tx(chain.spender(x, op, *from).await?),
            Read::FeeRate => Answer::Fee(chain.fee_rate(x).await?),
            Read::Tx(id) => Answer::Tx(chain.tx(x, id).await?),
            Read::Unspent(a) => Answer::Utxos(chain.unspent(x, &addr(a)?).await?),
            Read::UnspentWithin(a, budget) => {
                let mut left = *budget;
                let v = chain.unspent_within(x, &addr(a)?, &mut left).await?;
                Answer::Within(v, left)
            }
            Read::InBlock(id, h) => Answer::InBlock(chain.in_block(x, id, *h).await?),
            Read::Unconfirmed(id) => Answer::Unconfirmed(chain.unconfirmed(x, id).await?),
            Read::FeeEstimates => Answer::Estimates(chain.fee_estimates(x).await?),
            Read::FindTx(id, hint) => Answer::Located(chain.find_tx(x, id, *hint).await?),
            Read::BlockTime(h) => Answer::Time(chain.block_time(x, *h).await?),
            Read::Witness(pos) => {
                let (p, r) = x.gnr_witness(*pos).await?;
                Answer::Witness(p, r)
            }
            Read::BlockTxs(h) => Answer::Txs(x.gnr_block_txs(*h).await?),
        })
    }
    .await;
    a.map_err(|e| Failure::of(&e))
}

fn addr(s: &str) -> Result<Address> {
    Ok(Address::from_str(s)?.assume_checked())
}

fn snapshot(w: &Wallet) -> Vec<(&'static str, Option<Value>)> {
    APP_KEYS
        .iter()
        .map(|k| (*k, w.app_data(k).cloned()))
        .collect()
}

fn restore(w: &mut Wallet, snap: &[(&'static str, Option<Value>)]) -> Result<()> {
    for (k, v) in snap {
        if w.app_data(k) != v.as_ref() {
            w.set_app_data(k, v.clone().unwrap_or(Value::Null))?;
        }
    }
    Ok(())
}

/// One engine call, run until it has everything it reads (see the module's text).
pub async fn run<X: ExchangeWallet, T>(
    x: &X,
    chain: &Chain,
    rp: &Replay,
    btc_network: bitcoin::Network,
    mut f: impl FnMut(&mut Engine<'_, ReplayGnr<'_>>) -> Result<T>,
) -> Result<T> {
    let timing = krypton_swap::Timing::for_network(btc_network);
    for round in 0..MAX_ROUNDS {
        rp.begin(round + 1 == MAX_ROUNDS);
        let (out, snap) = x.with_wallet(|w| {
            let snap = snapshot(w);
            let gnr = ReplayGnr(rp);
            let btc = ReplayBtc(rp);
            let blocks = |h: u64| -> Result<Vec<Transaction>> {
                match rp.read(Read::BlockTxs(h))? {
                    Answer::Txs(t) => Ok(t),
                    _ => Err(bad_answer()),
                }
            };
            let mut e = Engine {
                wallet: w,
                gnr: &gnr,
                btc: &btc,
                btc_network,
                timing,
                block_txs: &blocks,
            };
            let out = f(&mut e);
            Ok((out, snap))
        })?;
        if !rp.incomplete() {
            let gnr = std::mem::take(&mut *rp.gnr_out.borrow_mut());
            let btc = std::mem::take(&mut *rp.btc_out.borrow_mut());
            if !gnr.is_empty() || !btc.is_empty() {
                let t = krypton_light::clock::now();
                x.with_wallet(|w| {
                    queue(
                        w,
                        GNR_OUTBOX,
                        gnr.iter()
                            .map(|tx| (hex::encode(tx.to_bytes()), tx.expiry_height)),
                        t,
                    )?;
                    queue(
                        w,
                        BTC_OUTBOX,
                        btc.iter().map(|tx| {
                            (
                                krypton_swap::bitcoin::consensus::encode::serialize_hex(tx),
                                t + BTC_OUTBOX_SECS,
                            )
                        }),
                        t,
                    )
                })?;
            }
            x.save_wallet().await?;
            if !gnr.is_empty() || !btc.is_empty() {
                flush(x, chain, true).await;
            }
            if rp.stale.replace(false) {
                rp.forget();
            }
            return out;
        }
        x.with_wallet(|w| restore(w, &snap))?;
        let misses = std::mem::take(&mut *rp.misses.borrow_mut());
        let answers = futures::future::join_all(misses.iter().map(|r| fetch(x, chain, r))).await;
        for (r, a) in misses.into_iter().zip(answers) {
            rp.put(r, a);
        }
        let pending = rp.pending_btc.borrow_mut().take();
        if let Some(tx) = pending {
            broadcast_once(x, chain, rp, &tx).await;
        }
    }
    Err(anyhow!(
        "the Bitcoin server or the node did not give everything in time; try again in a moment"
    ))
}

/// Rounds of a call that only reads (Refunds, proof checks): its reads depend on each
/// other in longer chains than an engine step's.
const READ_ROUNDS: usize = 30;

/// A synchronous look at the Bitcoin chain that only reads, run until it has everything it
/// asks for; the last round takes what is still missing as a server that did not answer.
pub async fn read<X: ExchangeWallet, T>(
    x: &X,
    chain: &Chain,
    rp: &Replay,
    mut f: impl FnMut(&dyn BtcChain) -> T,
) -> T {
    let mut round = 0;
    loop {
        round += 1;
        rp.begin(round >= READ_ROUNDS);
        let out = f(&ReplayBtc(rp));
        let misses = std::mem::take(&mut *rp.misses.borrow_mut());
        *rp.pending_btc.borrow_mut() = None;
        if misses.is_empty() {
            return out;
        }
        let answers = futures::future::join_all(misses.iter().map(|r| fetch(x, chain, r))).await;
        for (r, a) in misses.into_iter().zip(answers) {
            rp.put(r, a);
        }
    }
}

/// Sends a transaction a run built, once: a second, different one spending what an
/// accepted one of this call spent is refused before any server sees it.
async fn broadcast_once<X: ExchangeWallet>(
    x: &X,
    chain: &Chain,
    rp: &Replay,
    tx: &bitcoin::Transaction,
) {
    let id = tx.compute_txid();
    let clash = {
        let spent = rp.spent.borrow();
        tx.input.iter().any(|i| spent.contains(&i.previous_output))
    };
    let answer = if clash {
        Err(Failure {
            text: "a payment from these coins was just sent".into(),
            away: None,
        })
    } else {
        match chain.broadcast(x, tx).await {
            Ok(got) => {
                rp.spent
                    .borrow_mut()
                    .extend(tx.input.iter().map(|i| i.previous_output));
                rp.stale.set(true);
                Ok(got)
            }
            Err(e) => Err(Failure::of(&e)),
        }
    };
    rp.sent.borrow_mut().insert(id, answer);
}

/// A Bitcoin transaction a committed run accepted is sent from the outbox for this long.
const BTC_OUTBOX_SECS: u64 = 24 * 3600;
/// Between two sends of the same transaction from an outbox.
const OUTBOX_RETRY_SECS: u64 = 30;

/// An outbox entry: the transaction (hex), until when it is sent (GNR: its expiry height;
/// Bitcoin: unix seconds), and when it is sent next.
type Entry = (String, u64, u64);

fn outbox(w: &Wallet, key: &str) -> Vec<Entry> {
    w.app_data(key)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn queue(
    w: &mut Wallet,
    key: &str,
    txs: impl Iterator<Item = (String, u64)>,
    t: u64,
) -> Result<()> {
    let mut v = outbox(w, key);
    let before = v.len();
    for (hex, until) in txs {
        if !v.iter().any(|e| e.0 == hex) {
            v.push((hex, until, t));
        }
    }
    if v.len() != before {
        w.set_app_data(key, serde_json::to_value(&v)?)?;
    }
    Ok(())
}

/// Sends what waits in the outboxes: each GNR transaction until the node has it or its
/// expiry height has passed, each Bitcoin transaction until a server has it or a day has
/// passed. `now`: send what is due regardless of the pause between tries.
pub async fn flush<X: ExchangeWallet>(x: &X, chain: &Chain, now: bool) {
    let t = krypton_light::clock::now();
    let Ok((gnr, btc, tip)) = x.with_wallet(|w| {
        Ok((
            outbox(w, GNR_OUTBOX),
            outbox(w, BTC_OUTBOX),
            w.synced_height().unwrap_or(0),
        ))
    }) else {
        return;
    };
    if gnr.is_empty() && btc.is_empty() {
        return;
    }
    let mut done: Vec<String> = Vec::new();
    let mut tried: Vec<String> = Vec::new();
    for (hex, until, next) in &gnr {
        if *until < tip {
            done.push(hex.clone());
            continue;
        }
        if !now && *next > t {
            continue;
        }
        let Some(tx) = hex::decode(hex)
            .ok()
            .and_then(|b| Transaction::from_bytes(&b).ok())
        else {
            done.push(hex.clone());
            continue;
        };
        match x.gnr_submit(&tx).await {
            Ok(_) => done.push(hex.clone()),
            Err(e) if format!("{e:#}").contains("already") => done.push(hex.clone()),
            Err(_) => tried.push(hex.clone()),
        }
    }
    for (hex, until, next) in &btc {
        if *until < t {
            done.push(hex.clone());
            continue;
        }
        if !now && *next > t {
            continue;
        }
        let Ok(tx) =
            krypton_swap::bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(hex)
        else {
            done.push(hex.clone());
            continue;
        };
        match chain.broadcast(x, &tx).await {
            Ok(_) => done.push(hex.clone()),
            Err(_) => tried.push(hex.clone()),
        }
    }
    let changed = x.with_wallet(|w| {
        let mut changed = false;
        for key in [GNR_OUTBOX, BTC_OUTBOX] {
            let mut v = outbox(w, key);
            let before = v.clone();
            v.retain(|e| !done.contains(&e.0));
            for e in v.iter_mut().filter(|e| tried.contains(&e.0)) {
                e.2 = t + OUTBOX_RETRY_SECS;
            }
            if v != before {
                w.set_app_data(key, serde_json::to_value(&v)?)?;
                changed = true;
            }
        }
        Ok(changed)
    });
    if changed.unwrap_or(false) {
        let _ = x.save_wallet().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Host, HttpRequest, HttpResponse};
    use krypton_swap::bitcoin::{
        Amount, ScriptBuf, TxIn, TxOut, absolute::LockTime, transaction::Version,
    };

    struct NoHost;
    impl Host for NoHost {
        async fn http(&self, _: HttpRequest) -> Result<HttpResponse> {
            Err(anyhow!("no network in this test"))
        }
        async fn get(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn set(&self, _: &str, _: &[u8]) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn now_ms(&self) -> u64 {
            0
        }
        async fn sleep(&self, _: u32) {}
    }

    struct NoWallet(NoHost);
    impl ExchangeWallet for NoWallet {
        type H = NoHost;
        fn host(&self) -> &NoHost {
            &self.0
        }
        fn network(&self) -> krypton_core::Network {
            krypton_core::Network::Devnet
        }
        fn wallet_id(&self) -> Option<String> {
            None
        }
        fn has_wallets(&self) -> bool {
            false
        }
        fn with_wallet<T>(&self, _: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
            Err(anyhow!("wallet locked"))
        }
        async fn save_wallet(&self) -> Result<()> {
            Ok(())
        }
        async fn sync_wallet(&self) -> Result<()> {
            Ok(())
        }
        async fn confirm_password(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn node_urls(&self) -> Vec<String> {
            vec![]
        }
        async fn gnr_witness(&self, _: u64) -> Result<(Vec<Digest>, Digest)> {
            Err(anyhow!("no node"))
        }
        async fn gnr_submit(&self, _: &Transaction) -> Result<Hash32> {
            Err(anyhow!("no node"))
        }
        async fn gnr_block_txs(&self, _: u64) -> Result<Vec<Transaction>> {
            Ok(vec![])
        }
        async fn gnr_mempool(&self) -> Result<Vec<Transaction>> {
            Ok(vec![])
        }
        async fn sleep(&self, _: u32) {}
    }

    fn btc_tx(spend: u8, to: u8) -> bitcoin::Transaction {
        bitcoin::Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint::new(
                    <Txid as krypton_swap::bitcoin::hashes::Hash>::from_byte_array([spend; 32]),
                    0,
                ),
                ..Default::default()
            }],
            output: vec![TxOut {
                value: Amount::from_sat(1_000 + u64::from(to)),
                script_pubkey: ScriptBuf::new(),
            }],
        }
    }

    fn gnr_tx() -> Transaction {
        use krypton_core::types::{HexHash, Output, TX_VERSION, TxKind};
        let out = || Output {
            cm: [5; 32],
            ciphertext: vec![],
        };
        Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: [0; 32],
            nullifiers: [HexHash([1; 32]), HexHash([2; 32])],
            outputs: [out(), out()],
            fee: 1_000,
            mint: 0,
            expiry_height: 99,
            lock: None,
            proof: vec![],
            asset: None,
        }
    }

    fn rp() -> Replay {
        let r = Replay::default();
        r.lists_unconfirmed.set(true);
        r.spender_direct.set(true);
        r
    }

    #[test]
    fn a_read_that_is_not_there_throws_the_run_away_and_is_fetched() {
        let r = rp();
        r.begin(false);
        let btc = ReplayBtc(&r);
        let e = btc.tip().unwrap_err();
        assert!(e.downcast_ref::<Missing>().is_some());
        assert!(btc.fee_rate().is_err());
        assert!(r.incomplete());
        assert_eq!(*r.misses.borrow(), vec![Read::Tip, Read::FeeRate]);
        // Fetched: the next run has it, the same answer every time, errors included.
        r.put(Read::Tip, Ok(Answer::Height(7)));
        r.put(
            Read::FeeRate,
            Err(Failure::of(&anyhow::Error::from(Away(
                "mempool.space".into(),
            )))),
        );
        r.begin(false);
        assert_eq!(btc.tip().unwrap(), 7);
        let away_err = btc.fee_rate().unwrap_err();
        assert!(
            away(&away_err).is_some(),
            "an away server stays away for the engine"
        );
        assert!(!r.incomplete());
    }

    #[test]
    fn a_broadcast_is_sent_between_runs_and_the_next_run_gets_the_real_answer() {
        let r = rp();
        let tx = btc_tx(1, 1);
        r.begin(false);
        let btc = ReplayBtc(&r);
        assert!(btc.broadcast(&tx).is_err());
        assert!(r.incomplete(), "the run that reached it is thrown away");
        assert_eq!(r.pending_btc.borrow().as_ref(), Some(&tx));
        // A refusal is a refusal for the engine, as on the desktop.
        r.sent.borrow_mut().insert(
            tx.compute_txid(),
            Err(Failure {
                text: "Bitcoin broadcast refused: min relay fee not met".into(),
                away: None,
            }),
        );
        r.begin(false);
        let e = btc.broadcast(&tx).unwrap_err();
        assert!(e.to_string().contains("min relay fee"));
        assert!(!r.incomplete());
        // Nothing is ever broadcast from a run that is missing reads.
        let r = rp();
        r.begin(false);
        let btc = ReplayBtc(&r);
        let _ = btc.tip();
        assert!(btc.broadcast(&btc_tx(2, 2)).is_err());
        assert!(r.pending_btc.borrow().is_none());
    }

    #[test]
    fn a_second_payment_from_coins_just_spent_is_refused_before_any_server_sees_it() {
        let x = NoWallet(NoHost);
        let chain = Chain::connect("http://127.0.0.1:9").unwrap();
        let r = rp();
        r.spent
            .borrow_mut()
            .push(btc_tx(3, 1).input[0].previous_output);
        let other = btc_tx(3, 2);
        futures::executor::block_on(broadcast_once(&x, &chain, &r, &other));
        let got = r.sent.borrow().get(&other.compute_txid()).cloned().unwrap();
        assert!(got.unwrap_err().text.contains("just sent"));
    }

    #[test]
    fn a_gnr_transaction_commits_the_run_and_waits_in_the_outbox() {
        let r = rp();
        let tx = gnr_tx();
        // Not while reads are missing: the wallet then writes nothing down.
        r.begin(false);
        let _ = ReplayBtc(&r).tip();
        let e = ReplayGnr(&r).submit(&tx).unwrap_err();
        // A refusal: the wallet undoes the send at once rather than keep it as perhaps
        // relayed (and send it again outside of the run).
        assert!(krypton_light::refused(&e), "{e}");
        assert!(!r.committed.get() && r.gnr_out.borrow().is_empty());
        // In a complete run it is accepted at once and the run is kept from then on: what it
        // still misses is a server that did not answer, and a Bitcoin payment goes out after.
        r.begin(false);
        assert_eq!(ReplayGnr(&r).submit(&tx).unwrap(), tx.txid());
        assert!(r.committed.get() && !r.incomplete());
        let e =
            ReplayBtc(&r).outputs(&addr("bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080").unwrap());
        assert!(away(&e.unwrap_err()).is_some());
        let pay = btc_tx(4, 1);
        assert_eq!(ReplayBtc(&r).broadcast(&pay).unwrap(), pay.compute_txid());
        assert_eq!(r.btc_out.borrow().len(), 1);
        assert_eq!(r.gnr_out.borrow().len(), 1);
    }

    #[test]
    fn a_run_thrown_away_leaves_the_swap_records_as_they_were() {
        let dir = std::env::temp_dir().join(format!("gk-exch-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let words = krypton_wallet_core::keys::new_mnemonic();
        let mut w = Wallet::create(
            &dir.join("w.krypton"),
            "a test password 123",
            &words,
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap();
        w.set_app_data("swaps", serde_json::json!([{"id": "before"}]))
            .unwrap();
        let snap = snapshot(&w);
        w.set_app_data("swaps", serde_json::json!([{"id": "after"}]))
            .unwrap();
        w.set_app_data("btc_own", serde_json::json!([["x", 1, "s", 2]]))
            .unwrap();
        restore(&mut w, &snap).unwrap();
        assert_eq!(w.app_data("swaps").unwrap()[0]["id"], "before");
        assert!(w.app_data("btc_own").is_none_or(|v| v.is_null()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outbox_entries_are_kept_once() {
        let dir = std::env::temp_dir().join(format!("gk-exch-outbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Wallet::create(
            &dir.join("w.krypton"),
            "a test password 123",
            &krypton_wallet_core::keys::new_mnemonic(),
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap();
        let tx = gnr_tx();
        let hex = hex::encode(tx.to_bytes());
        queue(&mut w, GNR_OUTBOX, [(hex.clone(), 99)].into_iter(), 5).unwrap();
        queue(&mut w, GNR_OUTBOX, [(hex.clone(), 99)].into_iter(), 6).unwrap();
        assert_eq!(outbox(&w, GNR_OUTBOX), vec![(hex, 99, 5)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
