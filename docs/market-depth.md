# Reading the GNR/BTC market

[Live exchange](https://genoryn.io/exchange) · [Price specification](spec/market-price.md) · [Wallet screenshot](../website/assets/shots/market-v1.0.83.png)

## What can I trade now?

**Sell now** shows the highest bid for one GNR. **Buy now** shows the lowest ask. The first row on each side gives the quantity available at that price. Larger orders may need several quotes at different prices. Each offer has its own settlement and fees.

![Bid and ask lists ordered from the best available price](../website/assets/shots/book-v1.0.83.png)

The default view ranks the entire book before pagination. **Latest 30 per side** limits the selection to recent listings before ranking. Enabling **Show offline offers** puts unavailable makers last. Neither control changes the market totals.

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

For example, the public board on 16 December 2026 at approximately 20:53 UTC showed the following values. The screenshots replay this snapshot in a demo wallet and on the website.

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

[Order totals and ranking](../design/assets/order-book.js) · [Tests](../tools/design/order-book.mjs) · [Reference engine](../crates/krypton-swap/src/price.rs) · [Mobile view](images/site-exchange-mobile-v1.0.83.png)
