//! Devnet-only rehearsal. The extra proof condition is a test fixture, not
//! KryptoHash v2. The real block validator, PoW, share accounting, work and
//! redb fork choice still run on every branch. No schedule ships in a client.
#![forbid(unsafe_code)]
use krypton_agility::Profile;
use krypton_core::{Block, BlockHeader, Network, consensus, reward};
use krypton_crypto::{field::digest_to_bytes, hash::tagged, rescue};
use krypton_store::{Chain, Outcome};
use tempfile::tempdir;

const BOUNDARY: u64 = 4;
const NOW: u64 = 1_794_000_000;

// An additional bit of domain-separated work is a strict subset of v1.
// It exercises a change in validity without inventing a production algorithm.
fn extra_work(header: &BlockHeader) -> bool {
    tagged("TestOnly/devnet/additional-work/v2", &header.hash())[0] & 1 == 0
}

fn eligible(network: Network, header: &BlockHeader) -> bool {
    network == Network::Devnet
        && Profile::at(network, header.height)
            .check_header_version(header.version)
            .is_ok()
        && (header.height < BOUNDARY || extra_work(header))
}

fn admit(chain: &Chain, b: &Block) -> Option<Outcome> {
    let network = chain.params.network;
    if !eligible(network, &b.header) || !b.shares.iter().all(|s| eligible(network, s)) {
        return None;
    }
    chain.process_block(b, NOW).ok()
}

fn mine(c: &Chain, seed: u64, shares: Vec<BlockHeader>, extra: bool) -> Block {
    assert_eq!(c.params.network, Network::Devnet);
    let owner = digest_to_bytes(&rescue::SpendKeys::from_sk(rescue::scalar(seed)).owner);
    let mut b = c
        .template(owner, shares, vec![], c.tip().header.timestamp + 60)
        .unwrap();
    let input = b.header.pow_hash();
    for nonce in 0..100_000 {
        b.header.nonce = nonce;
        if extra_work(&b.header) == extra
            && c.pow
                .verify(b.header.height, &input, nonce, b.header.difficulty)
        {
            return b;
        }
    }
    panic!("bounded Devnet fixture search exhausted");
}

fn grow(c: &Chain, seed: u64) -> Block {
    let b = mine(c, seed, vec![], c.tip().height() + 1 >= BOUNDARY);
    assert_eq!(admit(c, &b), Some(Outcome::Connected { reorg_depth: 0 }));
    b
}

#[test]
fn strict_upgrade_and_pre_boundary_share_use_their_own_heights() {
    let d = tempdir().unwrap();
    let c = Chain::open(d.path(), Network::Devnet).unwrap();
    grow(&c, 1);
    grow(&c, 1);
    let share = mine(&c, 9, vec![], false).header;
    grow(&c, 1);
    assert_eq!(share.height, BOUNDARY - 1);
    assert!(eligible(Network::Devnet, &share));
    assert!(!eligible(Network::Mainnet, &share));
    assert!(!eligible(Network::Testnet, &share));
    let before = c.tip();
    let old_only = mine(&c, 1, vec![share.clone()], false);
    assert_eq!(old_only.header.height, BOUNDARY);
    assert!(!extra_work(&old_only.header));
    assert_eq!(admit(&c, &old_only), None);
    assert_eq!(c.tip().hash, before.hash);
    let b = mine(&c, 1, vec![share.clone()], true);
    assert!(admit(&c, &b).is_some());
    assert_eq!(c.share_height(&share.hash()).unwrap(), Some(BOUNDARY));
    assert_ne!(reward::share_difficulty(share.difficulty), 0);
    consensus::check_share_pow(&c.pow, &share).unwrap();
    // The same old-only block is valid on an unmodified replay of the prefix.
    let d2 = tempdir().unwrap();
    let plain = Chain::open(d2.path(), Network::Devnet).unwrap();
    for h in 1..BOUNDARY {
        let old = c.block_at(h).unwrap().unwrap();
        plain.process_block(&old, NOW).unwrap();
    }
    plain.process_block(&old_only, NOW).unwrap();
    assert_eq!(plain.tip().hash, old_only.hash());
}

#[test]
fn competing_branches_replay_and_reopen_across_activation() {
    let (da, db, dc) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let a = Chain::open(da.path(), Network::Devnet).unwrap();
    let b = Chain::open(db.path(), Network::Devnet).unwrap();
    for _ in 0..2 {
        let common = grow(&a, 1);
        assert!(admit(&b, &common).is_some());
    }
    let old: Vec<_> = (0..3).map(|_| grow(&a, 2)).collect();
    let new: Vec<_> = (0..5).map(|_| grow(&b, 3)).collect();
    let losing = a.tip();
    assert!(b.tip().work > losing.work);
    let outcomes: Vec<_> = new.iter().map(|block| admit(&a, block).unwrap()).collect();
    assert!(outcomes.contains(&Outcome::Connected { reorg_depth: 3 }));
    assert!(!a.is_main(&losing.hash).unwrap());
    assert_eq!(a.tip().hash, b.tip().hash);
    assert_eq!(a.tip().work, b.tip().work);
    assert_eq!(a.tip().frontier, b.tip().frontier);
    for orphan in old {
        assert!(eligible(Network::Devnet, &orphan.header));
    }
    drop(a);
    let reopened = Chain::open(da.path(), Network::Devnet).unwrap();
    let replay = Chain::open(dc.path(), Network::Devnet).unwrap();
    for h in 1..=b.tip().height() {
        let block = reopened.block_at(h).unwrap().unwrap();
        assert_eq!(block.hash(), b.main_hash(h).unwrap().unwrap());
        assert_eq!(extra_work(&block.header), h >= BOUNDARY);
        assert!(admit(&replay, &block).is_some());
        assert_eq!(replay.payouts_at(h).unwrap(), b.payouts_at(h).unwrap());
    }
    assert_eq!(replay.tip().hash, b.tip().hash);
    assert_eq!(replay.tip().frontier, b.tip().frontier);
}
