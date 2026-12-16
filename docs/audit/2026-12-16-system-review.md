# Genoryn Krypton system review

16 December 2026 · Internal engineering review · Signed release 1.0.78 and pending changes

The signed desktop archives include node 1.0.71 by design. The incorrect version warning has a fix in the desktop source. The website and the desktop preview use the same rules to display offers. Two RustSec advisories apply to versions in the dependency lists. One requires further compatibility work before a node release.

## Scope and decisions

We checked the [1.0.78 source](https://github.com/genoryn/genoryn/tree/748c3d890791274623ee3f1ace6cf9ff4ee04f1d), its signed downloads, local desktop and web changes, Android, the browser extension, node and wallet tests, the exchange SDK, Talks and News. The transaction tests used disposable data on local Devnet and Bitcoin Regtest. The review did not use customer files, spend mainnet funds, alter the chain rules or replace the production node or miner.

This is a project review. It provides test evidence and identifies work still needed. It does not certify zero knowledge, establish the absence of defects, or replace a third-party audit of the cryptography and release process. The desktop fixes below require a future signed build. The [signed 1.0.78 release](https://github.com/genoryn/genoryn/releases/tag/v1.0.78) has not been repackaged.

## Desktop warning and update behavior

**Finding.** The wallet compared the node's version to the wallet's version. A wallet-only release can intentionally carry an older, unchanged node. The 1.0.78 Windows and Linux packages contain the same node bytes as 1.0.71. This pair alone is no reason to reinstall, delete data, restore a wallet or disclose a recovery phrase.

**Correction.** The upcoming desktop client compares the node with the bundled node baseline. A genuinely older node still produces a warning. Packaging checks the expected SHA-256 for each platform, including an explicit baseline override. Version labels are diagnostic information. Verification of signed downloads and file hashes remains necessary.

**Pending swaps.** Windows can defer a full update while a swap is active. Repeated checks could reapply an unchanged node and miner. After a successful component update, the running wallet remembers the verified installer digest and installed binary hashes. A different installer, missing hash or changed file invalidates this shortcut. The record is in memory, so it does not replace verification after restart. No production installer was run during this review.

## Order book and price integrity

The [exchange](https://genoryn.io/exchange) and desktop preview select the newest 30 open offers on each side before sorting them from lowest to highest price. Older listings remain under **All offers**. Missing listing times disable the time filter when a complete ranking is impossible. Sorting works on a copy. The display filter leaves the underlying offers, totals, trade history, Quick Swap and settlement logic intact.

A quote at least twice the verified market reference receives a red label and slightly quieter text. The comparison uses integers and the published scaled BTC price, avoiding differences hidden by cent rounding. No order is removed by this rule. The reference comes from prior trades and can have low confidence in a thin market. It is not a guarantee of execution or a statement of fair value.

**No GNR for sale** requires a loaded order book, zero asks, no best ask, no pending sell and a usable market reference. A disconnected feed, an offline seller, a forming price or a reference older than 72 hours cannot establish scarcity. The two feeds can change between requests. The display is a snapshot, and an offer can expire before execution.

Eight offline tests covered the best online quote, selection before sorting, ties, missing dates, pagination, exact and near-threshold prices, stale data, offline and pending offers, empty sell books and both renderers. We tested the pages with sample orders and a read-only snapshot of public listings, including the price warning above the table. Chromium and WebKit checks covered widths from 320 to 1440 pixels across ten languages. The example dollar price in screenshots is synthetic.

## Privacy and the external tracker

The [external tracker](https://balance0014.github.io/post-quantum-blockchains/chains/genoryn/) discussed in [News](https://genoryn.io/news#post-4) classifies deployment progress. Stage 5 is not a security score. The separate question is whether the spend proof's custom masking preserves privacy across all permitted statements.

The project adds random rows after the active part of each trace column and a random mask column. We reviewed that code against the [spend circuit notes](https://github.com/genoryn/genoryn/blob/v1.0.78/docs/spec/spend-circuit.md). All 18 release-profile proof tests passed, including verification of valid spends, hidden coin transfers, lock ownership, and rejection of changed statements and proofs.

A separate local regression generated eight proofs for the same synthetic spend in each of two isolated builds, the 1.0.78 baseline and the dependency candidate. In each run all eight byte sequences differed and all verified against the same public inputs. This detects simple accidental reuse of proof output. It does not measure entropy or establish that an observer learns nothing.

**Open review.** An independent cryptographer should review trace openings, the masking argument, DEEP and FRI composition, randomness assumptions and repeated proofs. Distinct proof bytes alone cannot prove witness confidentiality. No proof parameter or verification rule changed as part of this work.

## Dependencies and release gates

A 16 December snapshot of the [RustSec database](https://github.com/RustSec/advisory-db/tree/6ec1da012ca7d3ca50dbd106194d42cbf6d84f3b) covered 642 packages in the workspace lockfile, 260 in the exchange SDK and 108 in Talks. The first two scans reported the same two advisories. The Talks scan reported none. These counts describe dependency lists and overlap across builds.

**[RUSTSEC-2026-0682](https://rustsec.org/advisories/RUSTSEC-2026-0682.html) · fips204 0.4.6 · open.** The advisory concerns possible 32-bit arithmetic overflow in ML-DSA verification. RustSec reports no known triggering input or established forgery against an honest key. Version 0.5.1 addresses the arithmetic. The library is shared by release verification and protocol code. Replacing it requires review of verification compatibility across nodes, previously accepted data, platforms and the SDK.

In a separate build with fips204 0.5.1, 265 tests across the crypto, release, core, wallet and swap packages and 41 exchange SDK tests passed. This verifier accepted the original signed 1.0.78 manifest. The candidate scan no longer reported 0682. These samples cannot establish equivalence for all consensus inputs. The production dependency and signed binaries remain unchanged.

**[RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html) · curve25519-dalek 4.1.3 · tracked.** The issue concerns a particular AVX-512 code path. The release uses stable Rust and the existing CI exception documents the X25519 usage and backend constraints. The advisory still appears in an unfiltered scan. Reassess the exception on compiler, target or backend changes and test migration to the corrected dependency line.

The workspace scan also flagged maintenance warnings for proc-macro-error and ttf-parser, a withdrawn owned_ttf_parser version, and a [glib warning](https://rustsec.org/advisories/RUSTSEC-2024-0429.html) in the Linux GUI dependency tree. These require follow-up with the dependency owners and platform-specific testing. No new audit exception was introduced.

## Test evidence

- **Workspace.** The initial Windows run reported 634 passed, none failed and 13 ignored. Some integration wrappers need separate binaries to exercise the complete path. The separate runs below overlap with these counts. Clippy passed with warnings treated as errors. A separate run of the revised desktop suite reported 135 passed, none failed and one external test ignored. The bundled-node warning has three additional JavaScript regression cases.
- **Network and swaps.** Local tests reconciled a 2,300-block partition, checked history with one million swaps, ran three price simulations and verified hybrid signatures. No public router test or mainnet transaction was used.
- **Android.** Direct and Play unit suites passed 30 and 28 tests respectively. Lint reported zero errors and 22 and 18 warnings respectively. The native Devnet round trip covered payments, memos, proof verification, cross-client restore, encrypted backup import and maximum-send fee planning. Package structure, signing certificate and APK alignment were checked. Device-specific behavior and store approval remain outside this result.
- **Browser extension.** Sixteen host tests and the multi-wallet suite passed. The signed archive checks covered 72 entries, the manifest, permissions, content security policy, entry points, icons and 11 locales. The web engine passed its local Devnet payment and Bitcoin Regtest integration runs.
- **Exchange SDK.** Forty-one Rust unit tests and three JavaScript SDK tests passed. The SDK refused an inherited proxy configuration on the first run. With proxy variables removed for the test process only, the complete two-node Devnet test passed. It exercised deposits and confirmations, idempotent withdrawals and restarts, proof verification, disputes, node downtime and credit reversal after a reorganization.
- **Website and desktop views.** Tests covered both themes, 36 desktop balance layout cases, node warnings, the exchange, the explorer and localization. Translation validation checks structure. It does not replace native-language review.
- **Talks and News.** Forty-seven Talks tests passed, as did the Linux News service suite of 15 tests. These checks used test data and created no public posts.
- **Distribution.** Twenty-one release-tool tests, eight deployment tests and six Android tooling tests passed. The hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature verified over SHA256SUMS, and all ten listed 1.0.78 file hashes matched. Four executable files in Windows Setup matched the portable ZIP. Four files in the Debian package matched the Linux archive.

## What remains

Before a new signed wallet release, resolve the signature dependency review, run the release checks on the exact source revision across supported operating systems, and verify the signed outputs again. Additional work includes physical Android device coverage, GPU hardware testing, independent cryptographic review and manual translation review. This assessment did not audit third-party infrastructure or conduct intrusive testing of production systems.

Please report concerns through the [private security reporting process](https://github.com/genoryn/genoryn/blob/main/SECURITY.md). Never include a recovery phrase, private key or wallet password.
