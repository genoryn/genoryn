# Security review of Genoryn Krypton 1.0.68

**Date:** 11 December 2026 · **Code reviewed:** the 1.0.68 release branch and Genoryn Talks
1.2.4 · **Fixes released in:** 1.0.68 and Talks 1.2.4

*Internal, AI-assisted review of everything 1.0.68 adds or changes, before release. One review of
the whole change, then independent reviewers, each in one area in depth and from the attacker's
side: the money paths (refunds, swap contracts, the Bitcoin side, contacts), the market price and
the node, the wallet's local API and pages with the website, and Genoryn Talks. Every finding was
checked against the code, and every fix has a test that shows the attack failing; the money
fixes were also run end to end on a test network. The reviews were read-only. This is not a
substitute for an audit by a specialised firm. It follows the
[1.0.67 review](2026-12-10-security-review-1.0.67.md).*

## Summary

No issue was found that lets anyone mint coins beyond the schedule, spend someone else's GNR,
break the privacy of transfers, forge a block, or reach a wallet's keys. No consensus rule
changed: nothing under `krypton-core`, the proof-of-work hashing, `krypton-zk`, `krypton-crypto`
or `krypton-p2p`. Every node and wallet keeps working with every other: one network.

24 findings: 0 critical, 2 high, 6 medium, 15 low, 1 informational. All are fixed in 1.0.68 and
Talks 1.2.4, except one low that is reduced (see the end).

The two high ones were in the new market price (gnr-price-3.1), before any release had it:

* **Self-swaps before the week could set the band (P-1).** The band around the swaps took its
  first value without the confidence rule, so three small self-swaps made a week earlier could
  pin the published price far outside every real offer. Now the band starts from the 30-day
  swaps, where a few swaps weigh little, and a band that misses the offers heads for their
  middle instead of staying outside them.
* **Self-taken offers (P-2).** A maker could mark his own offers as taken, so that nobody else
  could fill them, and push the middle of the book. Now a taken offer counts no better than the
  open offers of its side, and the window of offers that count is set by open offers only.

## The medium ones, in short

* **A finished swap's payment (R-1).** With the new hourly look at swap contracts, a buyer's
  wallet could have taken back the bitcoin of a finished swap whose claim had not reached a
  block. Never released: now the swap's own payment is never taken back by any path; only other
  payments into the contract are returned. Tested end to end on a test network.
* **A node's watcher (R-2).** In a rare case, a node watching a swap for a wallet that is away
  could send the buyer's refund after the buyer had already taken the GNR. This one is older
  than 1.0.68. Now the watcher reads, on the GNR chain, whether the GNR lock was claimed (the
  rules of the chain let a claim in only before the lock's end), and then never sends that
  refund. **Nodes should update.**
* **Forged refund proofs (R-3).** A proof of a small extra payment could be shown as the
  refund of a whole swap. Now a proof names the swap's own payment, and the checker reports a
  seller's claim of it.
* **Contacts that only look the same (C-1).** An imported list could add a second "Alice"
  that looks the same as the real one, with invisible characters or letters of another
  alphabet, and another address. Now such names are refused.
* **Many small offers (P-3).** Fifty offers of the minimum size at a better price could push a
  deep side of the book out of the price. Now the offers that count are chosen by their coins
  too, and the deposit checks of counted offers take at most half of each round.
* **The price check (P-4).** `verifymarketprice` did not compare the price a board shows with
  the one it recomputes. Now it does, exactly, and refuses a method it does not know.

## The low ones

Fifteen smaller issues: fourteen fixed, one reduced (below).

* Refunds: what a proof says it was is now checked or marked as not checked; the proof reader
  is strict; the payer is read from the earlier transaction; a contract that cannot be
  emptied is looked at again later, not every round; one failing swap no longer stops the
  others; one lying Bitcoin server can no longer end the look at a contract; a proof no longer
  says where the bitcoin went later, and sharing one warns when it names the balance address;
  the refund check names nothing of a wallet past its lock time.
* Price: the newest-swaps price needs three swaps found on chain; the band's centre is
  published.
* Talks: a "verified" or "official" claim written with lookalike or hidden characters is
  caught; names that sound like a check by Talks are refused for proof cards; a matching
  secret no longer shows a tick, because the author chooses both the secret and the lock;
  characters that turn text around are removed everywhere; the list of who is online is worked
  out once for everyone.

The informational one: the website's script for moved pages now refuses an address that starts
with two slashes.

## Reduced, not removed

* **Sweeping a deposit under the wallet lock.** When "Look and send back" finds bitcoin left at
  an offer's deposit address, it still sends it back while holding the wallet. Every other look
  at the chain now runs without the lock. This is rare and slows the wallet for a moment; it
  moves nothing it should not.

## Known limits

* In a thin market, real funded offers near the best prices can still move the price within the
  honest offers (on the board of 10 December, from 89 to 155 sat). Anyone can take those offers.
* The reviews are internal and AI-assisted. Independent reviews are welcome and will be
  published at genoryn.io/audits.
