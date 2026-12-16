Genoryn Krypton 1.0.81 shows how much buyers offer and what sellers ask across the live GNR/BTC order book.

### Desktop wallet and website

- Buy offers start with the highest bid. Sell offers start with the lowest ask. The default view sorts the entire book before paging. The latest 30 listings remain available as a filter.
- Sell now shows the best bid and the BTC offered by online buyers, with its USD equivalent. Buy now shows the lowest ask, GNR for sale and sellers' total asking price. Reference value and asking prices are shown separately.
- Market cap uses issued GNR multiplied by the reference price. Order totals cover online listings before fees. A deposit check at listing does not guarantee that an order will fill.
- See [how pricing works](https://github.com/genoryn/genoryn/blob/v1.0.81/docs/market-depth.md) and the [live exchange](https://genoryn.io/exchange). The reference algorithm, settlement rules and transaction fees are unchanged.

![Exchange in the desktop wallet](https://raw.githubusercontent.com/genoryn/genoryn/v1.0.81/docs/images/market-v1.0.81.png)

### Downloads

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.81/genoryn-krypton-1.0.81-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.81/genoryn-extension-1.0.81.zip) · [All downloads](https://genoryn.io/download)

Android and the extension focus on payments. Use the desktop wallet to trade. Back up the wallet before updating and update an unpacked extension in place. Android may ask for confirmation to install the update. The Play bundle is for future submission.

macOS packages are built on a Mac and signed separately. Use the version listed on the [Mac download page](https://genoryn.io/download#macos) and verify the matching SHA256SUMS-macOS with the [Mac key](https://github.com/genoryn/genoryn/blob/v1.0.81/docs/macos-release-key.pub). The manifest below covers the primary release only.

The node, miner and command-line wallet are unchanged from signed 1.0.71. Consensus and transaction rules are unchanged. The [Hive OS guide](https://genoryn.io/mining#hiveos) links to the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the project’s pinned public key before checking these file hashes.

```text
{{SUMS}}
```
