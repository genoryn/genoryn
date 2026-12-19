# Genoryn Krypton 1.0.86 on macOS

[Universal DMG](https://github.com/genoryn/genoryn/releases/download/v1.0.86/GenorynKrypton-1.0.86-macOS-Universal.dmg) · [Universal ZIP](https://github.com/genoryn/genoryn/releases/download/v1.0.86/GenorynKrypton-1.0.86-macOS-Universal.zip) · [Release and checksums](https://github.com/genoryn/genoryn/releases/tag/v1.0.86)

This preview supports macOS 14 and later on Apple silicon and Intel. It includes the desktop wallet, Exchange, Quick Swap, the node and the command-line wallet. **There is no miner.** The Mac interface shares the desktop wallet's Rust engine and uses a private WebKit window. Bitcoin swaps require an active wallet and a working Bitcoin connection. Finish your swaps before quitting or updating.

![Exchange from the signed macOS package, rendered in WebKit with sample data](../website/assets/shots/macos-market-v1.0.86.png)

## Verify before opening

This preview uses ad hoc code signatures and a separate Genoryn release signature. It has no Apple Developer ID or Apple notarization. macOS may prevent it from opening. Keep Gatekeeper enabled. If you cannot verify the release or macOS reports damage or malware, stop. See [Apple's guidance for downloaded apps](https://support.apple.com/en-us/102445).

1. Download either the DMG or the ZIP, plus [SHA256SUMS-macOS](https://github.com/genoryn/genoryn/releases/download/v1.0.86/SHA256SUMS-macOS) and [SHA256SUMS-macOS.sig](https://github.com/genoryn/genoryn/releases/download/v1.0.86/SHA256SUMS-macOS.sig). Use all three files from the same release.
2. Use the [Mac public key](macos-release-key.pub) from a trusted checkout. The SHA-256 fingerprint of the decoded public key is `dbc5517c68c5307a5c36a8b44a0da75df998968a38c4b5ab6b231707fc148cd6`. Confirm the key independently before trusting your first download.
3. Put the three downloads in `../Release` relative to your trusted checkout. Run the commands below from the checkout. Use `ext=zip` if you chose the ZIP. Continue only if the hybrid signature verifies and the file check prints `OK`.

```sh
(
  set -e
  ext=dmg
  cargo build --locked --release -p krypton-release
  target/release/krypton-release verify docs/macos-release-key.pub ../Release/SHA256SUMS-macOS ../Release/SHA256SUMS-macOS.sig
  cd ../Release
  file="GenorynKrypton-1.0.86-macOS-Universal.$ext"
  awk -v file="$file" '$2 == file { print }' SHA256SUMS-macOS | shasum -a 256 -c -
)
```

4. Open the DMG and drag Genoryn Krypton into Applications. Alternatively, extract the ZIP and move the app there. Install one copy. Updates are manual.
5. Use a new empty wallet for testing. Record recovery words offline. Never share them or keep a screenshot of them. Wallet data normally lives in `~/.genoryn-krypton/mainnet`. Back up before updating. Never run a second copy against the same files.

## Reading the two status indicators

- **Wallet** shows the current source and whether the wallet's verified block agrees with the reported chain tip. Light mode checks headers, work and proofs locally. A syncing wallet needs more time even if the node is ready.
- **Full node** tracks the background process separately. On a fresh mainnet installation with at least 5 GiB free and no proxy the node starts automatically. Incoming peers and router port mapping require opt-in. Choose Light in Your node to stop it. An explicit choice is saved.
- The wallet waits for the node to catch up to the verified wallet block and the known network tip. It checks the network, genesis, block hashes and inclusion proofs for older anchors. Unavailable or conflicting local sources send the next read back to the configured light source. A single public source can withhold data. Local verification does not guarantee availability.
- Both modes share one encrypted wallet. Switching never initiates a payment. A confirmed payment is bound to its wallet, exact fee, merge limit and confirmation ID. If the relay response is lost, the core can rebroadcast the same signed bytes. **Check History before authorizing another payment.**
- Tor routing takes priority. The wallet needs a working Tor installation for Tor mode. The package does not ship a Tor executable. Fully private mode keeps the node off. In the explicit private mode that allows a node, its peers can see the node's network address. The wallet still uses its proxied source.
- In [Exchange](market-depth.md), **Sell now** shows the highest bid and funded BTC available across online bids. **Buy now** shows the lowest ask, the GNR for sale at reference value and the BTC sellers request. Market cap uses issued GNR and the reference price. Last swap shows a completed trade.
- The two summaries above **Buy all** and **Sell all** cover online, backed offers across pages with more than 15 minutes remaining and at least 10,000 satoshis per offer. Check the live quote and fees before confirming. Sorting and pagination never change the totals.

## Building from the release tag

Check out [v1.0.86](https://github.com/genoryn/genoryn/tree/v1.0.86) to build the Mac wallet from the same sources as the other platforms. The commands below use Xcode, its command-line tools, stable Rust 1.98 and Python 3. Keep build tools outside the distributed app.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
export CARGO_TARGET_DIR="$PWD/target/mac"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
for arch in aarch64 x86_64; do
  cargo build --locked --release --target "$arch-apple-darwin" -p krypton-wallet -p kryptond -p krypton-wallet-cli
done
python3 apps/krypton-wallet/macos/test_devnet.py "$CARGO_TARGET_DIR/$(uname -m | sed s/arm64/aarch64/)-apple-darwin/release"
apps/krypton-wallet/macos/package.sh target/mac-packages
```

The Devnet integration check uses temporary directories and two node processes. It needs the default Devnet RPC port free. The wallet-core tests include a separate payment with a simulated lost acknowledgement and real Devnet proofs.

## Signing on the release Mac

Build the signing tool from reviewed sources and keep it outside the package. Its Rust signing library is linked statically. The private seed stays in the release Mac's Keychain and the signing process. The `create` operation is for initial key setup only. Do not generate a replacement for an established key or put secret material in the repository.

```sh
unset CARGO_TARGET_DIR RUSTFLAGS
cargo rustc --locked --release -p krypton-release --lib --crate-type staticlib
swiftc apps/krypton-wallet/macos/Sign.swift target/release/libkrypton_release.a -o target/genoryn-sign
codesign -f -s - --options runtime --timestamp=none target/genoryn-sign
target/genoryn-sign sign target/mac-packages/SHA256SUMS-macOS
```

Verify the signature against the pinned public key before publication. The Mac manifest and its detached signature are independent of the signed Windows, Linux and mobile artifacts. Website builds with the release verifier check the pinned Mac manifest in `release/macos/1.0.86`.
