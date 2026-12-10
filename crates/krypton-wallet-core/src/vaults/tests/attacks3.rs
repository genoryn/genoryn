//! Attacks of the third review, each written before its fix.

use super::*;

fn local(chain: &Chain) -> Local<'_> {
    Local {
        chain,
        pool: RefCell::new(vec![]),
    }
}

/// (1) Only six or more distinct words of the word list, not in a run of the list, are a
/// vault word: guessable sentences are refused.
#[test]
fn guessable_words_are_refused() {
    for weak in [
        "the cat sat on the mat",
        "abandon ability able about above absent",
        "zoo zone zero youth young yellow",
        "orbit orbit coral lamp river stone",
        "orbit coral lamp river stone",
        "orbit coral lamp river stone v\u{ed}olet",
        "correct horse battery staple and more",
        "Password123!Password",
        "x7#Kq9!mZ2?wLp8%vR6&jN^",
    ] {
        assert!(word_problem(weak).is_some(), "{weak}");
    }
    for ok in [
        "orbit coral lamp river stone violin",
        "  Orbit  CORAL lamp river\tstone violin ",
        "anchor wisdom velvet harbor quote engine fossil",
        // Two neighbours of the list in a row are chance, not a pattern.
        "abandon ability orbit coral lamp river",
    ] {
        assert_eq!(word_problem(ok), None, "{ok}");
    }
    for _ in 0..50 {
        assert_eq!(word_problem(&suggest_word()), None);
    }
}

/// (2) A flood of more valuable transfers pushes a real one out of the open list, but it
/// is kept, comes back when the flood is claimed back, and pays at its date.
#[test]
fn a_real_vault_pushed_out_comes_back_when_the_flood_ends() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let value = 5_000_000;
    let mut s = spec(VaultKind::Transfer, value, tip + 30);
    s.recipient = Some(victim.address());
    let (_, real) = attacker
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(victim.vault(&real).is_some());
    let mut flood = Vec::new();
    for k in 0..MAX_INCOMING as u64 {
        let mut s = spec(VaultKind::Transfer, 10_000_000 + k, tip + 300);
        s.recipient = Some(victim.address());
        flood.push(
            attacker
                .create_vault(&src, &s, None, None, Funding::Notes)
                .unwrap()
                .1,
        );
    }
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(victim.vault(&real).is_some(), "pushed out, but kept");
    for id in &flood {
        attacker.vault_cancel(&src, id, None).unwrap();
    }
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert!(!victim.vault(&real).unwrap().dormant, "followed again");
    mine_until(&src, &other, tip + 31);
    sync(&mut [&mut victim], &src);
    let b0 = victim.balance().total;
    victim.vault_refund(&src, &real).unwrap();
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert_eq!(victim.balance().total, b0 + value - SPEND_FEE);
}

/// (2) A real vault that comes after a flood of more valuable ones is kept too, not
/// refused, and followed again when the flood is claimed back.
#[test]
fn a_real_vault_after_a_flood_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let mut flood = Vec::new();
    for k in 0..MAX_INCOMING as u64 {
        let mut s = spec(VaultKind::Transfer, 10_000_000 + k, tip + 300);
        s.recipient = Some(victim.address());
        flood.push(
            attacker
                .create_vault(&src, &s, None, None, Funding::Notes)
                .unwrap()
                .1,
        );
    }
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    let mut s = spec(VaultKind::Transfer, 5_000_000, tip + 30);
    s.recipient = Some(victim.address());
    let (_, real) = attacker
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(
        victim.vault(&real).is_some_and(|v| v.dormant),
        "kept, dormant"
    );
    for id in &flood {
        attacker.vault_cancel(&src, id, None).unwrap();
    }
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert!(!victim.vault(&real).unwrap().dormant, "followed again");
}

/// (3) A forger who locks a little and claims it back, block after block, does not grow
/// the wallet: the cancelled records go, and each block costs the same.
#[test]
fn a_lock_and_claim_loop_does_not_grow_the_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = wallet(dir.path(), "w", &keys::new_mnemonic());
    let me = w.address();
    let header = krypton_core::consensus::genesis_block(&Network::Devnet.params()).header;
    let (value, fee) = (2_000_000, DEFAULT_FEE);
    let mut times = Vec::new();
    let mut t = std::time::Instant::now();
    for k in 0..2_000u32 {
        let h = 100 + 3 * k as u64;
        let tk = digest_from_uniform(&tagged("tk", &k.to_le_bytes()));
        let seq = Seq {
            index: k,
            refund_height: 0,
            value: 0,
            derivation: 0,
        };
        let refund = pair(
            me.owner,
            value,
            fee,
            [0, 1].map(|j| share_rcm(&tk, &seq, j)),
        );
        let claim_outputs = [
            HexCm(tagged("c0", &k.to_le_bytes())),
            HexCm(tagged("c1", &k.to_le_bytes())),
        ];
        let terms = LockTerms {
            hash: tagged("h", &k.to_le_bytes()),
            refund_height: h + 50,
            claim_outputs,
            refund_outputs: cms(&refund),
        };
        let cm = terms.commitment(value);
        let note = NotePlain {
            value,
            rcm: tk,
            memo: share_memo(&ShareMemo {
                kind: VaultKind::Transfer,
                index: k,
                fee: fee as u32,
                refund_height: (h + 50) as u32,
                hash: terms.hash,
                claim_outputs,
                derivation: 0,
                to: None,
            }),
        };
        let carrier = CompactBlock {
            header: header.clone(),
            leaf_start: k as u64,
            outputs: vec![Output {
                cm,
                ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
            }],
            nullifiers: vec![],
            payouts: vec![],
            matured: vec![],
            matured_from: 0,
        };
        w.vault_incoming(&note, &cm, h, &carrier);
        w.vault_position(&cm, k as u64);
        let spend = CompactBlock {
            header: header.clone(),
            leaf_start: 0,
            outputs: claim_outputs
                .iter()
                .map(|c| Output {
                    cm: c.0,
                    ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
                })
                .collect(),
            nullifiers: vec![terms.nullifier(k as u64), [0; 32]],
            payouts: vec![],
            matured: vec![],
            matured_from: 0,
        };
        w.vault_spent(&spend, h + 1);
        w.vault_expire(h + 1);
        if k % 500 == 499 {
            times.push(t.elapsed());
            t = std::time::Instant::now();
        }
    }
    let n = w.vaults().list.len();
    assert!(n <= 64, "{n} records kept");
    assert!(
        times[3] < times[0] * 3 + std::time::Duration::from_millis(200),
        "{times:?}"
    );
}

/// (4) A vault for this wallet that was removed can be brought back.
#[test]
fn a_removed_vault_can_be_restored() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut owner, mut heir, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let value = 5_000_000;
    let mut s = spec(VaultKind::Transfer, value, tip + 14);
    s.recipient = Some(heir.address());
    let (_, id) = owner
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut heir], &src);
    heir.vault_forget(&id).unwrap();
    assert!(heir.vault(&id).is_none());
    assert!(heir.vaults().removed.iter().any(|v| v.id() == id));
    heir.vault_restore(&id).unwrap();
    assert!(heir.vault(&id).is_some() && heir.vaults().removed.is_empty());
    mine_until(&src, &other, tip + 13);
    sync(&mut [&mut heir], &src);
    let b0 = heir.balance().total;
    heir.vault_refund(&src, &id).unwrap();
    mine(&src, &other);
    sync(&mut [&mut heir], &src);
    assert_eq!(heir.balance().total, b0 + value - SPEND_FEE);
}

/// (5) While a word renewal waits for its new lock, moving the vault wallet out does not
/// take the coin the renewal locks again.
#[test]
fn a_sweep_does_not_take_a_renewals_coin() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, heir, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let wk = a.vault_word(WORD, Argon2Params::TEST).unwrap();
    let mut s = spec(VaultKind::Inheritance, 20_000_000, tip + 300);
    s.recipient = Some(heir.address());
    s.period = Some(300);
    let (_, id) = a
        .create_vault(&src, &s, Some(&wk), None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    a.vault_renew(&src, &id, Some(&wk), DEFAULT_FEE).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let _ = a.vault_sweep(&src, &wk, &a.address(), DEFAULT_FEE);
    assert!(
        a.vaults().coins.iter().all(|c| c.pending_spend.is_none()),
        "the renewal's coin stays where it is"
    );
    assert!(
        a.vault_renew_next(&src, &id, Some(&wk), DEFAULT_FEE)
            .unwrap()
            .is_some()
    );
}

/// (6) What a vault for this wallet may pay as fee is fixed here, not by today's relay
/// limits: a release that raises them still follows older vaults.
#[test]
fn the_fee_bounds_of_vaults_for_us_are_pinned() {
    assert_eq!((VAULT_FEE_FLOOR, VAULT_FEE_CEIL), (1_280, 10_000_000));
    let c = [HexCm([1; 32]), HexCm([2; 32])];
    assert!(sane_foreign(MIN_VALUE, VAULT_FEE_FLOOR, &c));
    assert!(!sane_foreign(MIN_VALUE, VAULT_FEE_FLOOR - 1, &c));
    assert!(!sane_foreign(MIN_VALUE * 100, VAULT_FEE_CEIL + 1, &c));
}
