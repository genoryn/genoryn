# Desktop Exchange

This guide covers [Desktop Exchange in 1.0.86](../../website/assets/shots/market-v1.0.86.png).
The website can open a draft in the installed Windows wallet for review.
Only the local wallet can authorize a trade.

## Read the market

The header separates the reference price from the last swap, 24-hour change,
GNR volume and estimated market cap. **Price per GNR** opens on one month
and uses up to 2,000 verified swaps. Choose **1D**, **7D**, **1M**, **3M** or
**All** for the time range. Set the candle interval separately to 15 minutes,
1 hour, 4 hours or 1 day. Move the pointer or use the arrow keys on the chart
to inspect a candle in UTC. USD values use the available BTC/USD rate today.
Switch to satoshis to compare execution prices.

Depth shows online offers. The compact order book lists up to 30 eligible
offers per side, cheapest sells and highest bids first. Select a row to check
the amount, funding status and price. **All offers** opens the full book with
filters. Choose **Back** to return to your draft. Verify the full offer ID
with the sender when using a shared link.

## Review a match

Use **Trade** next to the chart to create an offer. **Buy GNR** uses BTC.
**Sell GNR** uses GNR. **Max** checks the active wallet and reserves room for
fees. Review the quantity, BTC total, price, expiry and funding terms. You can
switch to **Quick Swap** to look for a match instead.

In **Publish an offer**, enable **Match a Quick Swap first** for a fixed price.
Choose the maximum price tolerance. At zero, a buy can cost no more than the
specified BTC total and a sale must pay at least that total, before fees.
Inspect the exact quote and confirm locally. A missing match does not publish
an offer. Review any changed or expired quote again.

## Authorize a conditional sale

**Stop-limit selling is available only on Devnet.** Mainnet and Testnet reject unattended stop-limit sales. Trades on the public network still require local review of the order.

**Stop-limit sell** grants permission for one attempt to sell the whole amount
against one eligible Quick bid. Set a trigger and minimum gross price in
satoshis per GNR. The floor can be at most 5% below the trigger. The gross
minimum must be at least 10,000 satoshis. **Review stop** shows the terms.
Confirm with the wallet password only if you accept execution without another
prompt while the wallet stays open, active and unlocked for up to one hour.

The wallet requires fresh corroborating readings and a newer swap claim on
the verified chain. The market service still supplies price and volume data.
The private GNR amount cannot be independently read from a public block.
The gross floor is checked separately against the actual bid. Estimated BTC
fees above 5% of proceeds block the attempt. Final network costs can differ.

Missing liquidity, changing prices, network delays or a failed check can
prevent execution. Use **Cancel stop** before execution, or lock the wallet to
clear a pending instruction. Closing the window can leave the wallet running.
A swap already started follows its normal settlement
and refund rules. Check **Your swaps** before placing another order.


## Start on the web

On [Exchange](https://genoryn.exchange/), select a row and check the exact
GNR and BTC amounts. Choose **Copy link**, then paste the link into
**Exchange → Find** in the desktop wallet.

If you used the Windows installer, you can also choose **Review in wallet →
Open on Windows**. This one-use request expires within two minutes. The wallet
checks the full ID, side and both amounts against a fresh listing. If the
browser blocks the request, open the wallet manually and use **Copy link**.
Review the wallet's own confirmation and fees. Ignore any site that asks for
a password or recovery phrase.

A [Quick Swap](https://genoryn.trade/) request supplies only the side and GNR amount. Its price
filter is for search. The wallet makes a fresh quote and asks for approval.
The website cannot see whose wallet took an offer. Only the wallet's own
swap record and chain evidence establish the outcome of your trade.


## Draft an offer

Choose **Create offer** on either site, set the side, GNR amount and BTC
total and inspect the unit price. Open the draft in a compatible Windows
wallet. Confirm the amounts, funding source and fees in the wallet before
publishing. If the handoff has expired, review a fresh draft. The public
page cannot sign or publish on your behalf.

## Display a balance

See [Preview a balance](../../docs/market-depth.md#preview-a-balance) for
the one-use request. Use **Balance preview** in Exchange and check the domain
and code in your own browser. A site that receives the response can see the
amount you approved. It cannot use the response as authorization to trade.
