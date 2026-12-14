Genoryn Krypton 1.0.77 brings payment proofs to History across wallets, adds order book totals and moves Talks to the website.

### Payments

Open a sent GNR payment in History on desktop, Android or the browser extension. If your wallet has the information needed to prove that payment, you can retrieve the proof there. Share it privately with the intended recipient. A transaction ID alone cannot recreate missing proof data.

### Trading on desktop

- **Buy all** and **Sell all** review eligible offers across pages, best price first. Check the active wallet, offer list, BTC total and estimated fees before approving. The website shows indicative totals only.
- Each swap starts separately. If an offer changes or a request fails, the wallet stops submitting further requests. Earlier swaps may still be running. Check their status before trying again.
- **Today** and **Yesterday** use your local calendar in trade history on desktop and on the website.

### Wallet and website

The desktop balance now fits on first display. **Updates** keeps release notes available offline. **Community** opens [Talks](https://genoryn.io/talks/chat) in your browser. Right-click a message to react. The chat shows completed swaps with proof links. Talks closes on 5 May 2027 at 00:00 New York time (04:00 UTC).

See the [new guides](https://genoryn.io/articles), [mining instructions](https://genoryn.io/mining) and [internal release review](https://genoryn.io/audits#latest).

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.77/genoryn-krypton-1.0.77-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.77/genoryn-extension-1.0.77.zip) · [All downloads](https://genoryn.io/download)

Android and the extension focus on payments. Use the desktop wallet to trade. Back up the wallet before updating and update an unpacked extension in place. Android may ask for confirmation to install the update. The Play bundle is for future submission.

The node, miner and command-line wallet are unchanged from signed 1.0.71. Consensus and transaction rules are unchanged. The [Hive OS guide](https://genoryn.io/mining#hiveos) links to the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the project’s pinned public key before checking these file hashes.

```text
{{SUMS}}
```
