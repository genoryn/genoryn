# Chrome Web Store listing

[listings.json](listings.json) contains the title, summary and detailed description in all ten wallet languages.
The release build writes the titles and summaries into Chrome’s `_locales` directories. Enter the corresponding
descriptions and images through the store dashboard. Test builds retain their explicit test labels.

The [five screenshots](https://developer.chrome.com/docs/webstore/images) show the payments interface with a
synthetic demo wallet. Each is an opaque 1280 × 800 PNG. No real account, transaction or payment address appears.

| File | What it shows |
| --- | --- |
| [Popup](store-1-popup.png) | Wallet shortcuts in the browser toolbar popup |
| [Wallet](store-2-tab-home.png) | GNR balance and recent payments in a full tab |
| [Send](store-3-tab-send.png) | Recipient, amount, memo and network fee in light mode |
| [History](store-4-tab-history.png) | Payment search, filters and fees |
| [Proof](store-5-tab-proof.png) | An outgoing payment with the disclosure warning and proof actions |

The language-neutral [small](promo-small.png) and [marquee](promo-marquee.png) promotional images are
440 × 280 and 1400 × 560 pixels respectively.

## Reproduce the listing checks and images

Run these commands from the repository root with Playwright and Chromium available. Set `PLAYWRIGHT_DIR`
to the installed Playwright package if it is outside the normal Node module search path.

```sh
node apps/krypton-extension/tests/store-metadata.test.mjs
node apps/krypton-extension/build.mjs --mock --payments
node apps/krypton-extension/tools/store-shots.mjs
```

The renderer checks the build mode, blocks external requests, uses in-memory fixtures and verifies the PNG
dimensions and color format. It does not build or upload a release.

## Reviewing a public offer

With the default mainnet node and price lookup enabled, open the unlocked
wallet from Chrome’s toolbar and choose **Review offer**. The extension can
prefill the selected public link on genoryn.io using existing site access.
Otherwise choose **Copy review link** on the site and paste it in the popup.
Canonical HTTPS links on genoryn.io/exchange, genoryn.trade and genoryn.exchange
must include the full 32-character offer ID.

**Check offer** requests the public book from genoryn.io. The selected ID stays
local. The popup checks the board's timestamp, network, online status, funding
flags and expiry. It shows the taker's side, the order amounts and the price.
Use **Copy offer ID** to continue in your desktop wallet, where you must
check the order, fees and deadlines again before trading. Reviewing a listing
does not authorize a payment or open a wallet session for the website.

This feature adds no Chrome permissions, web-accessible files, content scripts
or external messaging. The extension never reads the system clipboard for the
offer input. The public book request includes no wallet information. Network
providers can see connection metadata.
