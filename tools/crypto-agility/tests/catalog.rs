use krypton_agility::{
    Error, PURPOSES, Profile, Purpose, REGISTERED, binding, check_mainnet_genesis, registered,
};
use krypton_core::{Network, types};
use krypton_crypto::AlgorithmId::*;
use proptest::prelude::*;
use std::collections::HashSet;

#[test]
fn all_codes_are_pinned_and_every_other_code_fails_closed() {
    let stable = [
        (1, Rp64_256),
        (2, Sha3_256),
        (3, Blake3),
        (0x101, HybridKemX25519MlKem1024),
        (0x201, HybridSigMlDsa87SlhDsa256s),
        (0x202, MlDsa87),
        (0x301, StarkSpendV1),
    ];
    assert_eq!(REGISTERED.len(), stable.len());
    for (n, id) in stable {
        assert_eq!(n, id as u16);
        assert_eq!(registered(n), Ok(id));
        assert!(PURPOSES.iter().any(|p| binding(*p).ids().contains(&id)));
    }
    for code in 0..=u16::MAX {
        let expected = stable
            .iter()
            .find(|(n, _)| *n == code)
            .map(|(_, id)| *id)
            .ok_or(Error::UnknownId);
        assert_eq!(registered(code), expected);
    }
}

#[test]
fn a_known_algorithm_is_not_a_substitute_for_a_different_purpose() {
    assert_eq!(
        binding(Purpose::Release).check(1, &[0x202]),
        Err(Error::WrongPurpose)
    );
    assert_eq!(binding(Purpose::Release).check(1, &[0x201]), Ok(()));
    assert_eq!(
        binding(Purpose::Release).check(1, &[0xffff]),
        Err(Error::UnknownId)
    );
    assert_eq!(
        binding(Purpose::NoteEncryption).check(1, &[]),
        Err(Error::WrongPurpose)
    );
    assert_eq!(
        binding(Purpose::PeerSession).check(1, &[0x101]),
        Err(Error::WrongPurpose)
    );
    assert_eq!(
        binding(Purpose::Address).check(1, &[0x101]),
        Err(Error::UnsupportedRevision)
    );
    assert!(
        binding(Purpose::SpendProof)
            .check(1, &[0x301, 2, 1])
            .is_err()
    );
    let mut seen = HashSet::new();
    for purpose in PURPOSES {
        let b = binding(purpose);
        assert!(seen.insert(purpose));
        assert_eq!(b.purpose(), purpose);
        assert!(!b.suite().is_empty());
        let ids: Vec<_> = b.ids().iter().map(|&x| x as u16).collect();
        assert_eq!(b.check(b.revision(), &ids), Ok(()));
        for revision in [0, b.revision() - 1, b.revision() + 1, u16::MAX] {
            assert_eq!(b.check(revision, &ids), Err(Error::UnsupportedRevision));
        }
    }
}

#[test]
fn no_mainnet_transition_is_introduced() {
    check_mainnet_genesis().unwrap();
    for (network, height, lock, assets) in [
        (Network::Mainnet, 0, false, false),
        (Network::Mainnet, 3299, false, false),
        (Network::Mainnet, 3300, true, false),
        (Network::Mainnet, 3301, true, false),
        (Network::Mainnet, u64::MAX, true, false),
        (Network::Testnet, u64::MAX, false, false),
        (Network::Devnet, 0, true, true),
    ] {
        let p = Profile::at(network, height);
        assert_eq!(
            (p.network(), p.height(), p.locks(), p.assets()),
            (network, height, lock, assets)
        );
        assert!(p.check_transaction_version(types::TX_VERSION).is_ok());
        assert_eq!(
            p.check_transaction_version(types::TX_VERSION_LOCK).is_ok(),
            lock
        );
        assert_eq!(
            p.check_transaction_version(types::TX_VERSION_ASSET).is_ok(),
            assets
        );
        for v in [0, 4, 255, u16::MAX] {
            assert_eq!(
                p.check_transaction_version(v),
                Err(Error::UnsupportedTransaction)
            );
        }
    }
}

proptest! {
    #[test]
    fn lookup_is_independent_of_tip_or_lookup_order(height in any::<u64>(),tip in any::<u64>(),header in any::<u32>(),tx in any::<u16>()){
        let first=Profile::at(Network::Mainnet,height);
        let _later=Profile::at(Network::Devnet,tip);
        let _fork=Profile::at(Network::Mainnet,tip);
        prop_assert_eq!(first, Profile::at(Network::Mainnet,height));
        prop_assert_eq!(first.check_header_version(header).is_ok(),header==1);
        prop_assert_eq!(first.check_transaction_version(tx).is_ok(),tx==1 || tx==2 && height>=3300);
        prop_assert_eq!(first.locks(),height>=3300);
        prop_assert!(!first.assets());
    }
}

#[test]
fn historical_bindings_require_the_native_feature_at_that_height() {
    for (net, height) in [
        (Network::Mainnet, 3299),
        (Network::Mainnet, 3300),
        (Network::Testnet, 3300),
        (Network::Devnet, 0),
    ] {
        let p = Profile::at(net, height);
        for purpose in PURPOSES {
            let expected = match purpose {
                Purpose::AssetIssuer if net != Network::Devnet => Err(Error::InactiveTransaction),
                Purpose::SwapLock
                    if net == Network::Testnet || (net == Network::Mainnet && height < 3300) =>
                {
                    Err(Error::InactiveTransaction)
                }
                _ => Ok(binding(purpose)),
            };
            assert_eq!(p.binding_for(purpose), expected);
        }
    }
}

#[test]
fn cli_has_no_activation_or_file_mode() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_krypton-agility"))
            .args(args)
            .output()
            .unwrap()
    };
    for bad in [
        &["mainnet", "0", "--activate"][..],
        &["mainnet", "-1"],
        &["mainnet", "18446744073709551616"],
        &["other", "1"],
        &["devnet"],
        &["testnet", ""],
    ] {
        let r = run(bad);
        assert_eq!(r.status.code(), Some(2));
        assert!(r.stdout.is_empty());
    }
    let result = run(&["mainnet", "3300"]);
    assert!(result.status.success());
    let report = String::from_utf8(result.stdout).unwrap();
    assert!(report.contains("lock spends true · assets false"));
    assert!(report.contains("AssetIssuer | inactive"));
    assert!(report.contains("SwapLock | 1 |"));
    assert!(report.contains("0x0201"));
}
