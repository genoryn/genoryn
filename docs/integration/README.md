# Integrating Genoryn Krypton

For exchanges, payment processors, wallets, explorers and anyone who wants to accept, hold or
show GNR. The same guide, with the logo files, is at
[genoryn.io/integrate](https://genoryn.io/integrate).

**Status:** GNR is not listed on any exchange yet, and there is no official listing process,
fee or contact: the software is open source and anyone may integrate it. GNR exists only on its
own chain. A token called Genoryn or GNR on Solana, Ethereum or any other chain is not GNR and
is not backed by it ([genoryn.io/real-gnr](https://genoryn.io/real-gnr)).

## The coin

| | |
|---|---|
| Name, ticker | Genoryn Krypton, `GNR` |
| Chain | Its own layer-1 chain (not a token, not a fork); chain id `genoryn-krypton-mainnet-1`, genesis `3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3` |
| Decimals | 8: 1 GNR = 100,000,000 krypton (the smallest unit) |
| Maximum supply | 21,000,000 GNR; 5 GNR a block, halving every 2,100,000 blocks |
| Block time | 60 seconds on average (difficulty: LWMA over the last 91 blocks, every block) |
| Proof of work | KryptoHash v1 (memory-bandwidth bound, GPU and CPU) |
| Privacy | Every transfer is a zk-STARK proof: amounts, senders, recipients and memos are hidden |
| Keys and encryption | No elliptic curve guards coins: hash-based zk-STARK spends, notes encrypted with X25519 + ML-KEM-1024, peers with X25519 + ML-KEM-768, releases signed with ML-DSA-87 + SLH-DSA |
| Addresses | Full `gnr1…` (about 2,600 characters, with the post-quantum key and a 128-bit checksum) or short `gnrs1…` (a hash of the full one, resolved by a node and checked against that hash) |
| Ports (mainnet) | P2P `30333`, node API `30334` (bind it to localhost) |

## 1. Run your own node

Never credit deposits from someone else's node. On Ubuntu 24.04+ or Debian 13+:

```sh
curl -fLO https://github.com/genoryn/genoryn/releases/download/v<version>/genoryn-krypton_<version>_amd64.deb
curl -fLO https://github.com/genoryn/genoryn/releases/download/v<version>/SHA256SUMS
sha256sum -c SHA256SUMS --ignore-missing
sudo apt install ./genoryn-krypton_<version>_amd64.deb
sudo bash /usr/lib/genoryn-krypton/deploy/setup-server.sh mainnet   # user krypton, systemd, sandboxed
curl -s http://127.0.0.1:30334/v1/info                               # synced when height == best_peer_height
```

`SHA256SUMS` is signed with the hybrid post-quantum release key (`docs/release-key.pub`,
fingerprint `e4567fb116258bdd`): check `SHA256SUMS.sig` with
`cargo run --release -p krypton-release -- verify docs/release-key.pub SHA256SUMS SHA256SUMS.sig`.
Other distributions: the `linux-x64.tar.gz` archive holds the same programs; from source:
`cargo build --release -p kryptond`. Step by step: [genoryn.io/full-node](https://genoryn.io/full-node).

**Docker.** There is no official image. A container needs nothing but the signed Linux archive:

```dockerfile
FROM debian:13-slim
ARG V=<version>
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
 && curl -fLO https://github.com/genoryn/genoryn/releases/download/v$V/genoryn-krypton-$V-linux-x64.tar.gz \
 && curl -fLO https://github.com/genoryn/genoryn/releases/download/v$V/SHA256SUMS \
 && sha256sum -c SHA256SUMS --ignore-missing \
 && tar -xzf genoryn-krypton-$V-linux-x64.tar.gz && mv genoryn-krypton-$V /opt/krypton \
 && rm -rf /var/lib/apt/lists/* genoryn-krypton-* SHA256SUMS
EXPOSE 30333
VOLUME /data
CMD ["/opt/krypton/kryptond", "--network", "mainnet", "--data-dir", "/data", "--rpc", "0.0.0.0:30334"]
```

Publish only port 30333 to the internet; keep 30334 on a private network (`-p 127.0.0.1:30334:30334`).

## 2. Accept deposits

Transfers are shielded, so nobody (you included) can watch an address on the chain. Your wallet
finds what was paid to it by trying to decrypt every new output with its key.

1. Create one service wallet: `krypton-wallet-cli --node http://127.0.0.1:30334 new`. Write the
   24-word recovery phrase down offline. `krypton-wallet-cli address` prints its address (full
   and short form; `--publish` makes the short form resolve on your node).
2. A wallet has one address. Tell each customer a **deposit reference** to put in the payment's
   memo (up to 128 bytes, encrypted for you alone), or give large customers a wallet of their own.
3. Sync and read what arrived: `krypton-wallet-cli sync` then `history` lists every payment with
   its block (or `pending`), amount and memo. Run it from a scheduler; it verifies every block
   and proof it reads against your node.
4. Credit a deposit after **10 confirmations** (about 10 minutes), more for large amounts.
   Mining payout notes can be spent only 100 blocks after they are paid.
5. A deposit without its reference is not lost: ask the customer for a **payment proof**. Their
   wallet makes one for any payment they sent (History, *Proof*, or
   `krypton-wallet-cli prove-payment <txid>`): a `gnrpay1…` text. Check it with
   `krypton-wallet-cli verify-payment <proof>` or `POST /v1/verify-payment
   {"proof": "gnrpay1…", "address": "<your address>"}`: it shows the amount, memo, recipient,
   block and confirmations, checked against the chain, and reveals nothing else of the sender.

**Why 10 confirmations.** The valid chain with the most cumulative work wins, so a recent block
can be replaced by a heavier branch, and a reorganization undoes the replaced blocks exactly. A
payment in a replaced block is unconfirmed again until the new branch includes it, and it is
gone if the new branch spends the same coins (a double spend). Every block on top of a payment
makes replacing it cost more mining: 10 confirmations is about ten minutes of the whole
network's work. For amounts that matter to you wait longer (60 or more), and stop crediting
while your node is behind the network (`height` < `best_peer_height` in `/v1/info`).

## 3. Pay withdrawals

```sh
krypton-wallet-cli --node http://127.0.0.1:30334 send <gnr1… or gnrs1… address> <amount in GNR> --memo <reference>
```

- Check the address first: `GET /v1/validate/{address}` (or JSON-RPC `validateaddress`). A
  short `gnrs1…` address is resolved by the node and checked against its hash by the wallet.
- A transaction spends at most two notes. Run `consolidate` from time to time (the wallet also
  consolidates by itself in parallel rounds when a payment needs it).
- Fees are a market: `GET /v1/fee` returns `economy_per_kb`, `normal_per_kb` and `fast_per_kb`
  (krypton per KB). A transfer is about 100 KB and wallets pay `rate × 128`; the relay floor is
  10 krypton per KB (about 0.00001 GNR a transfer). `send` uses the normal rate unless `--fee` is given.
- Keep only what withdrawals need in this hot wallet; keep the rest in a wallet whose phrase
  never touches an online computer. Your customers can ask you for a payment proof of every
  withdrawal (`prove-payment <txid>`).

## Node API

REST under `/v1`, JSON-RPC 2.0 at `/rpc`, and a WebSocket at `/v1/ws`
(`apps/kryptond/src/rpc.rs`). Mainnet listens on `127.0.0.1:30334` by default.

```sh
curl -s localhost:30334/v1/info
curl -s localhost:30334/v1/fee
curl -s localhost:30334/v1/validate/<address>
curl -s localhost:30334/v1/tx/<txid>
curl -s localhost:30334/rpc -d '{"jsonrpc":"2.0","id":1,"method":"getblock","params":[100]}'
```

| What | REST | JSON-RPC |
|---|---|---|
| Height, tip, peers, hashrate | `GET /v1/info` | `getinfo`, `getblockcount`, `getbestblockhash` |
| Blocks and headers | `GET /v1/block/{height or hash}`, `/v1/blocks`, `/v1/header/{height}` | `getblock`, `getblockhash`, `getblockheader` |
| A transaction | `GET /v1/tx/{txid}` | `gettransaction` |
| Broadcast | `POST /v1/tx` | `sendrawtransaction` |
| Mempool, fees | `GET /v1/mempool`, `/v1/fee` | `getmempoolinfo` |
| Supply | `GET /v1/supply` | `getsupply` |
| Addresses | `GET /v1/validate/{address}`, `/v1/address/{short}` | `validateaddress` |
| Payment proofs | `POST /v1/verify-payment` | |
| Peers | `GET /v1/peers` | `getpeerinfo` |

### Browser extension (1.0.69)

The node answers pages of other websites only with public reads, and a node on your own
computer answers only programs and pages of that computer. The one exception is the Genoryn
Krypton browser extension, whose requests carry `Origin: chrome-extension://<id>`: it may read
the public data its wallet uses and post transactions, its short address and the swap board's
writes (the list is `EXTENSION_READS` / `EXTENSION_POSTS` in `apps/kryptond/src/rpc.rs`).
Nothing else, and never the node's own state.

On your own computer, where your wallet and miner are not rate limited, every extension has a
request budget of its own (eight clients' worth; a full sync from genesis fits in it), and
`429` beyond it. Which extensions may come at all is yours to choose:

| `--api-extension` / `KRYPTON_API_EXTENSIONS` | Extensions accepted |
|---|---|
| not set | any (the extension from the Chrome Web Store works with your node as it is) |
| `<id>[,<id>...]` | only these (32 letters `a`–`p`, shown in `chrome://extensions`) |
| `none` | none |

```sh
kryptond --api-extension abcdefghijklmnopabcdefghijklmnop
KRYPTON_API_EXTENSIONS=none kryptond
```

## Wallets

Embed `krypton-wallet-core` (Rust) and implement `ChainSource`, or use the provided HTTP
`NodeClient`. Keys, scanning and proving stay on the device. For other languages use the C ABI
(`crates/krypton-sdk/include/krypton.h`) for address validation and amounts, and the node API.

## Explorers

Use `/v1/blocks`, `/v1/block/{id}`, `/v1/tx/{txid}`, `/v1/nullifier/{hex}` and the WebSocket
feed. Amounts and parties of transfers are not public by design; show fees, sizes and proofs.

## Mining

There are no pools: the protocol pays every miner in proportion to its shares
([rewards.md](../spec/rewards.md)). `POST /v1/mining/template {address}` returns a job
(`pow_hash`, `difficulty`, `target`, `epoch`, `chain_seed`); `POST /v1/mining/submit
{job_id, nonce}` submits it. `GET /v1/miner/{address}` shows a miner's unpaid balance and next
payout height; `GET /v1/shares` the shares waiting to be credited.

## Trading with bitcoin

GNR and BTC are exchanged by atomic swaps between wallets on the public offer board
(`/v1/swap/*`, [atomic-swaps.md](../spec/atomic-swaps.md)); the market price is computed from
completed swaps whose bitcoin was found on the Bitcoin chain ([market-price.md](../spec/market-price.md),
`GET /v1/swap/market`). Live: [genoryn.io/exchange](https://genoryn.io/exchange).

## Logo

Official files, free to use to show GNR: [genoryn.io/assets/genoryn-logos.zip](https://genoryn.io/assets/genoryn-logos.zip)
(the SVG mark on a dark and a light tile, the sign alone in black and in white, and PNG icons
of 192 and 512 pixels). Do not change the mark or its proportions.
