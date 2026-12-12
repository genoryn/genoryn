//! Light-client sync: the tip proven by proof of work (FlyClient), compact blocks checked
//! by the wallet core's `CompactVerifier` against it, fetched ahead of the wallet so that
//! its synchronous sync runs from memory ([`crate::source`]).

use crate::Engine;
use crate::host::Host;
use crate::node::Node;
use crate::source::{Need, Source};
use anyhow::{Result, anyhow, ensure};
use futures::future::join_all;
use krypton_core::Hash32;
use krypton_core::types::{BlockHeader, Transaction};
use krypton_wallet_core::Wallet;

/// Blocks one wallet takes in per round (the rest follows next round).
const BUDGET: u64 = 1000;
/// Blocks the node is asked for at once (as the desktop wallet asks).
const BATCH: u64 = 50;
/// Requests in flight at once.
const PARALLEL: usize = 6;
/// Times a call is run again after fetching what it lacked.
const MAX_ROUNDS: usize = 16;
/// A proven tip is used for this long before it is proven again (ms).
const TIP_FRESH_MS: u64 = 4_000;
/// New pending transactions fetched per round.
const POOL_PER_ROUND: usize = 40;

enum Got {
    Header(u64, Box<BlockHeader>),
    Blocks(Vec<krypton_light::CompactBlock>),
    Frontier(u64, krypton_core::tree::Frontier),
    Chunk(u64, crate::node::Chunk),
    HeaderIn(Hash32, Hash32, bool),
    TipWork(Hash32, u128),
    Mempool(Option<Vec<Hash32>>),
    TxHeight(Hash32, Option<u64>),
    RawBlock(u64, Box<krypton_core::types::Block>),
    Pending(Hash32, Option<Box<Transaction>>),
    Nullifier(Hash32, Option<u64>),
    Resolved(String, Option<String>),
    Stale(u64),
}

impl<H: Host> Engine<H> {
    pub(crate) fn nodes(&self) -> Vec<String> {
        self.st.borrow().settings.nodes.clone()
    }

    /// The first configured node that answers.
    pub(crate) async fn pick(&self) -> Result<String> {
        let nodes = self.nodes();
        let recent = {
            let st = self.st.borrow();
            st.node
                .clone()
                .filter(|_| self.now_ms().saturating_sub(st.tip_at) < 30_000)
        };
        if let Some(n) = recent
            && nodes.contains(&n)
        {
            return Ok(n);
        }
        let mut last = anyhow!("no node configured");
        for u in nodes {
            match Node::new(&self.host, &u) {
                Ok(n) => match n.info_quick().await {
                    Ok(i) => {
                        let v = serde_json::to_value(&i).map(|mut v| {
                            v["stats"] = crate::util::scrub(v["stats"].take());
                            v
                        });
                        let mut st = self.st.borrow_mut();
                        if let Ok(v) = v {
                            st.info = Some((self.now_ms(), v));
                        }
                        st.node = Some(u.clone());
                        return Ok(u);
                    }
                    Err(e) => last = e,
                },
                Err(e) => last = e,
            }
        }
        Err(last.context("no node reachable"))
    }

    /// The height a node reports (unproven: for a new wallet's birthday).
    pub(crate) async fn tip_height(&self) -> Result<u64> {
        let u = self.pick().await?;
        Ok(Node::new(&self.host, &u)?.info().await?.height)
    }

    /// With several nodes configured, refuses to continue when they disagree about a
    /// recent common block (an attack or a network split).
    async fn cross_check(&self) -> Result<()> {
        let nodes = self.nodes();
        if nodes.len() < 2 {
            return Ok(());
        }
        let mut heights = Vec::new();
        for u in &nodes {
            if let Ok(n) = Node::new(&self.host, u)
                && let Ok(i) = n.info().await
            {
                heights.push((u.clone(), i.height));
            }
        }
        let Some(min) = heights.iter().map(|(_, h)| *h).min() else {
            return Ok(());
        };
        let mut points = vec![min.saturating_sub(2)];
        if let Some(cp) = self.network.params().checkpoint {
            ensure!(
                min > cp.height,
                "a configured node is behind this release's checkpoint (block {})",
                cp.height
            );
            points.push(cp.height);
        }
        for at in points {
            let mut hashes = std::collections::HashSet::new();
            for (u, _) in &heights {
                if let Ok(h) = Node::new(&self.host, u)?.header(at).await {
                    hashes.insert(h.hash());
                }
            }
            ensure!(
                hashes.len() <= 1,
                "configured nodes disagree about block {at}: possible attack or network split"
            );
        }
        Ok(())
    }

    /// The tip proven by proof of work, and its total work (fetched again when older than
    /// a few seconds, or when `force`).
    pub(crate) async fn prove_tip(&self, force: bool) -> Result<BlockHeader> {
        let fresh = self.now_ms().saturating_sub(self.st.borrow().tip_at) < TIP_FRESH_MS;
        if !force
            && fresh
            && let Some(t) = self.chain.borrow().tip.clone()
        {
            return Ok(t);
        }
        let base = self.pick().await?;
        self.cross_check().await?;
        let params = self.network.params();
        let genesis = krypton_core::consensus::genesis_block(&params).header;
        let known = self.chain.borrow().tip.clone();
        let node = Node::new(&self.host, &base)?;
        let tip = node
            .verified_tip(&params, self.pow(), known.as_ref())
            .await?;
        if !self.chain.borrow().tip_work.contains_key(&tip.hash()) {
            let w = node.tip_work(&tip, &genesis).await?;
            self.chain.borrow_mut().tip_work.insert(tip.hash(), w);
        }
        {
            let mut c = self.chain.borrow_mut();
            c.set_tip(tip.clone());
            c.headers.insert(0, genesis);
        }
        let mut st = self.st.borrow_mut();
        st.tip_at = self.now_ms();
        st.node = Some(base);
        Ok(tip)
    }

    /// Fetches what calls lacked, several requests at a time.
    pub(crate) async fn fetch_needs(&self, needs: Vec<Need>) -> Result<()> {
        let base = self.pick().await?;
        let tip = self.chain.borrow().tip.clone();
        let mut first_err = None;
        for part in needs.chunks(PARALLEL) {
            let jobs = part.iter().map(|n| self.fetch_one(&base, n, tip.as_ref()));
            for r in join_all(jobs).await {
                match r {
                    Ok(g) => self.apply(g),
                    Err(e) => {
                        first_err.get_or_insert(e);
                    }
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    async fn fetch_one(&self, base: &str, n: &Need, tip: Option<&BlockHeader>) -> Result<Got> {
        let node = Node::new(&self.host, base)?;
        Ok(match n {
            Need::Header(h) => Got::Header(*h, Box::new(node.header(*h).await?)),
            Need::Compact(from, count) => Got::Blocks(node.compact_blocks(*from, *count).await?),
            Need::Frontier(h) => Got::Frontier(*h, node.frontier(*h).await?),
            Need::Chunk(c) => Got::Chunk(*c, node.chunk(*c).await?),
            Need::HeaderIn(x) => {
                let (h, t) = &**x;
                // Only against the tip proven this round.
                ensure!(
                    tip.is_some_and(|x| x.hash() == t.hash()),
                    "the chain moved on; try again"
                );
                Got::HeaderIn(h.hash(), t.hash(), node.header_in(h, t).await?)
            }
            Need::TipWork(t) => {
                ensure!(
                    tip.is_some_and(|x| x.hash() == t.hash()),
                    "the chain moved on; try again"
                );
                let g = krypton_core::consensus::genesis_block(&self.network.params()).header;
                Got::TipWork(t.hash(), node.tip_work(t, &g).await?)
            }
            Need::Mempool => {
                let (ids, whole) = node.mempool().await?;
                Got::Mempool(whole.then_some(ids))
            }
            Need::TxHeight(id) => Got::TxHeight(*id, node.tx_height(id).await?),
            Need::RawBlock(h) => Got::RawBlock(*h, Box::new(node.raw_block(*h).await?)),
            Need::PendingTx(id) => Got::Pending(*id, node.pending_tx(id).await?.map(Box::new)),
            Need::Nullifier(nf) => Got::Nullifier(*nf, node.nullifier_spent(nf).await?),
            Need::Resolve(s) => {
                let mut found = None;
                for u in self.nodes() {
                    if let Ok(n) = Node::new(&self.host, &u)
                        && let Ok(full) = n.resolve_short(s).await
                    {
                        found = Some(full);
                        break;
                    }
                }
                Got::Resolved(s.clone(), found)
            }
            Need::Stale(from) => Got::Stale(*from),
        })
    }

    fn apply(&self, g: Got) {
        let mut c = self.chain.borrow_mut();
        match g {
            Got::Header(h, x) => {
                if x.height == h {
                    c.headers.insert(h, *x);
                }
            }
            Got::Blocks(v) => {
                for b in v {
                    c.blocks.insert(b.header.height, b);
                }
            }
            Got::Frontier(h, f) => {
                c.frontiers.insert(h, f);
            }
            Got::Chunk(i, ch) => {
                c.chunks.insert(i, ch);
            }
            Got::HeaderIn(h, t, b) => {
                c.header_in.insert((h, t), b);
            }
            Got::TipWork(t, w) => {
                c.tip_work.insert(t, w);
            }
            Got::Mempool(m) => c.mempool = Some(m),
            Got::TxHeight(id, h) => {
                c.tx_height.insert(id, h);
            }
            Got::RawBlock(h, b) => {
                c.raw_blocks.insert(h, *b);
            }
            Got::Pending(id, t) => {
                c.pending.insert(id, t.map(|t| *t));
            }
            Got::Nullifier(nf, h) => {
                c.nullifiers.insert(nf, h);
            }
            Got::Resolved(s, f) => {
                c.resolved.insert(s, f);
            }
            Got::Stale(from) => c.drop_from(from),
        }
    }

    /// Fetches the blocks a wallet at `synced` takes in next (and, once a session, the
    /// blocks before its last one that the header checks look back over), with the
    /// proofs that the ends of the batches are part of the proven chain.
    async fn prefetch(&self, synced: Option<u64>, seeded: bool, tip: &BlockHeader) -> Result<()> {
        let Some(s) = synced else {
            return Ok(());
        };
        let mut needs = Vec::new();
        {
            let c = self.chain.borrow();
            if s < tip.height && !c.headers.contains_key(&s) && !c.blocks.contains_key(&s) {
                needs.push(Need::Header(s));
            }
            if !seeded {
                let low = s
                    .saturating_sub(krypton_light::HEADER_HISTORY as u64 - 1)
                    .max(1);
                let mut h = low;
                while h < s {
                    let count = (s - h).min(BATCH);
                    if (h..h + count).any(|x| !c.blocks.contains_key(&x)) {
                        needs.push(Need::Compact(h, count as u32));
                    }
                    h += count;
                }
            }
            let end = tip.height.min(s.saturating_add(BUDGET));
            let mut h = s + 1;
            while h <= end {
                let count = (tip.height - h + 1).min(BATCH);
                if (h..h + count).any(|x| !c.blocks.contains_key(&x)) {
                    needs.push(Need::Compact(h, count as u32));
                }
                h += count;
            }
        }
        self.fetch_needs(needs).await?;
        let mut proofs = Vec::new();
        {
            let c = self.chain.borrow();
            let end = tip.height.min(s.saturating_add(BUDGET));
            let mut h = s + 1;
            while h <= end {
                let count = (tip.height - h + 1).min(BATCH);
                let last = h + count - 1;
                if last < tip.height
                    && let Some(b) = c.blocks.get(&last)
                    && !c.header_in.contains_key(&(b.hash(), tip.hash()))
                {
                    proofs.push(Need::HeaderIn(Box::new((b.header.clone(), tip.clone()))));
                }
                h += count;
            }
        }
        self.fetch_needs(proofs).await
    }

    /// Runs `f` with the unlocked wallet `id` and the chain data, fetching what it lacks
    /// and running it again. Returns its result and the transactions it submitted on the
    /// way (not sent yet: see [`Engine::broadcast`]), also when it failed later on.
    pub async fn run_with<T>(
        &self,
        id: &str,
        mut f: impl FnMut(&mut Wallet, &Source) -> Result<T>,
    ) -> (Result<T>, Vec<Transaction>) {
        let mut outbox = Vec::new();
        for _ in 0..MAX_ROUNDS {
            let (r, needs) = {
                let mut st = self.st.borrow_mut();
                let Some(slot) = st.open.get_mut(id) else {
                    return (Err(anyhow!("unlock the wallet first")), outbox);
                };
                let c = self.chain.borrow();
                let r = f(&mut slot.wallet, &c);
                outbox.extend(c.take_outbox());
                (r, c.take_needs())
            };
            match r {
                Err(_) if !needs.is_empty() => {
                    if let Err(x) = self.fetch_needs(needs).await {
                        return (
                            Err(x.context("the node did not send what the wallet needs")),
                            outbox,
                        );
                    }
                }
                r => return (r, outbox),
            }
        }
        (
            Err(anyhow!(
                "the node did not send what the wallet needs; try again"
            )),
            outbox,
        )
    }

    /// Sends transactions to every configured node; Ok when one took each. Every
    /// transaction is tried, whatever became of the ones before it. The error is a
    /// [`krypton_light::Refused`] only when every failure was a refusal by every node:
    /// after any other failure some node may have taken it.
    pub(crate) async fn broadcast(&self, txs: &[Transaction]) -> Result<()> {
        let (mut refused, mut unknown) = (None, None);
        for tx in txs {
            if let Err(e) = self.broadcast_one(tx).await {
                if krypton_light::refused(&e) {
                    refused.get_or_insert(e);
                } else {
                    unknown.get_or_insert(e);
                }
            }
        }
        match unknown.or(refused) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    async fn broadcast_one(&self, tx: &Transaction) -> Result<()> {
        let mut ok = false;
        let mut refused = None;
        let mut unknown = None;
        for u in self.nodes() {
            match Node::new(&self.host, &u) {
                Ok(n) => match n.submit(tx).await {
                    Ok(_) => ok = true,
                    Err(e) if krypton_light::refused(&e) => refused = Some(e),
                    Err(e) => unknown = Some(e),
                },
                Err(e) => unknown = Some(e),
            }
        }
        if ok {
            return Ok(());
        }
        Err(unknown
            .or(refused)
            .unwrap_or_else(|| anyhow!("no node configured")))
    }

    /// Syncs one unlocked wallet up to [`BUDGET`] blocks further.
    pub(crate) async fn sync_wallet(&self, id: &str) -> Result<()> {
        let tip = self.prove_tip(false).await?;
        let start = self
            .st
            .borrow()
            .open
            .get(id)
            .map(|s| s.wallet.synced_height());
        let Some(mut start) = start else {
            return Ok(());
        };
        let mut rounds = 0;
        loop {
            rounds += 1;
            ensure!(
                rounds <= MAX_ROUNDS + 8,
                "the node did not send what the wallet needs; try again"
            );
            let (synced, seeded) = {
                let st = self.st.borrow();
                let Some(s) = st.open.get(id) else {
                    return Ok(());
                };
                (s.wallet.synced_height(), s.seeded)
            };
            self.prefetch(synced, seeded, &tip).await?;
            let (r, needs, outbox, now) = {
                let mut st = self.st.borrow_mut();
                let Some(slot) = st.open.get_mut(id) else {
                    return Ok(());
                };
                if synced.is_some() {
                    slot.seeded = true;
                }
                let mut c = self.chain.borrow_mut();
                c.horizon = match slot.wallet.synced_height() {
                    Some(h) => c.end_of_run(h + 1),
                    None => 0,
                };
                let r = slot.wallet.sync(&*c, |_, _| {});
                (
                    r,
                    c.take_needs(),
                    c.take_outbox(),
                    slot.wallet.synced_height(),
                )
            };
            // Transactions the nodes lost, sent again by the wallet.
            let _ = self.broadcast(&outbox).await;
            if !needs.is_empty() {
                self.fetch_needs(needs).await?;
                continue;
            }
            if let Err(e) = r {
                // The blocks above where the wallet is may be of another chain.
                if let Some(h) = now {
                    self.chain.borrow_mut().drop_from(h + 1);
                }
                return Err(e);
            }
            let got = now.unwrap_or(0);
            // A new wallet's first round only finds where it starts.
            let from = *start.get_or_insert(got);
            if now == synced || got >= tip.height || got >= from.saturating_add(BUDGET) {
                break;
            }
        }
        Ok(())
    }

    /// The pool's pending transactions, a bounded number of new ones per round, so the
    /// node cannot tell which ones a wallet is interested in.
    async fn pool_snapshot(&self) -> Result<()> {
        let base = self.pick().await?;
        let node = Node::new(&self.host, &base)?;
        let (ids, whole) = node.mempool().await?;
        self.chain.borrow_mut().mempool = Some(whole.then(|| ids.clone()));
        let missing: Vec<Hash32> = {
            let mut st = self.st.borrow_mut();
            st.pool.retain(|k, _| ids.contains(k));
            ids.iter()
                .filter(|id| !st.pool.contains_key(*id))
                .take(POOL_PER_ROUND)
                .copied()
                .collect()
        };
        for id in missing {
            if let Ok(Some(tx)) = node.pending_tx(&id).await {
                self.st.borrow_mut().pool.insert(id, tx);
            }
        }
        self.st.borrow_mut().pool_ids = ids;
        Ok(())
    }

    /// Every unlocked wallet: synced (the active one first), then pending payments to it
    /// looked for in the mempool.
    pub(crate) async fn sync_all(&self) -> Result<()> {
        let active = self.active_id();
        let mut ids = self.open_ids();
        ids.sort_by_key(|i| *i != active);
        let mut first_err = None;
        for id in &ids {
            if self.st.borrow().open.get(id).is_none_or(|s| s.busy) {
                continue;
            }
            if let Err(e) = self.sync_wallet(id).await
                && *id == active
            {
                first_err = Some(e);
            }
        }
        let pool = self.pool_snapshot().await;
        let low = {
            let mut st = self.st.borrow_mut();
            let txs: Vec<Transaction> = st.pool.values().cloned().collect();
            let live = st.pool_ids.clone();
            let mut low = u64::MAX;
            let mut notes = Vec::new();
            for (id, s) in st.open.iter_mut() {
                if pool.is_ok() && !s.busy {
                    s.wallet.scan_mempool(&txs, &live);
                }
                low = low.min(s.wallet.synced_height().unwrap_or(0));
                notes.push((id.clone(), crate::cached(&s.wallet)));
            }
            for (id, c) in notes {
                st.cache.insert(id, c);
            }
            low
        };
        self.chain
            .borrow_mut()
            .prune(low.saturating_sub(krypton_light::HEADER_HISTORY as u64 + 1));
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::host::{HttpRequest, HttpResponse};
    use std::cell::RefCell;

    /// Every node refuses every transaction (HTTP 400 with its reason); counts the tries.
    #[derive(Default)]
    struct Refusing(RefCell<Vec<String>>);

    impl Host for Refusing {
        async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
            self.0.borrow_mut().push(req.url);
            Ok(HttpResponse {
                status: 400,
                body: br#"{"error":"nullifier already spent"}"#.to_vec(),
            })
        }
        async fn get(&self, _key: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn set(&self, _key: &str, _value: &[u8]) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _key: &str) -> Result<()> {
            Ok(())
        }
        fn now_ms(&self) -> u64 {
            0
        }
        async fn sleep(&self, _ms: u32) {}
    }

    fn tx(b: u8) -> Transaction {
        use krypton_core::types::{HexHash, NOTE_CIPHERTEXT_LEN, Output, TX_VERSION, TxKind};
        let out = |c: u8| Output {
            cm: [c; 32],
            ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
        };
        Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: [0; 32],
            nullifiers: [HexHash([b; 32]), HexHash([b ^ 1; 32])],
            outputs: [out(b), out(b ^ 2)],
            fee: 1,
            mint: 0,
            expiry_height: 10,
            lock: None,
            proof: vec![],
            asset: None,
        }
    }

    /// A transaction that fails does not keep the ones after it from being sent; when
    /// every node refused all of them, the answer is a refusal.
    #[test]
    fn every_transaction_is_tried() {
        let e = Engine::with_network(Refusing::default(), krypton_core::Network::Devnet);
        e.st.borrow_mut().settings.nodes =
            vec!["http://127.0.0.1:1".into(), "http://127.0.0.1:2".into()];
        let r = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(e.broadcast(&[tx(1), tx(5), tx(9)]));
        assert!(krypton_light::refused(&r.unwrap_err()));
        let tries = e.host.0.borrow();
        assert_eq!(tries.iter().filter(|u| u.ends_with("/v1/tx")).count(), 6);
    }
}
