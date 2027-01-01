# Desktop payment review

**Local pre-release engineering review** · Windows · baseline b0bfd44 · isolated Devnet

## Results

707 Rust workspace tests and 82 desktop JavaScript tests passed. No failures. The workspace marked 13 tests as ignored. The two-way and concurrent native Devnet scenarios and the separate UI exercise below are additional checks.

| Isolated Devnet | Send request to response | Start to pending detection | Response to detection |
|---|---:|---:|---:|
| A → B | 0.836 s | 1.223 s | 0.387 s |
| B → A | 0.955 s | 1.347 s | 0.392 s |

The final desktop browser run showed a pending receipt **1.369 s after the confirmation click**. A Chromium profile opened the compiled wallet's own pages on Windows and used two disposable wallets on different local Devnet peers. The test checked that no submit occurred before confirmation, that one POST followed confirmation, that the pending value was not spendable, and that the wallet requested one sound with no repeated notification after the next block. This is a sound-event assertion, not a test of a physical speaker.

The timing table uses HTTP requests to the native wallet and polling at 100 ms. It excludes the user's time reviewing the payment. The desktop run uses the ordinary UI refresh and observer. These are individual local samples. There is no measured speedup factor, external network latency estimate or guarantee of settlement by a deadline.

## Observed native checks

- incorrect active wallet_id rejected before debit
- wallet switch, lock, restart, pending only after 20 s
- receiver node offline and reconnected
- confirmed at height 8, exact output commitment, amount and fee
- confirmed at height 9, exact output commitment, amount and fee
- two equal receipts and one insufficient-funds rejection in 1.277s
- two-source send, two unique notes, two fees, exact balance at height 11
- two-way native transfers, peer sync and cleanup

## Fixes and scope

- Kept transaction creation, proof checks, consensus and block acceptance in their existing implementations. Parallel work is limited to independent preparation and node reads. The submitting path still waits for explicit confirmation.
- Bound each desktop review to its active wallet ID and the backend spend to the same unlocked file and session. Checked stale responses after lock or switch. Submitted the per-transaction fee shown in the review.
- Added bounded, local-only node event handling with timed fallback. A cached observation can prompt a fresh state read but cannot itself change available funds. Partial lists and expired observations do not prove that a payment settled.
- Prevented same-amount receipts from masking each other. Kept pending data out of new permanent storage. Kept the existing sound and screen controls.
- The first test configuration still attempted unrelated public price and update requests. The Windows Devnet guards were corrected before the final tests. Mainnet settings were left unchanged. A monitor sampled 1,133 snapshots of the final native test processes and found zero non-loopback TCP entries. Sampling began during test funding and did not cover startup or traffic between samples.
- Verified the generated macOS UI on Windows, including empty success responses and readiness lost during review. No native macOS build, mobile build or mainnet payment was attempted.
- Tested the separate local visual simulation. Its synthetic balance increases only after a simulated block and payment POSTs are rejected. Its fixed timing is not a benchmark.

## Boundaries

This is an internal review of the payment change. A sender using two isolated copies of a wallet can still present conflicting pending transfers. The local concurrency check used independent wallets and two simultaneous requests to one of them. It did not establish irrevocable settlement before block confirmation. A remote or private node continues on the normal refresh schedule.

## Workspace tests explicitly ignored by the suite

- devnet::native_wallet_devnet_roundtrip
- mainnet_probe::disposable_mainnet_light_scan_resumes
- sign::tests::hybrid_sign_verify
- cuda::tests::each_kernel_matches_cpu
- tests::a_partition_longer_than_a_thousand_blocks_heals
- btc::tests::the_public_servers_answer_alike
- price::live::live_table
- price::sim3::sim3_table
- price::sim::sim_table
- price::tests::real_market
- update::tests::the_release_page_names_a_version
- history::tests::a_million_swaps
- portmap::tests::finds_this_networks_router
