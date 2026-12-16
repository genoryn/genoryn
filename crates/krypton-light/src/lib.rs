//! Light client protocol.
//!
//! A light client never trusts a server for validity, only for availability:
//!
//! 1. **Tip**: the tip header commits (MMR root) to every earlier block. The client
//!    samples headers across the whole chain, checks each one's proof of work and
//!    its MMR inclusion proof, and fully checks the most recent headers
//!    ([`verify_flyclient`]). Cost grows with log(chain length), so even a chain of
//!    billions of blocks is verified in seconds.
//! 2. **Blocks since the wallet birthday** arrive as [`CompactBlock`]s whose outputs,
//!    nullifiers and note-tree updates are each checked against the block header
//!    ([`CompactVerifier`]).
//! 3. Keys, trial decryption and proof generation never leave the device.

#![forbid(unsafe_code)]

#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "client")]
mod public_reads;

/// A node's explicit refusal of a submitted transaction: it answered that it will not take
/// it. Any other failure of a submission (a timeout, a dropped connection, an answer that
/// cannot be read) leaves open whether the node took the transaction and relayed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "transaction rejected: {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// Whether a submission failed because the node refused the transaction ([`Refused`]).
pub fn refused(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Refused>().is_some()
}

/// The outcome of submitting one transaction to several nodes: taken if one node took it;
/// refused only if every node refused it (or there was none to send it to); otherwise the
/// first failure that leaves open whether a node took it. (A list, not an iterator: every
/// node is sent the transaction, whatever the first one answers.)
pub fn submit_outcome(
    results: Vec<anyhow::Result<krypton_core::Hash32>>,
) -> anyhow::Result<krypton_core::Hash32> {
    let (mut refusal, mut unknown) = (None, None);
    for r in results {
        match r {
            Ok(id) => return Ok(id),
            Err(e) if refused(&e) => {
                refusal.get_or_insert(e);
            }
            Err(e) => {
                unknown.get_or_insert(e);
            }
        }
    }
    Err(unknown
        .or(refusal)
        .unwrap_or_else(|| Refused("no node to send it to".into()).into()))
}

/// The time for the light client's checks. WebAssembly in a browser has no system clock:
/// there the embedding sets it with [`clock::set`], and until it does the time is 0, so
/// every check that compares with it fails closed. Everywhere else it is the system clock.
pub mod clock {
    #[cfg(target_arch = "wasm32")]
    static NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// Unix seconds.
    pub fn now() -> u64 {
        #[cfg(target_arch = "wasm32")]
        {
            NOW.load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            krypton_core::now()
        }
    }

    /// Sets the time on WebAssembly; does nothing where the system clock is used.
    pub fn set(_secs: u64) {
        #[cfg(target_arch = "wasm32")]
        NOW.store(_secs, std::sync::atomic::Ordering::Relaxed);
    }
}

use anyhow::{Result, bail, ensure};
use krypton_core::codec::{Reader, Writer};
use krypton_core::mmr::{self, MmrNode, MmrProof};
use krypton_core::reward::{Payout, payout_digest};
use krypton_core::tree::Frontier;
use krypton_core::types::{BlockHeader, Output, nullifier_digest_raw, output_digest_raw};
use krypton_core::{ChainParams, Hash32};
use krypton_crypto::field::{digest_from_bytes, digest_to_bytes};
use krypton_pow::Verifier;

/// Everything a wallet needs from one block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactBlock {
    pub header: BlockHeader,
    /// Note tree size before this block.
    pub leaf_start: u64,
    /// All transaction outputs of the block, in order.
    pub outputs: Vec<Output>,
    /// All nullifiers of the block in transaction order.
    pub nullifiers: Vec<Hash32>,
    /// Reward payouts made by this block (committed by `header.payout_digest`).
    pub payouts: Vec<Payout>,
    /// Payouts of block `matured_from` maturing into the note tree in this block.
    pub matured: Vec<Payout>,
    pub matured_from: u64,
}

fn write_payouts(w: &mut Writer, v: &[Payout]) {
    w.u32(v.len() as u32);
    for p in v {
        w.raw(&p.owner).u64(p.value);
    }
}

fn read_payouts(r: &mut Reader) -> Result<Vec<Payout>> {
    let n = r.u32()? as usize;
    ensure!(
        n <= krypton_core::params::MAX_PAYOUTS_PER_BLOCK,
        "too many payouts"
    );
    (0..n)
        .map(|_| {
            Ok(Payout {
                owner: r.array()?,
                value: r.u64()?,
            })
        })
        .collect()
}

impl CompactBlock {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer(self.header.to_bytes());
        w.u64(self.leaf_start).u32(self.outputs.len() as u32);
        for o in &self.outputs {
            w.raw(&o.cm).bytes(&o.ciphertext);
        }
        w.u32(self.nullifiers.len() as u32);
        for n in &self.nullifiers {
            w.raw(n);
        }
        write_payouts(&mut w, &self.payouts);
        write_payouts(&mut w, &self.matured);
        w.u64(self.matured_from);
        w.0
    }
    pub fn from_reader(r: &mut Reader) -> Result<Self> {
        let header = BlockHeader::from_reader(r)?;
        let leaf_start = r.u64()?;
        let n = r.u32()? as usize;
        ensure!(n <= 20_000, "too many outputs");
        let mut outputs = Vec::with_capacity(n);
        for _ in 0..n {
            let cm = r.array()?;
            let ciphertext = r.bytes(krypton_core::types::NOTE_CIPHERTEXT_LEN)?;
            outputs.push(Output { cm, ciphertext });
        }
        let n = r.u32()? as usize;
        ensure!(n <= 20_000, "too many nullifiers");
        let nullifiers = (0..n)
            .map(|_| r.array())
            .collect::<krypton_core::Result<_>>()?;
        let payouts = read_payouts(r)?;
        let matured = read_payouts(r)?;
        let matured_from = r.u64()?;
        Ok(Self {
            header,
            leaf_start,
            outputs,
            nullifiers,
            payouts,
            matured,
            matured_from,
        })
    }
    pub fn hash(&self) -> Hash32 {
        self.header.hash()
    }
    /// Commitments of the matured payouts, recomputed from their public data.
    pub fn matured_cms(&self) -> Result<Vec<Hash32>> {
        Ok(krypton_core::consensus::payout_cms(
            self.matured_from,
            &self.matured,
        )?)
    }
    /// Leaves appended to the note tree, in order.
    pub fn appended(&self) -> Result<Vec<Hash32>> {
        let mut v = self.matured_cms()?;
        v.extend(self.outputs.iter().map(|o| o.cm));
        Ok(v)
    }
}

pub fn encode_compact_list(v: &[CompactBlock]) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32(v.len() as u32);
    for b in v {
        w.bytes(&b.to_bytes());
    }
    w.0
}

pub fn decode_compact_list(b: &[u8]) -> Result<Vec<CompactBlock>> {
    let mut r = Reader::new(b);
    let n = r.u32()? as usize;
    ensure!(n <= 10_000, "too many blocks");
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let raw = r.bytes(64 << 20)?;
        let mut rr = Reader::new(&raw);
        v.push(CompactBlock::from_reader(&mut rr)?);
        rr.finish()?;
    }
    r.finish()?;
    Ok(v)
}

/// Checks a stream of compact blocks against their headers and the note tree.
pub struct CompactVerifier {
    pub last: BlockHeader,
    pub frontier: Frontier,
    /// (timestamp, difficulty) of the latest headers, oldest first, ending with `last`:
    /// what the difficulty rule and the median time past of the next header need.
    history: Vec<(u64, u128)>,
}

/// Headers the consensus checks of the next header look back over.
pub const HEADER_HISTORY: usize = krypton_core::difficulty::WINDOW + 1;

impl CompactVerifier {
    /// Starts from a trusted header (from [`verify_flyclient`]) and the frontier at
    /// that height, which is checked against the header's note root.
    pub fn new(start: BlockHeader, frontier: Frontier) -> Result<Self> {
        ensure!(
            digest_to_bytes(&frontier.root()) == start.note_root,
            "frontier does not match header note root"
        );
        let history = vec![(start.timestamp, start.difficulty)];
        Ok(Self {
            last: start,
            frontier,
            history,
        })
    }

    /// Whether the headers before `last` are known as far back as the next header's
    /// checks need (all of them near genesis).
    pub fn history_complete(&self) -> bool {
        self.history.len() as u64 >= (HEADER_HISTORY as u64).min(self.last.height + 1)
    }

    /// Takes the headers just before `last`, oldest first: they must link up to it.
    pub fn seed_history(&mut self, before: &[BlockHeader]) -> Result<()> {
        let mut next = &self.last;
        for h in before.iter().rev() {
            ensure!(
                next.prev == h.hash() && next.height == h.height + 1,
                "earlier headers do not link to the wallet's last block"
            );
            next = h;
        }
        let mut history: Vec<(u64, u128)> =
            before.iter().map(|h| (h.timestamp, h.difficulty)).collect();
        history.push((self.last.timestamp, self.last.difficulty));
        let n = history.len();
        self.history = history.split_off(n.saturating_sub(HEADER_HISTORY));
        Ok(())
    }

    /// The consensus checks of a header that extends `last`, as a full node makes them:
    /// version, link, time after the median of the last blocks and not in the future,
    /// the difficulty the rule sets after those blocks, and its proof of work. Without them
    /// a node could hand a light wallet blocks it never had to work for.
    pub fn check_header(
        &self,
        params: &ChainParams,
        pow: &Verifier,
        h: &BlockHeader,
        now: u64,
    ) -> Result<()> {
        ensure!(
            self.history_complete(),
            "the earlier headers are not known yet"
        );
        ensure!(
            h.version == krypton_core::types::HEADER_VERSION,
            "unsupported header version"
        );
        ensure!(
            h.height == self.last.height + 1 && h.prev == self.last.hash(),
            "header does not extend the chain"
        );
        ensure!(
            h.timestamp > krypton_core::consensus::median_time_past(&self.history),
            "block {} is dated before the median of the blocks before it",
            h.height
        );
        ensure!(
            h.timestamp <= now + krypton_core::params::MAX_FUTURE_DRIFT + CLOCK_SKEW_SECS,
            "block {} is dated in the future",
            h.height
        );
        ensure!(
            h.difficulty == krypton_core::consensus::expected_difficulty(params, &self.history),
            "block {} does not have the difficulty the rule sets",
            h.height
        );
        ensure!(
            pow.verify(h.height, &h.pow_hash(), h.nonce, h.difficulty),
            "block {} lacks its proof of work",
            h.height
        );
        Ok(())
    }

    pub fn verify(&mut self, b: &CompactBlock) -> Result<()> {
        let h = &b.header;
        ensure!(
            h.height == self.last.height + 1 && h.prev == self.last.hash(),
            "compact block does not extend chain"
        );
        ensure!(b.leaf_start == self.frontier.size, "wrong leaf start");
        ensure!(
            output_digest_raw(&b.outputs) == h.output_digest,
            "outputs do not match header"
        );
        ensure!(
            nullifier_digest_raw(&b.nullifiers) == h.nullifier_digest,
            "nullifiers do not match header"
        );
        ensure!(
            payout_digest(&b.payouts) == h.payout_digest,
            "payouts do not match header"
        );
        ensure!(
            b.matured.is_empty() || b.matured_from < h.height,
            "matured payouts must come from an earlier block"
        );
        let mut f = self.frontier.clone();
        for cm in b.appended()? {
            f.append(digest_from_bytes(&cm)?);
        }
        ensure!(
            digest_to_bytes(&f.root()) == h.note_root,
            "note tree update does not match header"
        );
        self.frontier = f;
        self.last = h.clone();
        self.history.push((h.timestamp, h.difficulty));
        if self.history.len() > HEADER_HISTORY {
            self.history.remove(0);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FlySample {
    pub header: BlockHeader,
    pub proof: MmrProof,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FlyProof {
    pub tip: BlockHeader,
    /// The most recent headers, oldest first, ending with `tip`'s parent.
    pub recent: Vec<BlockHeader>,
    pub samples: Vec<FlySample>,
}

/// Heights sampled for a FlyClient check: denser near the tip (where an attacker's
/// fork would start), sparse but present across the whole history.
pub fn sample_heights(tip_height: u64, count: usize, seed: u64) -> Vec<u64> {
    use rand::{Rng, SeedableRng};
    if tip_height <= 1 {
        return vec![];
    }
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let mut v: Vec<u64> = (0..count)
        .map(|_| {
            // x in [0,1): density proportional to 1/(1-x) (FlyClient-like).
            let u: f64 = rng.r#gen();
            let delta: f64 = 1.0 / tip_height as f64;
            let x = 1.0 - delta.powf(u);
            ((x * tip_height as f64) as u64).min(tip_height - 1)
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// How far ahead of this computer's clock a block may be dated, beyond consensus drift.
pub const CLOCK_SKEW_SECS: u64 = 2 * 3600;

/// Verifies a tip: sampled headers carry valid PoW and are committed by the tip's MMR,
/// recent headers link up to the tip. Returns the total work the tip's MMR commits to
/// (every block before the tip) plus the tip's own.
pub fn verify_flyclient(
    params: &ChainParams,
    genesis_hash: &Hash32,
    pow: &Verifier,
    p: &FlyProof,
    expected: &[u64],
) -> Result<u128> {
    let tip = &p.tip;
    ensure!(
        pow.verify(tip.height, &tip.pow_hash(), tip.nonce, tip.difficulty),
        "tip proof of work"
    );
    // Above the release checkpoint every header must carry real work: a cheap
    // low-difficulty chain presented by a server is refused.
    let cp = params.checkpoint;
    if let Some(cp) = cp {
        ensure!(
            tip.height > cp.height,
            "the node's chain ends before this release's checkpoint (block {})",
            cp.height
        );
    }
    let floor_ok = |h: &BlockHeader| {
        cp.is_none_or(|c| h.height <= c.height || h.difficulty >= c.min_difficulty())
    };
    ensure!(floor_ok(tip), "tip difficulty far below the checkpoint");
    // The difficulty rule must be checkable on the latest blocks.
    let need = (krypton_core::difficulty::WINDOW as u64 + 1).min(tip.height);
    ensure!(
        p.recent.len() as u64 >= need,
        "the node sent too few recent headers to check the difficulty rule"
    );
    ensure!(
        p.recent.len() as u64 <= need + 64,
        "the node sent too many recent headers"
    );
    // No header from the future: a chain whose clock runs ahead could lower its own
    // difficulty quickly (two hours of tolerance for this computer's clock).
    let latest = clock::now() + krypton_core::params::MAX_FUTURE_DRIFT + CLOCK_SKEW_SECS;
    ensure!(
        p.recent
            .iter()
            .chain(std::iter::once(tip))
            .all(|h| h.timestamp <= latest),
        "the node's chain has blocks dated in the future"
    );
    let leaves = tip.height;
    let mut found = std::collections::BTreeSet::new();
    let mut total_work: Option<u128> = None;
    let mut before_checkpoint: Option<u128> = None;
    let wanted: std::collections::BTreeSet<u64> = expected.iter().copied().collect();
    ensure!(
        p.samples.len() <= wanted.len(),
        "the node sent unrequested samples"
    );
    for s in &p.samples {
        let h = &s.header;
        // Checked before any proof of work: unrequested samples could only cost CPU.
        ensure!(
            wanted.contains(&h.height),
            "the node sent an unrequested sample"
        );
        ensure!(
            s.proof.leaves == leaves && s.proof.leaf_index == h.height,
            "sample proof shape"
        );
        let hash = h.hash();
        if h.height == 0 {
            ensure!(hash == *genesis_hash, "wrong genesis");
        } else {
            ensure!(
                pow.verify(h.height, &h.pow_hash(), h.nonce, h.difficulty),
                "sample proof of work at {}",
                h.height
            );
        }
        let Some((before, total)) =
            mmr::verify_work(&tip.mmr_root, &MmrNode::leaf(&hash, h.difficulty), &s.proof)
        else {
            bail!("sample not in tip MMR");
        };
        total_work = Some(total);
        ensure!(
            floor_ok(h),
            "sample difficulty far below the checkpoint at {}",
            h.height
        );
        if let Some(c) = cp
            && h.height == c.height
        {
            ensure!(
                hex::encode(hash) == c.hash,
                "the node's chain does not contain this release's checkpoint"
            );
            before_checkpoint = Some(before);
        }
        found.insert(h.height);
    }
    if let Some(c) = cp {
        ensure!(
            found.contains(&c.height),
            "the node did not prove this release's checkpoint"
        );
    }
    for e in expected {
        if !found.contains(e) {
            bail!("server omitted sampled height {e}");
        }
    }
    // Recent headers: full linkage, proof of work and difficulty rule.
    let mut prev: Option<&BlockHeader> = None;
    let mut history: Vec<(u64, u128)> = Vec::new();
    for h in p.recent.iter().chain(std::iter::once(tip)) {
        if let Some(pr) = prev {
            ensure!(
                h.prev == pr.hash() && h.height == pr.height + 1,
                "recent headers do not link"
            );
            if history.len() > krypton_core::difficulty::WINDOW {
                ensure!(
                    h.difficulty == krypton_core::consensus::expected_difficulty(params, &history),
                    "recent difficulty rule"
                );
            }
        }
        if h.height > 0 {
            ensure!(
                pow.verify(h.height, &h.pow_hash(), h.nonce, h.difficulty),
                "recent proof of work"
            );
        }
        ensure!(floor_ok(h), "recent difficulty far below the checkpoint");
        history.push((h.timestamp, h.difficulty));
        prev = Some(h);
    }
    let total = total_work.unwrap_or(0);
    // Since the checkpoint the blocks carry real work on average, not only one by one.
    if let (Some(c), Some(b)) = (cp, before_checkpoint) {
        let blocks = u128::from(tip.height - c.height);
        ensure!(
            total.saturating_sub(b) >= blocks * c.min_difficulty(),
            "the node's chain carries too little work since the checkpoint"
        );
    }
    // The MMR root commits to the work of every block before the tip.
    Ok(total.saturating_add(tip.difficulty))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampling_covers_history_and_recent_blocks() {
        let s = sample_heights(1_000_000_000, 80, 42);
        assert!(s.len() > 50);
        assert!(s.iter().any(|&h| h < 500_000_000), "old history sampled");
        assert!(s.iter().any(|&h| h > 999_000_000), "recent blocks sampled");
        assert!(s.iter().all(|&h| h < 1_000_000_000));
    }

    /// A header a node hands a light wallet is checked as a full node checks it: the
    /// difficulty the rule sets, real proof of work, and a sane timestamp.
    #[test]
    fn headers_need_the_rules_difficulty_work_and_time() {
        let params = krypton_core::Network::Devnet.params();
        let genesis = krypton_core::consensus::genesis_block(&params);
        let pow = Verifier::new(params.pow, genesis.hash());
        let now = krypton_core::now();
        let d = 1_000_000_000u128;
        let mut last = genesis.header.clone();
        let mut history = Vec::new();
        for i in 0..HEADER_HISTORY as u64 {
            last.height = 1_000 + i;
            last.timestamp = now - 3_600 + i * 30;
            last.difficulty = d;
            history.push((last.timestamp, last.difficulty));
        }
        let v = CompactVerifier {
            last: last.clone(),
            frontier: Frontier::new(),
            history,
        };
        let mut h = last.clone();
        h.height = last.height + 1;
        h.prev = last.hash();
        h.timestamp = last.timestamp + 30;
        h.difficulty = krypton_core::consensus::expected_difficulty(&params, &v.history);
        let msg = |h: &BlockHeader| {
            v.check_header(&params, &pow, h, now)
                .unwrap_err()
                .to_string()
        };
        assert!(msg(&h).contains("proof of work"), "{}", msg(&h));
        let mut cheap = h.clone();
        cheap.difficulty = 1;
        assert!(msg(&cheap).contains("difficulty the rule sets"));
        let mut old = h.clone();
        old.timestamp = last.timestamp - 10_000;
        assert!(msg(&old).contains("median"));
        let mut future = h.clone();
        future.timestamp = now + 6 * 3_600;
        assert!(msg(&future).contains("future"));
        let mut loose = h.clone();
        loose.prev = [7; 32];
        assert!(msg(&loose).contains("extend"));
        let fresh = CompactVerifier::new(genesis.header.clone(), Frontier::new()).unwrap();
        assert!(
            fresh.history_complete(),
            "at genesis nothing earlier is needed"
        );
        let mut start = last.clone();
        start.note_root = genesis.header.note_root;
        let unseeded = CompactVerifier::new(start, Frontier::new()).unwrap();
        assert!(!unseeded.history_complete());
        assert!(
            unseeded
                .check_header(&params, &pow, &h, now)
                .unwrap_err()
                .to_string()
                .contains("earlier headers")
        );
    }

    #[test]
    fn earlier_headers_must_link_to_the_last_block() {
        let params = krypton_core::Network::Devnet.params();
        let g = krypton_core::consensus::genesis_block(&params).header;
        let mut chain = vec![g.clone()];
        for i in 1..=5u64 {
            let mut h = chain[chain.len() - 1].clone();
            h.prev = h.hash();
            h.height = i;
            h.timestamp += 60;
            chain.push(h);
        }
        let mut v = CompactVerifier::new(chain[5].clone(), Frontier::new()).unwrap();
        v.seed_history(&chain[..5]).unwrap();
        assert!(v.history_complete());
        assert_eq!(v.history.len(), 6);
        let mut bad = chain[..5].to_vec();
        bad[2].nonce ^= 1;
        let mut w = CompactVerifier::new(chain[5].clone(), Frontier::new()).unwrap();
        assert!(w.seed_history(&bad).is_err());
        assert!(!w.history_complete());
    }
}
