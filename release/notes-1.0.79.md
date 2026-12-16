Genoryn Krypton 1.0.79 fixes an incorrect node warning and makes it easier to compare offers in the desktop wallet and on the [exchange](https://genoryn.io/exchange).

### Reading the market

- Each side starts with the latest 30 online offers, lowest price first. Choose **All offers** to see older entries. **Show offline offers** puts unavailable makers at the bottom.
- Compare prices and totals in USD when an exchange rate is available. Exact BTC amounts remain visible. **Last swap** shows the latest completed trade separately from the market reference. USD estimates use the current BTC rate.
- A red label and muted text flag prices at least twice the market reference. **No GNR for sale** appears only when the sell side is confirmed empty and a current reference is available.

### Desktop updates and verification

Wallet 1.0.78 can correctly run with the bundled 1.0.71 node. You do not need to reinstall or restore a wallet because of this version difference. The desktop wallet now checks the bundled node version and avoids repeating a verified component update during a pending swap.

New builds use fips204 0.5.1. The [internal system review](https://genoryn.io/review-2026-12-16) covers compatibility tests, the remaining dependency advisory and the limits of proof privacy testing.

### Downloads

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.79/genoryn-krypton-1.0.79-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.79/genoryn-extension-1.0.79.zip) · [All downloads](https://genoryn.io/download)

Android and the extension focus on payments. Use the desktop wallet to trade. Back up the wallet before updating and update an unpacked extension in place. Android may ask for confirmation to install the update. The Play bundle is for future submission.

The node, miner and command-line wallet are unchanged from signed 1.0.71. Consensus and transaction rules are unchanged. The [Hive OS guide](https://genoryn.io/mining#hiveos) links to the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the project’s pinned public key before checking these file hashes.

```text
{{SUMS}}
```
