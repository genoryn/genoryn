# How to prepare a Genoryn protocol upgrade

Use the [current inventory](CRYPTOGRAPHIC_AGILITY.md) and reproduce the [internal review](docs/audit/2026-12-17-cryptographic-agility.md) before proposing a change. No Mainnet activation is scheduled here.

## 1. Classify the effect before writing a selector

Compare complete sets of valid histories, state transitions, cumulative work and fork choice on every possible parent. Include malformed encodings, resource limits and historical replay. Passing a finite test set provides evidence only.

| Change | Classification | Evidence needed |
| --- | --- | --- |
| Faster implementation with identical bytes, accept/reject results and state | Ordinary software upgrade | Cross-implementation vectors, deterministic equivalence, resource and timing review |
| Wallet container, presentation or local KDF with compatible readers | Usually local | Authenticate before conversion, verify restoration, keep rollback, never reinterpret an old phrase |
| Peer encryption or a release signature transition | Transport or distribution migration when chain validity is identical | Version-bound transcripts, minimum policy, interoperable peers, separate rollout and rollback |
| New validation constraint under which **every** accepted block still passes old rules and state/work remain compatible | Possible soft fork | Show the subset property for all inputs. Coordinate enforcement. Old nodes alone cannot enforce the restriction. |
| Accepting any formerly invalid block, proof or spend, changing state, or changing work ordering | Incompatible upgrade, ordinarily a hard fork | Public specification, adoption by independent participants, tested activation and split plan |
| New PoW, incompatible circuit, note tree or header encoding | Assume a hard fork until compatibility is demonstrated | Historical verifiers and a fully reviewed consensus transition |

A new enum variant alone gives no upgrade authority. Older comments about soft forks describe a possibility subject to this test. A hard fork can extend the same genesis and shared prefix. It can also split the network if participants disagree. Neither release signing nor a website announcement selects consensus.

## 2. Specify and isolate the proposal

1. Inventory every caller, owner, persisted object, wire format, witness, encryption domain and dependency. Record the threat, intended lifetime, independent review, trust assumptions, recovery cost and failure conditions. Publish canonical vectors and testable rejection criteria.
2. Assign a permanent, unused identifier only to a defined primitive or suite. Define the exact purpose, revision, sizes, byte order, domains, public inputs, authentication requirements and canonical encoding. Never reuse an old domain or reinterpret a legacy field. Explicitly describe whether both members of a hybrid must succeed.
3. Prototype in a separate test package with synthetic data and a disposable network. Pin dependencies, forbid arbitrary plug-ins and reject unsupported cases without fallback. Cap untrusted allocations, arithmetic, parsing, proof work and concurrent requests. Avoid a second parser with broader acceptance.
4. Define an immutable per-network schedule only in a separately reviewed consensus proposal. Reject duplicate, unsorted, overlapping, ambiguous or missing rules. Each purpose must resolve to one rule per height and branch context. Distinguish receiving, creating, spending and historical verification. A suite can be retired for creation while remaining necessary for historical replay.
5. Bind activation to public rules, after coordinated adoption by node operators, wallets, exchanges, miners and light clients. No remote policy, private administrator key, wall clock, release number, peer suggestion or local preference can authorize different blocks.

## 3. Rehearse an activation

For a hypothetical agreed height H, replay from genesis and a snapshot verified against the same history. Verify the parent before using its context. Use the original rule below H and the reviewed successor from H onward. Do this independently for every historical object. Do not apply the current tip's rule to an earlier block.

The [test-only fixture](tools/crypto-agility/tests/activation.rs) applies an extra domain-separated condition at Devnet height 4, on top of the existing work check. It runs real block processing, accepts a qualifying pre-boundary share, compares an old-only candidate and reorganizes across the boundary. This tests a stricter rule. It neither implements KryptoHash v2 nor establishes equivalent economics for a new mining algorithm.

| Area | What the proposal must settle |
| --- | --- |
| Work | Specify header and seed derivation, nonce range, epoch caches, target comparison, normalized integer work per era, overflow and tie behavior. A ratio of benchmark speeds is insufficient to define consensus work. |
| Difficulty | Specify the first target, any transition window and treatment of preceding LWMA samples. Simulate rate shocks, timestamps, partitions and stalled blocks. Retain the old history for replay. |
| Templates and shares | Bind templates to parent, height and suite. Discard stale work on tip changes. Verify shares at their mining height even when included later. Specify the 32-block window, deduplication, accounting, maturity, rounding and carry on both branches. |
| Proofs and state | Bind circuit version to all public inputs and transcript parameters. Conserve amounts, outputs, fees and nullifiers. Cross-check tree roots and MMR work. Avoid an ambiguous decoder that tries the next verifier on failure. |
| Sync and forks | Disconnect to the common ancestor. Undo spent markers, reward balances, indexes, roots, caches and wallet state. Replay winners in height order. Re-evaluate the mempool, orphan tracking, pending sends and miner templates. Compare fresh sync with restart and replay. |
| Light clients | Review tip, recent chain, sampled headers, work, inclusion proofs, checkpoints and compact deltas across H. An unsupported proof must stop a future client from trusting that view. A checkpoint alone cannot make invalid work valid. |
| Hardware | Compare identical inputs across CPU full and light paths, CUDA kernels and OpenCL devices. Verify returned solutions independently. Do not let hardware choose a consensus rule. |

## 4. Protect existing balances before retirement

Plan while legacy authorization is still sound. Set separate public review dates for stopping new legacy outputs, supporting voluntary spends, monitoring lagging implementations without tracking users, and deciding whether retirement is possible. Never assume every holder is online.

- Preserve address decoding, encrypted note scanning, account and passphrase derivation, old anchors, mining rewards, transaction IDs, proof verification and wallet recovery. A new key scheme needs a distinct, explicit namespace. Back up encrypted data locally, validate a temporary copy, atomically replace only with informed consent and retain a readable rollback path.
- A voluntary transfer must prove control and old membership, bind the intended new commitment and enforce one shared spent identity across both paths. Reject duplicate spends within a block, across versions and after reorganization. Enforce input value equals authorized outputs plus fees, with separate explicit issuance rules. Do not create a parallel balance ledger, copy unspent coins or import a trusted snapshot.
- Preserve privacy across versions. Avoid public address mappings, permanent links between old and new notes, mass disclosure, forced exports, usage analytics and public recovery claims. Review timing, fingerprinting and anonymity-set effects before adoption. A future encryption change cannot restore confidentiality to already exposed ciphertext.
- Test outstanding swaps, timelocks and refunds through the longest supported expiry and potential reorganization. Allow enough time to claim or refund both legs. Keep watch services and fee handling compatible. Stop creating new incompatible contracts before any sunset.
- Recover from each supported phrase and encrypted format into a fresh isolated fixture, rescan from height zero and compare exact spendable and pending amounts, history, miner carry and proof results. Check cancellation, disk failure, duplicate migration, interruption at each write and downgrade. If state is incompatible, reject opening it safely. Never erase or silently initialize another database.

## 5. Test, review and release

Use clean, isolated builds with the same target, compiler and dependency locks. Limit all experiments to test keys, loopback peers, Devnet and Bitcoin regtest. Never run these exercises against an installed wallet or a public network. See [mixed-version instructions](tools/compat/README.md).

```sh
cargo fmt --all -- --check
cargo check --workspace --locked --offline
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo test --locked --offline --release -p krypton-zk
cargo test --locked --offline --release -p krypton-store -- --ignored
cargo test --locked --offline --release -p kryptond -- --ignored
cargo run --locked --offline --profile test -p krypton-agility --example measure
cargo audit --no-fetch
```

Refresh the advisory database in the controlled build environment before the offline run. Triage the actual shipped binaries as well as the source lock. Never blanket-enable ignored tests, some require public services. Test H−1, H, H+1, a share and a checkpoint crossing H, a false branch with greater height, a higher-work winner, restart, catch-up and rollback. Include invalid formats, downgraded hybrids, unsupported versions, repeated proofs, lock expiry and cancellation. Compare pairwise test vectors, sizes, memory, latency and resource use. Record skips.

Require independent review for any new cryptography or consensus change. Publish source and evidence. Require all applicable CI checks on the exact commit, fast-forward only, and the [official release process](tools/release/README.md). Verify the public tag, each platform's signed manifest, every downloaded checksum, updater aliases and previous-version recovery. Pin the Mac release separately. Keep downloads on the last verified version until verification succeeds.

## 6. Incident and rollback decisions

1. Follow [security reporting](SECURITY.md). Privately confirm scope with synthetic fixtures and isolate affected build outputs. Keep sensitive proof details and all user information out of public diagnostics.
2. Distinguish a library defect, compromised distribution key, confidentiality loss, broken spend authorization and consensus divergence. Stop affected publication. Publish verified guidance and compatible protections. Do not ask users to transmit a phrase or pay a recovery fee.
3. Before activation, withdraw an unsafe proposal through normal public coordination. For compatible software, verify the previous signed package and restore only a tested, closed, compatible copy. After an incompatible activation, blindly downgrading can fork the chain. Preserve state and coordinate an independently reviewed fix.
4. If legacy proofs no longer distinguish the rightful owner, unconditional legacy acceptance and automatic reassignment are both unsafe. Document what can still be proven, risks to offline holders and competing options. A new restriction may itself require a fork. There is no privileged recovery mechanism or guarantee of lossless migration.
5. Repeat the entire acceptance matrix and publish a redacted post-incident review before resuming distribution. Never rotate the consensus rules through the software update mechanism.
