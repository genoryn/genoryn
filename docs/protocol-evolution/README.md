# Protocol evolution

**English** · [Deutsch](de.md) · [Español](es.md) · [Français](fr.md) · [日本語](ja.md) · [한국어](ko.md) · [Português](pt.md) · [Русский](ru.md) · [Türkçe](tr.md) · [简体中文](zh-cn.md)

**Internal review · 2026-12-17** · [Protocol evolution](https://genoryn.io/protocol-evolution) · [Technical report in English](../audit/2026-12-17-protocol-evolution.md)

## Changing the code while preserving the chain

Can a new implementation verify the same payments as an old one? We tested a modular version of Genoryn against 1.0.82 and checked where compatibility ends.

> This work is on a development branch. Mainnet rules and published downloads are unchanged. No activation height has been set.

| Mainnet blocks replayed | Matching Devnet cases | Test payments, one each way |
| --- | --- | --- |
| **61 851** | **256 / 256** | **2 / 2** |

## What changed in the code?

The development version separates four operations. It prepares mining input, identifies blocks, identifies transactions and prepares the data to sign. Each operation still uses its original rules.

The code that encrypts a wallet file is now separate from the code that saves it. The file format and password checks are unchanged. Opening a wallet does not convert it.

## Two ways to replace a component

### 01 · Same algorithm, different implementation

We assembled the input to SHA3-256 in a single buffer instead of feeding it in parts. The reference, the new code and this alternative agreed on all 256 cases, including which blocks to reject.

### 02 · Different rule, different result

In a separate Devnet experiment, we changed the hash used to prepare mining input. After 111 matching cases, the test node rejected a valid reference block at height 7. This happened only on the test chain.

## What the audit verified

We replayed a saved copy of Mainnet from genesis through block 61,850. All 61,851 recorded states matched the reference, including 2,859 transactions. Issuance, fees, payouts, unpaid miner rewards and the reward pool reconciled exactly.

Last block in the snapshot

`c867eb6c6bf61a53cd714fcff328725f7ef503504c126cbb04cfac311042dcd7`

The snapshot ends at a fixed block. Public records cannot reveal each holder’s private balance. We used temporary wallets for recovery and payment tests.

On Devnet, the Windows wallet from the 1.0.82 package sent 0.25 test GNR to the new build and received 0.10 back. The bundled engine reports 1.0.71. Both nodes reopened each other’s test databases with matching history.

After a chain reorganization, the exchange software reversed a test deposit. When the same payment appeared again, it required review and prevented a second credit.

> This internal review used AI assistance. It does not provide independent certification.

## What this makes possible

Engineers can replace an implementation without a hard fork if every valid input, result and chain selection rule stays equivalent. Tests can reveal differences, but they cannot prove equivalence for every future block.

An algorithm that changes which blocks are valid may still require a hard fork. Independent cryptographic review, recovery drills and coordination with network participants remain necessary. A century of operation is a goal, not a guarantee.

## What should wallet owners do?

Keep your current wallet and encrypted backup. No transfer, new address or download is required for this research. Never enter a recovery phrase on a website.

[Cryptographic agility in 1.0.82](https://genoryn.io/cryptographic-agility) · [Test results](../audit/2026-12-17-protocol-evolution.json)
