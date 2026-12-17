# Compatibility of the modular work and wallet code

**Internal engineering review · 17 December 2026 · Development branch only**

The reference source is [v1.0.82](https://github.com/genoryn/genoryn/tree/4937d76864cfd1111c32b5a5479241e0d7978fe9). The tested development revision was `14c420b28db6d9ec9dcfd57954319c0f06c89d82`. This publication contains the results. The candidate code remains on a separate development branch. The changes described here introduce no new protocol version, network activation, release tag, download or migration step. A holder has no action to take.

[Overview in ten languages](https://genoryn.io/protocol-evolution) · [Test results in JSON](https://genoryn.io/assets/protocol-evolution-results.json)

This review used AI assistance. It is an internal engineering assessment. Independent cryptographic review is still required.

## What was separated

| Call | Bound input | Preserved rule |
| --- | --- | --- |
| Mining input | The canonical header before the nonce, using that header's own height | Tagged SHA3-256 under `Krypton/header/pow` for every height |
| Block ID | Complete header including nonce | `Krypton/block` |
| Transaction ID | Canonical transaction including proof data | `Krypton/tx` |
| Signing digest | Canonical transaction body with witness material omitted | `Krypton/sighash` |
| Encrypted wallet file | v1 metadata, salt, nonce and ciphertext | Same Argon2id parameters, authenticated data and XChaCha20-Poly1305 format |

Four internal functions accept typed objects. Callers cannot select a domain or ask a verifier to omit a field. The work module has one construction. No height table, peer-supplied value, release signature, external configuration or administrator can change this selection at runtime. Mining, validation and share verification continue to use the existing public methods. The KryptoHash kernel, issuance, difficulty, accounting, proof statements, serialization and fork choice were left in place.

The v1 codec owns only the bytes and cryptographic operations of the container. The storage layer retains the existing in-memory and file replacement behavior. No conversion is triggered by opening a file. A failed password, damaged file or unsupported version does not trigger an alternate reader. The release signing process, address derivation and recovery phrase format are outside this change.

## Would a replacement work without a fork?

The comparison fed identical serialized input to the released source, the development candidate and two controls. Each build used a separate Cargo target and temporary Devnet store. An offline generator in the pinned source produced the fixtures once per run. The checker requires the fixture digest and the exact number and order of cases. It verifies the tip, work, note root, supply, pool and payout list after each case. Rejecting an input must preserve that observed state.

| Build | Observed result |
| --- | --- |
| v1.0.82 source | 16 blocks accepted, 32 encodings refused, 16 future timestamps refused and 192 other blocks refused |
| Candidate with fixed production module | All 256 input records, outcomes and observed states matched |
| Equivalent control | The same SHA3-256 library processed a separately assembled transcript. All 256 records matched. |
| Changed-rule control | The first 111 cases matched. The control rejected the original valid block at **private Devnet height 7**. |

The equivalent control demonstrates how to replace an implementation while preserving the hash. The changed-rule control shows why a change of proof validity cannot be shipped as an equivalent implementation. The lab heights **7 and 13 have no Mainnet significance**. The separate overlap trial requires all original checks plus an additional predicate. Old readers follow the stricter chain but cannot enforce the added condition. A restriction of that kind still changes consensus and requires coordination.

This distinction follows the general compatibility model in the [Bitcoin developer guide](https://developer.bitcoin.org/devguide/block_chain.html#consensus-rule-changes). [NIST's crypto-agility guidance](https://csrc.nist.gov/pubs/cswp/39/upd1/considerations-for-achieving-crypto-agility/final) provides maintenance context. Neither source certifies Genoryn. These modules give engineers places to replace and test implementations. Future algorithms, proof systems and new spending conditions need their own compatibility analysis.

## Public history and accounting

The modular core replayed the previously captured canonical Mainnet prefix from genesis through **61,850** on an isolated in-memory state. The comparison checked all **61,851** ordered state fingerprints against the earlier v1.0.82 source replay. The complete report and per-height stream matched. The separate Python reader recomputed public accounting from the captured bytes. Neither comparison required a production database, wallet, private key or RPC connection.

| Measure | Result |
| --- | ---: |
| Transactions / lock spends | 2,859 / 216 |
| Commitments / nullifiers | 14,005 / 5,718 |
| Included shares excluding block finders | 1,966,017 |
| Issuance / fees | 309,250 GNR / 0.07145920 GNR |
| Payouts / unpaid miner credits / reward pool | 308,035.07250757 / 1,183.00187854 / 31.99707309 GNR |
| Immature portion of payouts | 504.80421541 GNR |
| Unpaid accounts | 57 |

Public conservation in atomic units is exact. Issuance plus fees equals payouts plus unpaid credits plus the pool. Immature payouts are already included in payouts. No unexplained public difference was observed. The capture ends at one pinned tip. This result cannot establish today's live tip or disclose a user's private balance.

| Evidence | Digest |
| --- | --- |
| Block at height 61,850 | `c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7` |
| SHA-256 of the archived block records | `b991cc01e0c75c972c62f0237e768cba8902d1f88928226fe04d64cd8d5cf390` |
| SHA-256 of the ordered state stream | `5069593211273d9d42596b6e2c9dba53aebf5871a7c09f14ab9bc6009a0d5926` |
| SHA-256 of the canonical Devnet inputs | `3fb64e7b374ccf463b4ba016531c83016241cc4df4c1b80591cf55768be793c0` |
| SHA-256 of each matching Devnet report | `d64ad3a94d046a58c1d52c3d80ea73fb3c9a4b12e60afd3176116e7112a38e80` |

These digests identify files for comparison. They carry no authority over the chain and cannot authenticate an untrusted archive by themselves.

## Wallet, node and integration results

- The signed Windows 1.0.82 portable package used for the test contains node, miner and CLI executables reporting **1.0.71**. The mixed test used those binaries. On loopback Devnet the candidate synchronized eight blocks, received 0.25 test GNR at height 9 and returned 0.10 at height 10. Each fee was 10,000 atoms. Both databases reopened with opposite engines and matched through 271,268 raw bytes, including genesis. All stores and payments were disposable.
- Protocol vectors covered 270 header combinations, fixed full and compact encodings, v1 ordinary transactions, v2 claims and refunds, and v3 issuance. Changing a witness changed the transaction ID while leaving its signing digest intact. Changing a signed field changed both. The synthetic v3 fixtures have inert proof data and do not activate assets.
- Wallet container checks exercised independent Argon2id and libsodium fixtures, fresh salts and nonces, old and new readers, rejected metadata and failed authentication. All three tests passed with archived 1.0.82 libraries and with current default and network-disabled builds. Only synthetic payloads were used.
- Store recovery used a closed Devnet database, producer handoff, return to the original producer, a stale copy and seven duplicate blocks. The independent archive restore drill refused interrupted or altered disposable copies. Production recovery remains untested.
- The SDK scenario passed with ordinary and private rules. A stale wallet could not credit a deposit. After synchronization the SDK credited it once, reversed it on the stronger branch and resisted re-credit after re-inclusion. This test exercises SDK rules and storage in process. The SDK suite passed 42 tests. The long HTTP service scenario was outside this repeat.
- The private lab passed 78 transition, vault, balance and swap tests plus the separate deposit scenario. Its extra measurement reached height 48. Unit tests also exercised missing, changed and reordered evidence, a divergent positive control and a missing negative control.

## Build and test scope

The Windows workspace run passed **681 tests** with zero failures. Cargo initially skipped 13 opted-in tests. Nine of those were run separately. The separate runs included hybrid signing with synthetic keys, six GPU modes compared with the CPU on one RTX 5090, convergence after a 1,100 versus 1,200 block Devnet partition, four market price tests using fixtures, a million synthetic swap records and the Android host bridge exercise. The remaining four require public network services or router access. They were intentionally excluded from this offline review. The independent file-vector tests were also run separately. These counts refer to separate suites and overlap in coverage.

The host-side Android test used an isolated Devnet node and temporary wallets. It exercised sending and receiving, restart, phrase recovery, encrypted import and a return transfer using Max. The Android ARM64 and x86-64 libraries compiled and had 16 KiB load-segment alignment. The extension's WebAssembly engine compiled and, in an offline in-memory host, restarted locked, refused a wrong password and reopened the same synthetic address. The host denied all HTTP access. The builds here do not establish physical phone, store, browser UI or full cross-platform readiness.

Formatting and strict Clippy checks passed for the changed libraries, compatibility crate and SDK scenario. The 18 Python comparison and history checks passed. The Windows linker repeated its existing LNK4217 message from the Bitcoin consensus dependency. The stripped WebAssembly build lacked a target-features section, so the binding generator could not infer those flags. Both builds completed and the offline checks above passed. Review these warnings before distribution.

## Reproduction and limits

The [public release source](https://github.com/genoryn/genoryn/tree/v1.0.82) is the reference. The accompanying JSON records the network, genesis, snapshot boundary, exact totals and comparison hashes. It is a summary, not the raw block archive. Full reproduction requires the matching development revision, its unpublished test harness and the pinned public prefix. The fixed inputs and hashes document this run without claiming independent replication.

## Decision

**Keep the candidate local.** Dependency and platform risks remain under review. The present tests cannot guarantee equivalence on every possible future block, recovery of every private wallet, unconditional fork-free migration or security for a fixed number of years. No independent external cryptographic assessment, network-wide readiness confirmation, current production restore rehearsal or full signed artifact matrix is supplied here. A seed restart would change none of those conditions.

Publishing these findings does not sign a new release, change a public node, update a wallet or alter downloads. Repeat the [upgrade procedure](https://github.com/genoryn/genoryn/blob/main/PROTOCOL_UPGRADE_GUIDE.md) for each proposed replacement. Stop on any unexplained difference in balance, accepted input, rewards, rollback, work, proof verification or transaction identity.
