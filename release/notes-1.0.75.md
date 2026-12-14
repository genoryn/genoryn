Genoryn Krypton 1.0.75 updates the Android wallet and corrects the Hive OS installation instructions.

- **Android launcher**. The G is smaller and centered with more room at the edges on standard and themed icons.
- **Network fees**. Review all eight decimal places when sending GNR. Transaction details show recorded fees in GNR and whole krypton. The total debited already includes the fee. The amount charged by the network has not changed.
- **Wallet sounds**. Hear distinct tones on opening, leaving, locking, unlocking and successful sends. Use Settings → Wallet sounds to preview or mute them. Silent mode and Do Not Disturb are respected.

[Download the signed Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.75/genoryn-krypton-1.0.75-android.apk) for Android 9+ on 64-bit ARM or x86 devices. Install over the existing direct APK. Android may ask you to confirm installation. The Play bundle is for future store submission.

### Hive OS

Use the [1.0.71 custom miner archive](https://github.com/genoryn/genoryn/releases/download/v1.0.71/genoryn-1.0.71.tar.gz) and its [own signed checksums](https://github.com/genoryn/genoryn/releases/tag/v1.0.71). Working Flight Sheets need no change for this wallet update. See the [installation guide](https://genoryn.io/mining#hiveos).

The node, miner and command-line wallet remain byte-for-byte identical to signed 1.0.71. Consensus and transaction rules are unchanged. Version 1.0.74 was a local Android build.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` against the project's pinned public key before checking these file hashes.

```text
{{SUMS}}
```
