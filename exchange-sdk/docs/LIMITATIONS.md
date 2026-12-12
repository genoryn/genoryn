# Limitations

**Status: beta. Not production-ready until an independent security review has been done.**

## By design (GENORYN is not changed for exchanges)

- **No viewing credential for other wallets.** The SDK can only see payments to the
  exchange's own wallet. There is no viewing key, master key or watch-only credential over
  any other user, and there will not be one through the SDK.
- **No KEM decapsulation challenge.** Proving control of an address by decrypting a
  challenge sent to its ML-KEM key would need wallets to implement a new feature. Wallets
  are not changed, so the sender check uses ordinary payments and payment proofs instead.
- **No signature ownership proofs.** The ML-DSA key of a wallet is not bound to its
  addresses, so a signature cannot prove that someone owns an address. The SDK offers no
  "sign a message" check.
- **An incoming view cannot see spends.** Even the exchange's knowledge of its own
  deposits says nothing about what a customer does with other funds.
- **The sender check proves little, on purpose**: control of the funds spent in one
  transaction after the challenge was issued. Not identity, not address ownership, not
  source of funds.

## Of this version

- **Single wallet, single instance.** One `genoryn-exchange` per data directory (enforced
  by a lock); the wallet file must not be used by another program at the same time.
- **Reversals are flagged, not undone.** A credited deposit whose block leaves the chain
  becomes `reversed`; the exchange decides what to do with the customer's balance.
- **Uncertain withdrawals need a person.** If the service stops, or the node's answer is
  a timeout or a proxy error, at the moment a withdrawal is submitted, it becomes
  `needs_review` and is never sent again automatically. It can be cancelled only once no
  transaction made then can still be mined and the wallet shows no unexplained spend;
  until then it can only be linked to a payment (`paid_by`). The unexplained-spend check
  compares spend heights with the wallet's own confirmed sends; a wallet that also does
  other things (swaps, vaults) can make it refuse a cancel that would be safe.
- **A restored or replaced database stops the service** until an operator accepts it.
  The check relies on the record in the wallet file; if both the wallet file and the
  database are restored from the same old backup, the history search before each send is
  the remaining safeguard (it sees only payments the restored wallet rescans as its own
  sends, i.e. those it still has a history entry for; a wallet restored from its phrase
  has none, and then `needs_review` for uncertain sends and the operator's records are
  what is left).
- **Expired withdrawals are not retried**; the exchange creates a new one (new id). A
  withdrawal counts as expired only `reorg_watch_blocks` after its expiry height.
- **Fees** come from the own node's estimate (or a fixed fee); no replace-by-fee.
- **Throughput**: proving a withdrawal takes seconds; a few withdrawals per cycle
  (`withdrawals.max_per_cycle`). Many small deposit notes are merged first, which waits
  for a block.
- **Database growth**: every deposit and withdrawal is kept; withdrawals and deposits
  past the re-check window are skipped cheaply but still read once per cycle. Very large
  histories (millions of records) were not tested.
- **"Node behind" is checked against the node's own view**: the median of the heights its
  peers reported at connection (`/v1/peers`, at least three peers), the highest claimed
  height once the tip has stalled for `behind_grace_secs`, peers and tip age. Peer
  heights from `/v1/peers` date from when each peer connected, so the median catches a
  node that is far behind rather than one a few blocks behind; a node that is behind and
  still catching up is credited on (its chain is the heavier one it follows). A node
  isolated from the honest network by an attacker (eclipse) that also lies about its
  peers is not detected beyond these checks and the wallet's proof-of-work verification;
  run the node with good connectivity.
- **File permissions on Windows**: a new data folder and the secret files `init` writes
  get a user-only ACL (via `icacls`); existing files and folders are only checked, with a
  warning at start if `Everyone`, `Users`, `Authenticated Users` or `INTERACTIVE` can
  read them.
- **Redirects**: `/v1/info` and `/v1/peers` refuse them; the GENORYN client used for the
  other reads follows them (all it reads is verified against the proven chain, but
  `node_url` must point at the node itself).
- **No TLS** in the local API; keep it on loopback or put a TLS proxy in front.
- **Krypton coins** (non-GNR) sent to the exchange are recorded as `not_gnr` and never
  credited; handle them by hand.
- Tested on devnet only (see SECURITY.md); not yet on mainnet.
