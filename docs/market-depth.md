# Reading the GNR/BTC market

[Exchange](https://genoryn.exchange/) · [Quick Swap](https://genoryn.trade/) · [How to trade](https://genoryn.exchange/#how) · [Price specification](spec/market-price.md) · [Internal review](audit/2026-12-18-trading-terminal.md)

## What can I trade now?

Both sites use the same GNR/BTC market. You can compare prices without a website account. Select a screenshot to open it at full size. Prices in the examples are historical.

| Your goal | Where to start | What to check |
| --- | --- | --- |
| Buy GNR with BTC | **Buy GNR** on [Exchange](https://genoryn.exchange/) | Sellers’ asks start with the lowest price. Check how much BTC you pay. |
| Sell GNR for BTC | **Sell GNR** on [Exchange](https://genoryn.exchange/) | Buyers’ bids start with the highest price. Check how much BTC you receive. |
| Exchange a specific amount | [Quick Swap](https://genoryn.trade/) | Compare the parts of the quote, their prices and the fees for each. |
| Set your own price | **Create offer** on either site | Check the GNR amount and total BTC, then review the draft locally. |

[![Order book with a UTC price chart, bids, asks and a sample buy order](../website/assets/shots/preview-terminal.png)](../website/assets/shots/preview-terminal.png)

The order book starts with up to **30** recent listings on each side, sorted by price. Select **All** to compare the full book. **Quick** filters for automatic offers. **Offline** reveals unavailable makers below online offers. You can also search by offer code. Filters leave the market totals unchanged.

### Reading a quote

Suppose a seller asks **0.002 BTC for 500 GNR**. One bitcoin contains 100 million satoshis, so the seller is asking for 200,000 satoshis in total. Divide by 500 to get **400 satoshis per GNR**. At an example rate of $44,734 per bitcoin, the buyer pays about **$89.47 before fees**.

**Reference** estimates a market price from eligible activity. **Last swap** gives the price of the latest completed trade. **Best price** depends on the offers available for your side and quantity. Compare the amounts in your wallet before approving.

### Reading the charts

- **Candles** group completed swaps into 15-minute, hourly, four-hour or daily intervals in UTC. The body connects the first and last prices. The thin line spans the lowest and highest prices. Gaps may indicate a period without eligible trades.
- **Depth** adds up the GNR available across online price levels. A large step means a large quantity is listed around that price. Those listings can change before you confirm.
- **Recent orders** lists new offers. **Recent trades** lists completed swaps. **In progress** tracks activity still awaiting settlement.

[![Depth showing cumulative GNR at online bid and ask prices](../website/assets/shots/preview-depth.png)](../website/assets/shots/preview-depth.png)

Dollar charts convert historical trades with the available BTC/USD rate. Use satoshis to compare the original prices. [View indicators](images/indicators-dec18.png) · [Open trade history](images/trades-dec18.png) · [Browse mobile screens](gallery.md#exchange-on-mobile)

### Quick Swap

Enter the GNR amount and choose a maximum purchase price or a minimum sale price if desired. The web preview looks for up to three eligible offers that can cover the full amount. Each part settles separately. A price limit here filters the preview. Recheck the fresh wallet quote before approving.

[![Quick Swap with a buy or sell choice, GNR amount, price filter and total before fees](images/swap-terminal-dec18.png)](images/swap-terminal-dec18.png)

### Create an offer

Open **Trade → Create offer** on Exchange or select **Create offer** on Quick Swap. On a small screen, **+** opens the editor. Choose **Buy GNR** or **Sell GNR**. Enter both amounts, or set a price in satoshis per GNR and edit either amount. The other amount follows. Reference and best price copy the current value once. A new quote will not change your draft.

**Max and percentages** use the paying currency. After an optional balance preview, buys use available BTC and sells use GNR. Subtract the estimated reserve first, then apply the percentage. You can change the reserve. Remaining includes that reserve until you pay fees. If the snapshot has no BTC balance, you can still type a buy order. Disconnecting or hiding the tab clears a shared draft. The wallet checks the funds and actual fees.

The pictured offers and balances are examples. In this example a buyer proposes **0.0015 BTC for 500 GNR**, or **300 satoshis per GNR**.

<a href="images/offer-dec18.png"><img src="images/offer-dec18.png" width="390" alt="Buy 500 GNR, estimated dollar cost, price and BTC total"></a>

Use **Exchange → Trade** in the desktop wallet to enter the terms. **Publish an offer** opens the same form. On Windows, choose **Review in wallet → Open on Windows** to send a draft to the installed wallet. If the wallet stays closed, open it manually and enter the terms. Confirm the wallet, side, price, fees and settlement terms locally before publishing. [See the desktop form](gallery.md#publish-an-offer).

### Reading market totals

| Measure | Calculation |
| --- | --- |
| Total bids | Sum of BTC offered for GNR by online buyers with a deposit check |
| Total asks | Sum of BTC requested by online sellers with backed GNR |
| At reference price | GNR quantity on that side multiplied by the reference price |
| Market cap | Issued GNR multiplied by the reference price |
| Last swap | BTC paid per GNR in the last completed swap |

BTC and GNR totals use integer base units. Dollar amounts are estimates at the displayed BTC/USD rate. A dash indicates an unavailable value. Market cap estimates the value of the issued supply. It does not measure money deposited into the market or proceeds from selling the supply.

## Why can bids grow while the price holds?

A bid specifies a price **and** a quantity. A buyer willing to purchase a large quantity below the best bid adds demand at that lower price. The best available price can stay the same. The reference calculation considers eligible swaps, the prices and depth of qualifying bids and asks, freshness and confidence. It can hold the previous price if evidence is thin. The recent median and the last swap each describe a different sample.

The following earlier snapshot illustrates how the reference responds to order size. It comes from the public board on 16 December 2026 at approximately 20:53 UTC. The screenshots above were taken two days later.

| Snapshot | Value |
| --- | ---: |
| 13 online buy offers for 92,950 GNR | 0.12091398 BTC (about $5,289.62) |
| Highest bid / lowest ask, satoshis per GNR | 150 / 220 |
| 51 online sell offers | 32,315.19818117 GNR |
| Sell quantity at the reference price | $2,503.07 |
| Sum requested at all sellers’ own prices | 2.54623208 BTC ($111,390.01) |
| Issued supply | 307,615 GNR |
| Estimated market cap | 0.54466090 BTC ($23,827.28) |
| BTC/USD used for display | $43,747 |

Three bids accounted for 0.11329998 BTC at about 133.29 satoshis per GNR. The last swap traded at 222. With a confidence score of 26/100, the reference followed the qualifying two-sided book. Its calculated sides were 133.688650 and 234.500000 satoshis per GNR. Their geometric midpoint gave the published reference of **177.059279**. Replaying the board inputs with the existing price engine produced the same value. The display includes many more offers than qualify for pricing. Expensive outliers can inflate the sum requested by sellers.

Funding checks at listing do not guarantee settlement. Offers can expire, be withdrawn or lose their backing. Check the exact amounts, availability and fees before confirming any swap.

## Preview a balance

Balance preview is optional. These steps describe the [1.0.86 wallets](https://genoryn.io/download). Each tab at [Genoryn Exchange](https://genoryn.exchange/) or [Genoryn Trade](https://genoryn.trade/) has its own request.

1. Open the site yourself, check the address bar and select **Balance**. On small screens, use the wallet icon beside **+**.
2. Choose **Copy request**. Paste it into **Exchange → Balance preview** in the desktop wallet or **Share balance** in the Chrome extension. On Android, open **Settings → GNR / BTC → Balance preview** and paste the request or scan your own tab’s QR code.
3. A site name in a request cannot prove who created it. Compare the domain, all ten verification characters and the spendable amount with your own browser and wallet. Reject requests sent by others. Approve only your own request and paste the encrypted reply into the original tab.
4. Review the amount and UTC time. Select **Disconnect** to clear it. Switching away from the tab also clears the displayed balance. A new request is needed to refresh it.

Android and Chrome share spendable GNR. Desktop can include available BTC. The browser tab can read this snapshot for up to three minutes. It cannot authorize payments or prove funds. A compromised page could disclose the amount. Clipboard managers may keep the encrypted response. [See the balance screens](gallery.md#a-balance-in-the-trading-tab).

## From the web to the wallet

1. Select a public offer and check the side, full ID, expiry and both amounts. **Copy link** places the listing link on the clipboard. Paste it into **Exchange → Find** on desktop.
2. For **Quick Swap**, enter the GNR amount again in your desktop wallet. The web planner can show up to three eligible fills. Its price filter is a search preference. Recheck the fresh wallet quote and each part before approving it.
3. Review the active wallet, BTC and GNR amounts and network fees. Confirm only inside your wallet. Never provide credentials or recovery words to a website.
4. Keep the wallet online through settlement. If interrupted, check **Your swaps** in that wallet before retrying. The public activity feed cannot tell you which account placed an order.

**Windows installer.** You can also choose **Review in wallet → Open on Windows** for a selected offer. The request works once and expires after two minutes or when the offer expires, whichever comes first. The wallet checks the listing again before confirmation. The [desktop trading guide](../apps/krypton-wallet/TRADING.md) explains optional price matching and the Devnet-only conditional sale test.

[How to trade](https://genoryn.exchange/#how) · [Desktop Exchange](../website/assets/shots/market-v1.0.86.png) · [Order totals and ranking](../design/assets/order-book.js) · [Tests](../tools/design/order-book.mjs) · [Reference engine](../crates/krypton-swap/src/price.rs) · [Mobile view](../website/assets/shots/web-chart-dec19.png)
