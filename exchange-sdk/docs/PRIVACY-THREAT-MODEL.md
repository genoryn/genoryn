# Privacy threat model

GENORYN payments are shielded: amounts, senders, recipients and memos are encrypted on
chain. The SDK keeps it that way. **Privacy is mandatory, disclosure is voluntary,
compliance happens off-chain.**

## What the exchange learns

Only what any recipient learns about payments **to itself**, plus what a customer chooses
to disclose:

1. **Payments to the exchange's own address**: amount, memo (the deposit reference), the
   block and the transaction id. This is what its own wallet decrypts; nothing about the
   sender is in it.
2. **Its own withdrawals**: recipient address, amount, memo (it made them).
3. **A payment proof a customer hands over** (disputed deposit, sender check): that one
   transaction output's amount, memo, recipient (short address) and confirmation height.
   It is handed over voluntarily, for one payment.
4. **What its own node sees** anyway (blocks, mempool) - public, encrypted data.

## What the exchange can never learn through the SDK

- A customer's **balance**, other payments, other addresses or notes.
- **Who sent** a deposit: no sender address exists on chain, and nothing in the SDK asks
  for one.
- **Where funds came from**: the sender check proves control of the funds spent in one
  transaction, not their origin.
- Anything about **other users**: there is no viewing key, master key or any credential
  over anyone else's wallet, and the SDK cannot create one.
- What a customer **spends** later: an incoming view cannot see spends, and the SDK has
  no view at all beyond the exchange's own wallet.

## What others learn because of the SDK

Nothing, **as long as the node is really the exchange's own.**

- The SDK talks to **one server only: the node in `node_url`** (loopback or private
  network by default). It never contacts genoryn.io, sends no telemetry and has no
  update check.
- All trial decryption and matching happens inside the exchange's own wallet, on the
  exchange's servers.
- **What that node does learn:** which blocks the SDK fetches in full (the blocks that
  contain payments to the exchange), which transactions it looks up (its own
  withdrawals; transactions named in payment proofs it verifies), the transactions it
  submits (and resubmits) first-hand, and when. Anyone who runs that node, or can read its
  traffic, can link those blocks and transactions to the exchange. That is why the node
  must be the exchange's own: a node on a "private network" that someone else operates
  (a hosting provider's, a shared office's) learns all of this; so does a remote node
  allowed with `allow_remote_node`, and anyone on the path if it is reached over plain
  http.
- Customers do not have to tell anybody else anything.

## Threats to customers' privacy and how they are handled

| Threat | Handling |
| --- | --- |
| A shared node correlating the exchange's queries | the SDK refuses non-local nodes unless explicitly allowed, always refuses genoryn.io, refuses proxy variables unless allowed, and refuses redirects on `/v1/info` and `/v1/peers`; it cannot tell who operates a private-network address, so the operator must make sure the node is its own |
| Deposit references linking accounts | references are random (60 bits), not derived from account ids |
| Payment proofs leaking | proofs given to `/proofs/verify` or `/challenges/verify` are not stored or logged; only `txid:output` of a challenge payment is kept for replay protection |
| Logs leaking memos or proofs | logs carry counts, states and keys `txid:output`, never memos, proofs, passwords or tokens |
| The API reached by others | loopback by default, bearer token, rate and size limits |
| A database dump | holds the exchange's own deposits and withdrawals (amounts, memos, account ids, its own payment proofs): protect it like any customer ledger |

## What the exchange still must do

- Protect its server, database, wallet file and secrets.
- Treat payment proofs (its own and customers') as sensitive records.
- Apply its own compliance rules off-chain, with information customers provide.
