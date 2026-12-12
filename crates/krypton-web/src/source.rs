//! The wallet core reads the chain synchronously ([`ChainSource`], [`ProofSource`]); the
//! engine fetches asynchronously. [`Source`] answers from what was fetched before. What it
//! does not have yet it notes as a [`Need`] and fails the call, as a node that did not
//! answer would; the engine fetches the needs and runs the call again. A call fails before
//! it changes anything for such a reason (or stops at a block boundary, as a sync that
//! loses its node does), so running it again is what the desktop wallet does next round.
//!
//! Transactions handed to [`ChainSource::submit`] are kept in the outbox and sent by the
//! engine afterwards.

use anyhow::{Result, anyhow, bail};
use krypton_core::tree::Frontier;
use krypton_core::types::{Block, BlockHeader, Transaction};
use krypton_core::{ChainParams, Hash32};
use krypton_crypto::field::Digest;
use krypton_light::CompactBlock;
use krypton_wallet_core::ChainSource;
use krypton_wallet_core::proof::ProofSource;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use crate::node::Chunk;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Need {
    Header(u64),
    Compact(u64, u32),
    Frontier(u64),
    Chunk(u64),
    HeaderIn(Box<(BlockHeader, BlockHeader)>),
    TipWork(Box<BlockHeader>),
    Mempool,
    TxHeight(Hash32),
    RawBlock(u64),
    PendingTx(Hash32),
    Nullifier(Hash32),
    Resolve(String),
    /// Blocks from this height on were asked for again and again: they belong to a chain
    /// the wallet left (a reorganization), so they are fetched again.
    Stale(u64),
}

/// The marker error of a call that lacked data.
#[derive(Debug)]
pub struct Missing;

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("waiting for data from the node")
    }
}

impl std::error::Error for Missing {}

pub fn is_missing(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<Missing>().is_some())
}

/// Blocks kept in memory between rounds (about 50 MB at most for full blocks).
const KEEP_BLOCKS: usize = 4000;

#[derive(Default)]
pub struct Source {
    /// The tip proven by proof of work for this round.
    pub tip: Option<BlockHeader>,
    pub headers: BTreeMap<u64, BlockHeader>,
    pub blocks: BTreeMap<u64, CompactBlock>,
    /// `compact_blocks` from this height on answers "no more blocks" (the end of what was
    /// fetched for this round), as a node at its tip does.
    pub horizon: u64,
    pub frontiers: HashMap<u64, Frontier>,
    /// Chunks of the note tree, for the note root of `tip`.
    pub chunks: HashMap<u64, Chunk>,
    pub header_in: HashMap<(Hash32, Hash32), bool>,
    pub tip_work: HashMap<Hash32, u128>,
    pub mempool: Option<Option<Vec<Hash32>>>,
    pub tx_height: HashMap<Hash32, Option<u64>>,
    pub raw_blocks: HashMap<u64, Block>,
    pub pending: HashMap<Hash32, Option<Transaction>>,
    pub nullifiers: HashMap<Hash32, Option<u64>>,
    pub resolved: HashMap<String, Option<String>>,
    needs: RefCell<Vec<Need>>,
    asked: RefCell<HashMap<u64, u32>>,
    outbox: RefCell<Vec<Transaction>>,
}

impl Source {
    fn miss<T>(&self, n: Need) -> Result<T> {
        let mut v = self.needs.borrow_mut();
        if !v.contains(&n) {
            v.push(n);
        }
        Err(anyhow!(Missing))
    }

    /// What the last calls lacked (cleared).
    pub fn take_needs(&self) -> Vec<Need> {
        self.asked.borrow_mut().clear();
        std::mem::take(&mut *self.needs.borrow_mut())
    }

    /// Transactions submitted since the last call.
    pub fn take_outbox(&self) -> Vec<Transaction> {
        std::mem::take(&mut *self.outbox.borrow_mut())
    }

    /// Starts a round with a new proven tip: what depends on the tip is dropped.
    pub fn set_tip(&mut self, tip: BlockHeader) {
        if self.tip.as_ref().map(|t| t.hash()) != Some(tip.hash()) {
            self.chunks.clear();
            self.mempool = None;
            self.tx_height.clear();
            self.pending.clear();
            self.nullifiers.clear();
            if self.tip.as_ref().is_some_and(|t| tip.height <= t.height) {
                // Not simply longer: the blocks may be of the chain the node left.
                self.blocks
                    .retain(|h, _| *h < tip.height.saturating_sub(120));
                self.headers.retain(|h, _| *h == 0);
            }
        }
        self.tip = Some(tip);
    }

    /// Drops blocks from `from` on (they did not lead where the proven chain goes).
    pub fn drop_from(&mut self, from: u64) {
        self.blocks.retain(|h, _| *h < from);
        self.headers.retain(|h, _| *h < from || *h == 0);
    }

    /// Keeps the blocks from `low` on, and not too many.
    pub fn prune(&mut self, low: u64) {
        self.blocks.retain(|h, _| *h >= low);
        while self.blocks.len() > KEEP_BLOCKS {
            let Some((&h, _)) = self.blocks.iter().next() else {
                break;
            };
            self.blocks.remove(&h);
        }
        self.headers.retain(|h, _| *h >= low || *h == 0);
        if self.header_in.len() > 20_000 {
            self.header_in.clear();
        }
        if self.raw_blocks.len() > 16 {
            self.raw_blocks.clear();
        }
        self.frontiers.retain(|h, _| *h >= low);
    }

    /// The first height from `from` on that is not here.
    pub fn end_of_run(&self, from: u64) -> u64 {
        let mut h = from;
        while self.blocks.contains_key(&h) {
            h += 1;
        }
        h
    }

    fn known_header(&self, height: u64) -> Option<BlockHeader> {
        if let Some(t) = &self.tip
            && t.height == height
        {
            return Some(t.clone());
        }
        self.headers
            .get(&height)
            .cloned()
            .or_else(|| self.blocks.get(&height).map(|b| b.header.clone()))
    }
}

impl ChainSource for Source {
    fn tip_height(&self) -> Result<u64> {
        match &self.tip {
            Some(t) => Ok(t.height),
            None => bail!("no node reachable"),
        }
    }

    fn header(&self, height: u64) -> Result<BlockHeader> {
        match self.known_header(height) {
            Some(h) => Ok(h),
            None => self.miss(Need::Header(height)),
        }
    }

    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        let n = {
            let mut a = self.asked.borrow_mut();
            let n = a.entry(from).or_default();
            *n += 1;
            *n
        };
        // The same blocks asked for many times in one call: the wallet keeps stepping
        // back from them.
        if n > 3 {
            return self.miss(Need::Stale(from));
        }
        let got: Vec<CompactBlock> = (from..from.saturating_add(count as u64))
            .map_while(|h| self.blocks.get(&h).cloned())
            .collect();
        if !got.is_empty() {
            return Ok(got);
        }
        if from >= self.horizon {
            return Ok(vec![]);
        }
        self.miss(Need::Compact(from, count))
    }

    fn frontier(&self, height: u64) -> Result<Frontier> {
        match self.frontiers.get(&height) {
            Some(f) => Ok(f.clone()),
            None => self.miss(Need::Frontier(height)),
        }
    }

    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        match self.chunks.get(&Chunk::index(pos)) {
            Some(c) => c.witness(pos),
            None => self.miss(Need::Chunk(Chunk::index(pos))),
        }
    }

    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        self.outbox.borrow_mut().push(tx.clone());
        Ok(tx.txid())
    }

    fn verified_tip(
        &self,
        _params: &ChainParams,
        _pow: &krypton_pow::Verifier,
        _known: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        match &self.tip {
            Some(t) => Ok(Some(t.clone())),
            None => bail!("no node reachable"),
        }
    }

    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        if h.height >= tip.height {
            return Ok(h.height == tip.height && h.hash() == tip.hash());
        }
        match self.header_in.get(&(h.hash(), tip.hash())) {
            Some(b) => Ok(*b),
            None => self.miss(Need::HeaderIn(Box::new((h.clone(), tip.clone())))),
        }
    }

    fn tip_work(&self, tip: &BlockHeader) -> Result<Option<u128>> {
        match self.tip_work.get(&tip.hash()) {
            Some(w) => Ok(Some(*w)),
            None => self.miss(Need::TipWork(Box::new(tip.clone()))),
        }
    }

    fn mempool_ids(&self) -> Result<Option<Vec<Hash32>>> {
        match &self.mempool {
            Some(m) => Ok(m.clone()),
            None => self.miss(Need::Mempool),
        }
    }
}

impl ProofSource for Source {
    fn tx_height(&self, txid: &Hash32) -> Result<Option<u64>> {
        match self.tx_height.get(txid) {
            Some(h) => Ok(*h),
            None => self.miss(Need::TxHeight(*txid)),
        }
    }

    fn raw_block(&self, height: u64) -> Result<Block> {
        match self.raw_blocks.get(&height) {
            Some(b) => Ok(b.clone()),
            None => self.miss(Need::RawBlock(height)),
        }
    }

    fn proven_header(
        &self,
        height: u64,
        _params: &ChainParams,
        _pow: &krypton_pow::Verifier,
    ) -> Result<(BlockHeader, u64)> {
        let tip = self
            .tip
            .clone()
            .ok_or_else(|| anyhow!("no node reachable"))?;
        let h = ChainSource::header(self, height)?;
        anyhow::ensure!(
            ChainSource::header_in(self, &h, &tip)?,
            "the node's block is not part of the chain proven by proof of work"
        );
        Ok((h, tip.height))
    }

    fn tip_height(&self) -> Result<u64> {
        ChainSource::tip_height(self)
    }

    fn pending_tx(&self, txid: &Hash32) -> Result<Option<Transaction>> {
        match self.pending.get(txid) {
            Some(t) => Ok(t.clone()),
            None => self.miss(Need::PendingTx(*txid)),
        }
    }

    fn nullifier_spent(&self, nf: &Hash32) -> Result<Option<u64>> {
        match self.nullifiers.get(nf) {
            Some(h) => Ok(*h),
            None => self.miss(Need::Nullifier(*nf)),
        }
    }

    fn resolve_recipient(&self, short: &str) -> Result<Option<String>> {
        match self.resolved.get(short) {
            Some(s) => Ok(s.clone()),
            None => self.miss(Need::Resolve(short.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wallet's resend looks at the whole pool through `mempool_ids`: asked for when it
    /// is not here, `None` when the node listed only part of it.
    #[test]
    fn the_pool_is_asked_for_and_told_whole_or_not() {
        let mut s = Source::default();
        let e = s.mempool_ids().unwrap_err();
        assert!(is_missing(&e));
        assert_eq!(s.take_needs(), vec![Need::Mempool]);
        s.mempool = Some(None);
        assert_eq!(s.mempool_ids().unwrap(), None);
        s.mempool = Some(Some(vec![[7; 32]]));
        assert_eq!(s.mempool_ids().unwrap(), Some(vec![[7; 32]]));
        assert!(s.take_needs().is_empty());
    }
}
