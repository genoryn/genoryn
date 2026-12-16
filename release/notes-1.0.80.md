Genoryn Krypton 1.0.80 fixes the order book layout in the desktop wallet.

### Desktop exchange

The desktop wallet keeps every number together and shows USD and BTC totals on separate lines. When the table no longer fits, each offer switches to a compact card with labelled values and a Buy or Sell button. The website also keeps pending swap amounts and controls readable on narrow screens.

The exchange distinguishes the reference price, the recent median and the latest completed swap. It explains when low confidence and a lack of qualifying two-sided liquidity hold the reference steady. The website refreshes the header and the order book together.

These display changes leave price calculations, fees and swap execution unchanged.

### Downloads

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.80/genoryn-krypton-1.0.80-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.80/genoryn-extension-1.0.80.zip) · [All downloads](https://genoryn.io/download)

Android and the extension focus on payments. Use the desktop wallet to trade. Back up the wallet before updating and update an unpacked extension in place. Android may ask for confirmation to install the update. The Play bundle is for future submission.

[macOS preview 1.0.79](https://github.com/genoryn/genoryn/blob/main/docs/macos.md) remains a separate download with its own signature. This source release integrates the Mac wallet, its verified node handoff and shared public reads. Those Mac-specific features are not enabled on Windows or Linux.

The node, miner and command-line wallet are unchanged from signed 1.0.71. Consensus and transaction rules are unchanged. The [Hive OS guide](https://genoryn.io/mining#hiveos) links to the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the project’s pinned public key before checking these file hashes.

```text
{{SUMS}}
```
