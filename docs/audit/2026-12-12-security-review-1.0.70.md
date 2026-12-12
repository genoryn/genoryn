# Security review of Genoryn Krypton 1.0.70

**Date:** 12 December 2026 · **Code reviewed:** the 1.0.70 release branch: the return of
bitcoin from ended buy offers, Quick Swap's list of offers, the Tor fix, the browser extension's
startup and its mainnet sync · **Fixes released in:** 1.0.70

*Internal, AI-assisted review, read-only and from the attacker's side, of everything 1.0.70
changes, in three rounds before release. Every finding was checked against the code, and every
fix has a test. This is not a substitute for an audit by a specialised firm. It follows the
[1.0.69 review](2026-12-12-security-review-1.0.69.md).*

## Summary

No issue was found that lets anyone mint coins, spend someone else's GNR, break the privacy of
transfers or reach a wallet's keys. No consensus rule and no peer-to-peer code changed.

16 findings: 0 critical, 1 high, 2 medium, 13 low. All are fixed in 1.0.70.

The high one was in the new Quick Swap list, before any release had it:

* **A picked offer could be topped up (Q-1).** When the offer a user picked held less than the
  amount typed, or its maker did not answer, the wallet went on to buy or sell the rest from other
  offers, with their own fees. Now a picked offer is exactly the one part the user confirmed;
  if it does not go through, the order ends and nothing more is paid.

## The medium ones

* **Retrying a stuck deposit never ended (D-1).** The new return of bitcoin from ended buy offers
  retried a deposit it could not empty every hour, forever, and a wallet with one could not be
  removed. Now retries slow down from one hour to a day and stop after 40 tries or 30 days, and
  the Refunds page then points to Look and send back.
* **A payment whose answer was lost (E-1).** When the browser stopped the extension in the middle
  of a payment, the popup suggested trying again, although the payment might already have been
  sent. Now it says to check History first, and it never sends a payment twice.

## The low ones

* Ended buy offers: only deposits that go back to the wallet's own Bitcoin balance are returned by
  themselves (never an address typed long ago); at most three are tried per round; dust can no
  longer hold up a deposit; a deposit a running swap uses is never touched; a take that arrives
  after an offer ended is refused; purchases paid from the balance no longer keep the wallet busy;
  coins left at a deposit after its watch are retried; an empty deposit no longer reports an error
  when the fee server is down; old offers say what happens to their bitcoin.
* Quick Swap: an offer listed twice by the board is left out.
* Extension: the 24 words are never kept in a background job; job results expire after a minute and
  are cleared on lock; keeping the background worker awake has an upper limit, and the automatic
  lock still runs while it works.
* Tor: a request through Tor waits at most 45 seconds and a sync round at most two minutes, so the
  wallet is never held for minutes.

## Verified safe

* Bitcoin from an ended offer goes only to the address saved with that offer, which since 1.0.56
  is the wallet's own Bitcoin balance; nothing can be sent twice.
* A picked Quick Swap offer is started only on the terms the user confirmed, re-read from the board;
  a changed offer is refused.
* With a private mode on, no request goes around Tor, and a transaction's broadcast is never
  retried.
* The extension's longer request limit keeps every other rule: https only, no user name or
  password in an address, plain http only to this computer.
* A wallet file written by 1.0.70 still opens in 1.0.69, and the other way round.

## Known limits

* The reviews are internal and AI-assisted. Independent reviews are welcome and will be published
  at genoryn.io/audits.
