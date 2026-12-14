Genoryn Krypton 1.0.73 improves daily use of the Android and desktop wallets.

- **Android light wallet.** The app verifies compact payment data locally and saves progress between sessions. A restored wallet may need to check older payments to recover its history. The phone does not run a full node.
- **Payment confirmation.** Set up biometrics for each wallet. Review the recipient, amount and fee before confirming with a supported fingerprint or face sensor. The wallet password remains available.
- **Android design.** A smaller Genoryn mark, a clearer unlock screen, a theme switch in the upper right and an optional startup sound.
- **Desktop.** The amount and GNR stay together. Open the swap section for details about unfinished swaps. Existing update safeguards still apply.

[Download the latest Android APK](https://github.com/genoryn/genoryn/releases/latest/download/genoryn-krypton-android.apk) for 64-bit Android 9 or later. Install over the existing direct APK. Android may request installation confirmation. The separate Play AAB is for store submission only. It does not indicate Google Play publication.

The node, miner and command-line wallet remain byte-for-byte identical to signed 1.0.71. Network consensus and transaction rules are unchanged.

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` against the project's pinned public key before checking these file hashes.

```text
{{SUMS}}
```
