# Compatibility report

**Short version: nothing in GENORYN changes for exchanges, and nothing a user must
change.** The SDK works with unmodified wallets and unmodified nodes.

## What the SDK uses

| GENORYN part | How it is used | Changed? |
| --- | --- | --- |
| Consensus, transaction format, addresses, keys | used as they are, through the existing crates | no |
| `kryptond` | the exchange's own node, through its existing public `/v1` API | no |
| `krypton-wallet-core` | opening the exchange's wallet file, sync, send, payment proofs (`proof::verify`) | no |
| `krypton-light` | the existing light-client verification (FlyClient tip, compact blocks checked against headers, MMR inclusion proofs) | no |
| `krypton-core`, `krypton-pow`, `krypton-crypto` | types, block checks, proof-of-work verification | no |

The SDK lives in `exchange-sdk/`, its **own Cargo workspace**. It reads those crates by
path, with their default features only, and edits nothing outside its folder. It builds
and its unit tests pass both against the released crates (1.0.68, the repository's
`HEAD`) and against the 1.0.69 working tree.

One difference is chosen at build time: a small build script (`build.rs`) looks in the
crates it is built against for the explicit refusal signal of 1.0.69
(`krypton_light::Refused` / `refused`, `Wallet::unacknowledged`) and sets the
`krypton_refused` cfg if they are there. With it, a node's refusal of a withdrawal reaches
the wallet engine as `Refused` (so the 1.0.69 engine undoes the send and frees its notes),
and a send no node confirmed taking is shown with the engine's own reason. Without it
(1.0.68) the SDK tells a refusal from the HTTP answer of its own submission, exactly as
1.0.69 does (4xx other than 408/429, with the node's JSON reason), so both builds treat
refusals and unknown outcomes the same way. I chose this over requiring 1.0.69 because the
SDK is meant to run next to whatever node and crates an exchange already has; the check
is a text search of two source files, it is rerun when they change, and if it cannot read
them it falls back to the 1.0.68 behaviour (never to a less careful one).
`krypton_light::submit_outcome` (several nodes) is not used: the SDK submits to exactly one
node, the exchange's own. The GENORYN workspace does not list it, does
not build it and is not affected by it: deleting `exchange-sdk/` changes nothing in
GENORYN (checked with `cargo metadata` and `cargo check --workspace` at the repository
root, see [SECURITY.md](SECURITY.md#4-test-evidence)).

## Node endpoints the SDK calls (all existing; only `POST /v1/tx` writes)

Reads: `/v1/info`, `/v1/peers`, `/v1/header/{h}`, `/v1/compact`, `/v1/frontier/{h}`,
`/v1/subtree/{chunk}`, `/v1/mmrproof`, `/v1/flyclient`, `/v1/rawblock/{h}`,
`/v1/tx/{txid}`, `/v1/rawtx/{txid}`, `/v1/nullifier/{nf}`, `/v1/fee`,
`/v1/address/{short}` (to show a short address in a proof report), and `/v1/mempool`
(the wallet engine of 1.0.69 reads the whole pool during a sync to find its own
transactions without saying which they are).

Writes: `POST /v1/tx` for each withdrawal, and **automatically again**, unchanged, for a
submitted withdrawal that left the node's mempool before its expiry (and, from 1.0.69,
the wallet engine's own resend of its unconfirmed transactions). The same signed
transaction can be mined once at most.

No new endpoint was added, and only the configured node is ever contacted.

The SDK needs a node that reports `best_peer_height` in `/v1/info` (every current
`kryptond`); with an older node and `min_peers > 0` it refuses to credit (fail-closed).

## What customers do

Nothing new:

- **Deposit**: an ordinary payment from any GENORYN wallet (desktop, command line, the
  browser extension) to the exchange's address, with the deposit reference as the memo.
- **Disputed deposit / sender check**: the payment proof (`gnrpay1...`) their wallet
  already makes for their own payments; nothing else is disclosed.
- **Withdrawal**: an ordinary incoming payment. The exchange can show the customer the
  payment proof, which any wallet or the explorer verifies.

No wallet feature, setting, key or address type is needed for an exchange. No viewing
key, no special address and no change of wallet is ever asked of a customer.

## Networks

mainnet, testnet and devnet, as configured. The wallet, the node and the database are
bound to one network; a mismatch stops the service at start.

## Platforms

Wherever the GENORYN crates build (Windows, Linux, macOS); Rust 1.89 or newer. Built and
tested on Windows (x86_64) with Rust 1.98.
