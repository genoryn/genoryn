//! Public, local launch fixtures. These tests never instantiate a Mainnet store.
#![forbid(unsafe_code)]

use krypton_core::{
    Block, BlockHeader, Network, address, consensus, difficulty, emission, params, types,
};
use krypton_crypto::hash::tagged;
use krypton_zk::layout;

const LAUNCH_LABEL: &[u8] = b"KryptoHash-v1|StarkSpend-v1|X25519-MLKEM1024|LWMA-90|Shares-v1";

#[test]
fn catalogue_matches_the_frozen_launch() {
    assert_eq!(krypton_agility::GENESIS_LABEL.as_bytes(), LAUNCH_LABEL);
    assert_eq!(
        krypton_agility::MAINNET_GENESIS,
        "3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3"
    );
    krypton_agility::check_mainnet_genesis().unwrap();
}

#[test]
fn mainnet_launch_transcript_and_genesis_are_frozen() {
    // Reconstruct the documented bytes independently of ChainParams, anchor_bytes
    // and tagged_parts. The anchor hash is lower-case ASCII, not decoded bytes.
    let mut anchor = 974_438_u64.to_le_bytes().to_vec();
    anchor.extend_from_slice(b"00000000000000000001075275c9ea6c90ce99dd94214d855d2b726fb173bed9");
    let parts: &[&[u8]] = &[
        b"genoryn-krypton-mainnet-1",
        b"Genoryn Krypton: money that outlives its makers. Quantum-resistant, private, unowned.",
        &anchor,
        &500_000_000_u64.to_le_bytes(),
        &2_100_000_u64.to_le_bytes(),
        &2_100_000_000_000_000_u64.to_le_bytes(),
        &100_u64.to_le_bytes(),
        &360_u64.to_le_bytes(),
        &32_u128.to_le_bytes(),
        &32_u64.to_le_bytes(),
        &8_u128.to_le_bytes(),
        &4_u128.to_le_bytes(),
        LAUNCH_LABEL,
    ];
    let mut transcript = Vec::new();
    for part in parts {
        transcript.extend_from_slice(&(part.len() as u64).to_le_bytes());
        transcript.extend_from_slice(part);
    }
    let expected = tagged("Krypton/genesis/v1", &transcript);
    assert_eq!(
        hex::encode(expected),
        "742740c757a2ffdd415d191808ed9010b5e9be8fa26e1264219fc7966977d7a5"
    );
    let p = Network::Mainnet.params();
    assert_eq!(p.genesis_prev(), expected);
    let genesis = consensus::genesis_block(&p);
    let header = &genesis.header;
    assert_eq!(header.prev, expected);
    assert_eq!(header.height, 0);
    assert_eq!(header.timestamp, 1_793_738_591);
    assert_eq!(header.difficulty, 6_000_000_000);
    assert_eq!(header.version, 1);
    assert_eq!(header.nonce, 0);
    assert_eq!(
        hex::encode(header.note_root),
        "e75e83b72f0453e3fd3f824151219d26d1283fc46732aa14e2f87e1c4088f91d"
    );
    assert_eq!(
        hex::encode(header.pow_hash()),
        "ffffff5b6d9c6392dbe72747c478a6875ac188fdc74414a432da5dca3782dec7"
    );
    assert_eq!(header.to_bytes().len(), 332);
    assert_eq!(
        BlockHeader::from_bytes(&header.to_bytes()).unwrap(),
        *header
    );
    assert!(genesis.shares.is_empty() && genesis.txs.is_empty());
    assert_eq!(Block::from_bytes(&genesis.to_bytes()).unwrap(), genesis);
    assert_eq!(
        hex::encode(genesis.hash()),
        "3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3"
    );
}

#[test]
fn networks_and_existing_activation_boundaries() {
    let main = Network::Mainnet.params();
    assert_eq!(main.network.id(), 1);
    assert_eq!(main.magic, *b"GKM1");
    assert_eq!(main.address_prefix, "gnr");
    assert_eq!((main.lock_height, main.assets_height), (3_300, u64::MAX));
    assert_eq!((main.coinbase_maturity, main.payout_interval), (100, 360));
    // Checkpoint policy is separate from the genesis and validity rules.
    let cp = main.checkpoint.unwrap();
    assert_eq!(cp.height, 31_000);
    assert_eq!(
        cp.hash,
        "20751b098fcdda933e0402f3ffb684a58aa170272b38d3c16fcb457cc9080c02"
    );
    assert_eq!(cp.difficulty, 93_659_651_008);
    assert_eq!(cp.work, 1_842_849_811_280_578);
    let test = Network::Testnet.params();
    assert_eq!((test.network.id(), test.magic), (2, *b"GKT1"));
    assert_eq!((test.lock_height, test.assets_height), (u64::MAX, u64::MAX));
    assert_eq!(
        hex::encode(consensus::genesis_block(&test).hash()),
        "d9579c11d65bfb3ea8f38de84e9cd309cfc071402ca81f4b43370e4a278be877"
    );
    let dev = Network::Devnet.params();
    assert_eq!((dev.network.id(), dev.magic), (3, *b"GKD1"));
    assert_eq!((dev.lock_height, dev.assets_height), (0, 0));
    assert!(dev.seeds.is_empty());
    assert_eq!(
        hex::encode(consensus::genesis_block(&dev).hash()),
        "0a9f15b437fc8e12fa60bf509a8d06e13052c634ee0ea03d120b522e3fb26394"
    );
}

#[test]
fn encodings_proof_shape_and_limits() {
    assert_eq!(types::HEADER_VERSION, 1);
    assert_eq!(types::HEADER_LEN, 332);
    assert_eq!(
        (
            types::TX_VERSION,
            types::TX_VERSION_LOCK,
            types::TX_VERSION_ASSET
        ),
        (1, 2, 3)
    );
    assert_eq!(address::ADDRESS_VERSION, 2);
    assert_eq!(
        (
            types::MEMO_LEN,
            types::NOTE_PLAINTEXT_LEN,
            types::NOTE_CIPHERTEXT_LEN
        ),
        (128, 168, 1784)
    );
    assert_eq!(
        (
            params::MAX_PROOF_BYTES,
            params::MAX_TX_BYTES_V1,
            params::MAX_TX_BYTES,
            params::MAX_BLOCK_BYTES
        ),
        (150 << 10, 160 << 10, 320 << 10, 4 << 20)
    );
    assert_eq!(
        (
            layout::DEPTH,
            layout::ROUNDS,
            layout::TRACE_LEN,
            layout::RANDOM_ROWS
        ),
        (40, 7, 512, 192)
    );
    assert_eq!(
        (layout::WIDTH, layout::WIDTH_V2, layout::RANGE_BITS),
        (149, 152, 60)
    );
    assert_eq!(
        (
            params::ANCHOR_WINDOW,
            params::MEDIAN_TIME_WINDOW,
            params::MAX_FUTURE_DRIFT
        ),
        (2_880, 11, 300)
    );
}

#[test]
fn block_work_share_windows_and_issuance() {
    let p = Network::Mainnet.params();
    assert_eq!(p.pow.cache_items, 1 << 18);
    assert_eq!(
        (
            p.pow.dataset_init_bytes,
            p.pow.dataset_growth_bytes,
            p.pow.dataset_max_bytes
        ),
        (2 << 30, 4 << 20, 12 << 30)
    );
    assert_eq!(
        (
            krypton_pow::EPOCH_LENGTH,
            krypton_pow::ACCESSES,
            krypton_pow::DATASET_PARENTS,
            krypton_pow::CACHE_ROUNDS
        ),
        (16_384, 64, 64, 3)
    );
    assert_eq!((difficulty::WINDOW, difficulty::TARGET_SPACING), (90, 60));
    assert_eq!(
        (
            params::SHARE_RATIO,
            params::SHARE_WINDOW,
            params::POOL_SPREAD,
            params::MAX_SHARE_WEIGHT
        ),
        (32, 32, 8, 4)
    );
    assert_eq!(
        (params::MAX_SHARES_PER_BLOCK, params::MAX_PAYOUTS_PER_BLOCK),
        (256, 64)
    );
    for d in [1, 31, 32, 33, p.initial_difficulty, u128::MAX] {
        assert_eq!(krypton_pow::work(d), d);
        assert_eq!(krypton_core::reward::share_difficulty(d), (d / 32).max(1));
    }
    assert_eq!(emission::COIN, 100_000_000);
    assert_eq!(emission::subsidy(0), 0);
    assert_eq!(emission::issued_through(0), 0);
    for epoch in 0..64 {
        let height = epoch * 2_100_000 + 1;
        let expected = 500_000_000_u64 >> epoch;
        assert_eq!(emission::subsidy(height), expected);
        assert_eq!(
            emission::issued_through(height) - emission::issued_through(height - 1),
            expected
        );
    }
    assert_eq!(emission::last_subsidy_height(), 60_900_000);
    // Integer halvings leave a small gap below the nominal cap.
    assert_eq!(emission::issued_through(u64::MAX), 2_099_999_972_700_000);
    assert!(emission::issued_through(u64::MAX) <= emission::MAX_SUPPLY);
}
