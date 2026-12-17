//! Offline compatibility inventory. There is deliberately no file, RPC or activation option.
#![forbid(unsafe_code)]

use krypton_agility::{MAINNET_GENESIS, PURPOSES, Profile, check_mainnet_genesis};
use krypton_core::Network;
use std::process::ExitCode;

fn arguments() -> Option<(Network, u64)> {
    let mut args = std::env::args_os().skip(1);
    let network = Network::parse(args.next()?.to_str()?)?;
    let height = args.next()?;
    let height = height.to_str()?;
    if args.next().is_some() || !height.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((network, height.parse().ok()?))
}

fn main() -> ExitCode {
    let Some((network, height)) = arguments() else {
        eprintln!("Usage: krypton-agility <mainnet|testnet|devnet> <height>");
        return ExitCode::from(2);
    };
    if check_mainnet_genesis().is_err() {
        eprintln!("Mainnet genesis differs from the pinned launch hash. Stop review.");
        return ExitCode::FAILURE;
    }
    let p = Profile::at(network, height);
    println!("Mainnet genesis verified {MAINNET_GENESIS}");
    println!(
        "Offline inventory · {} · height {} · lock spends {} · assets {}",
        p.network().as_str(),
        p.height(),
        p.locks(),
        p.assets()
    );
    println!("Purpose | revision | suite | registered IDs");
    for purpose in PURPOSES {
        let Ok(b) = p.binding_for(purpose) else {
            println!("{purpose:?} | inactive");
            continue;
        };
        print!("{:?} | {} | {} |", b.purpose(), b.revision(), b.suite());
        for &id in b.ids() {
            print!(" {:#06x}", id as u16);
        }
        println!();
    }
    ExitCode::SUCCESS
}
