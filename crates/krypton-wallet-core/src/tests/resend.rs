//! Sends the nodes lose: kept signed, sent again until their expiry, freed after it.

use super::*;
use std::cell::Cell;

/// A node in front of `inner` that may refuse every transaction, may lose its answer to a
/// submission, and may show another pool (`pool: Some(None)` shows none at all).
struct Node<'a> {
    inner: &'a Local<'a>,
    refuse: bool,
    lost: Option<Lost>,
    pool: Option<Option<Vec<Hash32>>>,
    tries: Cell<u32>,
    privacy: u8,
}

/// How the answer to a submission goes missing.
#[derive(Clone, Copy, Debug)]
enum Lost {
    /// The node took and relayed it, then the connection timed out.
    AfterRelay,
    /// The node took it and answered 200 with a body that cannot be read.
    Unreadable,
    /// The connection broke before the node got it.
    BeforeNode,
}

impl<'a> Node<'a> {
    fn new(inner: &'a Local<'a>) -> Self {
        Self {
            inner,
            refuse: false,
            lost: None,
            pool: None,
            tries: Cell::new(0),
            privacy: 0,
        }
    }
}

impl ChainSource for Node<'_> {
    fn tip_height(&self) -> Result<u64> {
        self.inner.tip_height()
    }
    fn header(&self, height: u64) -> Result<BlockHeader> {
        ChainSource::header(self.inner, height)
    }
    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        self.inner.compact_blocks(from, count)
    }
    fn frontier(&self, height: u64) -> Result<Frontier> {
        self.inner.frontier(height)
    }
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        self.inner.witness(pos)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        self.tries.set(self.tries.get() + 1);
        if self.refuse {
            return Err(krypton_light::Refused("the node refuses transactions".into()).into());
        }
        match self.lost {
            None => self.inner.submit(tx),
            Some(Lost::AfterRelay) => {
                self.inner.submit(tx)?;
                anyhow::bail!("operation timed out")
            }
            Some(Lost::Unreadable) => {
                self.inner.submit(tx)?;
                anyhow::bail!("the node's answer to the transaction cannot be read")
            }
            Some(Lost::BeforeNode) => anyhow::bail!("connection reset"),
        }
    }
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        self.inner.verified_tip(params, pow, known)
    }
    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        self.inner.header_in(h, tip)
    }
    fn tip_work(&self, tip: &BlockHeader) -> Result<Option<u128>> {
        self.inner.tip_work(tip)
    }
    fn mempool_ids(&self) -> Result<Option<Vec<Hash32>>> {
        match &self.pool {
            Some(p) => Ok(p.clone()),
            None => self.inner.mempool_ids(),
        }
    }
    fn privacy(&self) -> u8 {
        self.privacy
    }
}

/// A send made through Tor is never sent again on its own from a less private place (that
/// would tie this computer's address to it); once the wallet is as private again, it is.
#[test]
fn a_private_send_is_not_sent_again_less_privately() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let tor = Node {
        privacy: 2,
        ..Node::new(&src)
    };
    let txid = a.send(&tor, &b, 1_000, DEFAULT_FEE, "private").unwrap();
    assert_eq!(a.state.unconfirmed[0].privacy, 2);
    drop(a);
    src.pool.borrow_mut().clear();
    let mut a = Wallet::open(&path, "password-x").unwrap();
    assert_eq!(a.state.unconfirmed[0].privacy, 2, "kept in the file");
    for privacy in [0, 1] {
        let less = Node {
            privacy,
            ..Node::new(&src)
        };
        let r = a.sync(&less, |_, _| {}).unwrap();
        assert_eq!((r.resent, less.tries.get()), (0, 0), "privacy {privacy}");
        assert!(!in_pool(&src, &txid));
        assert!(a.state.unconfirmed[0].error.is_some());
    }
    assert_eq!(a.sync(&tor, |_, _| {}).unwrap().resent, 1);
    assert!(in_pool(&src, &txid));
    assert_eq!(tor.tries.get(), 2, "the send, then once more");

    // A send made straight out writes nothing new into the file.
    let open = a.send(&src, &b, 2_000, DEFAULT_FEE, "plain").unwrap();
    let u = a
        .state
        .unconfirmed
        .iter()
        .find(|u| u.txid == hex::encode(open))
        .unwrap();
    assert_eq!(u.privacy, 0);
    assert!(serde_json::to_value(u).unwrap().get("privacy").is_none());
}

fn pending_of(w: &Wallet, txid: &str) -> Vec<OwnedNote> {
    w.notes()
        .iter()
        .filter(|n| n.pending_spend.as_deref() == Some(txid))
        .cloned()
        .collect()
}

fn in_pool(src: &Local, txid: &Hash32) -> bool {
    src.pool.borrow().iter().any(|t| t.txid() == *txid)
}

/// The wallet is closed right after it sent (and the node forgets the transaction): when
/// it is opened again the first sync sends the very same transaction again, and it is
/// mined. A send the node loses while the wallet stays open is sent again a few blocks
/// later, at most once every `RESEND_EVERY` blocks.
#[test]
fn a_send_lost_as_the_wallet_closed_is_sent_again_and_mined() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let txid = a
        .send(&src, &b.address(), 1_000, DEFAULT_FEE, "first")
        .unwrap();
    let id = hex::encode(txid);
    assert_eq!(a.state.unconfirmed.len(), 1);
    let size = a.state.unconfirmed[0].tx.len();
    assert!(
        size > 1_000 && size <= krypton_core::params::MAX_TX_BYTES,
        "{size}"
    );
    let expiry = a.state.unconfirmed[0].expiry;
    assert!(
        pending_of(&a, &id)
            .iter()
            .all(|n| n.pending_expiry == Some(expiry))
    );
    // The process dies; the node restarts with an empty pool.
    drop(a);
    src.pool.borrow_mut().clear();
    let mut a = Wallet::open(&path, "password-x").unwrap();
    assert!(a.balance().pending > 0);
    assert_eq!(a.balance().resent, 0);
    let r = a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(r.resent, 1);
    assert!(
        in_pool(&src, &txid),
        "the same transaction is in the pool again"
    );
    assert_eq!(a.state.unconfirmed[0].resent, 1);
    assert!(a.balance().resent > 0);
    // Not sent again while the pool has it.
    let r = a.sync(&src, |_, _| {}).unwrap();
    assert_eq!((r.resent, src.pool.borrow().len()), (0, 1));
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert!(
        a.history()
            .iter()
            .any(|h| h.txid == id && h.height.is_some())
    );
    assert_eq!(a.balance().pending, 0);
    assert!(a.state.unconfirmed.is_empty(), "dropped once mined");
    assert_eq!(b.balance().total, 1_000);

    // Lost while the wallet stays open: looked for again RESEND_EVERY blocks after it was
    // sent, then at most once every RESEND_EVERY blocks.
    let txid = a
        .send(&src, &b.address(), 2_000, DEFAULT_FEE, "second")
        .unwrap();
    let sent = a.synced_height().unwrap();
    src.pool.borrow_mut().clear();
    mine(&src, &miner);
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().resent, 0);
    mine_until(&src, &miner, sent + RESEND_EVERY);
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().resent, 1);
    assert!(in_pool(&src, &txid));
    // Lost once more at once: not before RESEND_EVERY more blocks.
    src.pool.borrow_mut().clear();
    mine(&src, &miner);
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().resent, 0);
    mine_until(&src, &miner, sent + 2 * RESEND_EVERY);
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().resent, 1);
    assert_eq!(a.state.unconfirmed[0].resent, 2);
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, 3_000, "each payment arrived once");
    assert_eq!(a.balance().pending, 0);
    assert!(a.state.unconfirmed.is_empty());
}

/// The node lost the transaction and refuses it when it is sent again: its notes stay
/// reserved up to its expiry (the chain could still include it), are freed after it, and
/// can be spent again. The old transaction can never be mined after that, so the coins
/// are paid once.
#[test]
fn a_lost_send_that_cannot_be_sent_again_is_freed_after_its_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let before = a.balance();
    let txid = a
        .send(&src, &b.address(), 5_000, DEFAULT_FEE, "lost")
        .unwrap();
    let id = hex::encode(txid);
    let lost = src.pool.borrow_mut().pop().unwrap();
    assert_eq!(lost.txid(), txid);
    let expiry = lost.expiry_height;
    let reserved = pending_of(&a, &id);
    assert!(!reserved.is_empty());

    let node = Node {
        refuse: true,
        ..Node::new(&src)
    };
    let start = chain.tip().height();
    while chain.tip().height() < expiry {
        mine(&src, &miner);
        let r = a.sync(&node, |_, _| {}).unwrap();
        assert_eq!((r.resent, r.released), (0, 0));
        assert_eq!(
            pending_of(&a, &id).len(),
            reserved.len(),
            "never freed while the chain may still include it (block {})",
            chain.tip().height()
        );
    }
    let blocks = chain.tip().height() - start;
    let tries = node.tries.get() as u64;
    assert!(
        tries >= 1 && tries <= blocks / RESEND_EVERY + 1,
        "{tries} tries in {blocks} blocks"
    );
    assert!(
        a.state.unconfirmed[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("refuses")),
        "the failure is written down"
    );
    // One block past the expiry: freed.
    mine(&src, &miner);
    let r = a.sync(&node, |_, _| {}).unwrap();
    assert_eq!(r.released, reserved.len());
    let freed_at = a.synced_height().unwrap();
    assert!(pending_of(&a, &id).is_empty());
    assert!(a.state.unconfirmed.is_empty(), "the kept bytes are dropped");
    let bal = a.balance();
    assert_eq!((bal.pending, bal.sending), (0, 0));
    assert_eq!(bal.released_at, Some(freed_at));
    assert_eq!(bal.released, reserved.iter().map(|n| n.value).sum::<u64>());
    assert_eq!(bal.total, before.total);
    assert_eq!(a.returned_sends()[0].txid, id);
    // The old transaction is dead for good.
    assert!(chain.check_mempool_tx(&lost).is_err());
    assert!(src.submit(&lost).is_err());
    // The freed notes pay again, once.
    a.send(&src, &b.address(), 5_000, DEFAULT_FEE, "second try")
        .unwrap();
    assert_eq!(
        a.balance().released_at,
        None,
        "a new send clears the notice"
    );
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, 5_000);
    assert_eq!(a.balance().pending, 0);
    assert_eq!(a.balance().total, before.total - 5_000 - DEFAULT_FEE);
}

/// A reservation without its history entry (and so without anything to send again) is
/// freed after its expiry. One written before 1.0.69 has no expiry at all: it is given
/// `ORPHAN_EXPIRY` above the highest block known and freed only once the pool shows the
/// transaction is not there either.
#[test]
fn an_orphan_reservation_is_freed_after_its_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let total = a.balance().total;

    // With its expiry, without history or kept transaction.
    let txid = a.send(&src, &b, 1_000, DEFAULT_FEE, "orphan").unwrap();
    let id = hex::encode(txid);
    let lost = src.pool.borrow_mut().pop().unwrap();
    a.state.history.retain(|h| h.txid != id);
    a.state.unconfirmed.clear();
    let n = pending_of(&a, &id).len();
    assert!(n > 0);
    mine_until(&src, &miner, lost.expiry_height);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(pending_of(&a, &id).len(), n, "kept up to its expiry");
    mine(&src, &miner);
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().released, n);
    assert_eq!(a.balance().total, total);

    // Written by an older wallet: no expiry anywhere.
    let ghost = hex::encode([0x5a; 32]);
    let cm = a
        .notes()
        .iter()
        .find(|n| n.spent_height.is_none() && n.position.is_some() && n.value > 0)
        .unwrap()
        .cm;
    for n in a.state.notes.iter_mut().filter(|n| n.cm == cm) {
        n.pending_spend = Some(ghost.clone());
        n.pending_expiry = None;
    }
    a.save().unwrap();
    drop(a);
    let mut a = Wallet::open(&path, "password-x").unwrap();
    let known = a
        .synced_height()
        .unwrap()
        .max(a.state.best_height.unwrap_or(0));
    let guess = known + ORPHAN_EXPIRY;
    assert_eq!(pending_of(&a, &ghost)[0].pending_expiry, Some(guess));
    mine_until(&src, &miner, guess);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(pending_of(&a, &ghost).len(), 1, "kept up to the bound");
    mine(&src, &miner);
    // Past the bound, but the pool cannot be seen, or still shows it: kept.
    let blind = Node {
        pool: Some(None),
        ..Node::new(&src)
    };
    assert_eq!(a.sync(&blind, |_, _| {}).unwrap().released, 0);
    let mut shown = Node::new(&src);
    shown.pool = Some(Some(vec![[0x5a; 32]]));
    assert_eq!(a.sync(&shown, |_, _| {}).unwrap().released, 0);
    assert_eq!(pending_of(&a, &ghost).len(), 1);
    // Not in the pool: freed.
    assert_eq!(a.sync(&src, |_, _| {}).unwrap().released, 1);
    assert!(pending_of(&a, &ghost).is_empty());
    assert_eq!(a.balance().pending, 0);
    assert_eq!(a.balance().total, total);
    a.send(&src, &b, 1_000, DEFAULT_FEE, "after").unwrap();
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.balance().pending, 0);
}

/// A wallet file written before 1.0.69 (no kept transactions, no per-note expiry) opens,
/// takes the expiry of its pending sends from their history, and frees them after it; a
/// file with fields this version does not know opens as well.
#[test]
fn wallet_files_without_the_new_fields_still_open() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let txid = a.send(&src, &b, 1_000, DEFAULT_FEE, "old file").unwrap();
    let id = hex::encode(txid);
    let lost = src.pool.borrow_mut().pop().unwrap();

    let mut v = serde_json::to_value(&a.state).unwrap();
    assert!(v.get("unconfirmed").is_some());
    let o = v.as_object_mut().unwrap();
    o.remove("unconfirmed");
    o.remove("released");
    for n in o["notes"].as_array_mut().unwrap() {
        n.as_object_mut().unwrap().remove("pending_expiry");
    }
    let old = serde_json::to_vec(&v).unwrap();
    assert!(!String::from_utf8_lossy(&old).contains("pending_expiry"));
    a.file_key.save(&path, &old).unwrap();
    drop(a);

    let mut a = Wallet::open(&path, "password-x").unwrap();
    assert!(a.state.unconfirmed.is_empty());
    let mine_ = pending_of(&a, &id);
    assert!(!mine_.is_empty());
    assert!(
        mine_
            .iter()
            .all(|n| n.pending_expiry == Some(lost.expiry_height)),
        "the expiry comes from the history"
    );
    assert!(a.balance().pending > 0);
    while chain.tip().height() < lost.expiry_height + 2 {
        mine(&src, &miner);
    }
    a.sync(&src, |_, _| {}).unwrap();
    assert!(pending_of(&a, &id).is_empty());
    assert_eq!(a.balance().pending, 0);

    // Fields of a later version are ignored, as 1.0.68 ignores the ones added here.
    let mut v = serde_json::to_value(&a.state).unwrap();
    v["from_the_future"] = serde_json::json!({"x": 1});
    v["notes"][0]["from_the_future"] = serde_json::json!(true);
    v["history"][0]["from_the_future"] = serde_json::json!(true);
    let s: State = serde_json::from_value(v).unwrap();
    assert_eq!(s.notes.len(), a.state.notes.len());
}

/// Every node refused the transaction: nothing of the send is left, in memory or on disk.
#[test]
fn a_send_every_node_refuses_is_undone() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let path = dir.path().join("a.wallet");
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let (before, entries) = (a.balance(), a.history().len());
    let node = Node {
        refuse: true,
        ..Node::new(&src)
    };
    let e = a
        .send(&node, &b, 1_000, DEFAULT_FEE, "refused")
        .unwrap_err();
    assert!(krypton_light::refused(&e), "{e}");
    let undone = |w: &Wallet| {
        assert!(w.notes().iter().all(|n| n.pending_spend.is_none()));
        assert!(w.notes().iter().all(|n| n.pending_expiry.is_none()));
        assert_eq!(w.history().len(), entries);
        assert!(w.state.unconfirmed.is_empty());
        assert_eq!(w.balance().spendable, before.spendable);
        assert_eq!(w.balance().pending, 0);
    };
    undone(&a);
    undone(&Wallet::open(&path, "password-x").unwrap());
    assert!(src.pool.borrow().is_empty());
}

/// The answer to a submission is lost: after the node relayed it (a timeout), in an
/// unreadable answer, or before the node got it (a reset). The send stays as sent, the
/// wallet says it is not confirmed yet, its notes cannot pay a second time, and the next
/// sync finds it in the pool or sends it again: each payment arrives exactly once.
#[test]
fn a_send_whose_answer_is_lost_stays_sent_and_pays_once() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let mut paid = 0;
    for (i, lost) in [Lost::AfterRelay, Lost::Unreadable, Lost::BeforeNode]
        .into_iter()
        .enumerate()
    {
        let amount = 1_000 * (i as u64 + 1);
        let node = Node {
            lost: Some(lost),
            ..Node::new(&src)
        };
        let txid = a
            .send(&node, &b.address(), amount, DEFAULT_FEE, "lost answer")
            .unwrap();
        let id = hex::encode(txid);
        assert!(a.unacknowledged(&txid).is_some(), "{lost:?}");
        assert!(!pending_of(&a, &id).is_empty(), "{lost:?}");
        assert!(
            a.history()
                .iter()
                .any(|h| h.txid == id && h.height.is_none())
        );
        assert_eq!(a.balance().sending, amount + DEFAULT_FEE);
        let relayed = !matches!(lost, Lost::BeforeNode);
        assert_eq!(in_pool(&src, &txid), relayed, "{lost:?}");
        let r = a.sync(&src, |_, _| {}).unwrap();
        assert_eq!(r.resent, usize::from(!relayed), "{lost:?}");
        assert_eq!(
            src.pool.borrow().len(),
            1,
            "{lost:?}: one transaction, never two"
        );
        assert!(in_pool(&src, &txid));
        assert!(a.unacknowledged(&txid).is_none(), "{lost:?}");
        mine(&src, &miner);
        a.sync(&src, |_, _| {}).unwrap();
        b.sync(&src, |_, _| {}).unwrap();
        paid += amount;
        assert_eq!(b.balance().total, paid, "{lost:?}: paid once");
        assert_eq!(a.balance().pending, 0, "{lost:?}");
    }
}

/// The connection broke before any node got the transaction, and stays broken for every
/// try to send it again: the send waits up to its expiry, its notes are freed after it,
/// the old transaction can never be mined, and the payment made again arrives once.
#[test]
fn a_send_no_node_got_is_released_after_its_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    let before = a.balance();
    let down = Node {
        lost: Some(Lost::BeforeNode),
        ..Node::new(&src)
    };
    let txid = a
        .send(&down, &b.address(), 5_000, DEFAULT_FEE, "never arrived")
        .unwrap();
    let id = hex::encode(txid);
    let old = Transaction::from_bytes(&a.state.unconfirmed[0].tx).unwrap();
    assert_eq!(old.txid(), txid);
    assert!(src.pool.borrow().is_empty());
    let n = pending_of(&a, &id).len();
    while chain.tip().height() < old.expiry_height {
        mine(&src, &miner);
        let r = a.sync(&down, |_, _| {}).unwrap();
        assert_eq!((r.resent, r.released), (0, 0));
        assert_eq!(pending_of(&a, &id).len(), n, "kept up to its expiry");
    }
    assert!(down.tries.get() > 1, "it was tried again");
    mine(&src, &miner);
    assert_eq!(a.sync(&down, |_, _| {}).unwrap().released, n);
    assert_eq!(a.balance().pending, 0);
    assert_eq!(a.balance().total, before.total);
    assert!(src.submit(&old).is_err(), "expired: no block can take it");
    a.send(&src, &b.address(), 5_000, DEFAULT_FEE, "again")
        .unwrap();
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    b.sync(&src, |_, _| {}).unwrap();
    assert_eq!(b.balance().total, 5_000);
    assert_eq!(a.balance().total, before.total - 5_000 - DEFAULT_FEE);
}

#[test]
fn devnet_light_local_disconnect_same_wallet_and_one_payment() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("remote"), Network::Devnet).unwrap();
    let other = Chain::open(&dir.path().join("local"), Network::Devnet).unwrap();
    let remote = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let local = Local {
        chain: &other,
        pool: RefCell::new(vec![]),
    };
    let mut alice = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let mut bob = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic());
    let initial = alice.address().encode();
    mine_until(&remote, &alice.address(), 12);
    alice.sync(&remote, |_, _| {}).unwrap();
    let (height, hash) = alice.verified_anchor().unwrap();
    assert!(other.tip().height() < height);
    for h in 1..=height {
        let block = chain.block_at(h).unwrap().unwrap();
        other.process_block(&block, u64::MAX / 4).unwrap();
    }
    assert_eq!(other.tip().hash, hash);
    alice.sync(&local, |_, _| {}).unwrap();
    let disconnect = Node {
        lost: Some(Lost::AfterRelay),
        ..Node::new(&local)
    };
    let id = alice
        .send(&disconnect, &bob.address(), 10_000, DEFAULT_FEE, "handoff")
        .unwrap();
    assert!(alice.unacknowledged(&id).is_some());
    // The reply was lost. Light mode only rebroadcasts the same signed bytes.
    alice.sync(&remote, |_, _| {}).unwrap();
    assert_eq!(local.pool.borrow().len(), 1);
    assert_eq!(remote.pool.borrow().len(), 1);
    assert!(in_pool(&remote, &id) && in_pool(&local, &id));
    mine(&remote, &alice.address());
    alice.sync(&remote, |_, _| {}).unwrap();
    bob.sync(&remote, |_, _| {}).unwrap();
    assert_eq!(bob.balance().total, 10_000);
    let block = chain.block_at(height + 1).unwrap().unwrap();
    other.process_block(&block, u64::MAX / 4).unwrap();
    local.pool.borrow_mut().clear();
    alice.sync(&local, |_, _| {}).unwrap();
    assert_eq!(alice.address().encode(), initial);
    assert_eq!(alice.verified_anchor().unwrap().1, other.tip().hash);
    assert_eq!(
        alice
            .history()
            .iter()
            .filter(|h| h.txid == hex::encode(id))
            .count(),
        1
    );
}
