Genoryn Krypton 1.0.72 adds the Android wallet and refreshes the website, desktop wallet and browser extension while preserving the existing colors.

- Android: send and receive GNR, balance and transaction history, wallet creation/restoration, encrypted backups, biometric unlock and the existing ten languages. Android 9 or newer; arm64-v8a and x86_64.
- Multiple wallets: create, restore or import independent wallets and switch between them on Android and in the browser extension. Switching clears prior wallet views and invalidates stale responses; browser payment confirmations are bound to their original wallet.
- Direct Android APK: authenticated update checks and downloads, with Android confirmation before installation. The versioned APK and stable download alias contain identical bytes.
- Separate Google Play build: updates are managed by Google Play, with no APK downloader, installer permission or APK FileProvider. The AAB is provided for store submission; this release does not claim Google Play publication or approval.
- Refined website, desktop wallet and browser extension layouts and loading states. Talks gains an emoji picker.

Consensus and transaction rules are unchanged. Node, miner and command-line wallet binaries are retained byte for byte from signed release 1.0.71; their reported engine version remains 1.0.71 intentionally. Existing wallet functionality and network rules are preserved.

Source commit: `{{COMMIT}}`

The Windows installer keeps its existing signed-update filename. Download the Android APK directly, or use the website's Android download button. `genoryn-krypton-1.0.72-play.aab` is a store upload bundle, not an installable APK.

Every asset below is bound to this release by SHA-256. `SHA256SUMS.sig` authenticates the exact manifest using the existing hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s release key. The public verification key is included as `release-key.pub`.

```text
{{SUMS}}
```
