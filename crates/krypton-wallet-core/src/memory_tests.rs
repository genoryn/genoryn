//! Wallets kept in memory (the browser extension) are the same wallet files.

use super::*;
use krypton_crypto::kdf::Argon2Params;

const PW: &str = "a long test password 1";

#[test]
fn a_wallet_in_memory_is_a_wallet_file() {
    let m = keys::new_mnemonic();
    let (mut w, mem) =
        Wallet::create_in_memory(PW, &m, "", Network::Devnet, 7, Argon2Params::TEST).unwrap();
    assert_eq!(mem.generation(), 1, "saved once when created");
    assert!(w.path().as_os_str().is_empty());
    let addr = w.address().encode();

    // The bytes open on disk as any wallet file does, and back in memory.
    let dir = std::env::temp_dir().join(format!("gk-memwallet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.krypton");
    std::fs::write(&path, mem.bytes()).unwrap();
    let on_disk = Wallet::open(&path, PW).unwrap();
    assert_eq!(on_disk.address().encode(), addr);
    assert_eq!(on_disk.mnemonic().as_str(), m.as_str());
    let (back, mem2) = Wallet::open_bytes(&std::fs::read(&path).unwrap(), PW).unwrap();
    assert_eq!(back.address().encode(), addr);
    assert_eq!(mem2.generation(), 0, "opening writes nothing");
    assert!(Wallet::open_bytes(&mem.bytes(), "the wrong password").is_err());

    // Every save lands in memory; nothing is written next to the empty path.
    w.set_app_data("k", serde_json::json!(1)).unwrap();
    assert_eq!(mem.generation(), 2);
    let (again, _) = Wallet::open_bytes(&mem.bytes(), PW).unwrap();
    assert_eq!(again.app_data("k"), Some(&serde_json::json!(1)));

    // A new password keeps saving into memory, and only it opens the file.
    w.change_password("another long password 2", Argon2Params::TEST)
        .unwrap();
    assert_eq!(mem.generation(), 3);
    assert!(Wallet::open_bytes(&mem.bytes(), PW).is_err());
    assert!(Wallet::open_bytes(&mem.bytes(), "another long password 2").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}
