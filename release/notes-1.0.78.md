Genoryn Krypton 1.0.78 adds in-wallet QR scanning, Max and fee controls on Android. It also improves recovery checks in the browser extension.

### Android payments

- Open **Send** and scan a QR code without switching apps. Closing the scanner returns to the same wallet. Leaving the app still locks it.
- Choose **Economy**, **Normal**, **Fast** or a custom network fee. **Max** accounts for reserved funds and network costs. Check the amount, recipient and fee before approving.
- For an exchange that accepts native GNR, check its deposit minimum and copy the requested memo exactly. The wallet rejects oversized memos. [Read the Android guide](https://genoryn.io/articles/send-gnr-on-android).
- Tap the connection indicator for node details. Its size stays fixed as the connection changes.

### Browser extension and desktop

Confirm a new backup using each complete recovery word, including its number. Locking or changing wallets clears the displayed phrase. The existing recovery format is unchanged. Desktop release notes are available under **Updates**. The TypeScript SDK now formats negative balance changes correctly.

Read the [internal release review](https://genoryn.io/audits#latest) for the test scope and remaining limitations.

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.78/genoryn-krypton-1.0.78-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.78/genoryn-extension-1.0.78.zip) · [All downloads](https://genoryn.io/download)

Android and the extension focus on payments. Use the desktop wallet to trade. Back up the wallet before updating and update an unpacked extension in place. Android may ask for confirmation to install the update. The Play bundle is for future submission.

The node, miner and command-line wallet are unchanged from signed 1.0.71. Consensus and transaction rules are unchanged. The [Hive OS guide](https://genoryn.io/mining#hiveos) links to the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the project’s pinned public key before checking these file hashes.

```text
{{SUMS}}
```
