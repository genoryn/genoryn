# GENORYN Exchange SDK (beta)

Status: **beta. Not production-ready until an independent security review is done.**
Licence: MIT OR Apache-2.0 (as the GENORYN repository).

The SDK lets an exchange (or any business) accept and pay out GNR with its **own** node
and its **own** wallet. It is a separate program, `genoryn-exchange`, plus a Rust library.

It does not change GENORYN in any way: no consensus change, no new node endpoint, no
change to wallets. Customers pay with the wallets they already have. Privacy stays
mandatory; anything a customer discloses (a payment proof) is disclosed voluntarily. The
SDK talks to exactly one server: the node URL you configure (default
`http://127.0.0.1:30334`). It never contacts genoryn.io or any shared node and sends no
telemetry. Node hosts outside loopback and private networks are refused unless
`allow_remote_node = true` (with a warning); it refuses to start if a proxy variable
(`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`) would carry the node traffic elsewhere, unless
`allow_proxy_env = true`; and a node that answers `/v1/info` or `/v1/peers` with a
redirect is refused. (Other reads go through the GENORYN client, which follows redirects;
everything it reads is checked against the proof-of-work-proven chain, but `node_url`
must be the node itself, not a forwarding address.)

What it does:

- **Deposits**: credits a payment to a customer account when its encrypted memo is that
  account's deposit reference and it has N confirmations (default 10). Fail-closed,
  idempotent per `(txid, output)`, reorganisation-aware. Payments with any other memo go to
  a manual queue and are never credited automatically.
- **Withdrawals**: sends GNR with a memo, idempotent per withdrawal id, and keeps the
  payment proof (`gnrpay1...`) for your records. Never pays twice, even if the database
  is restored from an old backup (see [Database in doubt](#database-in-doubt)).
- **Disputed deposits**: verifies a customer's payment proof on your node; credit only
  by an explicit operator action that includes that proof.
- **Sender check** (optional): a challenge the customer answers with a tiny payment and
  its proof. See [what it proves and what it does not](#sender-check).
- **Local JSON API** for your back office: loopback only by default, bearer token, size
  and rate limits.

See also: [SECURITY.md](SECURITY.md), [COMPATIBILITY.md](COMPATIBILITY.md),
[PRIVACY-THREAT-MODEL.md](PRIVACY-THREAT-MODEL.md), [LIMITATIONS.md](LIMITATIONS.md).

## Quick start

1. **Run your own node** (`kryptond`) on the same server or your private network, fully
   synced, with normal peers. Its API stays on loopback (the default).
2. **Create the exchange wallet** with the command-line wallet (write the 24 words on
   paper; they are shown once):

   ```
   krypton-wallet-cli --wallet exchange.wallet new
   ```

3. **Build the SDK** (its own Cargo workspace inside the GENORYN source tree):

   ```
   cd exchange-sdk
   cargo build --release
   ```

4. **Write the config and secrets** (an exchange secret and an API token are written to
   new files next to the config, readable only by you: mode 0600 on Unix, an ACL for the
   current user on Windows; nothing is printed):

   ```
   genoryn-exchange init --config /srv/gnr/genoryn-exchange.toml --exchange-id myexchange
   ```

   Edit `wallet_file`, then give the wallet password through the environment variable
   `GENORYN_EXCHANGE_WALLET_PASSWORD` or a `wallet_password_file`. All options with their
   defaults: [`../genoryn-exchange.example.toml`](../genoryn-exchange.example.toml).

5. **Check**, then **run**:

   ```
   genoryn-exchange check --config /srv/gnr/genoryn-exchange.toml
   genoryn-exchange run   --config /srv/gnr/genoryn-exchange.toml
   ```

   `check` is read-only: it checks the database without repairing it, syncs the wallet
   (as any sync does), evaluates the fail-closed checks and counts payments not recorded
   yet; it credits nothing, sends nothing and settles nothing. `run` makes its data folder
   and database private to its user (0700/0600 on Unix; a new data folder gets a
   user-only ACL on Windows) and warns at start about any secret, wallet, database or
   folder that other users can read. `RUST_LOG=info` (default) logs counts and states,
   never secrets, memos or proofs.

## Deposits

Each customer account gets one **deposit reference**, e.g. `GX7K3M9Q2R8T4V`:
`POST /references {"account":"alice"}`. Show the customer your deposit address
(`GET /health` → `deposit_address`) and the reference, and ask them to put the reference
in the payment's **memo**. The memo is encrypted to your wallet: nobody else reads it.

Format: the prefix (`deposits.reference_prefix`, default `GX`) and 12 random Crockford
base32 characters (60 bits). Matching ignores case and surrounding spaces and reads the
look-alike letters O, I, L as 0, 1, 1. A reference is random, not derived from the account.
Control characters and invisible formatting characters (bidirectional controls,
zero-width characters) are removed from memos; `memo_flagged: true` says that happened.

A payment is filed as:

| status | meaning |
| --- | --- |
| `pending` | names an account, waiting for N confirmations |
| `credited` | credited (seq number changes, see below) |
| `unknown` | memo names no reference (or a challenge this exchange did not issue): manual queue, never credited by itself |
| `orphaned` | not credited yet and its block left the chain; back when re-mined |
| `reversed` | it was credited and its block left the chain: **act on it** |
| `challenge` | a payment answering a challenge this exchange issued |
| `dust` | below `deposits.min_amount` |
| `not_gnr` | a Krypton coin, not GNR: manual handling |
| `own` | an output of a transaction that spends the wallet's own notes (change, merges): the exchange's own money, never a deposit, never assignable |

Your back office polls `GET /deposits?since=<next_since>` and applies each record by
its key `<txid>:<output>`. Every status change gets a new, higher `seq`, so each change is
seen once; applying the same record twice must be a no-op on your side too. Every answer
carries `db_id`, a random id of the database: **if it changes, the database was replaced;
restart your cursor at 0 and rely on the keys** (and check `/health`).

**Fail-closed.** In a cycle nothing is credited unless:
- the wallet synced to the tip the node proved by proof of work (FlyClient), with every
  block checked against its header;
- the node has at least `min_peers` peers;
- it is not behind its peers: the median of the heights its peers reported (with at least
  three peers) is not above its own (`max_behind_blocks`), and the highest height any
  single peer claims (`best_peer_height`) counts only once the proven tip has not moved
  for `behind_grace_secs` (default 600), so one peer cannot stall crediting by claiming
  a height while a node that is really stuck still stops it;
- the newest block is not older than `max_tip_age_secs`;
- the database is not in doubt (below).

`GET /health` says `crediting: false` and why.

**Reorganisations.** Every deposit's block is re-checked against the proven chain each
cycle until `confirmations + reorg_watch_blocks` deep. A credited deposit whose block
left the chain becomes `reversed` (logged as an error, counted in `/health`); you decide
what to do with the customer's balance. A pending one becomes `orphaned` and returns
when mined again.

**Disputed deposits.** A customer who paid with a wrong memo gives you the payment proof
from their wallet (History → payment proof). `POST /proofs/verify {"proof":"gnrpay1..."}`
checks it on your node and shows whether it paid you and the deposit record. Crediting
needs an operator decision with that proof: `POST /deposits/assign
{"txid":"…","output":0,"account":"alice","operator":"jane","proof":"gnrpay1..."}`. The
proof is verified again for exactly that `txid:output`; only `unknown` deposits can be
assigned, once; the deposit is then credited after its N confirmations like any other.
Only the payer (or the recipient) can make a payment proof, so nobody can claim the
exchange's own change this way.

## Withdrawals

```
POST /withdrawals {"id":"w-2026-0001","address":"gnr1...","amount":150000000,"memo":"payout 1"}
GET  /withdrawals/w-2026-0001
```

`amount` is in krypton (1 GNR = 100,000,000); one withdrawal is at most
`withdrawals.max_amount` (default 1,000 GNR; set 0 explicitly for no limit). The id is
yours: the same id with the same details returns the existing withdrawal; with other
details it is refused (409). The service sends queued withdrawals in its cycle (merging
small notes first when needed); `GET` then shows `txid`, `proof` (the payment proof for
your records), `expiry`, `confirmations` and `status`:

`queued` → (`merging`) → `sending` → `submitted` → `confirmed`, or

- `expired`: not mined, and its expiry height (about 120 blocks after sending) is more
  than `reorg_watch_blocks` behind; the coins are back and nothing is retried: create a
  new withdrawal;
- `cancelled`;
- `failed`: the node explicitly refused the transaction three times (`last_error` gives
  its reason). Nothing was paid; a refused withdrawal is queued again after the first
  and second refusal, then given up; create a new withdrawal (new id) to try again;
- `needs_review`: either it is not certain whether it was paid (a timeout or a proxy
  error while submitting, a stop while sending), or the wallet already shows a payment
  with the same address, amount and memo that no withdrawal claims (`candidates`; e.g. a
  database restored from an old backup).

Settling `needs_review`:

- `POST /withdrawals/{id}/resolve {"operator":"jane","paid_by":"<txid>"}` links it to the
  wallet payment that paid it;
- `POST /withdrawals/{id}/resolve {"operator":"jane","not_paid_by":["<txid>",…]}` (only
  for `candidates`, naming all of them) declares those payments foreign and queues the
  withdrawal again;
- `POST /withdrawals/{id}/cancel {"operator":"jane"}` for an uncertain send only once no
  transaction made then can still be mined (the wallet is past its start height + 120 +
  `reorg_watch_blocks`) **and** the wallet shows no spent note that no recorded payment
  explains; otherwise it is refused.

Only an explicit refusal by the node (HTTP 4xx other than 408/429, with its JSON reason;
`krypton_light::Refused` in 1.0.69) counts as "not sent" and lets the withdrawal be
retried; a 502/504 from a proxy, a timeout or an unreadable answer is uncertain. With the
1.0.69 wallet engine an uncertain send stays `submitted` (its `last_error` says "sent, but
no node has confirmed taking it yet: …" until a node does) and is watched like any other;
with 1.0.68 it goes to `needs_review`. A submitted transaction that left the node's
mempool is sent again unchanged (`POST /v1/tx`) until its expiry; it can be mined once at
most.

## Database in doubt

The wallet file (encrypted) remembers the database it last worked with: its `db_id`, the
last deposit sequence number and how many withdrawal changes it holds. At start, a
database with another id (replaced or deleted) or with less (restored from an older
backup) puts the service in doubt: **nothing is sent or credited** (`/health`:
`database_locked`, `crediting: false`) until an operator has checked it and calls `POST
/admin/accept-database {"operator":"jane"}`. Independently of that, before any withdrawal
is sent the wallet's history is searched for a payment with the same details that no
withdrawal claims; if there is one, the withdrawal goes to `needs_review` instead of being
paid again.

## Sender check

Optional. `POST /challenges {"label":"alice"}` (or `{}`) returns a challenge text such as
`gxc1.myexchange.1797050000.<32 hex nonce>.<32 hex MAC>`, your address and the minimum
amount. The customer pays that amount with exactly the challenge as the
memo and gives you the payment proof; `POST /challenges/verify {"challenge":"…","proof":"…"}`
verifies proof, memo, expiry and single use.

**What it proves:** whoever made that payment controlled the funds spent in that one
transaction, after the challenge was issued. **Not** identity, **not** ownership of an
address or wallet, **not** the source of funds. Payment proofs are sensitive: store them
only as your policy requires.

## API

All endpoints need `Authorization: Bearer <token>`. JSON in and out; errors are
`{"error": "...", "code": "..."}`. The token is checked before the rate limit, and
requests without it have a small budget of their own, so they cannot use up yours.

| method | path | |
| --- | --- | --- |
| GET | `/health` | sync state, crediting allowed or not, `db_id`, `database_locked`, counts, deposit address |
| GET | `/deposits?since=&limit=&status=` | changes after `since` (seq), oldest first, with `db_id` |
| GET | `/deposits/unknown?limit=` | the manual queue |
| POST | `/deposits/assign` | operator assigns an unknown deposit to an account (with the customer's proof) |
| POST | `/references` | the account's deposit reference (made once) |
| POST | `/withdrawals` | queue a withdrawal (idempotent by id) |
| GET | `/withdrawals/{id}` | its state, txid and payment proof |
| POST | `/withdrawals/{id}/cancel` | cancel a queued withdrawal, or one under review when that is safe |
| POST | `/withdrawals/{id}/resolve` | settle one under review (`paid_by` / `not_paid_by`) |
| POST | `/admin/accept-database` | accept a database in doubt after checking it |
| POST | `/proofs/verify` | verify a payment proof on your node |
| POST | `/challenges` | issue a sender-check challenge |
| POST | `/challenges/verify` | verify a challenge payment |

Codes: 400 invalid, 401 no/wrong token, 404 not found, 409 conflict or replay, 410
expired, 413 body too large, 422 proof rejected or not confirmed yet, 429 rate limit,
503 busy.

## Using the library

`genoryn_exchange::Service::open(config)`, then `recover()` once, then `cycle()` on a
timer (or `service::run_loop`), and `api::router(service, token)` for the HTTP API;
`inspect()` is the read-only check. Call `Service` methods from threads with a large stack
(the binary uses 32 MiB; wallet sync and proof verification recurse deeply), and from
blocking threads, not async tasks (the node client is blocking).

## Tests

```
cargo test                                   # unit tests
cargo test --test devnet -- --ignored --nocapture
```

The second runs the whole flow on a private devnet (two `kryptond`, a CPU miner,
synthetic wallets); see [SECURITY.md](SECURITY.md#4-test-evidence).
