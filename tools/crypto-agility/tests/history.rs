//! Version inventory deliberately does not accept or reject chain state.
#![forbid(unsafe_code)]
use krypton_agility::{Error, inspect_block, inspect_light_headers};
use krypton_core::{Network, consensus::genesis_block, mmr::MmrProof};
use krypton_light::{FlyProof, FlySample};

#[test]
fn genesis_is_network_bound_and_every_share_version_is_checked() {
    let n = Network::Devnet;
    let mut block = genesis_block(&n.params());
    assert_eq!(inspect_block(n, &block), Ok(()));
    assert_eq!(
        inspect_block(Network::Mainnet, &block),
        Err(Error::WrongGenesis)
    );
    block.header.height = 5;
    let mut share = block.header.clone();
    share.height = 3;
    block.shares.push(share);
    assert_eq!(inspect_block(n, &block), Ok(()));
    block.shares[0].version = u32::MAX;
    assert_eq!(inspect_block(n, &block), Err(Error::UnsupportedHeader));
}

#[test]
fn inventory_checks_tip_recent_and_sampled_headers_individually() {
    let n = Network::Devnet;
    let g = genesis_block(&n.params());
    let mut h = g.header.clone();
    h.height = 1;
    let mut tip = h.clone();
    tip.height = 2;
    // Only the header formats are under test. The mock MMR path isn't proof of work.
    let trace = FlyProof {
        tip,
        recent: vec![h],
        samples: vec![FlySample {
            header: g.header,
            proof: MmrProof {
                leaves: 2,
                leaf_index: 0,
                siblings: vec![],
                peaks: vec![],
                peak_index: 0,
            },
        }],
    };
    assert_eq!(inspect_light_headers(n, &trace), Ok(()));
    assert_eq!(
        inspect_light_headers(Network::Testnet, &trace),
        Err(Error::WrongGenesis)
    );
    for segment in 0..3 {
        let mut other = trace.clone();
        let h = match segment {
            0 => &mut other.tip,
            1 => &mut other.recent[0],
            _ => &mut other.samples[0].header,
        };
        h.version = 0;
        assert_eq!(
            inspect_light_headers(n, &other),
            Err(Error::UnsupportedHeader)
        );
    }
}
