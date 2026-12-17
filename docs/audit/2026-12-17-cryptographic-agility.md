# Cryptographic Agility & Future Protocol Upgradability — Security Review

**17 December 2026 · Genoryn Krypton 1.0.82 candidate · Internal, AI-assisted engineering review**

| Reference | Revision |
| --- | --- |
| Starting source, 1.0.81 with Mac release records | [`f81181e1a62b6292ea919cbbcd4cfdc043f7230b`](https://github.com/genoryn/genoryn/commit/f81181e1a62b6292ea919cbbcd4cfdc043f7230b) |
| Reviewed implementation | [`31e5e3e4a36911ef3034cdf9bcdab8f3642750a8`](https://github.com/genoryn/genoryn/commit/31e5e3e4a36911ef3034cdf9bcdab8f3642750a8) |
| Preserved desktop engines | [Signed 1.0.71](https://github.com/genoryn/genoryn/releases/tag/v1.0.71), source `6e7598cdefc3f8ad3ddce78fb2396f071235fbbd` |

The implementation revision precedes this report and the release notes. The final distribution must identify its own source commit and separately verify every artifact. This document describes the source and offline tests. It provides neither independent certification nor proof that every defect has been found.

## Decision and scope

The change prepares developers to compare cryptographic profiles and replay transitions safely. **No Mainnet activation, new verification rule, data migration or user action is proposed.** No critical or high finding was identified in the reviewed change. The findings below require continued tracking. A release still requires successful CI, signed package verification and all applicable compatibility checks.

Reviewers inspected the changed source, dependency locks, public launch constants, the caller paths below and the production source diff. Additional independent passes compared public fixtures, reviewed dependency reachability, tested mixed binaries, checked privacy and exercised web and mobile surfaces. Scope included core, crypto, PoW, ZK, store, light, wallet core, P2P, SDK, swaps, assets, node, CPU and GPU miners, desktop and mobile, web engine, extension, release packaging, website and documentation. Coverage varied by component. This was a change-focused system review, with no formal proof of the circuits, exhaustive line-by-line certification or production experiment.

### Consensus and historical verification

- Compared source trees against the starting revision. Production crates, node, miner, desktop and CLI wallet engines, release verifier, launch specification and pinned release key are unchanged. The separate [inventory](../../CRYPTOGRAPHIC_AGILITY.md) is a workspace consumer. It cannot decide block validity. The only new package in the root lock is the offline tool.
- Reconstructed the original length-prefixed genesis transcript and compared it with both the starting implementation and the candidate. The final field remains `KryptoHash-v1|StarkSpend-v1|X25519-MLKEM1024|LWMA-90|Shares-v1`. The previous field remains `742740c757a2ffdd415d191808ed9010b5e9be8fa26e1264219fc7966977d7a5`. **Mainnet genesis remains `3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3`.** No Mainnet database was opened.
- Checked network constants, header version 1, transaction formats, proof size limits, the existing lock gate at 3,300 and unscheduled Mainnet assets. Reviewed canonical transaction IDs, signing transcript, note tree, nullifiers, history MMR, proof binding, reward shares, integer work and issuance. Pinned the 90-block adjustment window, 32-block share window, 2,100,000-block halvings and actual rounded terminal issuance of 2,099,999,972,700,000 atoms under the existing cap.
- The test-only transition adds one deterministic work condition at Devnet height 4. A legacy-only candidate passed on an ordinary replay and failed the stricter overlay. A qualifying pre-transition share retained its original rules. A three-block reorganization crossed the boundary. Work, canonical history, reward payouts and commitment frontier agreed on replay and reopening. This models a stricter rule. A different PoW still requires a separate economics, difficulty, fork-choice and hardware review.

### Cryptography and wallet security

[Tests](../../tools/crypto-agility/tests) enumerate all 65,536 candidate numeric codes, recognize seven and reject 65,529. They cover role confusion, hybrid substitution, order and revision mismatches, all 19 bindings, unsupported headers and transactions, invalid CLI arguments and randomized lookup order. Frozen vectors cover hashes, work epochs, canonical transaction bytes and proof binding, old and new phrase derivation, addresses and encrypted notes. Ten comparable fixture tests also passed against the starting libraries.

The catalogue distinguishes peer ML-KEM-768 from address ML-KEM-1024, the stand-alone asset signature from the required two-part release signature, and network transaction rules from local wallet protection. No new serializer, signer, KDF or cryptographic implementation was introduced. The tool never accepts keys, remote configuration or file paths. It is a read-only consistency check. Production verification remains mandatory.

The [mixed Windows test](../../tools/compat/README.md) verified the public hybrid signature over the baseline manifest and the portable archive digest. It used the preserved 1.0.71 engines inside 1.0.81 and fresh 1.0.82 source builds. It mined with both versions, exchanged 0.25 GNR and 0.10 GNR in opposite directions, confirmed payments, re-created both wallets from synthetic recovery words in memory, rescanned, interrupted the test nodes and reopened each database with both versions. Histories and balances agreed. Only isolated loopback Devnet and disposable keys were used.

| Independent run | Evidence |
| --- | --- |
| First comparison | At height 13 all 347,380 raw history bytes agreed, with 65 test GNR accounted for across balances and reward accounting. |
| Expanded comparison | Candidate started at genesis and reached height 8 in 773.83 ms including startup. At height 12 both payments and 394,169 bytes agreed. |
| Mixed peer reorganization | Separate branches from height 12 reached heights 13 and 14. The old peer selected the higher-work branch. Both retained both payments and agreed on 401,489 bytes through height 14. |
| Conservation after reorganization | Wallet totals 41.05919692 + 0.14990000 GNR, unpaid rewards 6.55604276 GNR and pool 22.23486032 GNR sum to exactly 70 test GNR. |

No change requires users to move funds, replace an address or reveal a phrase. Recovery in these fixtures assumes functioning legacy authorization. A future break in a proof system can destroy that assumption. See the [migration and emergency procedure](../../PROTOCOL_UPGRADE_GUIDE.md).

### Privacy, mining and network

Reviewed local diagnostic retention, extension permissions, caller-visible errors, peer session separation, encrypted note boundaries and the voluntary one-output payment proof. The browser fix limits diagnostic content to operation categories, timing, counts and bounded status values. It does not change endpoint permissions or enable telemetry. Timing and network metadata can still reveal information. User-exported payment proofs deliberately disclose the selected payment.

The ordinary full and light paths were exercised through store, compact sync and wallet tests. CUDA checks compared 64 returned hashes per probe against CPU and ran the kernel suite. CUDA on RTX 5090 and OpenCL on both RTX 5090 and Intel Graphics returned CPU-verifiable solutions for synthetic Devnet jobs. No public pool or running miner was used. Isolated tests healed a 1,100 versus 1,200 block partition and exercised restart and refund handling with Devnet plus Bitcoin Core 28.1 regtest. The swap suite dropped an initial lock and payment, resumed processing and checked timeout refunds. No real coins were involved.

### Software quality and evidence

| Local check | Outcome |
| --- | --- |
| Formatting, locked offline workspace check and Clippy across all targets with warnings denied | Passed with Rust 1.98.0 on Windows x64 |
| Final workspace test pass | 662 passed, 0 failed, 13 ignored by the default runner. Includes all 21 offline agility tests. |
| Selected ignored tests run separately | Native Android engine, hybrid signing with synthetic keys, CUDA kernels, long partition, million-swap history, three price tables and one synthetic market input passed. Four environment-dependent checks were left out, covering public Mainnet, live Bitcoin servers, the live updater and router discovery. |
| Additional suites, counted separately to avoid double counting | 14 GPU-feature PoW checks, 18 optimized ZK checks, 28 release-tool tests, 6 Android packaging tests and 19 design tests passed. Some exercise the same code as the workspace. |
| Wallet engines and UI | Android native round trip, web engine Devnet round trip, swap regtest, 180 desktop order-book layouts, 4 extension Node suites, 226 mock browser checks and a separate two-tab scenario passed. |
| Android | 30 direct and 28 Play unit tests passed. Both unsigned packages passed native alignment and catalogue checks. Direct APK alignment and absence of the external updater in Play were checked. Lint had 0 errors, 24 direct and 20 Play warnings. |
| Website | Built locally with verified previous downloads. Four affected pages across ten languages and three browser layouts passed 120 checks. Translation checks reported no errors. Older translation warnings remain. |

The optional exchange integration harness initially omitted the Windows user context required to protect a disposable secret file. The SDK refused the operation. The failure was reproduced with a synthetic unit test. Restoring the Windows identity to the isolated launcher let the restricted-file and secrets unit tests pass. No permission check was weakened. Treat final integration and CI status as separate release evidence.

The added Rust package forbids unsafe code, performs checked parsing and exhaustively matches purposes. The protocol test overlay lives only in integration tests. Reviewed restart, concurrent worker cancellation and duplicate payment behavior with fixtures. These checks do not prove memory safety in native or GPU dependencies, eliminate all races or establish bit-for-bit reproducibility on every platform. The Windows test linker reported the existing LNK4217 warning in the Bitcoin dependency.

## Performance measurements

Local medians. The first group used eight alternating pairs of the same [Devnet harness](../../tools/crypto-agility/examples/measure.rs) against starting and candidate libraries, test profile, one Rayon worker. The same 48-block tip was produced in every pair, `c64916fadd2ffcf03975787888eacd76f4f2d5ade01f8679d822b7dab199cf8f`. Peak memory was sampled at roughly 10 ms intervals. The machine also ran other checks.

| Measure | Starting | Candidate |
| --- | ---: | ---: |
| CPU full hashes per second, small dataset | 233,490 | 282,583 |
| Proof generation, ms | 475.56 | 499.47 |
| Proof verification, ms | 1.405 | 1.458 |
| Empty block verification, ms | 0.09674 | 0.09661 |
| Verify and store one block, ms | 5.924 | 5.861 |
| Database open / reopen, ms | 22.51 / 26.58 | 21.54 / 27.27 |
| Read 48 blocks, ms | 0.1903 | 0.1741 |
| Compact verification, ms | 16.98 | 17.97 |
| Full / compact encoded payload, bytes | 16,320 / 18,388 | 16,320 / 18,388 |
| Process CPU time / wall time, ms | 2,344 / 2,652 | 2,242 / 2,595 |
| Sampled peak working set, bytes | 46,858,240 | 46,880,768 |
| Benchmark executable, bytes | 4,458,496 | 4,458,496 |

A separate eight-pair comparison measured 65,536-nonce Devnet search batches. CUDA medians were 344.5 and 363.5 µs. OpenCL medians were 1,327.5 and 1,298.5 µs on NVIDIA, 83,753 and 83,917 µs on Intel. NVIDIA utilization sampled before runs was 22.5% and 21.5%, respectively, for the entire device. These samples indicate background load only.

Four alternating trials per Windows engine on copies of the same closed height-12 database measured the following.

| Measure | Preserved engine | Fresh engine |
| --- | ---: | ---: |
| Ready for RPC, ms | 159.215 | 149.82 |
| CLI wallet rescan including launch, ms | 84.715 | 83.72 |
| Node CPU time, ms, coarse | 31 | 23.5 |
| Peak working set, bytes | 11,565,056 | 11,538,432 |
| Database bytes | 2,965,504 | 2,965,504 |
| Node executable bytes | 16,841,728 | 16,770,048 |

The one-million-swap fixture took 28.14 s to write and 134.6 µs to fetch its first page. Proof generation and compact verification medians rose by about 5% and 6% in noisy local trials. Code on these production paths is unchanged. No sustained material regression was established. Do not infer a speedup, Mainnet bandwidth, wallet GUI startup or device battery life from these measurements. Encoded payload excludes transport framing.

An independent loopback counter measured the empty-chain handshake and initial encrypted traffic across all four old/new peer combinations, with three trials each. Every trial transferred 1,326 bytes from the source and 1,422 from the receiver, excluding IP, TCP headers and RPC.

Twelve more trials used the same 10-block history with one confirmed private test payment. All four combinations synchronized the same 214,575 bytes of raw history including genesis. Each trial carried exactly 216,156 bytes from source and 2,438 from receiver, or 218,594 bytes of TCP payload including handshake and encrypted messages, measured through 350 ms of quiet. The counter retained only lengths.

## Additional preservation checks

Compared the implementation with the signed 1.0.81 tag and the source baseline. All 397 entries in the selected chain, wallet, Android, release, design and deployment paths matched, including file modes. A second pass compared production dependency graphs with workspace versions and paths normalized. Native wallet, release, Android, WebAssembly, node, miner and CLI dependencies showed no shared feature drift. The two external lock changes are installer-only.

An offline comparison exercised 4,096 deterministic synthetic histories and heights, including the lock, epoch and halving boundaries. Difficulty, share weights, reward results, serialized header round trips, header and work-input hashes, cumulative issuance and per-block accounting matched byte for byte. The two output streams had SHA-256 `12eb3bf51293bc495a75dbe76b240da3b0cd8b1f2577d2bac9043639538a7087`. This compares deterministic functions on public parameters. It does not replay a production database. A further 41 exchange SDK unit checks and eight local deployment-tool tests passed.

**Low, packaging.** The first Windows candidate showed the previous release in its embedded Updates list. The site preview was unversioned and therefore omitted from the generated wallet history. That package was set aside. Regenerate the versioned update before assembly and require the wallet, installer, extension and embedded release entry to agree on 1.0.82.

The packaging revision replaces the preview with a versioned entry and regenerates the wallet's 30-entry release history. This changes the embedded news data only. Of the 397 entries compared above, the other 396 remain identical to 1.0.81. The previous 29 most recent entries are preserved. Transaction history is unrelated to the release list. The final site candidate passed the same 120 layout checks, with direct links to the report and release.

## Findings and disposition

Severity refers to reviewed exposure. Upstream advisories are linked for their own scope.

| Severity | Finding | Disposition |
| --- | --- | --- |
| Medium | Extension diagnostics retained unnecessary request and storage metadata and exception text in memory. | Fixed in source. Verified success, failure, restart and multi-wallet scenarios. No evidence of remote exfiltration was identified in the reviewed path. |
| Medium, legacy scope | The preserved engine source lock includes fips204 0.4.6, subject to [RUSTSEC-2026-0682](https://rustsec.org/advisories/RUSTSEC-2026-0682.html). | Current source uses 0.5.1. The reviewed legacy verifier use is gated by the asset format, which is unscheduled on Mainnet and Testnet. Use fresh builds for Devnet assets. Replace and reverify retained engines before enabling assets or expanding verification uses. |
| Low | The previous installer dependency set included a withdrawn owned_ttf_parser 0.25.1. | Updated ab_glyph 0.2.32 to 0.2.33 and owned_ttf_parser to 0.25.3. Rechecked the lock, installer tests and workspace. |
| Low, future compatibility | Header-version checks are not uniform across full, compact and sampled verification interfaces. | Added explicit offline inventory checks for tip, recent and sampled versions. Existing FlyClient acceptance remains unchanged. Require explicit version handling and parity tests in any future header proposal. |
| Low, maintenance | [ttf-parser](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) and [proc-macro-error](https://rustsec.org/advisories/RUSTSEC-2024-0370.html) maintenance, and a [glib advisory](https://rustsec.org/advisories/RUSTSEC-2024-0429.html) remain in the lock. | Installer font use is limited to bundled inputs in the reviewed path. The latter two were absent from the examined active build trees. Reassess on any dependency, target or feature change. |
| Informational, configuration-dependent | Unfiltered Cargo audit exits nonzero on curve25519-dalek 4.1.3, [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). | The reviewed stable build excludes the affected backend. The project's X25519-only use is also outside the affected operation. The existing CI policy passes with its one documented exception. No new suppression was added. Reassess before changing backend, toolchain or use. |

Cargo audit examined 643 entries using advisory database revision `34c4348eb368207fb6b5322181ae126a39881ce6`. The raw result includes one advisory and three warnings. The older engine lock was checked separately. Fixing a source dependency cannot patch a previously signed binary.

## Remaining gates

Test and record the exact release revision on Windows, Linux and macOS CI. Check that the packaged engines match the preserved, signed baseline, verify all manifests and aliases and keep separately signed macOS downloads pinned until independently verified. Recheck localized links before publishing. Physical phone behavior, full Mainnet replay, live deployment, all GPU models and independent cryptographic review are outside this local evidence. This assessment confers no authority to waive those gates or to change consensus.
