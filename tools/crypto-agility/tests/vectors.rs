//! Public known-answer vectors captured on f81181e (1.0.81). The fixture
//! below has no actual funds, network access or dependency on user files.
#![forbid(unsafe_code)]

use krypton_core::{
    Network, Transaction,
    address::{self, Address, NotePlain},
    consensus,
    types::{HexHash, NOTE_CIPHERTEXT_LEN, Output, TxKind},
};
use krypton_crypto::{field::digest_to_bytes, hash, rescue};
use krypton_pow::Verifier;
use krypton_wallet_core::keys::{self, Keys};
use proptest::prelude::*;

#[test]
fn primitive_known_answers() {
    assert_eq!(
        hex::encode(hash::tagged("Krypton/genesis/v1", b"")),
        "53df30a956a2d368eb3c8441109344db29a3b5288ca1b0b867dea94630482388"
    );
    let mut bytes = [0; 32];
    hash::shake("test", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], &mut bytes);
    assert_eq!(
        hex::encode(bytes),
        "ffbc65045d1921fa3e289842331510d94b79a89f6c1c3ed47e74d923b7f3570e"
    );
    assert_eq!(
        hex::encode(hash::blake3(b"")),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
}

#[test]
fn krypto_hash_devnet_epoch_vectors() {
    let params = Network::Devnet.params();
    let genesis = consensus::genesis_block(&params);
    let pow = Verifier::new(params.pow, genesis.hash());
    // Synthetic header inputs, not blocks to be submitted. Revisit epoch 0
    // after checking later epochs to catch a verifier using the current tip.
    for (height, expected) in [
        (
            1,
            "ef57d0b3ed042bf2661e7e13597f7d8aedc4531a898bf2e67bbf6a938894539b",
        ),
        (
            16_383,
            "02fc112ba0f4361c784732d9bb3183a2d41fdf75006522dc78a200adbca217f5",
        ),
        (
            16_384,
            "cc7390f92bee46c0e2161e4d3c1462ea974daf47fe5e14208264662b0534efea",
        ),
        (
            32_768,
            "626bf69632cfded2338e5a057da64509671449f2fae80c63b5062c8302fafb35",
        ),
        (
            1,
            "ef57d0b3ed042bf2661e7e13597f7d8aedc4531a898bf2e67bbf6a938894539b",
        ),
    ] {
        let mut header = genesis.header.clone();
        header.height = height;
        let digest = pow.pow_hash(height, &header.pow_hash(), 42);
        assert_eq!(hex::encode(digest), expected);
    }
}

// Deliberately synthetic proof and ciphertext. Structural parsing by itself
// must not be confused with proof verification or acceptance by consensus.
fn codec_fixture() -> Transaction {
    let output = |x| Output {
        cm: [x; 32],
        ciphertext: vec![x; NOTE_CIPHERTEXT_LEN],
    };
    Transaction {
        version: 1,
        kind: TxKind::Transfer,
        anchor: [1; 32],
        nullifiers: [HexHash([2; 32]), HexHash([3; 32])],
        outputs: [output(4), output(5)],
        fee: 1234,
        mint: 0,
        expiry_height: 123_456,
        lock: None,
        proof: vec![6, 7, 8],
        asset: None,
    }
}

#[test]
fn canonical_transfer_bytes_and_proof_binding() {
    let mut tx = codec_fixture();
    let raw = tx.to_bytes();
    assert_eq!(raw.len(), 3_770);
    assert_eq!(Transaction::from_bytes(&raw).unwrap(), tx);
    assert_eq!(
        hex::encode(tx.sighash_bytes()),
        "12ca5e62b2b8b19536c7b150ec8cd609009d18197b644c99ab57c14092e1252f"
    );
    assert_eq!(
        hex::encode(tx.txid()),
        "14519c7fdd21b22f50dbf3fb89c514eecacc25a5686c4c5101e8329da3666947"
    );
    let st = consensus::check_tx_structure(&tx).unwrap();
    assert!(consensus::verify_proof(&tx, &st).is_err());
    let old_id = tx.txid();
    let old_sig = tx.sighash_bytes();
    tx.proof[0] ^= 1;
    assert_ne!(tx.txid(), old_id);
    assert_eq!(tx.sighash_bytes(), old_sig);
    tx.outputs[0].ciphertext[0] ^= 1;
    assert_ne!(tx.sighash_bytes(), old_sig);
    tx.version = u16::MAX;
    assert!(consensus::check_tx_structure(&tx).is_err());
}

#[test]
fn synthetic_legacy_recovery_and_encrypted_note() {
    // BIP-39 all-zero test entropy, deliberately unusable for real funds.
    let fixture = "abandon ".repeat(23) + "art";
    let recover =
        |account| Keys::from_mnemonic(&fixture, "agility-test", Network::Devnet, account).unwrap();
    let keys = recover(0);
    let recipient = keys.address();
    let encoded = recipient.encode();
    assert_eq!(Address::decode(&encoded).unwrap(), recipient);
    assert_eq!(
        hex::encode(hash::tagged("agility/fixture", encoded.as_bytes())),
        "3ddf800a0ee118556606a169b74288798728e9613657e496bbf7b79faaea9602"
    );
    assert_eq!(
        hex::encode(recipient.short_id()),
        "27be3c57ce6ace6285c92b2800eb1bdf07ecf4570c10dbc966fed24e468f01f4"
    );
    assert_eq!(
        hex::encode(recipient.owner_bytes()),
        "721c5d7359430ea11c1af66438a5e6e0b2442e18411dfa756d658f7d7bbe7142"
    );
    assert_eq!(
        hex::encode(hash::tagged(
            "agility/fixture",
            &keys.signing.public_bytes()
        )),
        "11081d69a7d4a2dbcf72d50e3211157c8742c4e698bc6840dceb449f788584ca"
    );
    let note = NotePlain {
        value: 321,
        rcm: rescue::scalar(7),
        memo: address::memo_from_str("synthetic"),
    };
    let (cm, mut ct) = address::encrypt_note(&recipient, &note).unwrap();
    drop(keys);
    let restored = recover(0);
    let other = recover(1);
    assert_eq!(restored.address(), recipient);
    assert_ne!(other.address(), recipient);
    let decrypt = |k: &Keys, ciphertext: &[u8]| {
        address::try_decrypt_note(&k.kem, &k.spend.owner, &cm, ciphertext)
    };
    assert_eq!(decrypt(&restored, &ct), Some(note));
    assert!(decrypt(&other, &ct).is_none());
    ct[NOTE_CIPHERTEXT_LEN - 1] ^= 1;
    assert!(decrypt(&restored, &ct).is_none());
    assert_eq!(
        hex::encode(cm),
        "2323ed2674b331c39a4c81617f7e3b23a4ac135c68578ad96eb17b47b663e3c0"
    );
    let nf = rescue::nullifier(&restored.spend.nk, 13);
    assert_eq!(
        hex::encode(digest_to_bytes(&nf)),
        "6500a16254c90463e7248611f147c22f0d9ce6b4cf75d11570e448a3dcfd0c1a"
    );
    let mut tree = krypton_core::tree::MemTree::new();
    tree.append(krypton_crypto::field::digest_from_bytes(&cm).unwrap());
    assert_eq!(
        hex::encode(digest_to_bytes(&tree.root())),
        "a5dc0c8dda454147079fb93c4b607562a8d25b09f363c3852b6d78f4f45061db"
    );
}

#[test]
fn synthetic_v2_recovery_keeps_public_identity() {
    let phrase = keys::new_mnemonic();
    assert!(!keys::is_legacy(&phrase));
    let recover = || Keys::from_mnemonic(&phrase, "agility-test", Network::Devnet, 0).unwrap();
    let original = recover().address();
    assert_eq!(original, recover().address());
    assert_eq!(
        Address::parse_short(&original.short()).unwrap(),
        (Network::Devnet, original.short_id())
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn transfer_round_trip_and_strict_eof(fee in 0..=1_000_000_u64,
        expiry in any::<u64>(), proof in prop::collection::vec(any::<u8>(), 0..256)) {
        let mut tx=codec_fixture();
        tx.fee=fee;
        tx.expiry_height=expiry;
        tx.proof=proof;
        let mut bytes=tx.to_bytes();
        let decoded = Transaction::from_bytes(&bytes).unwrap();
        prop_assert_eq!(decoded.txid(),tx.txid());
        prop_assert_eq!(decoded,tx);
        prop_assert!(Transaction::from_bytes(&bytes[..bytes.len()-1]).is_err());
        bytes.push(0);
        prop_assert!(Transaction::from_bytes(&bytes).is_err());
    }
}
