//! A source that submits later (the browser extension's): what every node refused is undone
//! for that transaction only.

use super::*;
use crate::vaults::{Funding, SPEND_FEE, VaultKind, VaultSpec};

/// Takes every transaction as the extension's source does (sent to the nodes afterwards).
struct Later<'a> {
    inner: &'a Local<'a>,
    out: RefCell<Vec<Transaction>>,
}

impl ChainSource for Later<'_> {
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
        self.out.borrow_mut().push(tx.clone());
        Ok(tx.txid())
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
}

#[test]
fn a_refused_send_is_undone_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let mut a = new_wallet(dir.path(), "a.wallet", &keys::new_mnemonic());
    let b = new_wallet(dir.path(), "b.wallet", &keys::new_mnemonic()).address();
    let miner = new_wallet(dir.path(), "m.wallet", &keys::new_mnemonic()).address();
    for _ in 0..10 {
        mine(&src, &a.address());
    }
    mine_until(&src, &miner, 12);
    a.sync(&src, |_, _| {}).unwrap();
    a.set_app_data("contacts", serde_json::json!([{"name": "kept"}]))
        .unwrap();
    let before = a.balance();
    let history = a.history().len();
    let amt = before.spendable / 8;
    assert!(amt > 2 * vaults::MIN_VALUE, "{before:?}");

    let later = Later {
        inner: &src,
        out: RefCell::new(vec![]),
    };
    // A payment to someone else, and one to itself (two history entries).
    a.send(&later, &b, amt, DEFAULT_FEE, "refused").unwrap();
    let me = a.address();
    a.send(&later, &me, amt / 2, DEFAULT_FEE, "to me").unwrap();
    let out = later.out.take();
    assert_eq!(out.len(), 2);
    assert!(a.balance().pending > 0);
    assert_eq!(a.history().len(), history + 3);
    // Something else changed meanwhile stays as it is.
    a.set_app_data("board", serde_json::json!({"offers": []}))
        .unwrap();
    for tx in &out {
        a.undo_refused(tx).unwrap();
    }
    let after = a.balance();
    assert_eq!(
        (after.spendable, after.total, after.pending, after.sending),
        (before.spendable, before.total, 0, 0)
    );
    assert_eq!(a.history().len(), history);
    assert!(a.state.unconfirmed.is_empty());
    assert!(a.app_data("contacts").is_some() && a.app_data("board").is_some());
    // Saved: the file opens as undone.
    let (path, pw) = (dir.path().join("a.wallet"), "password-x");
    let re = Wallet::open(&path, pw).unwrap();
    assert_eq!(re.balance().pending, 0);
    // The notes pay again, for real this time.
    a.send(&src, &b, amt, DEFAULT_FEE, "real").unwrap();
    mine(&src, &miner);
    a.sync(&src, |_, _| {}).unwrap();
    assert_eq!(a.balance().pending, 0);
    assert!(
        a.history()
            .iter()
            .any(|h| h.memo == "real" && h.height.is_some())
    );

    // A vault that never got locked is gone again, its notes free.
    let before = a.balance();
    let tip = a.synced_height().unwrap();
    let spec = VaultSpec {
        kind: VaultKind::Time,
        early: false,
        value: amt,
        refund_height: tip + 20,
        fee: DEFAULT_FEE,
        spend_fee: SPEND_FEE,
        recipient: None,
        label: String::new(),
        period: None,
        keep_private: false,
    };
    a.create_vault(&later, &spec, None, None, Funding::Notes)
        .unwrap();
    assert_eq!(a.vaults().list.len(), 1);
    for tx in later.out.take() {
        a.undo_refused(&tx).unwrap();
    }
    assert!(a.vaults().list.is_empty());
    assert_eq!(a.balance().spendable, before.spendable);
}
