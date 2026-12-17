//! Test helper for devnet.py, compiled against the candidate libraries.
//! No network or file access. Both input and output are encrypted fixtures.
use krypton_core::Network;
use krypton_crypto::kdf::Argon2Params;
use krypton_wallet_core::Wallet;
use std::io::{Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let password = std::env::var("KRYPTON_WALLET_PASSWORD")?;
    if !password.starts_with("disposable-devnet-") {
        return Err("expected a disposable test password".into());
    }
    let mut encrypted = Vec::new();
    std::io::stdin().take(1 << 22).read_to_end(&mut encrypted)?;
    let (source, _) = Wallet::open_bytes(&encrypted, &password)?;
    if source.network() != Network::Devnet {
        return Err("only Devnet fixtures are allowed".into());
    }
    // Recreate the keys from the words, dropping all history and checkpoints.
    // The harness next syncs this empty wallet against its own node.
    let (restored, mem) = Wallet::create_in_memory(
        &password,
        &source.mnemonic(),
        "",
        Network::Devnet,
        0,
        Argon2Params::TEST,
    )?;
    if restored.address().encode() != source.address().encode()
        || !restored.history().is_empty()
        || !restored.notes().is_empty()
    {
        return Err("restored wallet mismatch".into());
    }
    std::io::stdout().write_all(&mem.bytes())?;
    Ok(())
}
