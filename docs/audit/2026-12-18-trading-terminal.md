# Trading, wallets and website safety

Internal engineering review · 18 December 2026

This review covers the public exchange and the associated wallet changes in development. It records checks performed by the project. It does not certify the software or guarantee a trade.

> **Release boundary**
> The public terminal is live. Version 1.0.83 users can paste an offer link into the desktop Exchange. The balance preview requires a compatible wallet build. Native order handoff, conditional orders, miner restart preferences and new phone and extension features are candidate code. This review does not approve automatic trading for mainnet.

## What the website can do

Visitors can view the market, search an order, compare prices, estimate a Quick Swap and request a wallet review. No browser form takes a key, seed phrase or wallet password. Always compare the direction, amount, price, fees and time limits in the wallet. A malicious or outdated page could display false information.

The two trading origins serve a read-only snapshot. A local service reads fixed public node paths approximately every four seconds. It publishes only selected fields and never accepts an order. It excludes unbacked offers, invalid quantities and duplicate or malformed trade proofs. The service checks the published claim preimage and requires a positive confirmed payment reported by the node. This is not an independent verification of the Bitcoin chain.

- **Stale prices.** A browser test caught a response that could leave a previous quote visible. The terminal now clears invalid snapshots. The maximum age is 45 seconds for the book, 180 seconds for the reference snapshot and 30 minutes for BTC/USD. A fresh snapshot may still contain old trades. Check the latest trade time and confidence.

- **Domain isolation.** The initial route order redirected reserved paths to the main site. We corrected the order and verified that the two new origins return 404 on the checked node and wallet routes and 405 on writes to the homepage. Full (strict) TLS, HTTPS redirects and a TLS 1.2 minimum were confirmed for both zones. Scripts and data requests are limited to the same origin.

- **Privacy.** Prices and QR codes are computed locally in the browser from public data. The receipt of an offer link does not prove ownership. A listing disappearing or moving into progress cannot identify the party that took it. Check your wallet and the chain proofs for settlement.

## Market reference and execution

On 18 December at 14:50 UTC a replay of 213 trades, 195 hourly samples and 39 eligible offers reproduced the node's integer reference of 289702076, or 289.702076 sat per GNR. Its confidence was low. This confirms agreement for those inputs. It does not validate every historical price or predict a future price.

The reference, last execution and best funded bid and ask can differ. A candle summarizes recorded swaps. Empty intervals are left empty. Dollar charts use the current BTC/USD conversion. The Quick Swap preview rounds payments in whole satoshis and limits its plan to three parts. A terminal price filter only narrows the preview. Review the fresh wallet quote before signing.

## Trading screens

Exchange shows the order book, chart, recent orders and trades. Quick Swap opens on its own domain. Both screens offer a return to the main site. Visible pages request the market snapshot every four seconds. A cached response can be two seconds old before the browser receives it. Quotes can change during review.

The web and desktop charts share calculations for moving averages, volatility bands, volume-weighted prices, RSI, MACD and ATR. A short history can leave a study unavailable. No indicator grants trading authority. Create offer prepares a buy or sell draft containing the GNR amount and BTC total. A compatible desktop wallet requires local review before publishing.

### Inline order entry in 1.0.84

The web editor derives BTC totals and GNR quantities with integer arithmetic. It rounds a fractional amount in the direction that preserves the entered limit. The reference and best price are optional shortcuts. Refreshing the book does not replace the entered price. Max uses only a shared snapshot of the paying currency and subtracts an editable estimate for fees. It cannot know the final network fee or which notes the wallet will select.

Local checks covered buy and sell rounding, input bounds, budget limits, minimum offers and user-interface changes during a price refresh. Review identified a narrow interval between snapshot expiry and the cleanup timer. The editor now checks freshness when the user opens a draft and again before sending it to the installed wallet. No web input grants authority to publish. The installation still validates the exact terms and requires a local decision.

## What Balance discloses

Each trading site can display a separate snapshot of spendable GNR. Desktop users can also include BTC when available. The Android and browser wallets share only GNR. The receiving page can read the amounts, wallet type and observation time. No wallet address, private key, account password, spending permission or signed transaction is part of this exchange.

Start the request yourself. Check the HTTPS domain and match all ten characters in your own tab and wallet. A request copied from someone else could send your balance to that person. The code identifies the request and cannot authenticate a site on its own. The amount is unverified. Anyone who has the request could create a reply. Never use this display as proof of funds.

The tab creates a non-exportable private key and a random 16-byte request identifier. The wallet encrypts its reply using RSA-OAEP with a 3072-bit key and SHA-256. This temporary browser feature uses classical cryptography and leaves chain and wallet signing algorithms intact. The request lasts three minutes and accepts one reply. The page clears the snapshot after three minutes from observation, when hidden or on disconnect. Clipboard tools may retain copies.

Tests rejected changed, expired and reused responses. We exercised synthetic displays and disconnects on both public domains in Chromium and WebKit. During the tested displays we saw no request carrying a balance to a server. Both Android variants produced compatible replies in local tests. A QR reader failed to decode four of six original screen captures. After matching the rendered width to the QR grid, ZXing decoded all 16 test captures across both sites. This checks rendered images, not physical cameras. On an Android 36 emulator, we checked the consent control, cancellation, masking both balances and local encryption. This test used an offline simulated wallet and simulated scan result. The production-mode Chrome build opened in a clean profile with unchanged permissions. Extension sharing tests used sample data. No personal wallet was connected. A compromised browser, page or device could still disclose an amount.

## Wallet authorization

- **Windows.** The proposed handler accepts a public identifier or a narrowly defined draft. A whole offer includes direction, ID, both atomic amounts and an expiry of at most two minutes from creation. A Quick Swap draft carries only a side and a GNR amount. The handler does not take an RPC URL, callback, payout destination or password. The user must review the request in the wallet. The local whole-order handler binds the wallet and exact terms again before starting.

- **Matching and stop-limit.** Matching is optional. The conditional sale is available only on Devnet in 1.0.84. It is a single attempt with a user-approved gross floor, active unlocked wallet and maximum one-hour lifetime. Weak or stale evidence, missing volume, lack of a full bid and excessive estimated costs can block it. The market service still supplies private trade amounts. Network fees may change and execution is never guaranteed. Lock the wallet or cancel a pending instruction to disarm it. A started swap follows its settlement and refund rules.

- **Android and Chrome.** The new review screens check public offers. Neither is authorized to start a mainnet swap from the web. On supported devices, a reminder after a password unlock can offer to set up biometrics. It can be dismissed permanently. It does not enroll the user automatically. Android estimates the active wallet's USD total locally and hides it with the balance. A stale rate suppresses the estimate.

- **Mining.** Resume is tied to a prior manual start and a matching unlocked payout wallet. The option starts checked for new users. Stop disarms it while running or waiting, including from the locked screen. The checkbox can stay selected for the next manual start. No operating-system startup entry was added.

## Website and community

The public forum reader was skipping video artwork. It now validates YouTube identifiers and loads the first covers as soon as the reader opens. The player is created after a click. The public forum and chat allow thumbnail requests to the approved media hosts. Private messages and the administrator area retain their same-origin image policy.

Website traffic reports group document requests by time, domain, section and device family. Website reports exclude node traffic and wallet operations. They do not store cookies, query strings, referrers, complete IP addresses or message contents. Network prefixes in recent error groups are masked. A response error can have many causes and requires investigation. Reports measure requests reaching the origin. Caching and automated visits can change the counts. Membership statistics are separate.

Local tests exercised one-use approval, expiration, replay rejection and the report screen in Chromium and WebKit with artificial data. The device signature was checked with a disposable request. No owner's signed-in session was opened during this review.

## Test record and limitations

Checks covered both new trading domains, the primary Exchange page, the directory and the second seed dashboard. Mobile and desktop browsers covered all ten terminal languages. Tests included stale data, incorrect amounts, invalid request formats, offline offers, cancellation and price limits.

Local results included 151 desktop and 11 installer Rust tests, 42 desktop JavaScript tests, 120 Android unit test executions across both variants, 20 extension tests, 6 service tests and 19 terminal and shared module tests. The separate community service passed 67 tests. The traffic aggregation utility passed 10 synthetic checks. A native desktop test used a local board, simulated BTC and a temporary Devnet wallet. It rejected changed GNR amounts, changed BTC totals, reversed sides, an offline maker and expired terms before any payment. One separate desktop network check is normally skipped. Android lint reported warnings and no errors. Price tests included a separate replay of the public board.

The exchange integration test transferred test amounts between local GNR Devnet and Bitcoin Core regtest wallets. It checked interrupted broadcasts and recovery after restart, both balances, expired offers and rejection of a forged refund proof. It used the existing web swap engine. A complete funded rehearsal of the new Windows web handoff, matched orders and stop-limit execution remains outstanding. A physical Android device and third-party security review are also outstanding. No real-money trade was used to test these changes. No consensus, chain history or mining algorithm changes were part of the review.

## Further reading

- [Published review](https://genoryn.io/assets/exchange-review.html)
- [Price specification](../spec/market-price.md)
- [How to compare offers](../market-depth.md)
- [Desktop controls and authorization](../../apps/krypton-wallet/TRADING.md)
- [Updated screenshots](../gallery.md)
