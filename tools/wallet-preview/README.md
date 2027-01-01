# Faster payment detection

**Desktop 1.0.87 · implementation and isolated tests**
Base revision `b0bfd44` of `genoryn/genoryn`. This change follows the existing Send and Receive screens. It has no activation height and introduces no protocol, fee class or alternate asset.

## Updates

- The desktop wallet prepares the amount and fee estimate while resolving the recipient. With multiple direct nodes it can overlap two independent reads. It still checks for inconsistent answers, asks for confirmation and uses the same transaction format, proof, signature and submission rules. An unavailable peer does not supply evidence of agreement.
- A review is scoped to the active unlocked wallet. The desktop sends its wallet ID and the fee per transaction that was reviewed. A changed wallet or lock while preparing a payment invalidates the operation. Consolidating notes can still involve multiple fees and blocks.
- A local node can notify an unlocked wallet when a transaction or block arrives. The wallet checks the transaction before showing a pending receipt. Pending amounts stay out of spendable funds. When the block arrives, an ordinary verified sync updates the balance.
- The wallet can play the existing receive sound once per notification batch. A transient notification label matches an incoming output to its history entry instead of assuming equal amounts are the same transfer. Sound settings and browser audio policies still apply.
- The regular remote sync keeps its existing polling interval. The first background round starts sooner. Private routes, remote light nodes, disconnected peers and long catch-up can take longer. There is no guaranteed confirmation time.

## Local preview

Run `node tools/wallet-preview/preview.mjs` from the repository root and open [the local preview](http://127.0.0.1:41783/). Choose **Demo · +0.42 GNR**. The preview injects synthetic activity and simulates a block after about nine seconds. This delay is fixed for demonstration and is unrelated to block production. It uses the in-memory mock engine, cannot sign or send a payment and has no access to wallet files. Do not enter any real account information. The demo button and server are separate from the installed application.

[Read the Windows test report](REVIEW.md)

## Repeat the local checks

The native tests use Windows, Python 3, the built workspace binaries and temporary directories. The UI test also needs Playwright for Python with Chromium. The browser profile is temporary. The miner only produces local Devnet test blocks. No user wallet, recovery words or production balance are needed.

```powershell
cargo build --locked --offline -p kryptond -p krypton-miner -p krypton-wallet
node --test apps/krypton-wallet/tests/*.test.mjs
cargo test --workspace --locked --offline --no-fail-fast
python -B tools/wallet-preview/devnet_receipts.py --bin target/debug
python -B tools/wallet-preview/desktop_receipts.py
```

The native and browser tests start fresh local chains. They time different events. The native test measures receipt discovery with a local API poll. The browser measures time from the confirmation click to visible pending status. Block production is deliberately paused for some assertions. Neither test predicts public network performance.

## Scope and safeguards

The WebSocket connects only to a literal loopback address. A hint carries no authority to credit a balance. The observer checks the chain identity, uses bounded work and a periodic retry, and yields long catch-up or fork handling to regular sync. The read-only local status route requires the desktop session token and expires observations. The UI treats an observation as a reason to reread normal state. It never applies a balance directly from an event.

The public price and automatic release checks that had still run in the Windows Devnet background now skip Devnet. The local tests disable public seeds and use explicit loopback peers. These settings do not change the Mainnet updater or its market feed.

Two independently running copies of a wallet can still produce conflicting *pending* transactions. A pending receipt does not authorize delivery of goods or make the funds final. Wait for network confirmation. This work changes no consensus rule, mining reward, wallet format or recovery process.
