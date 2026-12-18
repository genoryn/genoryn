# GNR/BTC price limits and experimental markets

**18 December 2026 · Internal review · 1.0.84 application candidate**

The candidate includes the BTC price correction. The separate exchange lab, its user interface, GNR/LTC and GNR/USDT on TRON (TRC-20) are excluded. No independent external audit was performed. This report makes no claim that the candidate was signed, published or installed.

## What changed

The [desktop wallet](../../apps/krypton-wallet/src/board.rs) and [web wallet](../../crates/krypton-web/src/exchange/board/mod.rs) previously rounded a market-following offer to the nearest unit after applying the price limit. A seller offering 100 GNR at a floor of 300.004 sat/GNR needs at least 30,001 sat before fees. Rounding 30,000.4 to 30,000 would miss the floor. The calculation was reproduced locally. No production loss was observed in this review.

At creation and repricing, the [shared calculation](../../crates/krypton-swap/src/board/follower.rs) fixes the maker’s spend, rounds their receipt up, and checks both final amounts against existing bounds. A buyer spending 30,000 sat at the same maximum price must receive at least 9,999,866,669 GNR atoms. The [desktop](../../apps/krypton-wallet/src/board/quick.rs) and [web](../../crates/krypton-web/src/exchange/board/quick.rs) Quick Swap checks compare the payment with the execution limit using checked integer products. The old relative tolerance could admit a payment beyond that limit.

The existing API still passes a floating-point target after applying the margin and price clamp. The helper uses its shortest round-trip decimal. It cannot recover digits lost before this conversion. The market reference remains an estimate. The order’s two integer amounts determine its gross exchange rate. Network fees are separate. The patch leaves consensus, mining, the price reference algorithm and swap wire format unchanged.

## Recorded results

The local development bundle at `32753a1` recorded **590 tests passed and 6 ignored**. These totals combine baseline checks, price changes and lab experiments. They are not a test count for the final application package. The focused checks below overlap the broader run.

| Result | Evidence |
| --- | --- |
| **PASS** | Four shared Rust calculation tests covered fractional receipts, equality, amount bounds, invalid prices and overflow. Sixteen targeted JavaScript checks covered order previews, limits, price consistency and stale data. The existing swap engine passed 39 cases using local GNR Devnet components and simulated Bitcoin. |
| **PASS, limited scope** | Four paired GNR Devnet and Litecoin Regtest exercises produced two settlements and two refunds. Both maker directions were covered. GNR locked first in every case. These were isolated trials with no retail integration. |
| **FAIL** | A simulated TRC-20 settlement could complete only one side. A second scenario missed a recovery deadline. The corresponding assertions passed by reproducing these unsafe outcomes. Both experimental markets remain excluded. |
| **NOT RUN** | End-to-end execution on a private TRON network, customer-facing LTC trading, live screening, real-money transactions, an upgrade from every historical version and an independent audit. |

Tether can freeze USDT, which may prevent payment or refund after a successful check. Genoryn cannot reverse issuer action. A warning alone cannot make that design safe. Any future proposal must demonstrate delivery, refunds, recovery and monitoring on the intended networks.

## Reproduction and limits

Run from the repository root in an isolated Devnet build with cached dependencies.

```sh
cargo test --offline --locked -p krypton-swap --lib board::follower
node --test deploy/exchange/terminal.test.mjs apps/krypton-wallet/tests/market-draft.test.mjs apps/krypton-wallet/tests/market-reference.test.mjs
```

These commands reproduce the focused checks. The separate lab bundle is outside the application source. The broader offline dependency review also flagged a [RustSec version match](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). Its affected backend was not identified in the examined builds. Confirm the dependency path and toolchain on the actual release platforms. Verify the exact candidate through CI and authenticate the final signed assets separately.
