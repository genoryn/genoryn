//! Attacks of the second review, each written before its fix.

use super::*;

fn local(chain: &Chain) -> Local<'_> {
    Local {
        chain,
        pool: RefCell::new(vec![]),
    }
}

/// What anyone with `to`'s address can send: a "transfer to you" lock note with these
/// numbers (its claim outputs `claim`, or two fresh ones).
#[allow(clippy::too_many_arguments)]
fn forge_incoming(
    w: &mut Wallet,
    src: &Local,
    to: &Address,
    value: u64,
    fee: u64,
    refund_height: u64,
    claim: Option<[HexCm; 2]>,
    seed: u8,
) -> Hash32 {
    let index = seed as u32;
    let tk = digest_from_uniform(&[seed; 32]);
    let refund = pair(
        to.owner,
        value,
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
    let claim_outputs = claim.unwrap_or([HexCm([seed; 32]), HexCm([seed ^ 0xff; 32])]);
    let terms = LockTerms {
        hash: [seed; 32],
        refund_height,
        claim_outputs,
        refund_outputs: cms(&refund),
    };
    let memo = share_memo(&ShareMemo {
        kind: VaultKind::Transfer,
        index,
        fee: fee as u32,
        refund_height: refund_height as u32,
        hash: [seed; 32],
        claim_outputs,
        derivation: 0,
        to: None,
    });
    forge_lock(w, src, &terms, value, &to.kem, tk, memo);
    terms.commitment(value)
}

/// (1) Notes no spend could ever pay (fee below the relay floor, a date already past, too
/// little, a date beyond any vault) are not taken in as vaults for this wallet: each would
/// cost a proof every round, for good.
#[test]
fn unpayable_incoming_vaults_are_not_taken_in() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let to = victim.address();
    forge_incoming(&mut attacker, &src, &to, 2_000_000, 0, tip + 30, None, 1);
    forge_incoming(
        &mut attacker,
        &src,
        &to,
        2_000_000,
        DEFAULT_FEE,
        tip,
        None,
        2,
    );
    forge_incoming(
        &mut attacker,
        &src,
        &to,
        900_000,
        DEFAULT_FEE,
        tip + 30,
        None,
        3,
    );
    forge_incoming(
        &mut attacker,
        &src,
        &to,
        2_000_000,
        DEFAULT_FEE,
        tip + MAX_BLOCKS + 10,
        None,
        4,
    );
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert!(
        victim.vaults().list.is_empty(),
        "none of them is a vault anyone can pay: {:?}",
        victim
            .vaults()
            .list
            .iter()
            .map(|v| (v.fee, v.value, v.terms.refund_height))
            .collect::<Vec<_>>()
    );
}

/// (2) A flood of plausible forged transfers does not keep a real one out: when the list is
/// full the least valuable one makes room.
#[test]
fn a_flood_cannot_keep_a_real_transfer_out() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let to = victim.address();
    for k in 0..MAX_INCOMING as u8 {
        forge_incoming(
            &mut attacker,
            &src,
            &to,
            MIN_VALUE + k as u64,
            DEFAULT_FEE,
            tip + 300,
            None,
            10 + k,
        );
    }
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert_eq!(victim.vaults().list.len(), MAX_INCOMING);
    let mut s = spec(VaultKind::Transfer, 50_000_000, tip + 200);
    s.recipient = Some(to.clone());
    let (_, real) = attacker
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert!(victim.vault(&real).is_some(), "the real transfer got in");
    let open = victim.vaults().list.iter().filter(|v| !v.dormant).count();
    assert_eq!(open, MAX_INCOMING);
    assert_eq!(
        victim.vaults().list.len(),
        MAX_INCOMING + 1,
        "the one pushed out is kept"
    );
}

/// (3) An heir without a record of its inheritance (restored late, or pushed out) whose
/// refund someone delivered with a ciphertext it cannot read, gets the GNR with the code.
#[test]
fn an_heir_recovers_a_delivery_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut owner, mut heir, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let mallory = wallet(dir.path(), "m", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let value = 30_000_000;
    let mut s = spec(VaultKind::Inheritance, value, tip + 14);
    s.recipient = Some(heir.address());
    s.period = Some(14);
    let (_, id) = owner
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut owner, &mut heir], &src);
    let code = owner.vault_code(&id).unwrap();
    heir.state.vaults.list.clear();
    // Someone with the help sends the refund, encrypted to a key of their own.
    mine_until(&src, &other, tip + 13);
    sync(&mut [&mut heir], &src);
    let mut help = code.refund.clone();
    help.address = Address {
        kem: mallory.kem.clone(),
        ..heir.address()
    }
    .encode();
    let (path, root) = src.witness(code.pos).unwrap();
    let tx = build_lock_spend(
        &code.terms,
        code.value,
        code.pos,
        path,
        root,
        LockMode::Refund,
        &help,
        chain.tip().height(),
        "",
    )
    .unwrap();
    src.submit(&tx).unwrap();
    mine(&src, &other);
    sync(&mut [&mut heir], &src);
    let before = heir.balance().total;
    let spent = chain
        .nullifier_height(&code.terms.nullifier(code.pos))
        .unwrap()
        .expect("delivered");
    heir.vault_import(&src, &code, Some(spent)).unwrap();
    assert_eq!(heir.balance().total, before + value - SPEND_FEE);
    let n = heir
        .notes()
        .iter()
        .find(|n| n.cm == code.terms.refund_outputs[0].0)
        .unwrap();
    assert!(n.position.is_some() && n.spent_height.is_none());
}

/// (4) A node's word that a vault wallet's note is spent is taken only if the verified
/// block at that height has its nullifier.
#[test]
fn a_lying_node_cannot_mark_vault_wallet_notes_spent() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, _, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let wk = a.vault_word(WORD, Argon2Params::TEST).unwrap();
    let mut s = spec(VaultKind::Time, 20_000_000, tip + 400);
    s.early = true;
    let (_, id) = a
        .create_vault(&src, &s, Some(&wk), None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    a.vault_cancel(&src, &id, Some(&wk)).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    a.vault_learn_word(&wk);
    let (cm, nf) = a.vault_coins_to_check(&wk.owner())[0];
    let lie = chain.tip().height();
    assert!(!a.vault_mark_spent(&src, &nf, lie).unwrap());
    let c = a.vaults().coins.iter().find(|c| c.cm == cm).unwrap();
    assert!(c.spent_height.is_none(), "still in the vault wallet");
    // The truth is taken.
    a.vault_sweep(&src, &wk, &a.address(), DEFAULT_FEE).unwrap();
    mine(&src, &other);
    let h = chain.tip().height();
    assert_eq!(chain.nullifier_height(&nf).unwrap(), Some(h));
    a.state
        .vaults
        .coins
        .iter_mut()
        .for_each(|c| c.spent_height = None);
    a.state
        .vaults
        .coins
        .iter_mut()
        .for_each(|c| c.pending_spend = None);
    sync(&mut [&mut a], &src);
    a.state
        .vaults
        .coins
        .iter_mut()
        .for_each(|c| c.spent_height = None);
    assert!(a.vault_mark_spent(&src, &nf, h).unwrap());
}

/// (5) The public strength check of a vault word says nothing about the recovery phrase.
#[test]
fn the_public_word_check_tells_nothing_of_the_phrase() {
    let phrase = keys::new_mnemonic();
    let words: Vec<&str> = phrase
        .split(' ')
        .map(|t| t.split('-').next().unwrap())
        .collect();
    let w = format!("{} {} zebra pulse anchor wisdom", words[0], words[1]);
    assert_eq!(word_problem(&w), None);
    let e = word_allowed(&w, &phrase).unwrap_err().to_string();
    assert!(!e.contains("phrase") && !e.contains("24"), "{e}");
}

/// (6) A reset of the chain state forgets spends too: the rescan finds them again.
#[test]
fn a_chain_reset_forgets_spends_until_the_rescan() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, _, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let (_, id) = a
        .create_vault(
            &src,
            &spec(VaultKind::Time, 20_000_000, tip + 12),
            None,
            None,
            Funding::Notes,
        )
        .unwrap();
    mine_until(&src, &other, tip + 11);
    sync(&mut [&mut a], &src);
    a.vault_refund(&src, &id).unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let spent = a.vault(&id).unwrap().clone();
    assert!(spent.spent_height.is_some());
    a.reset_chain_state();
    let v = a.vault(&id).unwrap();
    assert_eq!(
        (v.spent_height, v.path, v.pending_spend.as_ref()),
        (None, None, None)
    );
    sync(&mut [&mut a], &src);
    let v = a.vault(&id).unwrap();
    assert_eq!((v.spent_height, v.path), (spent.spent_height, spent.path));
}

/// (7a) After a reorg deeper than its lock's expiry window, a vault is kept as long as its
/// own transaction could still be mined.
#[test]
fn a_deep_reorg_keeps_a_lock_until_its_own_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, _, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    mine_until(&src, &other, 170);
    sync(&mut [&mut a], &src);
    let tip = chain.tip().height();
    let (_, id) = a
        .create_vault(
            &src,
            &spec(VaultKind::Time, 20_000_000, tip + 500),
            None,
            None,
            Funding::Notes,
        )
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let fork = tip - 130;
    a.vault_rollback(fork, 0, false);
    a.vault_expire(fork + 241);
    assert!(a.vault(&id).is_some(), "its transaction can still be mined");
    a.vault_expire(tip + 121);
    assert!(a.vault(&id).is_none(), "not any more");
}

/// (7b) A renewal checks, before it cancels, that the fee it will pay leaves a vault.
#[test]
fn a_renewal_checks_the_fee_it_will_pay() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, heir, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let mut s = spec(
        VaultKind::Inheritance,
        MIN_VALUE + SPEND_FEE + DEFAULT_FEE + 1_000,
        tip + 200,
    );
    s.recipient = Some(heir.address());
    s.period = Some(200);
    let (_, id) = a
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a], &src);
    let fee = 10 * DEFAULT_FEE;
    assert!(a.vault_renew(&src, &id, None, fee).is_err());
    assert!(
        a.vault(&id).unwrap().pending_spend.is_none(),
        "nothing was cancelled"
    );
}

/// (8) Vault words are words of the list, and the same word typed with other capitals or
/// spaces gives the same key; letters of other forms are refused, not changed.
#[test]
fn vault_words_are_scored_by_what_they_are_worth() {
    for weak in [
        "Password123!Password",
        "velvet harbor engine fossil",
        "qwertyuiopasdfghjkl",
        "correct horse battery staple",
        "1234567890123456789",
        "x7#Kq9!mZ2?wLp8%vR6&jN^",
    ] {
        assert!(word_problem(weak).is_some(), "{weak}");
    }
    assert_eq!(word_problem(WORD), None);
    let dir = tempfile::tempdir().unwrap();
    let w = wallet(dir.path(), "w", &keys::new_mnemonic());
    let ascii = w.vault_word(WORD, Argon2Params::TEST).unwrap();
    let loud = format!("  {}  ", WORD.to_uppercase().replace(' ', "   "));
    let same = w.vault_word(&loud, Argon2Params::TEST).unwrap();
    assert_eq!(
        same.owner(),
        ascii.owner(),
        "capitals and spaces do not matter"
    );
    let wide: String = WORD
        .chars()
        .map(|c| {
            if c == ' ' {
                '\u{3000}'
            } else {
                char::from_u32(c as u32 - 0x21 + 0xff01).unwrap()
            }
        })
        .collect();
    assert!(
        w.vault_word(&wide, Argon2Params::TEST).is_err(),
        "full-width letters are refused"
    );
}

/// (9) Two copies of a wallet that draw the same vault number keep apart outputs.
#[test]
fn two_devices_that_draw_the_same_number_keep_their_own_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut a, _, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let phrase = a.mnemonic();
    let mut b = wallet(dir.path(), "copy", &phrase);
    sync(&mut [&mut b], &src);
    let tip = chain.tip().height();
    FORCE_INDEX.with(|f| f.set(Some(7)));
    let (_, x) = a
        .create_vault(
            &src,
            &spec(VaultKind::Time, 20_000_000, tip + 100),
            None,
            None,
            Funding::Notes,
        )
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut a, &mut b], &src);
    FORCE_INDEX.with(|f| f.set(Some(7)));
    let (_, y) = b
        .create_vault(
            &src,
            &spec(VaultKind::Time, 20_000_000, tip + 200),
            None,
            None,
            Funding::Notes,
        )
        .unwrap();
    let (x, y) = (a.vault(&x).unwrap(), b.vault(&y).unwrap());
    assert_eq!(x.index, y.index);
    for i in 0..2 {
        assert_ne!(x.terms.claim_outputs[i], y.terms.claim_outputs[i]);
        assert_ne!(x.terms.refund_outputs[i], y.terms.refund_outputs[i]);
    }
}
