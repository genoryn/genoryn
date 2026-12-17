//! Offline microbenchmark. Use the same compiler, profile and worker count on
//! both revisions. This exercises Devnet code paths, never a running node.
//! Run with `cargo run --profile test -p krypton-agility --example measure`.
#![forbid(unsafe_code)]

use krypton_core::{
    Network,
    consensus::{self, ParentContext},
    mmr,
    tree::{Frontier, MemTree},
};
use krypton_crypto::{
    field::digest_to_bytes,
    rescue::{SpendKeys, scalar},
};
use krypton_light::{CompactVerifier, decode_compact_list, encode_compact_list};
use krypton_pow::{Dataset, hash_full, header_words, meets_difficulty};
use krypton_store::{Chain, Outcome};
use krypton_zk::{InputWitness, OutputWitness, SpendWitness};
use serde_json::json;
use std::{hint::black_box, time::Instant};

const HASHES: u64 = 100_000;
const BLOCKS: u64 = 48;
const CHECKS: u32 = 64;
const PROOFS: u32 = 3;
const VERIFICATIONS: u32 = 16;

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.0
}

fn spend() -> SpendWitness {
    let mut tree = MemTree::new();
    let mut input = InputWitness {
        sk: scalar(1),
        value: 100,
        rcm: scalar(2),
        pos: 0,
        path: vec![],
        dummy: false,
        lock: false,
    };
    let pos = tree.append(input.commitment());
    input.path = tree.path(pos);
    let owner = SpendKeys::from_sk(scalar(3)).owner;
    SpendWitness {
        inputs: [input, InputWitness::dummy()],
        outputs: [
            OutputWitness {
                owner,
                value: 60,
                rcm: scalar(4),
            },
            OutputWitness {
                owner,
                value: 39,
                rcm: scalar(5),
            },
        ],
        root: tree.root(),
        fee: 1,
        mint: 0,
        sighash: scalar(6),
        asset: None,
    }
}

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let chain = Chain::open(dir.path(), Network::Devnet).unwrap();
    let open_ms = elapsed_ms(start);
    let owner = digest_to_bytes(&SpendKeys::from_sk(scalar(7)).owner);
    let start = Instant::now();
    let dataset = Dataset::generate(&chain.params.pow, &chain.pow.cache(0), 1);
    let dataset_ms = elapsed_ms(start);
    let words = header_words(&chain.genesis.header.pow_hash());
    // Exclude dataset construction and the initial cache warm-up.
    for nonce in 0..1_000 {
        black_box(hash_full(&dataset, &words, nonce));
    }
    let start = Instant::now();
    for nonce in 0..HASHES {
        black_box(hash_full(&dataset, &words, nonce));
    }
    let hashes_per_s = HASHES as f64 / start.elapsed().as_secs_f64();

    // Mine on the temporary Devnet only, with reproducible 60-second timestamps.
    // Report validation and storage separately from nonce search.
    let mut process_ms = 0.0;
    let mut check_ms = 0.0;
    let mut full_bytes = 0;
    for height in 1..=BLOCKS {
        let now = chain.params.genesis_time + 60 * height;
        let mut block = chain.template(owner, vec![], vec![], now).unwrap();
        let header = &mut block.header;
        let words = header_words(&header.pow_hash());
        header.nonce = (0..1_000_000)
            .find(|&n| meets_difficulty(&hash_full(&dataset, &words, n), header.difficulty))
            .expect("bounded Devnet nonce search");
        full_bytes += block.to_bytes().len();
        if height == 1 {
            let tip = chain.tip();
            let view = chain.view().unwrap();
            let context = ParentContext {
                parent: &tip.header,
                history: &[(tip.header.timestamp, tip.header.difficulty)],
                frontier: &tip.frontier,
                mmr_root: mmr::root(&view, tip.mmr_leaves()),
                matured: vec![],
            };
            let validate = || {
                consensus::check_block(&chain.params, &chain.pow, &view, &context, &block, now)
                    .unwrap()
            };
            black_box(validate());
            let start = Instant::now();
            for _ in 0..CHECKS {
                black_box(validate());
            }
            check_ms = elapsed_ms(start) / f64::from(CHECKS);
        }
        let start = Instant::now();
        let result = chain.process_block(&block, now).unwrap();
        process_ms += elapsed_ms(start);
        assert_eq!(result, Outcome::Connected { reorg_depth: 0 });
    }
    let tip = chain.tip();
    drop(chain);
    let start = Instant::now();
    let chain = Chain::open(dir.path(), Network::Devnet).unwrap();
    let reopen_ms = elapsed_ms(start);
    assert_eq!(tip.hash, chain.tip().hash);
    assert_eq!(tip.frontier, chain.tip().frontier);
    let start = Instant::now();
    for height in 1..=BLOCKS {
        black_box(chain.block_at(height).unwrap().unwrap());
    }
    let read_ms = elapsed_ms(start);
    let compact: Vec<_> = (1..=BLOCKS)
        .map(|height| chain.compact_block(height).unwrap().unwrap())
        .collect();
    let stream = encode_compact_list(&compact);
    let start = Instant::now();
    let mut light = CompactVerifier::new(chain.genesis.header.clone(), Frontier::new()).unwrap();
    for b in decode_compact_list(&stream).unwrap() {
        light
            .check_header(&chain.params, &chain.pow, &b.header, tip.header.timestamp)
            .unwrap();
        light.verify(&b).unwrap();
    }
    let compact_sync_ms = elapsed_ms(start);
    assert_eq!(light.last.hash(), tip.hash);
    assert_eq!(light.frontier, tip.frontier);

    let witness = spend();
    let mut prove_ms = 0.0;
    let mut verify_ms = 0.0;
    let mut proof_bytes = 0;
    for _ in 0..PROOFS {
        let start = Instant::now();
        let (statement, proof) = krypton_zk::prove(&witness).unwrap();
        prove_ms += elapsed_ms(start);
        proof_bytes += proof.len();
        let start = Instant::now();
        for _ in 0..VERIFICATIONS {
            krypton_zk::verify(&statement, &proof).unwrap();
        }
        verify_ms += elapsed_ms(start);
    }
    println!(
        "{}",
        json!({
            "network": "devnet",
            "height": BLOCKS,
            "tip": hex::encode(tip.hash),
            "hashes": HASHES,
            "dataset_ms": dataset_ms,
            "cpu_hashes_per_s": hashes_per_s,
            "empty_block_verify_ms": check_ms,
            "db_open_ms": open_ms,
            "db_reopen_ms": reopen_ms,
            "verify_and_store_ms_per_block": process_ms / BLOCKS as f64,
            "db_read_ms": read_ms,
            "full_payload_bytes": full_bytes,
            "compact_payload_bytes": stream.len(),
            "compact_sync_ms": compact_sync_ms,
            "prove_ms": prove_ms / f64::from(PROOFS),
            "proof_bytes_mean": proof_bytes as f64 / f64::from(PROOFS),
            "verify_ms": verify_ms / f64::from(PROOFS * VERIFICATIONS),
        })
    );
}
