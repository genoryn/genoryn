use super::*;
use crate::keys;
use krypton_core::tree::Frontier;
use krypton_core::types::BlockHeader;
use krypton_light::CompactBlock;
use krypton_store::Chain;
use std::cell::RefCell;
use std::path::Path;

mod attacks;
mod attacks3;
mod attacks4;

/// A local chain, trusted as a wallet trusts its own full node.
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
    fn verified_tip(
        &self,
        _: &krypton_core::ChainParams,
        _: &krypton_pow::Verifier,
        _: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        Ok(None)
    }
    fn header_in(&self, h: &BlockHeader, _: &BlockHeader) -> Result<bool> {
        Ok(self
            .chain
            .header_at(h.height)?
            .is_some_and(|x| x.hash() == h.hash()))
    }
}

fn mine(src: &Local, to: &Address) {
    let c = src.chain;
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
}

fn mine_until(src: &Local, to: &Address, height: u64) {
    while src.chain.tip().height() < height {
        mine(src, to);
    }
}

fn wallet(dir: &Path, name: &str, phrase: &str) -> Wallet {
    Wallet::create(
        &dir.join(name),
        "password-x",
        phrase,
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )
    .unwrap()
}

/// The total less mining payouts that arrived after `h` (their timing is the chain's).
fn without_payouts(w: &Wallet, h: u64) -> u64 {
    w.balance().total
        - w.notes()
            .iter()
            .filter(|n| n.coinbase && n.height > h)
            .map(|n| n.value)
            .sum::<u64>()
}

fn sync(ws: &mut [&mut Wallet], src: &Local) {
    for w in ws.iter_mut() {
        w.sync(src, |_, _| {}).unwrap();
    }
}

const WORD: &str = "orbit coral lamp river stone violin";

fn spec(kind: VaultKind, value: u64, refund_height: u64) -> VaultSpec {
    VaultSpec {
        kind,
        early: false,
        value,
        refund_height,
        fee: DEFAULT_FEE,
        spend_fee: SPEND_FEE,
        recipient: None,
        label: String::new(),
        period: None,
        keep_private: false,
    }
}

/// A time vault cannot move before its date, by its owner or by the chain, and opens at
/// it; a word vault opens early only with its word, into the vault wallet; a wallet
/// restored from the 24 words finds both, and with the word, the vault wallet.
#[test]
fn time_vault_and_vault_word() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let phrase = keys::new_mnemonic();
    let mut a = wallet(dir.path(), "a", &phrase);
    let addr = a.address();
    let other = wallet(dir.path(), "o", &keys::new_mnemonic()).address();
    for _ in 0..24 {
        mine(&src, &addr);
    }
    // Payouts still owed to A arrive first.
    for _ in 0..10 {
        mine(&src, &other);
    }
    sync(&mut [&mut a], &src);
    let tip = chain.tip().height();
    let bal = |w: &Wallet| without_payouts(w, tip);
    let start = bal(&a);

    let mut s = spec(VaultKind::Time, 30_000_000, tip + 20);
    s.label = "rent".into();
    let (_, tv) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert_eq!(bal(&a), start - 30_000_000 - DEFAULT_FEE);
    let v = a.vault(&tv).unwrap().clone();
    let pos = v.position.expect("mined");
    assert_eq!(v.terms.commitment(v.value), v.cm);
    // The wallet refuses to open it early, and so does the chain.
    assert!(a.vault_cancel(&src, &tv, None).is_err());
    assert!(a.vault_refund(&src, &tv).is_err());
    let (path, root) = src.witness(pos).unwrap();
    let help = a.vault_help(&v, VaultPath::Refund).unwrap();
    let early = build_lock_spend(
        &v.terms,
        v.value,
        pos,
        path,
        root,
        LockMode::Refund,
        &help,
        v.terms.refund_height - 1,
        "early",
    )
    .unwrap();
    assert!(chain.check_mempool_tx(&early).is_err(), "an early refund");
    // An ordinary spend cannot even name the lock note: its owner hash differs.
    let plain = InputWitness {
        sk: v.terms.keys().sk,
        value: v.value,
        rcm: v.terms.rcm(),
        pos,
        path: vec![],
        dummy: false,
        lock: false,
    };
    assert_ne!(digest_to_bytes(&plain.commitment()), v.cm);

    // A word vault that opens early with its word only.
    let wk = a.vault_word(WORD, Argon2Params::TEST).unwrap();
    let bad = a
        .vault_word("orbit coral lamp river stone violent", Argon2Params::TEST)
        .unwrap();
    assert_eq!(
        a.vault_word(
            "  Orbit CORAL lamp   river stone violin ",
            Argon2Params::TEST
        )
        .unwrap()
        .owner(),
        wk.owner(),
        "spaces and capitals do not change the word"
    );
    let mut s = spec(VaultKind::Time, 20_000_000, tip + 400);
    s.early = true;
    assert!(
        a.create_vault(&src, &s, None, None, Funding::Notes)
            .is_err()
    );
    let (_, wv) = a
        .create_vault(&src, &s, Some(&wk), None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert!(a.vault_cancel(&src, &wv, None).is_err(), "no word");
    assert!(a.vault_cancel(&src, &wv, Some(&bad)).is_err(), "wrong word");
    let before = bal(&a);
    a.vault_cancel(&src, &wv, Some(&wk)).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert_eq!(a.vault(&wv).unwrap().path, Some(VaultPath::Claim));
    // In the vault wallet, not in the wallet: the 24 words alone cannot spend it.
    assert_eq!(bal(&a), before);
    assert_eq!(a.vaults().coins.len(), 1);
    assert_eq!(a.vaults().coins[0].value, 20_000_000 - SPEND_FEE);
    assert!(a.vault_sweep(&src, &bad, &addr, DEFAULT_FEE).is_err());
    a.vault_sweep(&src, &wk, &addr, DEFAULT_FEE).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert_eq!(bal(&a), before + 20_000_000 - SPEND_FEE - DEFAULT_FEE);
    assert!(a.vaults().coins[0].spent_height.is_some());

    // The time vault opens at its date.
    mine_until(&src, &other, v.terms.refund_height - 1);
    sync(&mut [&mut a], &src);
    let b0 = bal(&a);
    a.vault_refund(&src, &tv).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert_eq!(bal(&a), b0 + 30_000_000 - SPEND_FEE);
    let done = a.vault(&tv).unwrap();
    assert!(done.spent_height.is_some() && done.path == Some(VaultPath::Refund));

    // From the 24 words alone, both vaults are found again; with the word, the vault
    // wallet's note, which a node confirms spent.
    let mut r = wallet(dir.path(), "r", &phrase);
    sync(&mut [&mut r], &src);
    for id in [&tv, &wv] {
        let x = r.vault(id).expect("vault found from the phrase");
        let y = a.vault(id).unwrap();
        assert_eq!(
            (&x.terms, x.value, x.fee, x.kind),
            (&y.terms, y.value, y.fee, y.kind)
        );
        assert!(x.spent_height.is_some());
    }
    assert!(r.vault(&wv).unwrap().word && r.vault(&wv).unwrap().early);
    assert_eq!(r.balance().total, a.balance().total);
    assert_eq!(r.vaults().coins.len(), 1);
    assert_eq!(r.vault_learn_word(&bad), 0);
    assert_eq!(r.vault_learn_word(&wk), 1);
    let check = r.vault_coins_to_check(&wk.owner());
    assert_eq!(check.len(), 1);
    assert!(chain.nullifier_height(&check[0].1).unwrap().is_some());
}

/// A transfer is cancelled, or delivered by the recipient's own wallet at its date; an
/// inheritance is renewed and then sent to the heir by a third wallet holding its code;
/// the owner's wallet restored from its 24 words finds every one of them.
#[test]
fn transfers_inheritance_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let phrase = keys::new_mnemonic();
    let mut a = wallet(dir.path(), "a", &phrase);
    let mut b = wallet(dir.path(), "b", &keys::new_mnemonic());
    let mut c = wallet(dir.path(), "c", &keys::new_mnemonic());
    let mut d = wallet(dir.path(), "d", &keys::new_mnemonic());
    let addr = a.address();
    let other = wallet(dir.path(), "o", &keys::new_mnemonic()).address();
    for _ in 0..24 {
        mine(&src, &addr);
    }
    for _ in 0..10 {
        mine(&src, &other);
    }
    sync(&mut [&mut a, &mut b, &mut c, &mut d], &src);
    let tip = chain.tip().height();
    let h0 = tip;
    let value = 10_000_000;

    // A transfer to B, cancelled.
    let mut s = spec(VaultKind::Transfer, value, tip + 40);
    s.recipient = Some(b.address());
    let mut self_paid = s.clone();
    self_paid.recipient = Some(addr.clone());
    assert!(
        a.create_vault(&src, &self_paid, None, None, Funding::Notes)
            .is_err()
    );
    let (_, t1) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut b], &src);
    let seen = b.vault(&t1).expect("the recipient sees the transfer");
    assert_eq!(seen.role, VaultRole::Recipient);
    assert_eq!(seen.terms, a.vault(&t1).unwrap().terms);
    assert!(b.vault_cancel(&src, &t1, None).is_err());
    let a0 = without_payouts(&a, h0);
    a.vault_cancel(&src, &t1, None).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut b], &src);
    assert_eq!(without_payouts(&a, h0), a0 + value - SPEND_FEE);
    assert_eq!(b.vault(&t1).unwrap().path, Some(VaultPath::Claim));
    assert!(b.vault(&t1).unwrap().spent_height.is_some());

    // A transfer to B, which B's wallet sends itself at the date.
    let tip = chain.tip().height();
    let mut s = spec(VaultKind::Transfer, value, tip + 14);
    s.recipient = Some(b.address());
    s.keep_private = true;
    let (_, t2) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut b], &src);
    assert!(b.vault_refund(&src, &t2).is_err(), "not before the date");
    mine_until(&src, &other, tip + 13);
    sync(&mut [&mut b], &src);
    let b0 = b.balance().total;
    b.vault_refund(&src, &t2).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut b], &src);
    assert_eq!(b.balance().total, b0 + value - SPEND_FEE);
    assert_eq!(a.vault(&t2).unwrap().path, Some(VaultPath::Refund));

    // An inheritance for C, renewed once.
    let tip = chain.tip().height();
    let mut s = spec(VaultKind::Inheritance, value, tip + 16);
    s.recipient = Some(c.address());
    s.period = Some(16);
    let (_, i1) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut c], &src);
    assert_eq!(c.vault(&i1).unwrap().kind, VaultKind::Inheritance);
    a.vault_renew(&src, &i1, None, DEFAULT_FEE).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let back = a.vault(&i1).unwrap().terms.claim_outputs[0].0;
    assert!(
        a.holds().iter().any(|h| h.cm == back),
        "kept for the renewal"
    );
    let i2 = a
        .vault_renew_next(&src, &i1, None, DEFAULT_FEE)
        .unwrap()
        .expect("renewed");
    mine(&src, &other);
    sync(&mut [&mut a, &mut c], &src);
    let renewed = a.vault(&i2).unwrap().clone();
    assert_eq!(renewed.plan, a.vault(&i1).unwrap().plan);
    assert_eq!(renewed.value, value - SPEND_FEE - DEFAULT_FEE);
    assert!(c.vault(&i1).unwrap().spent_height.is_some());
    assert_eq!(
        c.vault(&i2).expect("the heir sees the renewal").value,
        renewed.value
    );

    // A third wallet with the code sends it to C at the date.
    let code = VaultCode::decode(&a.vault_code(&i2).unwrap().encode()).unwrap();
    sync(&mut [&mut d], &src);
    assert_eq!(d.vault_import(&src, &code, None).unwrap(), i2);
    assert_eq!(d.vault(&i2).unwrap().role, VaultRole::Helper);
    let mut forged = code.clone();
    forged.refund.address = d.address().encode();
    assert!(
        d.vault_import(&src, &forged, None).is_err(),
        "a code that pays someone else"
    );
    mine_until(&src, &other, renewed.terms.refund_height - 1);
    sync(&mut [&mut c, &mut d], &src);
    let c0 = c.balance().total;
    d.vault_refund(&src, &i2).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut c, &mut d], &src);
    assert_eq!(c.balance().total, c0 + renewed.value - SPEND_FEE);
    assert!(d.vault(&i2).unwrap().spent_height.is_some());
    assert_eq!(a.vault(&i2).unwrap().path, Some(VaultPath::Refund));

    // From the 24 words alone the owner's wallet finds all four, with their terms.
    let mut r = wallet(dir.path(), "r", &phrase);
    sync(&mut [&mut r], &src);
    for id in [&t1, &t2, &i1, &i2] {
        let x = r.vault(id).expect("vault found from the phrase");
        let y = a.vault(id).unwrap();
        assert_eq!(
            (&x.terms, x.value, x.kind, x.plan, x.refund_to),
            (&y.terms, y.value, y.kind, y.plan, y.refund_to)
        );
        assert_eq!((x.spent_height.is_some(), x.path), (true, y.path));
        assert!(x.recipient.is_none());
    }
    assert_eq!(r.vault(&i2).unwrap().period, Some(16));
    assert_eq!(r.vault(&i1).unwrap().next.as_deref(), Some(i2.as_str()));
    assert_eq!(r.balance().total, a.balance().total);
    assert!(r.vault_set_recipient(&i2, &b.address()).is_err());
    r.vault_set_recipient(&i2, &c.address()).unwrap();
    // Given once, after a restore; never replaced, not even by an address with the
    // recipient's owner tag and someone else's encryption key.
    assert!(r.vault_set_recipient(&i2, &c.address()).is_err());
    let swapped = Address {
        kem: d.address().kem,
        ..c.address()
    };
    assert!(a.vault_set_recipient(&i2, &swapped).is_err());
    assert_eq!(a.vault(&i2).unwrap().recipient, Some(c.address().encode()));
    // The opt-out of the nodes survives the restore.
    assert!(!r.vault(&t1).unwrap().keep_private);
    assert!(r.vault(&t2).unwrap().keep_private);
}

/// Someone with the 24 words (or the wallet file and its password) but not the vault word:
/// sees the word vaults, cannot cancel them, may send a refund that is due, and that pays
/// only the vault wallet, which only the word spends. The owner renews a word inheritance
/// through the vault wallet.
#[test]
fn the_24_words_alone_do_not_open_word_vaults() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let phrase = keys::new_mnemonic();
    let mut a = wallet(dir.path(), "a", &phrase);
    let mut c = wallet(dir.path(), "c", &keys::new_mnemonic());
    let addr = a.address();
    let other = wallet(dir.path(), "o", &keys::new_mnemonic()).address();
    for _ in 0..24 {
        mine(&src, &addr);
    }
    for _ in 0..10 {
        mine(&src, &other);
    }
    let mut thief = wallet(dir.path(), "t", &phrase);
    sync(&mut [&mut a, &mut c, &mut thief], &src);
    let tip = chain.tip().height();
    let wk = a.vault_word(WORD, Argon2Params::TEST).unwrap();
    let value = 20_000_000;
    let s = spec(VaultKind::Time, value, tip + 16);
    let (_, tv) = a
        .create_vault(&src, &s, Some(&wk), None, Funding::Notes)
        .unwrap();
    let mut s = spec(VaultKind::Inheritance, value, tip + 300);
    s.recipient = Some(c.address());
    s.period = Some(300);
    let (_, iv) = a
        .create_vault(&src, &s, Some(&wk), None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut c, &mut thief], &src);

    let guess = thief
        .vault_word("velvet harbor quiet engine", Argon2Params::TEST)
        .unwrap();
    for id in [&tv, &iv] {
        assert!(thief.vault(id).expect("seen").word);
        assert!(thief.vault_cancel(&src, id, None).is_err());
        assert!(thief.vault_cancel(&src, id, Some(&guess)).is_err());
    }

    // The owner renews the inheritance with the word, through the vault wallet.
    a.vault_renew(&src, &iv, Some(&wk), DEFAULT_FEE).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert!(
        a.vault_renew_next(&src, &iv, None, DEFAULT_FEE).is_err(),
        "the vault wallet's note needs the word"
    );
    let next = a
        .vault_renew_next(&src, &iv, Some(&wk), DEFAULT_FEE)
        .unwrap()
        .expect("renewed");
    mine(&src, &other);
    sync(&mut [&mut a, &mut c, &mut thief], &src);
    assert_eq!(
        c.vault(&next).expect("the heir sees the renewal").value,
        value - SPEND_FEE - DEFAULT_FEE
    );
    assert!(thief.vault(&next).unwrap().word);
    assert!(thief.vault_cancel(&src, &next, None).is_err());

    // The time vault's refund, sent by the thief, goes to the vault wallet only.
    mine_until(&src, &other, tip + 15);
    sync(&mut [&mut a, &mut thief], &src);
    let t0 = without_payouts(&thief, tip);
    thief.vault_refund(&src, &tv).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut thief], &src);
    assert_eq!(without_payouts(&thief, tip), t0);
    let coin = thief.vaults().coins.iter().find(|c| c.from == tv).unwrap();
    assert_eq!(coin.value, value - SPEND_FEE);
    assert!(
        thief
            .vault_sweep(&src, &guess, &thief.address(), DEFAULT_FEE)
            .is_err()
    );
    let a0 = without_payouts(&a, tip);
    a.vault_sweep(&src, &wk, &addr, DEFAULT_FEE).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    assert_eq!(
        without_payouts(&a, tip),
        a0 + value - SPEND_FEE - DEFAULT_FEE
    );
}

#[test]
fn memos_roundtrip_and_never_read_as_coins() {
    for b in [0u8, 0x5a, COIN_AT_MARKER, 0xff] {
        let o = OwnerMemo {
            kind: VaultKind::Inheritance,
            word: true,
            early: false,
            index: 0xdead_beef,
            plan: 7,
            fee: SPEND_FEE as u32,
            refund_height: 4_000_000,
            value: 12_345_678_901,
            hash: [b; 32],
            claim_to: [b; 32],
            refund_to: [b; 32],
            share: Some(b % 2 == 0),
            derivation: b % 2,
        };
        let m = owner_memo(&o);
        assert_eq!(read_owner_memo(&m), Some(o));
        let plain = NotePlain {
            value: 5,
            rcm: digest_from_uniform(&[9; 32]),
            memo: m,
        };
        assert!(plain.coin().is_none());
        let s = ShareMemo {
            kind: VaultKind::Transfer,
            index: 3,
            fee: 1_000,
            refund_height: 99,
            hash: [b; 32],
            claim_outputs: [HexCm([b; 32]), HexCm([!b; 32])],
            derivation: 1,
            to: (b != 0).then_some([b; 12]),
        };
        let m = share_memo(&s);
        assert_eq!(read_share_memo(&m), Some(s));
        assert_eq!(m[COIN_AT], 0);
        assert!(read_owner_memo(&m).is_none());
    }
    assert!(read_owner_memo(&memo_from_str("GKV1 an ordinary payment")).is_none());
    assert!(read_kind(kind_byte(VaultKind::Transfer, false, true)).is_none());
    assert!(read_kind(kind_byte(VaultKind::Time, false, true)).is_none());
    assert!(read_kind(0x41).is_none());
    assert_eq!(
        read_kind(kind_byte(VaultKind::Time, true, true)),
        Some((VaultKind::Time, true, true))
    );
}

const COIN_AT_MARKER: u8 = krypton_core::address::COIN_MARKER;

#[test]
fn vault_words_must_be_strong() {
    let phrase = "orbit-42 coral-07 lamp-11 river-03 zebra-01 pulse-02";
    for weak in [
        "",
        "short",
        "aaaaaaaaaaaaaaaaaaaa",
        "passwordpassword",
        "Tr0ub4dor&3-horse-st4ple",
        "ქართული სიტყვა ძლიერი პაროლი ზღვა მთა ცა ქვა",
    ] {
        assert!(word_problem(weak).is_some(), "{weak}");
    }
    assert_eq!(
        word_problem("anchor wisdom velvet harbor"),
        Some("use six or more different words from the word list, like the suggestion")
    );
    assert_eq!(
        word_problem("anchor wisdom velvet harbor quote engine"),
        None
    );
    // The phrase's own words: refused where the password was given, and without saying so.
    let e = word_allowed("orbit coral anchor wisdom zebra pulse", phrase).unwrap_err();
    assert_eq!(e.to_string(), "choose another vault word");
    word_allowed("anchor wisdom velvet harbor quote engine", phrase).unwrap();
    // Only case and spaces are evened out; any other letter is refused, not changed.
    assert_eq!(
        *normalize_word(" Anchor  WISDOM\tvelvet ").unwrap(),
        "anchor wisdom velvet"
    );
    assert!(normalize_word("caf\u{e9} au lait").is_err());
    assert!(normalize_word("tab\u{7}bell").is_err());
    for _ in 0..20 {
        let w = suggest_word();
        assert_eq!(w.split(' ').count(), 6);
        assert_eq!(word_problem(&w), None);
    }
}
#[test]
fn codes_roundtrip_and_refuse_damage() {
    let terms = LockTerms {
        hash: [1; 32],
        refund_height: 77,
        claim_outputs: [HexCm([2; 32]), HexCm([3; 32])],
        refund_outputs: [HexCm([4; 32]), HexCm([5; 32])],
    };
    let c = VaultCode {
        network: Network::Devnet,
        terms,
        value: 10,
        pos: 3,
        refund: SpendHelp {
            address: "dgnr1x".into(),
            rcm0: [6; 32],
            rcm1: [7; 32],
            fee: 2,
        },
        kind: Some(VaultKind::Inheritance),
    };
    let s = c.encode();
    assert!(s.starts_with("gkv1"));
    assert_eq!(VaultCode::decode(&s).unwrap(), c);
    assert_eq!(
        VaultCode::decode(&format!(" {} ", s.to_uppercase())).unwrap(),
        c
    );
    assert!(VaultCode::decode(&s[..s.len() - 9]).is_err());
    assert!(VaultCode::decode("gks1abc").is_err());
}

/// What anyone can do: lock `value` of `w`'s GNR in a lock note with any terms at all,
/// encrypted to `kem` with any randomness field and memo (the chain checks none of it).
#[allow(clippy::too_many_arguments)]
fn forge_lock(
    w: &mut Wallet,
    src: &Local,
    terms: &LockTerms,
    value: u64,
    kem: &kem::PublicKey,
    rcm_field: Digest,
    memo: [u8; MEMO_LEN],
) {
    let tip = w.synced_height().unwrap();
    let chosen = w.select_notes(value + DEFAULT_FEE).unwrap();
    let (inputs, root) = w.input_witnesses(src, &chosen).unwrap();
    let change = chosen.iter().map(|n| n.value).sum::<u64>() - value - DEFAULT_FEE;
    let lock_cm = terms.commitment(value);
    let ct0 = seal_note(
        kem,
        &lock_cm,
        &NotePlain {
            value,
            rcm: rcm_field,
            memo,
        },
    )
    .unwrap();
    let me = w.address();
    let chg = NotePlain {
        value: change,
        rcm: digest_from_uniform(&[3; 32]),
        memo: memo_from_str("change"),
    };
    let (cm1, ct1) = encrypt_note(&me, &chg).unwrap();
    let mut tx = Transaction {
        version: TX_VERSION,
        kind: TxKind::Transfer,
        anchor: digest_to_bytes(&root),
        nullifiers: [
            HexHash(digest_to_bytes(&inputs[0].nullifier())),
            HexHash(digest_to_bytes(&inputs[1].nullifier())),
        ],
        outputs: [
            Output {
                cm: lock_cm,
                ciphertext: ct0,
            },
            Output {
                cm: cm1,
                ciphertext: ct1,
            },
        ],
        fee: DEFAULT_FEE,
        mint: 0,
        expiry_height: tip + 120,
        lock: None,
        proof: vec![],
        asset: None,
    };
    let wit = SpendWitness {
        inputs: [inputs[0].clone(), inputs[1].clone()],
        outputs: [
            OutputWitness {
                owner: terms.owner(),
                value,
                rcm: terms.rcm(),
            },
            OutputWitness {
                owner: me.owner,
                value: change,
                rcm: chg.rcm,
            },
        ],
        root,
        fee: DEFAULT_FEE,
        mint: 0,
        sighash: tx.sighash(),
        asset: None,
    };
    tx.proof = krypton_zk::prove(&wit).unwrap().1;
    src.submit(&tx).unwrap();
    for n in w.state.notes.iter_mut() {
        if chosen.iter().any(|c| c.cm == n.cm) {
            n.pending_spend = Some("forged".into());
        }
    }
}

/// A chain with a funded `attacker` and a `victim`.
fn two_wallets(dir: &Path, chain: &Chain) -> (Wallet, Wallet, String) {
    let src = Local {
        chain,
        pool: RefCell::new(vec![]),
    };
    let mut attacker = wallet(dir, "attacker", &keys::new_mnemonic());
    let phrase = keys::new_mnemonic();
    let mut victim = wallet(dir, "victim", &phrase);
    let other = wallet(dir, "o", &keys::new_mnemonic()).address();
    for _ in 0..24 {
        mine(&src, &attacker.address());
    }
    for _ in 0..10 {
        mine(&src, &other);
    }
    sync(&mut [&mut attacker, &mut victim], &src);
    (attacker, victim, phrase.to_string())
}

/// The review's attack: a swap's counterparty knows the outputs the victim's claim pays,
/// and sends the victim a forged "transfer to you" whose memo names them as its claim
/// outputs. The victim's claim must still be found, also by a wallet restored from its
/// phrase.
#[test]
fn a_forged_incoming_vault_cannot_hide_a_swap_claim() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, phrase) = two_wallets(dir.path(), &chain);
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let (swap_value, claim_fee) = (5_000_000, DEFAULT_FEE);
    let claim_outputs = victim.claim_outputs(7, swap_value, claim_fee).unwrap();

    let (fake_value, fee, index) = (2_000_000, DEFAULT_FEE, 5);
    let tk = digest_from_uniform(&[9; 32]);
    let refund = pair(
        victim.address().owner,
        fake_value,
        fee,
        [0, 1].map(|j| {
            share_rcm(
                &tk,
                &Seq {
                    index,
                    refund_height: 0,
                    value: 0,
                    derivation: 0,
                },
                j,
            )
        }),
    );
    let terms = LockTerms {
        hash: [1; 32],
        refund_height: tip + 50,
        claim_outputs,
        refund_outputs: cms(&refund),
    };
    let memo = share_memo(&ShareMemo {
        kind: VaultKind::Transfer,
        index,
        fee: fee as u32,
        refund_height: (tip + 50) as u32,
        hash: [1; 32],
        claim_outputs,
        derivation: 0,
        to: None,
    });
    forge_lock(
        &mut attacker,
        &src,
        &terms,
        fake_value,
        &victim.address().kem,
        tk,
        memo,
    );
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(
        victim
            .vaults()
            .list
            .iter()
            .any(|v| v.role == VaultRole::Recipient),
        "the forged transfer is seen as one"
    );

    // The real swap: the attacker locks, the victim claims.
    let secret = [0x42; 32];
    let (_, swap_terms) = attacker
        .lock_funds(
            &src,
            7,
            krypton_core::lock::sha256(&secret),
            tip + 60,
            claim_outputs,
            swap_value,
            DEFAULT_FEE,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let lock = victim
        .watch_lock(7, swap_terms.clone(), swap_value, claim_fee)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    victim.claim_lock(&src, &lock, secret).unwrap();
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    let got = |w: &Wallet| {
        w.notes()
            .iter()
            .any(|n| n.cm == claim_outputs[0].0 && n.value == swap_value - claim_fee)
    };
    assert!(got(&victim), "the swap's claim is in the wallet");
    let mut restored = wallet(dir.path(), "restored", &phrase);
    sync(&mut [&mut restored], &src);
    assert!(got(&restored), "and in a wallet restored from the phrase");
}

/// A vault code that names someone's outputs (here the victim's own swap claim, whose help
/// the swap's counterparty holds) as its refund, and a lock that is not on the chain:
/// refused, and nothing of the victim's is hidden.
#[test]
fn a_forged_vault_code_is_refused_and_hides_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let (swap_value, claim_fee) = (5_000_000, DEFAULT_FEE);
    let claim_outputs = victim.claim_outputs(8, swap_value, claim_fee).unwrap();
    let code = VaultCode {
        network: Network::Devnet,
        terms: LockTerms {
            hash: [2; 32],
            refund_height: tip + 70,
            claim_outputs: [HexCm([7; 32]), HexCm([8; 32])],
            refund_outputs: claim_outputs,
        },
        value: swap_value,
        pos: 0,
        refund: victim.claim_help(8, swap_value, claim_fee).unwrap(),
        kind: Some(VaultKind::Transfer),
    };
    assert!(
        victim.vault_import(&src, &code, None).is_err(),
        "no such lock on the chain"
    );
    let secret = [0x43; 32];
    let (_, swap_terms) = attacker
        .lock_funds(
            &src,
            8,
            krypton_core::lock::sha256(&secret),
            tip + 60,
            claim_outputs,
            swap_value,
            DEFAULT_FEE,
            DEFAULT_FEE,
            None,
        )
        .unwrap();
    let lock = victim
        .watch_lock(8, swap_terms, swap_value, claim_fee)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    victim.claim_lock(&src, &lock, secret).unwrap();
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    let n = victim
        .notes()
        .iter()
        .find(|n| n.cm == claim_outputs[0].0)
        .expect("the swap's claim is in the wallet");
    assert_eq!(n.memo, "swap 8: GNR received");
}

/// Resetting the chain state (a relaunch, or checkpoints that cannot be read) keeps every
/// vault with what only this wallet knew of it, until the rescan finds it again.
#[test]
fn a_chain_reset_keeps_vaults() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, b, _) = two_wallets(dir.path(), &chain);
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let mut s = spec(VaultKind::Transfer, 3_000_000, tip + 500);
    s.recipient = Some(b.address());
    s.label = "rent".into();
    s.keep_private = true;
    let (_, id) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let before = a.vault(&id).unwrap().clone();
    assert!(before.position.is_some());
    a.reset_chain_state();
    a.vault_expire(1_000_000);
    let kept = a.vault(&id).expect("kept through the reset");
    assert_eq!(
        (&kept.label, &kept.recipient, kept.keep_private),
        (&before.label, &before.recipient, true)
    );
    assert_eq!((kept.height, kept.position), (None, None));
    sync(&mut [&mut a], &src);
    let again = a.vault(&id).unwrap();
    assert_eq!(
        (again.height, again.position),
        (before.height, before.position)
    );
    assert!(again.is_open());
}

/// A vault must stay spendable forever: its spend fee is fixed in its terms, and a release
/// with other fee limits must still send it.
#[test]
fn a_vault_stays_spendable_whatever_fee_limits_come() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut w, _, _) = two_wallets(dir.path(), &chain);
    let src = Local {
        chain: &chain,
        pool: RefCell::new(vec![]),
    };
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let (value, fee) = (30_000_000, MAX_FEE + 1_000);
    let r = [digest_from_uniform(&[4; 32]), digest_from_uniform(&[5; 32])];
    let me = w.address();
    let terms = LockTerms {
        hash: [6; 32],
        refund_height: tip + 12,
        claim_outputs: [HexCm([7; 32]), HexCm([8; 32])],
        refund_outputs: cms(&pair(me.owner, value, fee, r)),
    };
    forge_lock(
        &mut w,
        &src,
        &terms,
        value,
        &me.kem,
        terms.rcm(),
        memo_from_str("vault"),
    );
    mine(&src, &other);
    sync(&mut [&mut w], &src);
    let cm = terms.commitment(value);
    let b = chain.compact_block(chain.tip().height()).unwrap().unwrap();
    let at = b.leaf_start
        + b.appended()
            .unwrap()
            .iter()
            .position(|c| *c == cm)
            .expect("the lock is on the chain") as u64;
    let code = VaultCode {
        network: Network::Devnet,
        terms: terms.clone(),
        value,
        pos: at,
        refund: SpendHelp {
            address: me.encode(),
            rcm0: digest_to_bytes(&r[0]),
            rcm1: digest_to_bytes(&r[1]),
            fee,
        },
        kind: Some(VaultKind::Transfer),
    };
    // Today's limits refuse to take in such a vault from someone else; one this wallet
    // knows already (taken in under the limits of its time) is still sent.
    assert!(w.vault_import(&src, &code, None).is_err());
    let id = hex::encode(cm);
    w.state.vaults.list.push(Vault {
        role: VaultRole::Recipient,
        kind: VaultKind::Transfer,
        word: false,
        early: false,
        index: 0,
        plan: 0,
        terms: terms.clone(),
        value,
        fee,
        cm,
        claim_to: [0; 32],
        refund_to: me.owner_bytes(),
        height: None,
        position: Some(at),
        spent_height: None,
        pending_spend: None,
        pending_expiry: None,
        path: None,
        recipient: None,
        help: Some(code.refund.clone()),
        label: String::new(),
        created: 0,
        expiry: None,
        period: None,
        renew: false,
        next: None,
        watched: false,
        keep_private: true,
        imported: true,
        nf: None,
        derivation: 0,
        lock_expiry: None,
        dormant: false,
    });
    mine_until(&src, &other, tip + 13);
    sync(&mut [&mut w], &src);
    let b0 = w.balance().total;
    w.vault_refund(&src, &id).unwrap();
    mine(&src, &other);
    sync(&mut [&mut w], &src);
    assert_eq!(w.balance().total, b0 + value - fee);
}

#[test]
fn old_owner_memos_recover_as_private() {
    let o = OwnerMemo {
        kind: VaultKind::Transfer,
        word: false,
        early: false,
        index: 1,
        plan: 1,
        fee: 1_000,
        refund_height: 50,
        value: 5_000,
        hash: [1; 32],
        claim_to: [2; 32],
        refund_to: [3; 32],
        share: Some(true),
        derivation: 0,
    };
    let mut m = owner_memo(&o);
    assert_eq!(read_owner_memo(&m), Some(o.clone()));
    m[127] = 0;
    assert_eq!(read_owner_memo(&m).unwrap().share, None);
    m[127] = 9;
    assert!(read_owner_memo(&m).is_none());
}
