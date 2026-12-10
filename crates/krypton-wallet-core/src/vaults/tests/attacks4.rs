//! Attacks of the final review, each written before its fix.

use super::*;

fn local(chain: &Chain) -> Local<'_> {
    Local {
        chain,
        pool: RefCell::new(vec![]),
    }
}

/// (1) With the open and the dormant lists full, one more valuable transfer must not drop
/// an open vault for good, and a real vault refused meanwhile is taken in once the flood
/// is claimed back, and pays at its date.
#[test]
fn a_full_dormant_list_never_drops_an_open_vault() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let to = victim.address();
    // Each in a block of its own, so the attacker's change is spendable for the next.
    let make = |a: &mut Wallet, value: u64, date: u64| {
        let mut s = spec(VaultKind::Transfer, value, date);
        s.recipient = Some(to.clone());
        let id = a
            .create_vault(&src, &s, None, None, Funding::Notes)
            .unwrap()
            .1;
        mine(&src, &other);
        sync(&mut [a], &src);
        id
    };
    let h = make(&mut attacker, 5_000_000, tip + 40);
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    let mut flood = Vec::new();
    for k in 0..MAX_INCOMING as u64 - 1 {
        flood.push(make(&mut attacker, 5_000_001 + k, tip + 300));
    }
    for _ in 0..MAX_DORMANT {
        flood.push(make(&mut attacker, MIN_VALUE, tip + 300));
    }
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    flood.push(make(&mut attacker, 5_000_100, tip + 300));
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(
        victim.vault(&h).is_some_and(|v| v.is_open()),
        "an open vault is never dropped"
    );
    let real = make(&mut attacker, 2_000_000, tip + 40);
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    assert!(
        victim.vault(&real).is_none(),
        "refused while both lists are full"
    );
    assert!(
        victim
            .vaults()
            .refused
            .iter()
            .any(|r| hex::encode(r.cm) == real)
    );
    // One more than can be recorded: every block from it is looked at again.
    let late = make(&mut attacker, 1_500_000, tip + 40);
    sync(&mut [&mut victim], &src);
    assert!(victim.vault(&late).is_none() && victim.vaults().missed_from.is_some());
    for id in &flood {
        attacker.vault_cancel(&src, id, None).unwrap();
    }
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    for id in [&real, &late] {
        assert!(
            victim
                .vault(id)
                .is_some_and(|v| v.is_open() && v.position.is_some()),
            "a vault refused during the flood is taken in after it"
        );
    }
    assert!(victim.vaults().missed_from.is_none());
    mine_until(&src, &other, tip + 41);
    sync(&mut [&mut victim], &src);
    let b0 = victim.balance().total;
    for id in [&h, &real, &late] {
        victim.vault_refund(&src, id).unwrap();
    }
    mine(&src, &other);
    sync(&mut [&mut victim], &src);
    assert_eq!(
        victim.balance().total,
        b0 + 5_000_000 + 2_000_000 + 1_500_000 - 3 * SPEND_FEE
    );
}

/// (3) A removed vault forgets chain facts in a reorganisation or reset like the others,
/// so a restored one carries none that are stale.
#[test]
fn a_removed_vault_is_rolled_back_too() {
    let dir = tempfile::tempdir().unwrap();
    let chain = Chain::open(&dir.path().join("chain"), Network::Devnet).unwrap();
    let (mut attacker, mut victim, _) = two_wallets(dir.path(), &chain);
    let src = local(&chain);
    let other = wallet(dir.path(), "o2", &keys::new_mnemonic()).address();
    let tip = chain.tip().height();
    let mut s = spec(VaultKind::Transfer, 3_000_000, tip + 200);
    s.recipient = Some(victim.address());
    let (_, id) = attacker
        .create_vault(&src, &s, None, None, Funding::Notes)
        .unwrap();
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    attacker.vault_cancel(&src, &id, None).unwrap();
    mine(&src, &other);
    sync(&mut [&mut attacker, &mut victim], &src);
    let spent = victim.vault(&id).unwrap().spent_height.unwrap();
    victim.vault_forget(&id).unwrap();
    victim.vault_rollback(spent - 1, u64::MAX, false);
    let v = &victim.vaults().removed[0];
    assert!(
        v.spent_height.is_none() && v.path.is_none(),
        "the spend above the fork is forgotten"
    );
    victim.vault_rollback(0, 0, true);
    let v = &victim.vaults().removed[0];
    assert!(
        v.height.is_none() && v.position.is_none() && v.nf.is_none(),
        "a reset forgets where it stands"
    );
}

/// (4) Six words of the list in an evident order are refused: a progression of positions,
/// all close together, or sorted.
#[test]
fn ordered_list_words_are_refused() {
    for weak in [
        "abandon able above absorb absurd access",
        "arrive craft fiscal laptop penalty siege",
        "liar leader loop large link legend",
        "account chat claim idle romance when",
        "when romance idle claim chat account",
    ] {
        assert!(word_problem(weak).is_some(), "{weak}");
    }
    for ok in [
        "orbit coral lamp river stone violin",
        "anchor wisdom velvet harbor quote engine",
        "abandon ability orbit coral lamp river",
    ] {
        assert_eq!(word_problem(ok), None, "{ok}");
    }
    for _ in 0..200 {
        assert_eq!(word_problem(&suggest_word()), None);
    }
}
