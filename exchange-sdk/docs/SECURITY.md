# Security report - GENORYN Exchange SDK 0.1.0-beta.1

**Status: beta. Not production-ready until an independent security review has been done.**
This report is the authors' own. A first separate review (2026-12-12, internal and
AI-assisted, not by an independent firm) found no critical issue; its findings and their
fixes are in [section 5](#5-review-findings-and-fixes).

## 1. Design

```
customer wallet ──(shielded payment, memo = reference)──▶ GENORYN network
                                                              │
exchange servers:  kryptond (own node) ◀── light-client checks ── genoryn-exchange
                                                                     │  ├─ exchange wallet file (encrypted)
                                                                     │  ├─ redb database
                                                                     └──┴─ local JSON API (127.0.0.1, token)
                                                                              ▲
                                                                       exchange back office
```

- One process, `genoryn-exchange`: a background **cycle** (every `poll_secs`) and the
  **API**. A cycle: read `/v1/info` → sync the wallet (FlyClient-proven tip, every
  compact block checked against its header, headers checked as a full node checks them,
  the wallet refuses a chain with less work than one it verified) → evaluate the
  fail-closed **gate** → record new payments → re-check recent blocks → credit → work on
  withdrawals.
- The wallet is the unchanged `krypton-wallet-core` engine; its file stays encrypted
  (Argon2id + XChaCha20-Poly1305). The SDK never reads or exposes the recovery phrase.
- **Locating a payment.** For each new note the wallet found, the SDK fetches the block
  from the node and accepts it only if its header is in the proven chain (MMR inclusion
  proof against the proven tip) and its transactions hash to the header's `tx_root`. The
  transaction id and output index found there form the deposit key `<txid>:<output>`.
- **Database.** redb; every change is one ACID transaction, durable on return. Deposit
  keys are unique; a note commitment maps to one key; withdrawal ids are unique;
  challenge nonces and challenge payments are unique. At start the database is bound to
  one network, one wallet (fingerprint of its address) and one exchange id, every record
  is read, and the indexes are rebuilt if they do not match their records.

## 2. Threats handled

| # | Threat | Handling | Evidence |
| --- | --- | --- | --- |
| T1 | A node lies about the chain (fake blocks, fake confirmations) | FlyClient tip with proof of work, compact blocks and raw blocks checked against proven headers, more-work rule; confirmations counted from the proven tip | wallet-core engine; `verified_block`, `block_check`; devnet test |
| T2 | Crediting while the node is cut off, behind, stuck or unreachable, without letting one peer stall it | gate: wallet at proven tip, `min_peers`, median of peer heights (≥ 3 peers), `best_peer_height` only after the tip stalled `behind_grace_secs`, `max_tip_age_secs`; any error ends the cycle with nothing credited | unit `gate_is_fail_closed`, `median_needs_three_peers`; devnet step 7 |
| T3 | Double credit (restart, replay, same payment seen twice, two instances, a replaced or restored database) | unique `(txid, output)` key in one transaction; status machine; seq numbers; data-dir lock; `db_id` in every feed answer; the wallet's record of the database stops crediting when it does not match | unit `deposits_are_idempotent_and_sequenced`, `a_replaced_or_older_database_is_noticed`; devnet steps 1-2, 6c |
| T4 | Reorganisation removes a credited deposit | re-check every deposit's block until `confirmations + reorg_watch_blocks` deep; `reversed` + error log + `/health` count; a node whose header is not in its own proven chain is an error, never a reversal | unit `reorganisations`; devnet step 8 (two nodes, real reorg) |
| T5 | Crediting the wrong account (typos, garbage memos, look-alikes) | random 60-bit references, exact match after normalisation, everything else to the manual queue; Krypton coins never credited as GNR | unit `classification`, `look_alikes_and_garbage`; devnet step 1 |
| T6 | Operator mistakes or false claims on disputes; the exchange's own change given away | assignment only from the manual queue, once, with an operator name **and the customer's payment proof verified for that exact `txid:output`**; outputs of transactions spending the wallet's own nullifiers are `own`, never assignable | unit `assign_only_from_the_manual_queue`, `classification`; devnet steps 6, 6b |
| T7 | Paying a withdrawal twice | id unique, same id + other details refused; state written before sending; before sending, the wallet history is searched for an unclaimed payment with the same details (→ `needs_review`); a database the wallet does not recognise stops sending; only a node 4xx refusal is "not sent", a timeout or a proxy 5xx is uncertain (→ `needs_review`, never resent); cancelling an uncertain one needs its transaction lifetime + the reorg window to have passed and no unexplained spend; a rebroadcast resends the same signed transaction only (valid once, never after expiry); `expired` only after expiry + reorg window | unit `withdrawal_ids_are_used_once`, `refusal_and_uncertainty_are_told_apart`, `only_refusals_and_pre_submit_errors_are_safe_to_retry`, `withdrawal_safety_rules`; devnet steps 4, 6c |
| T8 | Challenge replay / forgery / expiry abuse | MAC (keyed BLAKE3 under a key derived from the exchange secret), exchange id bound, nonce 128-bit, single use and one payment per challenge enforced in one transaction, expiry checked at verification and against the block time, min confirmations, memo must equal the challenge exactly, payment must go to the exchange | unit `tampering_and_foreign_challenges_are_refused`, `challenges_are_used_once`; devnet step 5 |
| T9 | Contacting shared infrastructure, telemetry | only `node_url`; loopback/private by default; genoryn.io always refused; no other outbound connection exists in the code; refuses to start when `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` would route the node traffic through a proxy (unless `allow_proxy_env`) | unit `node_url_policy`, `proxy_variables_are_noticed`; code review of all network calls (only `NodeClient` with `node_url`) |
| T10 | API abuse | loopback by default (other addresses need `allow_non_loopback`), bearer token (≥ 32 characters, constant-time compare) checked **before** the rate limit, a separate small budget for requests without the token, body limit, timeout, at most `max_heavy` proof verifications at once, strict JSON (unknown fields refused); operator actions and cycles serialised | unit `token_is_required`, `bodies_and_rates_are_limited`, `requests_without_the_token_cannot_use_up_the_budget`; devnet step 3 |
| T11 | Secret leakage | passwords, token and secret from env or file, zeroized, never in errors or logs; init writes secrets to new files only (0600 on Unix, user-only ACL on Windows), never prints them; data folder 0700 and database 0600 on Unix (user-only ACL for a new folder on Windows); warnings at start for anything others can read; raw transactions not shown by the API | unit `errors_never_contain_the_secret`, `secrets_from_env_or_file`, `restricted_files_are_private`, `icacls_listing` |
| T12 | Resource exhaustion by a hostile payer or node | node responses size-capped by `NodeClient`; new deposits per cycle capped; dust recorded, not queued; challenge store capped and pruned; withdrawal queue capped; page size ≤ 1000 | config validation tests |
| T13 | Crash or power loss | redb transactions; index rebuild at start; interrupted withdrawals settled at start (`recover`) | unit `reopen_check_and_index_repair`; devnet step 2 |
| T14 | Terminal / log injection and disguised memos | control characters and invisible formatting characters (bidi controls, zero-width, tags) removed from memos before they are stored or shown; `memo_flagged` set | unit `classification` |
| T15 | Hidden payments | a `gxc1.` memo is a challenge only if this exchange issued it; anything else stays in the manual queue | unit `classification` |

## 3. Residual risks (see LIMITATIONS.md)

- An eclipsed node that lies about its peers: limited by proof-of-work verification and
  the more-work rule, not eliminated. Run the node with good connectivity.
- Whoever controls the server controls the hot wallet. Keep the hot wallet small.
- The local API has no TLS; keep it on loopback.
- The wallet engine and light client are GENORYN's; their own audits apply.
- Not yet reviewed by an independent firm.

## 4. Test evidence

Unit tests (`cargo test`), 39 tests: config and node-URL policy, proxy variables, secrets,
file permissions, references, challenges, the fail-closed gate (median and stall rules),
classification (own outputs, foreign `gxc1.` memos, invisible characters), crediting,
reorganisation rules, withdrawal safety rules (expiry window, unexplained spends, guarded
cancel), refusal vs uncertain submission against a local HTTP stub (400 with a reason vs
502/504/408/429/unreadable/timeout), redirect refusal, the database (idempotency,
sequence, read-only check vs repair, status counters, the database mark, references,
withdrawals, challenges, operator assignment) and the API guard (token, body size, rate,
separate budget without the token).

Devnet end to end (`cargo test --test devnet -- --ignored --nocapture`): two `kryptond`
on loopback, a CPU miner, an exchange wallet and a customer wallet made from fresh
temporary phrases:

1. deposit with the reference (typed in lower case with spaces) → `pending` below N,
   `credited` at N; a payment with an unknown memo → manual queue, never credited; no
   change or reward recorded as a deposit;
2. restart → same records and sequence numbers; a second instance on the same data dir
   refused;
3. API: no token → 401; `/health`, `/deposits` paging with `db_id`, `/deposits/unknown`,
   bad status 400;
4. withdrawal: 202 then 200 for the same id, 409 for other details, own address refused,
   above the default 1,000 GNR limit refused; the read-only `inspect` (`check`) leaves a
   queued withdrawal queued and the deposit feed unchanged; `confirmed` with a payment
   proof that verifies with `proof::verify` against the node (amount, memo, recipient);
   an unpayable withdrawal stays queued with the reason and is cancelled;
5. challenge: wrong challenge / tampered challenge → 422, valid → verified once, replay →
   409, expired → 410; the payment is filed as `challenge`;
6. disputed deposit: the customer's proof shows the unknown deposit; a proof of a
   payment to someone else says so; garbage → 400; assignment without a proof → 400, with
   the proof of another payment → 422, with the right proof → credited; second
   assignment → 409;
   6b. the exchange wallet restored from its phrase (history lost) with a new database:
   the change of the earlier withdrawal is filed as `own`, is not in the manual queue
   and cannot be assigned;
   6c. the database deleted → a new `db_id`, service in doubt; the database restored from
   a backup made before the withdrawal → same `db_id`, service in doubt, nothing sent or
   credited; the back office posts the same withdrawal again → stays queued; after the
   operator accepts the database it goes to `needs_review` with the original payment as
   its candidate (not paid twice); `resolve paid_by` links it → `confirmed` with the
   original txid and proof;
7. node stopped → cycle fails, `/health` `failing`, nothing changed;
8. node B forked from a copy of A, outmined it; A reconnected to B and reorganised → the
   deposit credited on A's branch became `reversed`; older deposits stay credited.

Not covered end to end: a node that is *behind its peers* (it catches up within seconds on
a two-node devnet, so the state cannot be held), and a submission whose answer is lost
(a timeout or a proxy 5xx after the node took the transaction). Both are covered by unit
tests (`gate_is_fail_closed`; `refusal_and_uncertainty_are_told_apart`,
`withdrawal_safety_rules`), and the "nothing credited when the gate fails" path is
exercised end to end by steps 6c and 7.

## Run log

2026-12-12, Windows 11 x86_64, Rust 1.98.0, kryptond and krypton-miner 1.0.68 built from
the same source tree (release), CPU mining (4 threads, 50 %), N = 4:

After the refusal-signal follow-up: `cargo test` 41 passed and `cargo clippy --all-targets
-- -D warnings` clean, both against the 1.0.69 working tree (`krypton_refused` set) and
against the `HEAD` 1.0.68 crates (not set). The devnet end to end was not rerun: the
successful send path is unchanged; only the error a refusal carries and how the SDK files
a refused or unacknowledged send changed, which the unit tests cover against a local HTTP
stub.

After the review fixes (same machine and toolchain):

- `cargo test` (unit): 39 passed, 0 failed; `cargo clippy --all-targets -- -D warnings`:
  clean.
- The same SDK sources built (`cargo check --all-targets`) and unit-tested (39 passed)
  against the repository's `HEAD` crates (1.0.68, exported with `git archive`), which
  have no `net` feature in `krypton-wallet-core`.
- devnet end to end, run 3 (all steps above, including 6b and 6c): passed in 864 s;
  credited deposit observed as (1, pending), (2, pending), (3, pending), (4, credited);
  reorganisation: A at block 44, B reached block 46 with more work, the deposit became
  `reversed`.

Before the review:

- `cargo test` (unit): 31 passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings`: clean.
- devnet end to end, run 1: passed in 837 s. Run 2 (after the last library change):
  passed in 816 s. Run 2 observed the credited deposit as (1, pending), (2, pending),
  (3, pending), (4, credited); the reorganisation: A at block 43 with the deposit
  credited, B forked from the copy and reached block 45 with more work, A switched to B,
  the deposit became `reversed` within one cycle.
- `genoryn-exchange run` against the devnet node left by run 2: `/health` `ok`,
  `crediting: true`, 401 without the token, `/deposits` listed; process killed hard;
  `genoryn-exchange check` afterwards: database consistent (4 deposits, 2 withdrawals),
  synced, crediting allowed.
- `genoryn-exchange init`: writes the config and two 64-character secret files, refuses
  to overwrite; a config naming `seed.genoryn.io` is refused.
- Repository root: `cargo metadata` lists the same 18 workspace members (none from
  `exchange-sdk/`), and `cargo check --workspace` passes.

## 5. Review findings and fixes

| Finding | Severity | Fix | Tests |
| --- | --- | --- | --- |
| A database restored from an old backup (or deleted) while the wallet is current: withdrawals sent after the backup queued and paid again; a deleted database answers 404 and the back office posts again; `seq` restarts and `since` cursors skip | medium | before a withdrawal is sent, the wallet history is searched for an unclaimed payment with the same address, amount and memo (→ `needs_review` with `candidates`, settled by `resolve paid_by` / `not_paid_by`); a random `db_id` in `/health` and `/deposits`; the wallet file keeps the database's mark (`db_id`, last seq, withdrawal changes, withdrawals) and a database that does not match stops sending and crediting until `POST /admin/accept-database` | `a_replaced_or_older_database_is_noticed`; devnet 6c |
| Cancelling `needs_review` without checks pays twice if the node had taken the transaction | medium | an uncertain withdrawal can be cancelled only when the wallet is past its start height + 120 + `reorg_watch_blocks` and shows no spent note that its recorded payments do not explain; otherwise only `resolve paid_by`; aligned with the 1.0.69 wallet engine, which keeps a send as sent unless the node explicitly refuses it | `withdrawal_safety_rules` |
| Own change / merge outputs recorded as `unknown` after the wallet history is lost, then assignable to a customer | medium | outputs of a transaction that spends one of the wallet's own nullifiers are `own`; `/deposits/assign` requires the customer's payment proof verified for that exact `txid:output` | `classification`; devnet 6, 6b |
| One peer can stall crediting through `best_peer_height` | medium | the median of `/v1/peers` heights (≥ 3 peers) decides "behind"; the highest claim counts only after the proven tip stalled for `behind_grace_secs` | `gate_is_fail_closed`, `median_needs_three_peers` |
| `check` ran a full cycle (credits, withdrawals, recovery) | medium | `check` uses `inspect`: database check without repair, sync, gate, count of unrecorded payments; nothing credited, sent or settled | `reopen_check_and_index_repair`; devnet 4 |
| The SDK asked for a `krypton-wallet-core` feature that only the uncommitted tree has | medium | default features only; builds and passes its unit tests against `HEAD` (1.0.68) and the working tree | build against `git archive HEAD` |
| Rate limit applied before authentication | low | token first; requests without it have their own small budget | `requests_without_the_token_cannot_use_up_the_budget` |
| Lost update between an operator assignment and a cycle | low | operator actions take the cycle lock | code review |
| "transaction rejected" treated as safe to retry | low | the SDK submits withdrawals itself: only HTTP 4xx (not 408/429) with a JSON reason is a refusal; 502/504, timeouts and unreadable answers are uncertain → `needs_review` | `refusal_and_uncertainty_are_told_apart`, `only_refusals_and_pre_submit_errors_are_safe_to_retry` |
| `expired` one block after expiry | low | only after expiry + `reorg_watch_blocks` | `withdrawal_safety_rules` |
| Any `gxc1.` memo hidden as `challenge` | low | only challenges this exchange issued; others go to the manual queue | `classification` |
| Invisible formatting characters in memos | low | removed and flagged (`memo_flagged`) | `classification` |
| File permissions | low | Unix 0700/0600 for data folder, database and secrets; Windows user-only ACL for secrets and new data folders, warning at start otherwise | `restricted_files_are_private`, `icacls_listing` |
| Privacy and compatibility documents overclaimed | low | PRIVACY: what the node itself learns; COMPATIBILITY: `/v1/peers`, `/v1/mempool`, automatic re-`POST /v1/tx` | docs |
| Follow-up: use the explicit refusal signal of 1.0.69 | - | `build.rs` sets `krypton_refused` when the crates have `krypton_light::Refused` and `Wallet::unacknowledged`; then a refusal reaches the wallet engine as `Refused` (it undoes the send), refused withdrawals are queued again and `failed` after 3 refusals, and an unacknowledged send stays `submitted` with the engine's reason; against 1.0.68 the same rules run on the SDK's own reading of the HTTP answer | `the_wallet_engine_gets_the_refusal_signal`, `refused_withdrawals_are_retried_then_failed`, `refusal_and_uncertainty_are_told_apart` (41 unit tests pass against both 1.0.68 and 1.0.69) |
| Redirects followed; no withdrawal limit by default; `/health` O(n) | info | `/v1/info`, `/v1/peers` and submissions refuse redirects (documented for the rest); `max_amount` defaults to 1,000 GNR (0 explicitly for none); `/health` reads status counters kept with each write | `redirects_are_refused`, `example_config_is_the_defaults`, `reopen_check_and_index_repair` |
