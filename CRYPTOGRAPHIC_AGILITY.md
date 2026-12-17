# Cryptographic agility in Genoryn Krypton

This document describes the 1.0.82 engineering change. The [upgrade guide](PROTOCOL_UPGRADE_GUIDE.md) describes possible future changes. The [review](docs/audit/2026-12-17-cryptographic-agility.md) records the evidence and limits.

A user restoring an old wallet needs the same keys, the same way to recognize a note, and a verifier that understands the history in which it was created. A miner extending that history needs exactly one set of rules for the next block. The design keeps those decisions separate from release numbers and the capabilities of a particular computer.

See the [protocol evolution study](docs/protocol-evolution/README.md) for a later comparison of modular implementations and the [internal audit](docs/audit/2026-12-17-protocol-evolution.md). The study ran on a development branch. It sets no Mainnet activation height.

## Inspect a historical profile

Run from the repository with the locked dependencies cached.

```sh
cargo run --locked --offline -p krypton-agility -- mainnet 3299
cargo run --locked --offline -p krypton-agility -- mainnet 3300
cargo test --locked --offline -p krypton-agility
```

These commands recompute a public constant or run synthetic tests locally. They require no wallet or RPC credentials. The CLI takes only a network and a decimal height. It checks Mainnet genesis even when describing a different network. Exit status 2 means invalid arguments and 1 means a genesis mismatch. Stop any proposed rollout on a mismatch.

The [separate Rust package](tools/crypto-agility/src/lib.rs) depends on the existing libraries. No node, wallet, miner or production verifier depends on the package. Its catalogue is compiled into the tool. It cannot load plug-ins, fetch a policy, activate a fork, grant privileges, process secrets or rewrite chain state.

- `registered(u16)` recognizes the seven existing values from [AlgorithmId](crates/krypton-crypto/src/lib.rs). The numbers are Rust discriminants. Never cast untrusted bytes to an enum or assume a serializer emits these numbers.
- `binding(Purpose)` describes a construction. `Binding::check` requires the exact revision, count, order and identity of its primary IDs. An empty list means the construction has no appropriate registered ID. Always bind the purpose too. Equal ID lists alone cannot distinguish roles or prove which code ran.
- `Profile::at(network, height)` reads the canonical [chain parameters](crates/krypton-core/src/params.rs). Use `binding_for` to exclude native features that are inactive at this height. A Bitcoin capability says nothing about whether a GNR lock can be created. `check_header_version` and `check_transaction_version` check format availability.
- `inspect_block` checks the block, each share at its own height and transaction versions at inclusion. `inspect_light_headers` checks tip, recent and sampled formats individually. Both compare height zero with the network's own genesis. These are offline preflight checks. A positive result alone grants no trust. The normal proof, header, share, transaction and state checks remain mandatory.

### Immutable existing identifiers

| Code | Variant | Meaning |
| --- | --- | --- |
| `0x0001` | Rp64_256 | Rescue-Prime over Goldilocks |
| `0x0002` | Sha3_256 | SHA3-256 |
| `0x0003` | Blake3 | BLAKE3, including use inside KryptoHash |
| `0x0101` | HybridKemX25519MlKem1024 | X25519 with ML-KEM-1024 |
| `0x0201` | HybridSigMlDsa87SlhDsa256s | Both ML-DSA-87 and SLH-DSA-SHAKE-256s |
| `0x0202` | MlDsa87 | ML-DSA-87 alone |
| `0x0301` | StarkSpendV1 | Winterfell StarkSpend v1 |

An ID identifies a primitive or construction. A profile revision describes a local binding. The block, transaction, address, handshake, file and application versions are separate. Existing canonical encodings do not gain a new field. Register any future code explicitly, permanently reserve obsolete codes, and test all decoders for unknown values before enabling that code anywhere. See [NIST CSWP 39](https://csrc.nist.gov/pubs/cswp/39/considerations-for-achieving-cryptographic-agility/final) for the broader engineering rationale.

### Inventory by purpose

Each binding below is revision 1 except the address binding, which is revision 2. Several implementations select primitives directly in code. The inventory makes these dependencies explicit without routing existing validation through a new dispatcher.

| Purpose | Current selection and upgrade boundary |
| --- | --- |
| Header and transaction IDs | [Canonical encoding](crates/krypton-core/src/types.rs) and domain-separated SHA3-256. Preserve the exact bytes, full ID and separate signing transcript. |
| Work | [KryptoHash v1](crates/krypton-pow), BLAKE3, epoch seed, dataset and target. All CPU, CUDA, OpenCL and lightweight verification paths must agree. |
| Difficulty | [LWMA-90](crates/krypton-core/src/difficulty.rs), 60-second target. All arithmetic and rounding are consensus rules. |
| Share accounting | [Shares v1](crates/krypton-core/src/reward.rs), the work at the share height, inclusion window and deterministic payouts. |
| Spend proof | [StarkSpend v1](crates/krypton-zk), Goldilocks, cubic extension, Winterfell, public inputs, AIR and transcript. A different proof system requires its own validity analysis. |
| Notes and nullifiers | [Rescue domains](crates/krypton-crypto/src/rescue.rs) separate ownership, commitments and spent markers. Never create independent spent sets for the same coin. |
| Note tree | [Binary commitment frontier](crates/krypton-core/src/tree.rs) using Rescue-Prime. Old witnesses and anchors must stay interpretable. |
| History tree | [Work-committing MMR](crates/krypton-core/src/mmr.rs) using SHA3-256. Preserve ordering, positions, work and historical roots. |
| Light proof | [FlyClient and compact headers](crates/krypton-light), checkpoints, work, recent chain and MMR samples. Review each historical header separately. |
| Note encryption | [Hybrid note encryption](crates/krypton-core/src/address.rs) combines X25519 and ML-KEM-1024 with XChaCha20-Poly1305. A change in ciphertext size can change consensus. |
| Peer session | [Handshake v1](crates/krypton-p2p/src/session.rs) uses X25519, **ML-KEM-768** and directional ChaCha20-Poly1305. It has its own domain and no note KEM ID. |
| Wallet file | [Local wallet](crates/krypton-wallet-core) uses Argon2id and XChaCha20-Poly1305. Keep authenticated legacy readers and bounded KDF settings. |
| Account keys | Legacy BIP39 and phrase v2, with [domain-separated derivation](crates/krypton-crypto/src/kdf.rs). Preserve words, passphrase semantics, network and account index. |
| Address | Version 2 carries a network-specific identity and hybrid public key. Validate the network and owner before sending. |
| Payment proof | Voluntary disclosure for one output, including its decryption material and a commitment check. A checksum is insufficient to prove chain inclusion. Keep proofs private. |
| Asset issuer | [ML-DSA-87 authorization](crates/krypton-core/src/asset.rs) only where the asset format is active. |
| Release | [Hybrid verification](apps/krypton-release) requires both signatures for the signed manifest and the pinned key. Update authority has no consensus role. |
| Swap lock | Native SHA-256 condition and refund rules, subject to the existing height gate. Avoid invalidating any outstanding claim or refund. |
| Bitcoin leg | [Bitcoin and atomic swaps](crates/krypton-swap) depend on Bitcoin rules, including SHA-256, secp256k1 and timelocks. Its security assumptions remain separate. |

## Fixed launch and history

The Mainnet chain ID remains `genoryn-krypton-mainnet-1`. The exact final field of the launch transcript is

```text
KryptoHash-v1|StarkSpend-v1|X25519-MLKEM1024|LWMA-90|Shares-v1
```

| Object | Expected digest |
| --- | --- |
| Mainnet genesis previous field | `742740c757a2ffdd415d191808ed9010b5e9be8fa26e1264219fc7966977d7a5` |
| Mainnet genesis block | `3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3` |

[Launch regression tests](tools/crypto-agility/tests/genesis.rs) independently rebuild the length-prefixed transcript, check the Bitcoin anchor in the original encoding and freeze the resulting block, parameters, sizes, work and emission boundaries. Never edit the launch label to list later suites. Even a future fork must retain the original history.

| Network | Header | Ordinary transaction v1 | Lock format v2 | Asset format v3 |
| --- | --- | --- | --- | --- |
| Mainnet | 1 | Available | From height 3,300 | Unscheduled |
| Testnet | 1 | Available | Unscheduled | Unscheduled |
| Devnet | 1 | Available | From 0 | From 0 |

The tool treats the maximum unsigned 64-bit height sentinel as unscheduled. Availability alone cannot authorize an output. Genesis has its own fixed contents. For historical blocks use inclusion height and branch parent state. For shares use their own height and the including block's separate window rules. For candidate transactions re-evaluate at the next height after every tip change. Preserve the original bytes of every header and transaction, including orphaned branch fixtures. No database conversion, network reset or new activation height is included.

## Preserving control of existing funds

No user action, payment, new phrase, replacement address or key export is required. Keep encrypted backups and recovery material offline. An upgrade request for these secrets is unsafe.

For a future transition, maintain legacy readers and scan paths, verify old spends against the right public inputs and reserve the same spent marker across all allowed paths. Test conservation including change, fees, pool carry, mining rewards, refunds and pending commitments. Reconstruct from the original phrase and compare identity, spendability and history before any optional local conversion. A change to ownership or spend rules requires public specification and coordination. If old authorization ceases to be trustworthy before migration, there may be no cryptographic way to recover every rightful claim. Never assign funds by administrator decision.

See the [upgrade and incident procedure](PROTOCOL_UPGRADE_GUIDE.md) for the decision rules, testing matrix, voluntary migration and retirement criteria. The [mixed-version harness](tools/compat/README.md) tests independent offline fixtures. Neither test access nor a release signature can change Mainnet.
