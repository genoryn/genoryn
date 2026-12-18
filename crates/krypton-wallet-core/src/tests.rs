use super::*;
use krypton_crypto::kdf::Argon2Params;
use krypton_store::Chain;
use std::cell::RefCell;

struct Local<'a> {
    chain: &'a Chain,
    pool: RefCell<Vec<Transaction>>,
}

impl ChainSource for Local<'_> {
    fn tip_height(&self) -> Result<u64> {
        Ok(self.chain.tip().height())
    }
    fn header(&self, height: u64) -> Result<BlockHeader> {
        self.chain.header_at(height)?.context("no header")
    }
    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        (from..from + count as u64)
            .filter_map(|h| self.chain.compact_block(h).transpose())
            .collect()
    }
    fn frontier(&self, height: u64) -> Result<Frontier> {
        self.chain.frontier_at(height)?.context("no checkpoint")
    }
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        self.chain.auth_path(pos)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        // The relay floor every node applies (kryptond's mempool). A node's verdict.
        let floor = tx.size().div_ceil(1024) as u64 * krypton_core::params::MIN_FEE_PER_KB;
        if tx.total_fee() < floor {
            return Err(krypton_light::Refused("fee below the relay floor".into()).into());
        }
        self.chain
            .check_mempool_tx(tx)
            .map_err(|e| krypton_light::Refused(e.to_string()))?;
        self.pool.borrow_mut().push(tx.clone());
        Ok(tx.txid())
    }
    fn mempool_ids(&self) -> Result<Option<Vec<Hash32>>> {
        Ok(Some(self.pool.borrow().iter().map(|t| t.txid()).collect()))
    }
    /// Exercises the full light-client path: a FlyClient proof built from the store.
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        _: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        let tip = self.chain.tip();
        if tip.height() == 0 {
            return Ok(Some(tip.header));
        }
        let mut heights = krypton_light::sample_heights(tip.height(), 8, 3);
        heights.insert(0, 0);
        heights.dedup();
        let p = krypton_light::FlyProof {
            tip: tip.header.clone(),
            // As the node serves them: the difficulty window and a margin.
            recent: (tip
                .height()
                .saturating_sub(krypton_core::difficulty::WINDOW as u64 + 10)
                ..tip.height())
                .map(|h| self.chain.header_at(h).unwrap().unwrap())
                .collect(),
            samples: heights
                .iter()
                .map(|&h| krypton_light::FlySample {
                    header: self.chain.header_at(h).unwrap().unwrap(),
                    proof: self.chain.mmr_proof(h, tip.height()).unwrap().unwrap(),
                })
                .collect(),
        };
        let genesis = krypton_core::consensus::genesis_block(params).hash();
        krypton_light::verify_flyclient(params, &genesis, pow, &p, &heights)?;
        Ok(Some(p.tip))
    }
    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        if h.height >= tip.height {
            return Ok(h.hash() == tip.hash());
        }
        let p = self
            .chain
            .mmr_proof(h.height, tip.height)?
            .context("proof")?;
        Ok(krypton_core::mmr::verify(
            &tip.mmr_root,
            &krypton_core::mmr::MmrNode::leaf(&h.hash(), h.difficulty),
            &p,
        ))
    }
    fn tip_work(&self, tip: &BlockHeader) -> Result<Option<u128>> {
        if tip.height == 0 {
            return Ok(Some(tip.difficulty));
        }
        let g = self.chain.header_at(0)?.context("genesis")?;
        let p = self.chain.mmr_proof(0, tip.height)?.context("proof")?;
        Ok(krypton_core::mmr::verify_work(
            &tip.mmr_root,
            &krypton_core::mmr::MmrNode::leaf(&g.hash(), g.difficulty),
            &p,
        )
        .map(|(_, total)| total + tip.difficulty))
    }
}

impl proof::ProofSource for Local<'_> {
    fn tx_height(&self, txid: &Hash32) -> Result<Option<u64>> {
        self.chain.tx_height(txid)
    }
    fn raw_block(&self, height: u64) -> Result<Block> {
        self.chain.block_at(height)?.context("no block")
    }
    fn proven_header(
        &self,
        height: u64,
        _: &krypton_core::ChainParams,
        _: &krypton_pow::Verifier,
    ) -> Result<(BlockHeader, u64)> {
        let h = self.chain.header_at(height)?.context("no header")?;
        Ok((h, self.chain.tip().height()))
    }
    fn tip_height(&self) -> Result<u64> {
        Ok(self.chain.tip().height())
    }
    fn pending_tx(&self, txid: &Hash32) -> Result<Option<Transaction>> {
        Ok(self
            .pool
            .borrow()
            .iter()
            .find(|t| t.txid() == *txid)
            .cloned())
    }
    fn nullifier_spent(&self, nf: &Hash32) -> Result<Option<u64>> {
        self.chain.nullifier_height(nf)
    }
}

/// A node that still shows a mined transaction as waiting in its mempool (its inputs are
/// spent: it can never be mined again).
struct StalePool<'a>(&'a Local<'a>, Transaction);
impl proof::ProofSource for StalePool<'_> {
    fn tx_height(&self, _: &Hash32) -> Result<Option<u64>> {
        Ok(None)
    }
    fn raw_block(&self, h: u64) -> Result<Block> {
        proof::ProofSource::raw_block(self.0, h)
    }
    fn proven_header(
        &self,
        h: u64,
        p: &krypton_core::ChainParams,
        v: &krypton_pow::Verifier,
    ) -> Result<(BlockHeader, u64)> {
        proof::ProofSource::proven_header(self.0, h, p, v)
    }
    fn tip_height(&self) -> Result<u64> {
        proof::ProofSource::tip_height(self.0)
    }
    fn pending_tx(&self, txid: &Hash32) -> Result<Option<Transaction>> {
        Ok(Some(self.1.clone()).filter(|t| t.txid() == *txid))
    }
    fn nullifier_spent(&self, nf: &Hash32) -> Result<Option<u64>> {
        proof::ProofSource::nullifier_spent(self.0, nf)
    }
}

fn mine(src: &Local, to: &Address) -> u64 {
    let c = src.chain;
    let h = c.tip().height() + 1;
    let txs: Vec<Transaction> = src.pool.borrow_mut().drain(..).collect();
    let mut b = c
        .template(
            digest_to_bytes(&to.owner),
            vec![],
            txs,
            c.tip().header.timestamp + 60,
        )
        .unwrap();
    while !c.pow.verify(
        b.header.height,
        &b.header.pow_hash(),
        b.header.nonce,
        b.header.difficulty,
    ) {
        b.header.nonce += 1;
    }
    c.process_block(&b, u64::MAX / 4).expect("block accepted");
    h
}

/// Sum of payouts made to `to` up to `max_height`.
fn paid_to(c: &Chain, to: &Address, max_height: u64) -> u64 {
    let o = digest_to_bytes(&to.owner);
    (0..=max_height.min(c.tip().height()))
        .flat_map(|h| c.payouts_at(h).unwrap())
        .filter(|p| p.owner == o)
        .map(|p| p.value)
        .sum()
}

#[test]
fn light_client_rejects_forged_data() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let to = Wallet::create(
        &dir.path().join("w"),
        "password-x",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap()
    .address();
    for _ in 0..12 {
        mine(&src, &to);
    }
    let tip = chain.tip();
    // FlyClient: sampled headers with MMR proofs against the tip.
    let heights = krypton_light::sample_heights(tip.height(), 8, 7);
    let mk = |hs: &[u64]| krypton_light::FlyProof {
        tip: tip.header.clone(),
        recent: (0..tip.height())
            .map(|h| chain.header_at(h).unwrap().unwrap())
            .collect(),
        samples: hs
            .iter()
            .map(|&h| krypton_light::FlySample {
                header: chain.header_at(h).unwrap().unwrap(),
                proof: chain.mmr_proof(h, tip.height()).unwrap().unwrap(),
            })
            .collect(),
    };
    let genesis = chain.genesis.hash();
    let good = mk(&heights);
    let work =
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &good, &heights)
            .expect("honest proof verifies");
    let all: u128 = (0..=tip.height())
        .map(|h| chain.header_at(h).unwrap().unwrap().difficulty)
        .sum();
    assert_eq!(work, all, "the proven total work of every block");
    let mut flood = good.clone();
    flood.recent = (0..200).map(|_| good.recent[0].clone()).collect();
    assert!(
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &flood, &heights)
            .is_err(),
        "an unbounded list of recent headers"
    );
    let mut forged = good.clone();
    forged.samples[0].header.timestamp += 1;
    assert!(
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &forged, &heights)
            .is_err(),
        "altered header"
    );
    let mut omitted = good.clone();
    omitted.samples.pop();
    assert!(
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &omitted, &heights)
            .is_err(),
        "omitted sample"
    );
    let mut short = good.clone();
    short.recent.truncate(2);
    assert!(
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &short, &heights)
            .is_err(),
        "too few recent headers to check the difficulty rule"
    );
    let mut extra = good.clone();
    extra.samples.push(extra.samples[0].clone());
    assert!(
        krypton_light::verify_flyclient(&chain.params, &genesis, &chain.pow, &extra, &heights)
            .is_err(),
        "unrequested samples"
    );
    // Release checkpoint: required in the chain, and headers above it need real work.
    let cp_h = heights[heights.len() / 2];
    let cp_hdr = chain.header_at(cp_h).unwrap().unwrap();
    let with_cp = |hash: String, difficulty: u128| {
        let mut p = chain.params.clone();
        p.checkpoint = Some(krypton_core::params::Checkpoint {
            height: cp_h,
            hash: Box::leak(hash.into_boxed_str()),
            difficulty,
            work: 0,
        });
        p
    };
    let ok = with_cp(hex::encode(cp_hdr.hash()), cp_hdr.difficulty);
    krypton_light::verify_flyclient(&ok, &genesis, &chain.pow, &good, &heights)
        .expect("honest chain contains the checkpoint");
    let wrong = with_cp(hex::encode([7u8; 32]), cp_hdr.difficulty);
    assert!(
        krypton_light::verify_flyclient(&wrong, &genesis, &chain.pow, &good, &heights).is_err(),
        "a chain without the checkpoint is refused"
    );
    let hard = with_cp(hex::encode(cp_hdr.hash()), u128::MAX / 2);
    assert!(
        krypton_light::verify_flyclient(&hard, &genesis, &chain.pow, &good, &heights).is_err(),
        "headers far below the checkpoint difficulty are refused"
    );

    // Compact blocks: any change to outputs, nullifiers or tree updates is caught.
    let start = chain.header_at(0).unwrap().unwrap();
    let f0 = chain.frontier_at(0).unwrap().unwrap();
    let blocks = src.compact_blocks(1, 12).unwrap();
    let mut v = CompactVerifier::new(start.clone(), f0.clone()).unwrap();
    for b in &blocks {
        v.verify(b).unwrap();
    }
    for tamper in 0..5 {
        let mut v = CompactVerifier::new(start.clone(), f0.clone()).unwrap();
        let mut bs = blocks.clone();
        let paying = bs.iter().position(|b| !b.payouts.is_empty()).unwrap();
        let maturing = bs.iter().position(|b| !b.matured.is_empty()).unwrap();
        match tamper {
            0 => bs[paying].payouts[0].value += 1,
            1 => bs[maturing].matured[0].value += 1,
            2 => bs[maturing].matured_from += 1,
            3 => {
                bs[maturing].matured[0].owner =
                    digest_to_bytes(&rescue::SpendKeys::from_sk(rescue::scalar(5)).owner)
            }
            _ => bs[maturing].leaf_start += 1,
        }
        assert!(
            bs.iter().try_for_each(|b| v.verify(b)).is_err(),
            "tamper case {tamper} accepted"
        );
    }
}

#[test]
fn mine_sync_send_receive() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let ma = keys::new_mnemonic();
    let mb = keys::new_mnemonic();
    let mut a = Wallet::create(
        &dir.path().join("a.wallet"),
        "password-a",
        &ma,
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let mut b = Wallet::create(
        &dir.path().join("b.wallet"),
        "password-b",
        &mb,
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let addr_a = a.address();
    let addr_b = b.address();

    // Devnet: payouts every 4 blocks, spendable 2 blocks later.
    for _ in 0..10 {
        mine(&src, &addr_a);
    }
    a.sync(&src, |_, _| {}).unwrap();
    let bal = a.balance();
    let tip = chain.tip().height();
    assert!(bal.total > 0);
    assert_eq!(bal.total, paid_to(&chain, &addr_a, tip), "{bal:?}");
    assert_eq!(
        bal.spendable,
        paid_to(&chain, &addr_a, tip - chain.params.coinbase_maturity),
        "{bal:?}"
    );
    assert!(a.history().iter().any(|h| h.memo == "mining reward"));

    let amount = 1_000_000;
    let txid = a
        .send(&src, &addr_b, amount, DEFAULT_FEE, "first private payment")
        .unwrap();
    assert_ne!(txid, [0; 32]);
    assert!(a.balance().pending > 0);
    // While it waits in the mempool its proof shows a pending payment, checked first as a
    // node checks a transaction (1.0.53 review, F-4).
    let pending_proof = a.payment_proof(&hex::encode(txid)).unwrap();
    let rep = b.verify_payment(&src, &pending_proof).unwrap();
    assert!(rep.pending && rep.value == amount, "{rep:?}");
    // Replaying the same spend is rejected by the mempool check after it is mined.
    let replay = src.pool.borrow()[0].clone();
    mine(&src, &addr_b);
    assert!(
        chain.check_mempool_tx(&replay).is_err(),
        "double spend must be rejected"
    );
    // A node still showing it as pending once its inputs are spent is not believed.
    let err = b
        .verify_payment(&StalePool(&src, replay.clone()), &pending_proof)
        .unwrap_err()
        .to_string();
    assert!(err.contains("spent already"), "{err}");

    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    let tip = chain.tip().height();
    let ba = a.balance();
    let bb = b.balance();
    assert_eq!(
        bb.total,
        amount + paid_to(&chain, &addr_b, tip),
        "recipient {bb:?}"
    );
    assert_eq!(
        b.notes().iter().find(|n| n.value == amount).unwrap().memo,
        "first private payment"
    );

    // Payment proof: A proves the payment; B confirms it paid B; tampering fails.
    let proof_text = a.payment_proof(&hex::encode(txid)).unwrap();
    assert!(proof_text.starts_with("dgnrpay1"));
    let rep = b.verify_payment(&src, &proof_text).unwrap();
    assert_eq!(rep.value, amount);
    assert_eq!(rep.memo, "first private payment");
    assert_eq!(rep.recipient_confirmed, Some(true));
    assert!(rep.recipient_verified);
    assert_eq!(rep.recipient, addr_b.short());
    let third = a.verify_payment(&src, &proof_text).unwrap();
    assert_eq!(third.recipient_confirmed, None, "A is not the recipient");
    assert!(
        !third.recipient_verified,
        "no directory: the named recipient is only a claim"
    );
    // A proof re-labelled to name another wallet as the recipient is refused by that wallet.
    let c = Wallet::create(
        &dir.path().join("c.wallet"),
        "password-c",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let mut p = proof::PaymentProof::decode(&proof_text).unwrap();
    p.recipient = c.address().short_id();
    let forged = p.encode();
    assert!(c.verify_payment(&src, &forged).is_err(), "forged recipient");
    let r = b.verify_payment(&src, &forged).unwrap();
    assert!(r.recipient_confirmed.is_none() && !r.recipient_verified);
    let mut p = proof::PaymentProof::decode(&proof_text).unwrap();
    p.key[0] ^= 1;
    assert!(b.verify_payment(&src, &p.encode()).is_err(), "wrong key");
    let mut p = proof::PaymentProof::decode(&proof_text).unwrap();
    p.output = 1;
    assert!(
        b.verify_payment(&src, &p.encode()).is_err(),
        "change output is not provable"
    );
    let mut p = proof::PaymentProof::decode(&proof_text).unwrap();
    p.owner = digest_to_bytes(&addr_a.owner);
    assert!(b.verify_payment(&src, &p.encode()).is_err(), "other owner");
    assert!(proof::PaymentProof::decode(&proof_text[..proof_text.len() - 2]).is_err());
    assert_eq!(
        ba.total,
        paid_to(&chain, &addr_a, tip) - amount - DEFAULT_FEE,
        "{ba:?}"
    );

    // Reopen from disk with the password.
    drop(a);
    let a2 = Wallet::open(&dir.path().join("a.wallet"), "password-a").unwrap();
    assert_eq!(a2.balance().total, ba.total);
    assert!(Wallet::open(&dir.path().join("a.wallet"), "wrong-password").is_err());

    // B pays back once its notes are spendable.
    let mut b = b;
    for _ in 0..3 {
        mine(&src, &addr_b);
    }
    b.sync(&src, |_, _| {}).unwrap();
    let back = b.send(&src, &addr_a, 500_000, DEFAULT_FEE, "back").unwrap();
    assert_ne!(back, [0; 32]);
    mine(&src, &addr_b);
    let mut a2 = a2;
    a2.sync(&src, |_, _| {}).unwrap();
    assert!(
        a2.notes()
            .iter()
            .any(|n| n.value == 500_000 && n.memo == "back")
    );
}

fn new_wallet(dir: &Path, name: &str, mnemonic: &str) -> Wallet {
    Wallet::create(
        &dir.join(name),
        "password-x",
        mnemonic,
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap()
}

fn mine_until(src: &Local, to: &Address, height: u64) {
    while src.chain.tip().height() < height {
        mine(src, to);
    }
}

/// The GNR side of an atomic swap end to end, with real proofs on a devnet chain:
/// lock, claim (the secret becomes public), a refund, and a refund by a wallet
/// restored from its recovery phrase.
#[test]
fn atomic_swap_lock_claim_and_refund() {
    use krypton_core::lock::sha256;
    use swap::LockRole;
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let phrase_a = keys::new_mnemonic();
    let mut a = new_wallet(dir.path(), "gnr-seller.wallet", &phrase_a);
    let mut b = new_wallet(dir.path(), "btc-seller.wallet", &keys::new_mnemonic());
    let (addr_a, addr_b) = (a.address(), b.address());
    for _ in 0..12 {
        mine(&src, &addr_a);
    }
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();

    // Swap 1: the BTC seller holds the secret and names its claim outputs.
    let secret = [0x5a; 32];
    let value = 2_000_000;
    let (claim_fee, refund_fee) = (DEFAULT_FEE, DEFAULT_FEE);
    let claim_outputs = b.claim_outputs(1, value, claim_fee).unwrap();
    let refund_height = chain.tip().height() + 60;
    let before = a.balance().total;
    let (_, terms) = a
        .lock_funds(
            &src,
            1,
            sha256(&secret),
            refund_height,
            claim_outputs,
            value,
            refund_fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm = b.watch_lock(1, terms.clone(), value, claim_fee).unwrap();
    assert_eq!(cm, terms.commitment(value));
    // Terms that do not pay B's own claim outputs are refused.
    let mut other = terms.clone();
    other.claim_outputs.swap(0, 1);
    assert!(b.watch_lock(1, other, value, claim_fee).is_err());
    mine(&src, &addr_a);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.locked_balance(), value);
    assert!(
        a.balance().total
            <= before - value - DEFAULT_FEE + chain.params.payout_interval * 5 * emission::COIN
    );
    assert!(b.locks()[0].position.is_some() && b.locks()[0].height.is_some());
    assert_eq!(a.locks()[0].position, b.locks()[0].position);

    // Wrong secret, wrong role and an early refund are refused.
    assert!(b.claim_lock(&src, &cm, [1; 32]).is_err());
    assert!(a.claim_lock(&src, &cm, secret).is_err());
    assert!(a.refund_lock(&src, &cm).is_err());

    let b_before = b.balance().total;
    b.claim_lock(&src, &cm, secret).unwrap();
    // The GNR seller learns the secret from the mempool, before the block.
    let pool = src.pool.borrow().clone();
    let live: Vec<Hash32> = pool.iter().map(|t| t.txid()).collect();
    a.scan_mempool(&pool, &live);
    assert_eq!(a.locks()[0].secret, Some(secret));
    let claim = pool[0].clone();
    assert!(claim.lock.is_some());
    mine(&src, &addr_a);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, b_before + value - claim_fee);
    assert!(
        b.notes()
            .iter()
            .any(|n| n.value == value - claim_fee && n.memo == "swap 1: GNR received")
    );
    assert!(a.locks()[0].spent_height.is_some() && b.locks()[0].spent_height.is_some());
    assert_eq!(a.locked_balance(), 0);
    assert!(
        chain.check_mempool_tx(&claim).is_err(),
        "a lock is spent once"
    );
    assert!(a.refund_lock(&src, &cm).is_err());

    // Swap 2: nobody claims; the GNR seller refunds from the refund height on.
    let claim_outputs = b.claim_outputs(2, value, claim_fee).unwrap();
    let refund_height = chain.tip().height() + 25;
    let (_, terms2) = a
        .lock_funds(
            &src,
            2,
            sha256(&[0x77; 32]),
            refund_height,
            claim_outputs,
            value,
            refund_fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm2 = b.watch_lock(2, terms2.clone(), value, claim_fee).unwrap();
    mine(&src, &addr_b);

    // A wallet restored from the phrase finds the lock and its terms on its own.
    let mut restored = new_wallet(dir.path(), "restored.wallet", &phrase_a);
    restored.sync(&src, |_, _| {}).unwrap();
    let rec = restored
        .locks()
        .iter()
        .find(|l| l.cm == cm2)
        .expect("lock recovered");
    assert_eq!(rec.role, LockRole::Refunder);
    assert_eq!(rec.terms, terms2);
    assert_eq!(rec.fee, refund_fee);
    assert!(
        restored.refund_lock(&src, &cm2).is_err(),
        "not before the refund height"
    );

    mine_until(&src, &addr_b, refund_height - 1);
    b.sync(&src, |_, _| {}).unwrap();
    assert!(
        b.claim_lock(&src, &cm2, [0x77; 32]).is_err(),
        "too late to claim"
    );
    restored.sync(&src, |_, _| {}).unwrap();
    let r_before = restored.balance().total;
    restored.refund_lock(&src, &cm2).unwrap();
    mine(&src, &addr_b);
    restored.sync(&src, |_, _| {}).unwrap();
    assert_eq!(restored.balance().total, r_before + value - refund_fee);
    assert_eq!(restored.locked_balance(), 0);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(
        a.locked_balance(),
        0,
        "the original wallet sees the refund too"
    );
}

/// 1.0.62: the other side of a swap, or anyone with the help, finishes a lock spend for
/// its owner: the seller claims for the buyer with the secret, the buyer refunds for the
/// seller. The GNR goes only to the outputs the terms fix, and the owner's wallet finds
/// them by their commitment, even when the spend's ciphertext is not readable by it.
#[test]
fn a_lock_spend_finished_by_someone_else_pays_only_its_owner() {
    use krypton_core::lock::{LockMode, sha256};
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "seller.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "buyer.wallet", &keys::new_mnemonic());
    let c = new_wallet(dir.path(), "third.wallet", &keys::new_mnemonic());
    let addr_a = a.address();
    for _ in 0..12 {
        mine(&src, &addr_a);
    }
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    let value = 2_000_000;
    let fee = DEFAULT_FEE;

    // Swap 1: the seller locks for the buyer; the buyer's claim help comes with its request.
    let secret = [0x31; 32];
    let claim_outputs = b.claim_outputs(1, value, fee).unwrap();
    let help = b.claim_help(1, value, fee).unwrap();
    help.check(Network::Devnet, value, &claim_outputs).unwrap();
    // Help that opens other outputs, or names another owner, or another network, is refused.
    let mut wrong = help.clone();
    wrong.rcm0[0] ^= 1;
    assert!(wrong.check(Network::Devnet, value, &claim_outputs).is_err());
    let mut wrong = help.clone();
    wrong.address = c.address().encode();
    assert!(wrong.check(Network::Devnet, value, &claim_outputs).is_err());
    assert!(help.check(Network::Mainnet, value, &claim_outputs).is_err());
    assert!(
        help.check(Network::Devnet, value + 1, &claim_outputs)
            .is_err()
    );
    let refund_height = chain.tip().height() + 60;
    let (_, terms) = a
        .lock_funds(
            &src,
            1,
            sha256(&secret),
            refund_height,
            claim_outputs,
            value,
            fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm = b.watch_lock(1, terms.clone(), value, fee).unwrap();
    mine(&src, &addr_a);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    let a_before = a.balance().total;
    let b_before = b.balance().total;
    // Without the secret no claim can be made; with the wrong help none is sent.
    assert!(
        a.help_spend_lock(&src, &cm, LockMode::Claim { secret: [9; 32] }, &help)
            .is_err()
    );
    assert!(
        a.help_spend_lock(&src, &cm, LockMode::Claim { secret }, &wrong)
            .is_err()
    );
    assert!(
        a.help_spend_lock(&src, &cm, LockMode::Refund, &help)
            .is_err(),
        "no refund before its height, and not with the buyer's outputs"
    );
    // The seller's wallet claims for the buyer, who is not running.
    let (txid, expiry) = a
        .help_spend_lock(&src, &cm, LockMode::Claim { secret }, &help)
        .unwrap();
    assert!(expiry < refund_height);
    mine(&src, &addr_a);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert!(chain.tx_height(&txid).unwrap().is_some());
    assert_eq!(
        b.balance().total,
        b_before + value - fee,
        "the buyer got it"
    );
    assert!(
        a.balance().total >= a_before,
        "nothing of the seller's own moved"
    );
    assert!(a.locks()[0].spent_height.is_some() && b.locks()[0].spent_height.is_some());

    // Swap 2: a claim whose ciphertext the buyer cannot read (sent by a careless or
    // spiteful helper) is still the buyer's: its wallet knows the commitments it waits for.
    let secret2 = [0x32; 32];
    let claim_outputs = b.claim_outputs(2, value, fee).unwrap();
    let (_, terms2) = a
        .lock_funds(
            &src,
            2,
            sha256(&secret2),
            chain.tip().height() + 60,
            claim_outputs,
            value,
            fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm2 = b.watch_lock(2, terms2.clone(), value, fee).unwrap();
    mine(&src, &addr_a);
    b.sync(&src, |_, _| {}).unwrap();
    let pos = b
        .locks()
        .iter()
        .find(|l| l.cm == cm2)
        .unwrap()
        .position
        .unwrap();
    let mut blind = b.claim_help(2, value, fee).unwrap();
    let mut to = Address::decode(&blind.address).unwrap();
    to.kem = c.address().kem;
    blind.address = to.encode();
    blind.check(Network::Devnet, value, &claim_outputs).unwrap();
    let (path, root) = src.witness(pos).unwrap();
    let tx = swap::build_lock_spend(
        &terms2,
        value,
        pos,
        path,
        root,
        LockMode::Claim { secret: secret2 },
        &blind,
        chain.tip().height(),
        "",
    )
    .unwrap();
    src.submit(&tx).unwrap();
    let b_before = b.balance().total;
    mine(&src, &addr_a);
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, b_before + value - fee);
    assert!(
        b.notes()
            .iter()
            .any(|n| n.value == value - fee && n.memo == "swap 2: GNR received")
    );

    // Swap 3: nobody claims; after the refund height the buyer's wallet refunds the
    // seller's GNR with the seller's help, and the seller's wallet sees it come back.
    a.sync(&src, |_, _| {}).unwrap();
    let claim_outputs = b.claim_outputs(3, value, fee).unwrap();
    let refund_height = chain.tip().height() + 25;
    let (_, terms3) = a
        .lock_funds(
            &src,
            3,
            sha256(&[0x33; 32]),
            refund_height,
            claim_outputs,
            value,
            fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm3 = b.watch_lock(3, terms3.clone(), value, fee).unwrap();
    let refund_help = a.refund_help(3, value, fee).unwrap();
    refund_help
        .check(Network::Devnet, value, &terms3.refund_outputs)
        .unwrap();
    mine(&src, &addr_a);
    b.sync(&src, |_, _| {}).unwrap();
    assert!(
        b.help_spend_lock(&src, &cm3, LockMode::Refund, &refund_help)
            .is_err(),
        "not before the refund height"
    );
    mine_until(&src, &addr_a, refund_height);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    let a_before = a.balance().total;
    b.help_spend_lock(&src, &cm3, LockMode::Refund, &refund_help)
        .unwrap();
    let c_addr = c.address();
    mine(&src, &c_addr);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(
        a.balance().total,
        a_before + value - fee,
        "the seller got it back"
    );
    assert!(
        a.locks()
            .iter()
            .find(|l| l.cm == cm3)
            .unwrap()
            .spent_height
            .is_some()
    );
    assert_eq!(a.locked_balance(), 0);
}

/// About one swap in 256 has a claim output whose byte lands on the coin marker inside
/// the lock memo; such a lock is created, recovered from the phrase and claimed like any other.
#[test]
fn a_lock_whose_claim_output_meets_the_coin_marker() {
    use krypton_core::address::{COIN_AT, COIN_MARKER};
    use krypton_core::lock::sha256;
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let phrase_a = keys::new_mnemonic();
    let mut a = new_wallet(dir.path(), "gnr-seller.wallet", &phrase_a);
    let mut b = new_wallet(dir.path(), "btc-seller.wallet", &keys::new_mnemonic());
    let addr_a = a.address();
    for _ in 0..12 {
        mine(&src, &addr_a);
    }
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();

    let (value, fee) = (2_000_000, DEFAULT_FEE);
    let (swap, claim_outputs) = (1..100_000u32)
        .map(|n| (n, b.claim_outputs(n, value, fee).unwrap()))
        .find(|(_, c)| c[1].0[COIN_AT - 88] == COIN_MARKER)
        .expect("a swap number with the marker byte");
    let secret = [0x3c; 32];
    let (_, terms) = a
        .lock_funds(
            &src,
            swap,
            sha256(&secret),
            chain.tip().height() + 60,
            claim_outputs,
            value,
            fee,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let cm = b.watch_lock(swap, terms.clone(), value, fee).unwrap();
    mine(&src, &addr_a);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.locked_balance(), value);

    let mut restored = new_wallet(dir.path(), "restored.wallet", &phrase_a);
    restored.sync(&src, |_, _| {}).unwrap();
    let rec = restored
        .locks()
        .iter()
        .find(|l| l.cm == cm)
        .expect("lock recovered from the phrase");
    assert_eq!(rec.terms, terms);

    let b_before = b.balance().total;
    b.claim_lock(&src, &cm, secret).unwrap();
    mine(&src, &addr_a);
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, b_before + value - fee);
}

#[test]
fn expired_sends_release_their_notes() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = Wallet::create(
        &dir.path().join("a.wallet"),
        "password-a",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let to = Wallet::create(
        &dir.path().join("b.wallet"),
        "password-b",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap()
    .address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    a.sync(&src, |_, _| {}).unwrap();
    let before = a.balance();
    let spendable = before.spendable;
    assert!(spendable > 0);
    assert_eq!(before.sending, 0);
    a.send(&src, &to, 1_000, DEFAULT_FEE, "never mined")
        .unwrap();
    // On its way: it has left the total already, fee included; the rest of the notes it
    // spends is change that comes back with its block.
    let on_way = a.balance();
    assert!(on_way.pending > 0);
    assert_eq!(on_way.sending, 1_000 + DEFAULT_FEE);
    assert_eq!(on_way.total, before.total - 1_000 - DEFAULT_FEE);
    assert!(on_way.pending >= on_way.sending);
    assert!(a.returned_sends().is_empty());
    // The transaction is lost (never relayed): it can never be mined after its expiry.
    let lost = src.pool.borrow_mut().pop().unwrap();
    let expiry = lost.expiry_height;
    while chain.tip().height() <= expiry + 1 {
        mine(&src, &a.address());
    }
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.balance().pending, 0, "expired spend released");
    assert!(a.balance().spendable >= spendable);
    // The amount is back, and the wallet can say what became of the payment.
    assert_eq!(a.balance().sending, 0);
    let back = a.returned_sends();
    assert_eq!(back.len(), 1, "{back:?}");
    assert_eq!(back[0].txid, hex::encode(lost.txid()));
    assert_eq!(
        (back[0].amount, back[0].fee, back[0].memo.as_str()),
        (1_000 + DEFAULT_FEE, DEFAULT_FEE, "never mined")
    );
    assert_eq!(back[0].to.as_deref(), Some(to.short().as_str()));
    // It is written down once, and stays over the next sync and a reopened wallet.
    mine(&src, &a.address());
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.returned_sends(), back);
    assert!(
        a.history()
            .iter()
            .all(|h| h.txid != hex::encode(lost.txid())),
        "an expired send is not shown as sent"
    );
    // The released notes can be spent again.
    a.send(&src, &to, 1_000, DEFAULT_FEE, "second try").unwrap();
    mine(&src, &a.address());
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.balance().pending, 0);
}

/// A payment from many small notes says how far it is, in numbers: the rounds and merge
/// transactions it takes are known before the first one is sent, they count up as they are
/// sent and as they get into blocks, and they add up to what was planned.
#[test]
fn a_payment_that_merges_first_counts_its_steps() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    let (from, to) = (a.address(), b.address());
    for _ in 0..28 {
        mine(&src, &from);
    }
    for _ in 0..12 {
        mine(&src, &miner);
    }
    a.sync(&src, |_, _| {}).unwrap();
    let notes = a
        .state
        .notes
        .iter()
        .filter(|n| n.spent_height.is_none())
        .count();
    assert!(notes >= 5, "the payouts are {notes} notes");
    let fee = DEFAULT_FEE;
    // A payment the two largest notes cover is sent at once: no plan, nothing told.
    let small = a.state.notes.iter().map(|n| n.value).max().unwrap() / 2;
    assert!(a.merge_plan(small, fee).is_empty());
    // A payment nobody can make has no plan either.
    assert!(a.merge_plan(a.balance().total, fee).is_empty());

    // Everything the wallet can send: all but two notes are merged away.
    let max = a.max_send(fee);
    let plan = a.merge_plan(max, fee);
    let total: usize = plan.iter().sum();
    assert_eq!(total, notes - 2, "{plan:?}");
    assert!(plan.len() >= 2, "more than one round: {plan:?}");
    let mut seen: Vec<SendProgress> = Vec::new();
    let id = a
        .send_auto(&src, &to, max, fee, "everything", |p| {
            // The round's merges are sent: their block comes (once for each round).
            if p.stage == SendProgress::WAITING && p.round_done == 0 {
                mine(&src, &miner);
            }
            seen.push(p.clone());
        })
        .unwrap();
    assert!(seen.len() > 2 * total, "{}", seen.len());
    // Known from the first word on, and the same to the end.
    assert!(seen.iter().all(|p| p.total == total), "{seen:?}");
    assert!(
        seen.iter()
            .filter(|p| p.stage != SendProgress::SENDING)
            .all(|p| p.rounds == plan.len()),
        "{seen:?}"
    );
    let first = &seen[0];
    assert_eq!(
        (first.stage, first.round, first.done, first.round_sent),
        (SendProgress::MERGING, 1, 0, 0)
    );
    assert_eq!(first.round_txs, plan[0]);
    assert_eq!(first.left(), total);
    // Nothing ever goes backwards.
    let step = |p: &SendProgress| (p.round, p.done, p.round_sent, p.round_done);
    assert!(seen.windows(2).all(|w| w[1].done >= w[0].done));
    let merging: Vec<&SendProgress> = seen
        .iter()
        .filter(|p| p.stage != SendProgress::SENDING)
        .collect();
    assert!(merging.windows(2).all(|w| {
        let (x, y) = (step(w[0]), step(w[1]));
        y.0 >= x.0 && (y.0 > x.0 || (y.2 >= x.2 && y.3 >= x.3))
    }));
    // Each round: every merge is counted as it is sent, then all of them in their block.
    for (i, txs) in plan.iter().enumerate() {
        let round: Vec<&SendProgress> = seen
            .iter()
            .filter(|p| p.round == i + 1 && p.stage != SendProgress::SENDING)
            .collect();
        let sent: Vec<usize> = round
            .iter()
            .filter(|p| p.stage == SendProgress::MERGING)
            .map(|p| p.round_sent)
            .collect();
        assert_eq!(sent, (0..=*txs).collect::<Vec<_>>(), "round {}", i + 1);
        let last = round.last().unwrap();
        assert_eq!(
            (last.stage, last.round_txs, last.round_done),
            (SendProgress::WAITING, *txs, *txs),
            "round {}",
            i + 1
        );
        assert!(
            last.text()
                .contains(&format!("step {} of {}", i + 1, plan.len()))
        );
    }
    let end = seen.last().unwrap();
    assert_eq!(
        (end.stage, end.done, end.left()),
        (SendProgress::SENDING, total, 0)
    );
    // And the payment arrived.
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, max);
    assert!(
        a.history()
            .iter()
            .any(|h| h.txid == hex::encode(id) && h.height.is_some())
    );
    assert_eq!(a.balance().total, 0);
}

/// "Max" in the wallet: `max_send` names what `send_auto` can deliver. Merging the notes
/// and paying takes exactly that much and leaves nothing behind, and one krypton more is
/// not there to send.
#[test]
fn max_send_is_what_one_payment_can_carry() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    let (from, to) = (a.address(), b.address());
    assert_eq!(
        a.max_send(DEFAULT_FEE),
        0,
        "an empty wallet has nothing to send"
    );
    // Devnet pays out every 4 blocks: several payouts, each a note of its own.
    for _ in 0..20 {
        mine(&src, &from);
    }
    for _ in 0..12 {
        mine(&src, &miner);
    }
    a.sync(&src, |_, _| {}).unwrap();
    let before = a.balance();
    let paid = paid_to(&chain, &from, chain.tip().height());
    assert!(
        before.spendable == paid && before.total == paid && paid > 0,
        "{before:?}"
    );
    let notes = a
        .state
        .notes
        .iter()
        .filter(|n| n.spent_height.is_none())
        .count();
    assert!(notes >= 4, "the payouts are {notes} notes");
    let fee = DEFAULT_FEE;
    let max = a.max_send(fee);
    // All but two notes are merged away, a fee each, and the payment pays one more.
    assert_eq!(max, before.spendable - (notes as u64 - 1) * fee);
    assert!(a.needs_consolidation(max, fee));
    // What send_auto does, without its waiting: merge, a block, look again.
    let mut merges = 0;
    while a.needs_consolidation(max, fee) {
        merges += a.consolidate(&src, fee, MERGE_TXS).unwrap().len();
        assert!(merges < MERGE_TXS, "the merging ends");
        mine(&src, &miner);
        a.sync(&src, |_, _| {}).unwrap();
    }
    assert_eq!(merges, notes - 2);
    let err = a.send(&src, &to, max + 1, fee, "").unwrap_err().to_string();
    assert!(err.contains("insufficient"), "{err}");
    a.send(&src, &to, max, fee, "everything").unwrap();
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(
        paid_to(&chain, &from, chain.tip().height()),
        paid,
        "no payout arrived meanwhile"
    );
    let after = a.balance();
    assert_eq!(
        (after.total, after.spendable, after.pending),
        (0, 0, 0),
        "{after:?}"
    );
    assert_eq!(b.balance().total, max);
    assert_eq!(a.max_send(fee), 0);
}

/// GNR set aside for a sell offer stays where it is: sends and merges never pick it, a
/// released note goes straight into a new offer, and holds survive a restart.
#[test]
fn sell_lots_count_only_reusable_gnr_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = new_wallet(dir.path(), "lots.wallet", &keys::new_mnemonic());
    let fee = DEFAULT_FEE;
    let lot = 40_000_000;
    let exact = lot + fee;
    for i in 1..=8 {
        w.state.notes.push(OwnedNote {
            cm: [i; 32],
            value: exact,
            rcm: [i; 32],
            memo: String::new(),
            height: 1,
            coinbase: false,
            position: Some(i.into()),
            spent_height: None,
            pending_spend: None,
            coin: None,
            pending_expiry: None,
        });
        w.state.holds.push(Hold {
            cm: [i; 32],
            tag: "previous".into(),
            until: Some(crate::now() + 3600),
            keep: None,
        });
    }
    // Only the first two count: a cooling note and an expired (free) note.
    w.state.holds[1].until = Some(0);
    w.state.holds[2].until = None;
    w.state.notes[3].spent_height = Some(2);
    w.state.notes[4].pending_spend = Some("pending".into());
    w.state.notes[5].position = None;
    w.state.notes[6].coin = Some(AssetId {
        a0: 1,
        a1: 2,
        pausable: false,
    });
    w.state.notes[7].value = 0;
    assert_eq!(w.balance().spendable, exact);
    assert_eq!(w.balance().held, 2 * exact);
    // Exact notes can be held as-is without paying another transfer fee.
    w.check_sell_lots([lot, lot], fee, fee, 0).unwrap();
    assert!(w.check_sell_lots([lot, lot], fee, fee, 1).is_err());
    assert!(w.check_sell_lots([lot; 3], fee, fee, 0).is_err());
    // One exact note cannot satisfy two lots. The second needs a transfer.
    w.state.notes[1].value += fee - 1;
    let err = w.check_sell_lots([lot, lot], fee, fee, 0).unwrap_err();
    assert!(err.to_string().contains("ended offers"));
    w.state.notes[1].value += 1;
    w.check_sell_lots([lot, lot], fee, fee, 0).unwrap();
    assert!(w.check_sell_lots([lot], fee, fee, u64::MAX).is_err());
    assert!(w.check_sell_lots([u64::MAX], fee, fee, 0).is_err());
    assert!(w.check_sell_lots([u64::MAX / 2; 2], fee, fee, 0).is_err());
}

#[test]
fn sell_lots_reuse_an_ended_offer_without_unlocking_change() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut w = new_wallet(dir.path(), "seller.wallet", &keys::new_mnemonic());
    let to = new_wallet(dir.path(), "other.wallet", &keys::new_mnemonic()).address();
    for _ in 0..12 {
        mine(&src, &w.address());
    }
    for _ in 0..6 {
        mine(&src, &to);
    }
    w.sync(&src, |_, _| {}).unwrap();
    let fee = DEFAULT_FEE;
    let lot = 40_000_000;
    let value = 2 * lot + 4 * fee;
    let Aside::Pending { cm, .. } = w.set_aside(&src, value, fee, "old").unwrap() else {
        panic!("expected a transfer");
    };
    mine(&src, &to);
    w.sync(&src, |_, _| {}).unwrap();
    // Every other note backs an open offer.
    for n in w.state.notes.clone() {
        if n.cm != cm && n.spent_height.is_none() {
            w.hold(n.cm, "other").unwrap();
        }
    }
    assert!(w.check_sell_lots([lot, lot], fee, fee, 0).is_err());
    let until = crate::now() + 3600;
    w.release(&cm, Some(until)).unwrap();
    assert_eq!(w.balance().spendable, 0);
    assert_eq!(w.max_send(fee), 0);
    w.check_sell_lots([lot, lot], fee, fee, 0).unwrap();
    assert!(w.check_sell_lots([lot, lot + 1], fee, fee, 0).is_err());
    let first = w.set_aside(&src, lot + fee, fee, "first").unwrap();
    assert!(matches!(first, Aside::Pending { .. }));
    assert!(w.check_sell_lots([lot], fee, fee, 0).is_err());
    mine(&src, &to);
    w.sync(&src, |_, _| {}).unwrap();
    assert_eq!(w.balance().spendable, 0);
    assert!(w.holds().iter().any(|h| h.until == Some(until)));
    w.check_sell_lots([lot], fee, fee, 0).unwrap();
    let second = w.set_aside(&src, lot + fee, fee, "second").unwrap();
    assert!(matches!(second, Aside::Pending { .. }));
    assert!(w.check_sell_lots([lot], fee, fee, 0).is_err());
    assert_eq!(w.max_send(fee), 0);
}

#[test]
fn notes_set_aside_are_not_spent() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = Wallet::create(
        &path,
        "password-a",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let to = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    for _ in 0..12 {
        mine(&src, &a.address());
    }
    // Blocks from here on pay someone else, so this wallet's balance moves only by fees.
    for _ in 0..6 {
        mine(&src, &to);
    }
    a.sync(&src, |_, _| {}).unwrap();
    let before = a.balance();
    assert!(before.spendable > 0 && before.held == 0 && before.immature == 0);
    let amount = 40_000_000;
    // No note of exactly this amount yet: one transfer to itself makes it.
    let Aside::Pending { cm, .. } = a.set_aside(&src, amount, DEFAULT_FEE, "offer-a").unwrap()
    else {
        panic!("a new note was needed");
    };
    assert_eq!(a.holds().len(), 1, "held from the moment it is asked for");
    mine(&src, &to);
    a.sync(&src, |_, _| {}).unwrap();
    let b = a.balance();
    assert_eq!(b.held, amount);
    assert_eq!(b.total, before.total - DEFAULT_FEE);
    assert_eq!(b.spendable, b.total - amount);
    // What is free can be sent; a single krypton more cannot, though the total covers it.
    let err = a
        .send(&src, &to, b.spendable - DEFAULT_FEE + 1, DEFAULT_FEE, "")
        .unwrap_err()
        .to_string();
    assert!(err.contains("insufficient"), "{err}");
    assert!(!a.needs_consolidation(b.spendable, DEFAULT_FEE));
    // "Max" never reaches into it, and the send that merges notes by itself does not
    // either: what is published stays until its offer ends.
    let max = a.max_send(DEFAULT_FEE);
    assert!(max > 0 && max <= b.spendable - DEFAULT_FEE, "{max}");
    assert!(
        a.send_auto(
            &src,
            &to,
            b.spendable - DEFAULT_FEE + 1,
            DEFAULT_FEE,
            "",
            |_| {}
        )
        .is_err()
    );
    assert!(
        a.send_auto(&src, &to, b.total - DEFAULT_FEE, DEFAULT_FEE, "", |_| {})
            .is_err(),
        "nor the whole balance"
    );
    let n = a.note(&cm).expect("still there").clone();
    assert!(n.pending_spend.is_none(), "nothing reached for it");
    // Merging notes leaves it alone.
    if a.consolidate(&src, DEFAULT_FEE, 64).is_ok() {
        mine(&src, &to);
        a.sync(&src, |_, _| {}).unwrap();
    }
    let n = a.note(&cm).expect("still there").clone();
    assert!(n.pending_spend.is_none() && n.value == amount);
    assert_eq!(a.balance().held, amount);
    // Released for later: still held until then, but a new offer takes it at once and
    // without another transfer.
    let until = krypton_core::now() + 3600;
    a.release(&cm, Some(until)).unwrap();
    assert_eq!(a.balance().held, amount);
    assert!(a.holds()[0].until.is_some());
    assert_eq!(
        a.set_aside(&src, amount, DEFAULT_FEE, "offer-b").unwrap(),
        Aside::Ready(cm)
    );
    assert_eq!(a.holds().len(), 1);
    assert_eq!(a.holds()[0].tag, "offer-b");
    assert!(a.holds()[0].until.is_none());
    // Holds are part of the wallet file.
    drop(a);
    let mut a = Wallet::open(&path, "password-a").unwrap();
    assert_eq!(a.holds().len(), 1);
    assert_eq!(a.balance().held, amount);
    // The note was still committed when it went into the new offer. It stays committed
    // until then when that offer ends, however it ends: at once, or for a shorter time.
    a.release(&cm, None).unwrap();
    assert_eq!(a.holds()[0].until, Some(until));
    assert_eq!(a.balance().held, amount);
    a.release(&cm, Some(until - 600)).unwrap();
    assert_eq!(a.holds()[0].until, Some(until));
    // A third offer and a longer commitment: the longer one stands.
    assert_eq!(
        a.set_aside(&src, amount, DEFAULT_FEE, "offer-c").unwrap(),
        Aside::Ready(cm)
    );
    a.release(&cm, Some(until + 600)).unwrap();
    assert_eq!(a.holds()[0].until, Some(until + 600));
    a.release(&cm, None).unwrap();
    assert_eq!(a.holds()[0].until, Some(until + 600));
    assert!(
        a.send(&src, &to, a.balance().spendable, DEFAULT_FEE, "")
            .is_err()
    );
    // A note that was never committed is free the moment its offer is withdrawn.
    let free = a.balance().spendable;
    let other = 30_000_000;
    let Aside::Pending { cm: cm2, .. } = a.set_aside(&src, other, DEFAULT_FEE, "offer-d").unwrap()
    else {
        panic!("a new note was needed");
    };
    mine(&src, &to);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.balance().held, amount + other);
    a.release(&cm2, None).unwrap();
    assert_eq!(a.balance().held, amount);
    assert_eq!(a.balance().spendable, free - DEFAULT_FEE);
}

#[test]
fn wallet_from_another_genesis_rescans() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut w = Wallet::create(
        &dir.path().join("w.wallet"),
        "password-w",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    for _ in 0..8 {
        mine(&src, &w.address());
    }
    let r = w.sync(&src, |_, _| {}).unwrap();
    assert!(!r.reset);
    let before = w.balance().total;
    assert!(before > 0);
    assert!(!w.sync(&src, |_, _| {}).unwrap().reset);

    w.state.genesis = Some(hex::encode([9u8; 32]));
    let r = w.sync(&src, |_, _| {}).unwrap();
    assert!(r.reset);
    assert_eq!(w.balance().total, before);
    assert_eq!(w.synced_height(), Some(8));

    w.state.genesis = None;
    assert!(!w.sync(&src, |_, _| {}).unwrap().reset);
    assert_eq!(w.balance().total, before);
}

/// A source whose blocks are not part of the proven chain.
struct Liar<'a>(Local<'a>);
impl ChainSource for Liar<'_> {
    fn tip_height(&self) -> Result<u64> {
        self.0.tip_height()
    }
    fn header(&self, h: u64) -> Result<BlockHeader> {
        ChainSource::header(&self.0, h)
    }
    fn compact_blocks(&self, f: u64, c: u32) -> Result<Vec<CompactBlock>> {
        self.0.compact_blocks(f, c)
    }
    fn frontier(&self, h: u64) -> Result<Frontier> {
        self.0.frontier(h)
    }
    fn witness(&self, p: u64) -> Result<(Vec<Digest>, Digest)> {
        self.0.witness(p)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        self.0.submit(tx)
    }
    fn verified_tip(
        &self,
        p: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        k: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        self.0.verified_tip(p, pow, k)
    }
    fn header_in(&self, _: &BlockHeader, _: &BlockHeader) -> Result<bool> {
        Ok(false)
    }
}

#[test]
fn sync_rejects_blocks_outside_the_proven_chain() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut w = Wallet::create(
        &dir.path().join("w.wallet"),
        "password-l",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    for _ in 0..6 {
        mine(&src, &w.address());
    }
    let liar = Liar(Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    });
    assert!(w.sync(&liar, |_, _| {}).is_err());
    assert_eq!(w.balance().total, 0, "nothing applied from unproven blocks");
    w.sync(&src, |_, _| {}).unwrap();
    assert!(w.balance().total > 0);
}

/// A wallet keeps the heaviest chain it has verified: a lighter one from a node is refused
/// (a cheap fork cannot fake payments to it), and a heavier fork replaces what it followed.
#[test]
fn sync_follows_the_most_work_only() {
    let dir = tempfile::tempdir().unwrap();
    let a = Chain::open(&dir.path().join("a"), Network::Devnet).unwrap();
    let b = Chain::open(&dir.path().join("b"), Network::Devnet).unwrap();
    let src_a = Local {
        chain: &a,
        pool: RefCell::new(vec![]),
    };
    let src_b = Local {
        chain: &b,
        pool: RefCell::new(vec![]),
    };
    let mut w = Wallet::create(
        &dir.path().join("w.wallet"),
        "password-f",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    let other = Wallet::create(
        &dir.path().join("o.wallet"),
        "password-o",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap()
    .address();
    for _ in 0..10 {
        mine(&src_a, &w.address());
    }
    for _ in 0..6 {
        mine(&src_b, &other);
    }
    w.sync(&src_a, |_, _| {}).unwrap();
    assert_eq!(w.synced_height(), Some(10));
    let err = w.sync(&src_b, |_, _| {}).unwrap_err().to_string();
    assert!(err.contains("less proof of work"), "{err}");
    assert_eq!(w.synced_height(), Some(10), "nothing changed");
    // The other chain grows heavier: the wallet moves to it.
    for _ in 0..10 {
        mine(&src_b, &other);
    }
    let r = w.sync(&src_b, |_, _| {}).unwrap();
    assert!(r.reorged > 0 || r.reset, "{r:?}");
    assert_eq!(w.synced_height(), Some(16));
    // And the first chain, now lighter, is refused in turn.
    assert!(w.sync(&src_a, |_, _| {}).is_err());
}

/// A node can overstate the work its proofs claim (1.0.53 review, F-2). The wallet then
/// refuses honest nodes only until their chain has grown well past the overstated tip, and
/// a wallet file from before 1.0.53 forgets the work it remembered.
#[test]
fn an_overstated_work_claim_does_not_pin_the_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("w.wallet");
    let mut w = Wallet::create(
        &path,
        "password-p",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    for _ in 0..4 {
        mine(&src, &w.address());
    }
    w.sync(&src, |_, _| {}).unwrap();
    let h = w.state.best_height.unwrap();
    assert_eq!(h, 4);
    // What an overstating node would have left behind.
    w.state.best_work = Some((1u128 << 100).to_string());
    w.state.best_tip = Some(hex::encode([5u8; 32]));
    mine(&src, &w.address());
    let err = w.sync(&src, |_, _| {}).unwrap_err().to_string();
    assert!(err.contains("less proof of work"), "{err}");
    // Once the honest chain is far above that tip, it is followed again.
    for _ in 0..2 {
        mine(&src, &w.address());
    }
    assert_eq!(chain.tip().height(), h + BEST_WORK_HORIZON);
    w.sync(&src, |_, _| {}).unwrap();
    assert_eq!(w.state.best_height, Some(7));
    assert!(
        w.state
            .best_work
            .as_deref()
            .unwrap()
            .parse::<u128>()
            .unwrap()
            < 1u128 << 100
    );
    // A file from before 1.0.53 (no best height) forgets its remembered work.
    w.state.best_work = Some((1u128 << 100).to_string());
    w.state.best_height = None;
    w.save().unwrap();
    drop(w);
    let mut w = Wallet::open(&path, "password-p").unwrap();
    assert!(w.state.best_work.is_none());
    mine(&src, &w.address());
    w.sync(&src, |_, _| {}).unwrap();
    assert_eq!(w.state.best_height, Some(8));
}

/// Krypton coins through the wallet API on a devnet store: deploy, issue, a hidden
/// transfer, a burn, the GNR balance kept apart, and recovery from the phrase.
#[test]
fn coins_end_to_end() {
    use krypton_core::asset::{Backing, Manifest, Supply};
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mk = |name: &str, m: &str| {
        Wallet::create(
            &dir.path().join(name),
            "password-x",
            m,
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap()
    };
    let mut issuer = mk("issuer", &keys::new_mnemonic());
    let holder_phrase = keys::new_mnemonic();
    let mut holder = mk("holder", &holder_phrase);
    let (ia, ha) = (issuer.address(), holder.address());
    for _ in 0..300 {
        mine(&src, &ia);
    }
    issuer.sync(&src, |_, _| {}).unwrap();
    let gnr_before = issuer.balance().total;
    let m = Manifest {
        name: "Test Dollar Krypton".into(),
        ticker: "TUSDK".into(),
        decimals: 2,
        supply: Supply::Mintable,
        cap: None,
        burn: true,
        pause: false,
        backing: Backing::None,
        origin: None,
        reserves: None,
        website: None,
        terms: None,
        logo: None,
        issuer: issuer.issuer_key(),
    };
    let coin = m.id();
    let fee = MIN_FEE;
    issuer.deploy_coin(&src, &m, fee).unwrap();
    mine(&src, &ia);
    issuer.sync(&src, |_, _| {}).unwrap();
    assert!(chain.asset(&coin).unwrap().is_some(), "deployed");

    // Issue 1,000.00 to the holder and give it GNR for fees.
    issuer.issue_coin(&src, coin, &ha, 100_000, fee).unwrap();
    issuer
        .send(&src, &ha, 100_000_000, fee, "for fees")
        .unwrap();
    mine(&src, &ia);
    issuer.sync(&src, |_, _| {}).unwrap();
    holder.sync(&src, |_, _| {}).unwrap();
    assert_eq!(chain.asset(&coin).unwrap().unwrap().issued, 100_000);
    assert_eq!(holder.coin_balance(coin), 100_000);
    assert_eq!(
        holder.balance().total,
        100_000_000,
        "coins never count as GNR"
    );

    // A hidden transfer back to the issuer: no coin on chain.
    let txid = holder
        .send_coin(&src, coin, &ia, 30_000, fee, "thanks")
        .unwrap();
    let pending = src.pool.borrow().last().unwrap().clone();
    assert!(
        pending.asset.as_ref().unwrap().coin.is_none(),
        "the coin stays hidden"
    );
    mine(&src, &ia);
    holder.sync(&src, |_, _| {}).unwrap();
    issuer.sync(&src, |_, _| {}).unwrap();
    assert_eq!(holder.coin_balance(coin), 70_000);
    assert_eq!(issuer.coin_balance(coin), 30_000);
    assert!(
        holder.balance().total < 100_000_000,
        "the fee was paid in GNR"
    );
    let h = holder
        .history()
        .iter()
        .find(|h| h.txid == hex::encode(txid))
        .unwrap();
    assert_eq!(
        (h.amount, h.coin, h.height.is_some()),
        (-30_000, Some(coin), true)
    );
    let proof = holder.payment_proof(&hex::encode(txid)).unwrap();
    let report = issuer.verify_payment(&src, &proof).unwrap();
    assert_eq!((report.value, report.coin), (30_000, Some(coin)));

    // Burn 50.00: public and recorded in the registry.
    holder.burn_coin(&src, coin, 5_000, fee).unwrap();
    mine(&src, &ia);
    holder.sync(&src, |_, _| {}).unwrap();
    assert_eq!(holder.coin_balance(coin), 65_000);
    assert_eq!(chain.asset(&coin).unwrap().unwrap().burned, 5_000);

    // The issuer's GNR went to the deploy fee and the other fees only.
    assert!(gnr_before - issuer.balance().total >= krypton_core::asset::DEPLOY_FEE);
    // The phrase restores the coins.
    let mut restored = mk("restored", &holder_phrase);
    restored.sync(&src, |_, _| {}).unwrap();
    assert_eq!(restored.coin_balance(coin), 65_000);
    assert_eq!(restored.balance().total, holder.balance().total);
    drop(restored);

    // A one-transaction swap: the issuer buys 100.00 from the holder for 0.5 GNR.
    use coin_swap::SwapTerms;
    let terms = SwapTerms {
        coin,
        units: 10_000,
        gnr: 50_000_000,
    };
    issuer.sync(&src, |_, _| {}).unwrap();
    let half = issuer.coin_swap_half(&src, terms, &ha, fee).unwrap();
    let greedy = SwapTerms {
        units: 20_000,
        ..terms
    };
    assert!(
        holder.coin_swap_accept(&src, &half, greedy).is_err(),
        "terms must match"
    );
    let mut cheap = half.clone();
    cheap.terms.gnr = 1;
    assert!(
        holder
            .coin_swap_accept(&src, &cheap, SwapTerms { gnr: 1, ..terms })
            .is_err(),
        "pays less GNR"
    );
    let tx = holder.coin_swap_accept(&src, &half, terms).unwrap();
    assert!(
        src.pool.borrow().is_empty(),
        "nothing valid exists before the buyer proves"
    );
    // The buyer refuses a transaction that changes its half or does not pay it.
    let mut bad = tx.clone();
    bad.asset.as_mut().unwrap().fee_action.as_mut().unwrap().fee += 1;
    assert!(issuer.coin_swap_finish(&src, bad).is_err());
    let mut bad = tx.clone();
    bad.outputs.swap(0, 1);
    assert!(issuer.coin_swap_finish(&src, bad).is_err());
    let gnr_holder = holder.balance().total;
    let receipt = issuer.coin_swap_finish(&src, tx).unwrap();
    let mined = src.pool.borrow().last().unwrap().clone();
    assert_eq!(receipt.txid, mined.txid());
    // The receipt opens exactly the two outputs that cross.
    let open = |o: &(u8, [u8; 32], Hash32)| {
        let out = mined.all_outputs()[o.0 as usize].clone();
        krypton_core::address::open_disclosed_note(
            &o.1,
            &digest_from_bytes(&o.2).unwrap(),
            &out.cm,
            &out.ciphertext,
        )
        .unwrap()
    };
    assert_eq!(
        (
            open(&receipt.coin_output).value,
            open(&receipt.coin_output).coin()
        ),
        (10_000, Some(coin))
    );
    assert_eq!(
        (
            open(&receipt.gnr_output).value,
            open(&receipt.gnr_output).coin()
        ),
        (50_000_000, None)
    );
    assert!(
        mined.asset.as_ref().unwrap().coin.is_none(),
        "the swap hides the coin"
    );
    mine(&src, &ia);
    holder.sync(&src, |_, _| {}).unwrap();
    issuer.sync(&src, |_, _| {}).unwrap();
    assert_eq!(holder.coin_balance(coin), 55_000);
    assert_eq!(issuer.coin_balance(coin), 40_000);
    assert_eq!(holder.balance().total, gnr_holder + 50_000_000);
    assert!(
        holder
            .history()
            .iter()
            .any(|h| h.txid.starts_with("swap:") && h.height.is_some())
    );
}

/// A node that gets a header past the tip proof (a forged tip whose difficulty the rule
/// does not set) is caught when the wallet checks every block as a full node does.
struct Forger<'a>(Local<'a>);
impl Forger<'_> {
    fn forge(&self, mut h: BlockHeader) -> BlockHeader {
        if h.height == self.0.chain.tip().height() {
            h.difficulty += 1;
        }
        h
    }
}
impl ChainSource for Forger<'_> {
    fn tip_height(&self) -> Result<u64> {
        self.0.tip_height()
    }
    fn header(&self, h: u64) -> Result<BlockHeader> {
        Ok(self.forge(ChainSource::header(&self.0, h)?))
    }
    fn compact_blocks(&self, f: u64, c: u32) -> Result<Vec<CompactBlock>> {
        let mut v = self.0.compact_blocks(f, c)?;
        for b in &mut v {
            b.header = self.forge(b.header.clone());
        }
        Ok(v)
    }
    fn frontier(&self, h: u64) -> Result<Frontier> {
        self.0.frontier(h)
    }
    fn witness(&self, p: u64) -> Result<(Vec<Digest>, Digest)> {
        self.0.witness(p)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        self.0.submit(tx)
    }
    fn verified_tip(
        &self,
        _: &krypton_core::ChainParams,
        _: &krypton_pow::Verifier,
        _: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        Ok(Some(self.forge(self.0.chain.tip().header)))
    }
    fn header_in(&self, _: &BlockHeader, _: &BlockHeader) -> Result<bool> {
        Ok(true)
    }
}

#[test]
fn sync_checks_every_header_as_a_node_does() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut w = Wallet::create(
        &dir.path().join("w.wallet"),
        "password-f",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap();
    for _ in 0..12 {
        mine(&src, &w.address());
    }
    let forger = Forger(Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    });
    let e = w.sync(&forger, |_, _| {}).unwrap_err().to_string();
    assert!(e.contains("difficulty the rule sets"), "{e}");
    assert!(
        w.synced_height().unwrap() < chain.tip().height(),
        "the forged block is not applied"
    );
    assert!(
        w.state.best_work.is_none(),
        "nothing remembered from a tip that failed"
    );
    w.sync(&src, |_, _| {}).unwrap();
    assert_eq!(w.synced_height(), Some(chain.tip().height()));
}

mod resend;
mod undo;
