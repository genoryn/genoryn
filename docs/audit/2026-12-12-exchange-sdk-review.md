# Review of the Genoryn Exchange SDK 0.1.0-beta.1

**Date:** 12 December 2026 · **Code reviewed:** `exchange-sdk/` on the 1.0.69 release branch ·
**Fixes released in:** the SDK as published with 1.0.69

*Internal, AI-assisted review, read-only and from the attacker's side, of the SDK that lets an
exchange or a service take GNR deposits and send withdrawals through its own node. Every finding
was checked against the code, and every fix has a test. This is not a substitute for an audit by
a specialised firm. **The SDK is a beta: it is not production-ready until an independent security
review has been done.** The full design, threat table, test evidence and run log are in
[exchange-sdk/docs/SECURITY.md](../../exchange-sdk/docs/SECURITY.md); its limits are in
[LIMITATIONS.md](../../exchange-sdk/docs/LIMITATIONS.md).*

## What the SDK does not change

Genoryn does not change for exchanges; exchanges integrate with Genoryn. The SDK lives in its own
folder and its own Cargo workspace, and changes nothing in the node, the wallet or the rules of
the chain:

* **Privacy is mandatory.** There are no transparent transactions, no viewing or master keys for
  anyone else, no telemetry and no blacklisting. The SDK sees only the payments to the exchange's
  own wallet, as any wallet does.
* **Disclosure is voluntary.** A customer can prove a payment with the payment proof the wallet
  already makes; the SDK checks it against the node. Proofs are never published.
* **Compliance is off-chain.** Whatever an exchange must record, it records in its own systems.
* **Consensus is untouched.** The SDK talks only to the exchange's own node (genoryn.io and the
  public seed nodes are refused) and uses the unchanged wallet engine.

## Summary

No issue was found that lets a customer or a node take coins from the exchange, or that breaks
the privacy of anyone's payments. 20 findings: 0 critical, 0 high, 6 medium, 8 low,
6 informational. All are fixed.

## The medium ones, in short

* **A database restored from a backup.** Withdrawals sent after the backup could be sent again.
  Now the wallet keeps a mark of its database, a database that does not match stops crediting and
  sending until the operator accepts it, and a withdrawal that looks already paid goes to review
  instead of being paid again.
* **Cancelling a withdrawal in doubt.** A withdrawal whose answer was lost could be cancelled and
  paid again. Now it can be cancelled only once it can no longer be in a block.
* **The exchange's own change.** After the wallet's history was lost, its own change could look
  like an unknown deposit and be given to a customer who claimed it. Now it is recognised as the
  exchange's own, and giving an unknown deposit to a customer needs that customer's payment proof.
* **One peer could stop crediting.** Now the median height of at least three peers decides
  whether the node is behind.
* **The check command ran withdrawals.** Now it only reads.
* **A wallet-engine feature the published code did not have.** Now the SDK builds and passes its
  tests against both 1.0.68 and 1.0.69.

## The low and informational ones

Authentication now comes before the rate limit; operator actions and the background work no
longer overwrite each other; only an explicit refusal counts as "not sent"; a withdrawal counts as
expired only after the reorganisation window; challenges of other exchanges are not hidden;
invisible characters are removed from memos; secret files and the database are readable only by
their owner; the privacy and compatibility documents say exactly what the node learns. Redirects
are refused, withdrawals have a default limit of 1,000 GNR, and the health check no longer reads
every record.

## Tests

41 unit tests pass against both the 1.0.68 and the 1.0.69 crates, and the devnet end-to-end run
(two nodes, a miner, deposits, withdrawals, challenges, a disputed deposit, a restored database
and a real reorganisation) passes. Details in the SDK's security report.

## Known limits

* Whoever controls the exchange's server controls its hot wallet; keep it small.
* A node cut off from honest peers is limited by proof of work and the more-work rule, not
  stopped. Run the node with good connections.
* Not yet reviewed by an independent firm.
