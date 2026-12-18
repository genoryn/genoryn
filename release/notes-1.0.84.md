### Genoryn Krypton 1.0.84 · Exchange and wallet review

[Exchange](https://genoryn.exchange/) · [Quick Swap](https://genoryn.trade/) · [Trading guide](https://github.com/genoryn/genoryn/blob/v1.0.84/docs/market-depth.md) · [Screenshots](https://github.com/genoryn/genoryn/blob/v1.0.84/docs/gallery.md)

### Mobile Exchange and price limits

- On a phone, switch between the chart, book, order form, activity and liquidity. The best ask and bid open the corresponding trade side.
- BTC offers that follow the market now keep the amount spent fixed and round the minimum receipt up. Desktop and browser wallet Quick Swap check the actual integer payment against the accepted limit for each part.
- The public market remains GNR/BTC. GNR/LTC and GNR/USDT on TRON remain in isolated testing. Do not send those assets to a Genoryn address.
- [Internal review and limits](https://genoryn.io/audits#price-review)

### Compare offers and check a swap

- Open **Exchange** to compare GNR offers against BTC. Buyers see the lowest asks first. Sellers see the highest bids first. The reference price estimates the market. **Last swap** shows the most recent completed trade.
- Create your own offer in **Trade** next to the order book. On the web, choose a price or enter both totals. After you share a balance, **Max** uses the last available amount less an estimated reserve. The wallet checks funds and fees before you publish.
- **Recent orders** lists offers that may still be available. **Recent trades** shows completed swaps. Candles summarize trades over time. **Depth** shows the amounts offered at different prices.
- Enter a GNR amount in **Quick Swap** to preview up to three eligible offers. The web price filter applies to the preview. The wallet recalculates each quote. Check the exact GNR and BTC amounts, fees and expiry before approval. Each part settles separately.
- If a connection drops, check **Your swaps** in the wallet before trying again. A website status or balance display cannot confirm that your trade settled.

### Choose your wallet

Use the files and signed checksums listed for your platform. Availability can differ across platforms.

- **Windows.** The installed wallet can open a one-use review request from either market site. Check the direction, full offer ID and amounts in the wallet. **Create offer** opens a draft. Publishing requires separate local approval. With a portable wallet, copy the offer link into **Exchange → Find**.
- **Desktop mining.** On supported builds, choose whether to resume mining after a restart. The option starts checked. It takes effect after you start mining yourself and requires the same payout wallet to be unlocked. **Stop** cancels the permission.
- **macOS.** The universal Mac preview for Apple silicon and Intel uses a separate release signature. Choose a DMG or ZIP only when the matching Mac checksums and signature are available. The Mac build has no miner. Keep macOS security protections enabled.
- **Android and Chrome.** Compatible builds can inspect a public offer by QR code on Android or by link in the extension. Complete trades on desktop. Android can show an estimated USD value for the selected wallet when the price is fresh.

### Safety and compatibility

The Windows and Linux packages retain the signed 1.0.71 node, miner and command-line wallet. The Mac build uses its own universal binaries. Proof decoding allocates space as it reads each item. The verification rules and wire format remain unchanged. Unattended stop-limit sales are limited to Devnet. Mainnet orders require local review.

### Optional balance preview

Start a request in your own browser on **genoryn.exchange** or **genoryn.trade**. The site name in a request is unverified. Compare all ten code characters with your own tab. Check which amounts you are sharing, then paste the encrypted reply into that same tab. Never use a request sent by someone else.

A compatible wallet shares a single snapshot of spendable GNR. Desktop may include available BTC. The tab can read the amounts for up to three minutes. Select **Disconnect** to clear the display. The snapshot grants no spending permission. Never enter recovery words, passwords or private keys on a website.

### Release verification

Source commit `{{COMMIT}}`

Verify the ML-DSA-87 and SLH-DSA-SHAKE-256s signature on `SHA256SUMS` with the independently trusted project public key. Compare your download with the matching signed hash. Mac packages use `SHA256SUMS-macOS`, its signature and the separate trusted Mac public key for the same version.

```text
{{SUMS}}
```
