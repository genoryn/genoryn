# Security review of Genoryn Krypton 1.0.69

**Date:** 12 December 2026 · **Code reviewed:** the 1.0.69 release branch: the desktop wallet,
the new browser extension (its wallet engine and its pages), the node's new extension access,
the miner's new CUDA kernels, the website and the Exchange SDK · **Fixes released in:** 1.0.69

*Internal, AI-assisted review of everything 1.0.69 adds or changes, before release. Separate
reviewers, each in one area in depth and from the attacker's side: the desktop wallet (the
interrupted-payment fix, one-click Tor and the two private modes, sounds, Talks controls, News),
the Exchange SDK, the website with the miner's new kernel, the extension's wallet engine
(storage, memory, the light client, the exchange), the extension's pages with the node's
extension access, and the miner's new multi-thread CUDA kernel. Every finding was checked against the code, and every fix has a test that
shows the attack failing. The reviews were read-only. This is not a substitute for an audit by
a specialised firm. It follows the [1.0.68 review](2026-12-11-security-review-1.0.68.md). The
Exchange SDK has its own report: [Exchange SDK review](2026-12-12-exchange-sdk-review.md).*

## Summary

No issue was found that lets anyone mint coins beyond the schedule, spend someone else's GNR,
break the privacy of transfers, forge a block, or reach a wallet's keys. No consensus rule
changed: nothing under `krypton-core`, the proof-of-work hashing, `krypton-zk`, `krypton-crypto`
or `krypton-p2p`. The node's peer-to-peer code is unchanged. Every node and wallet keeps working
with every other: one network.

Wallet, extension, node, miner and website: 53 findings. 1 high, 9 medium, 29 low and
14 informational. All are fixed in 1.0.69; one fix leaves a rare case (see the end). The
Exchange SDK's 20 findings (6 medium, 8 low, 6 informational) are in its own report; all are
fixed.

The high one was in the browser extension, before any release had it:

* **A refused payment could undo other work (E-1).** When every node refused a payment, the
  extension put the whole wallet back as it was before the payment, and with it any other change
  made at the same moment, such as a step of a swap or a changed password. Now only the refused
  transaction is undone, by a new function of the wallet engine, and everything that builds a
  transaction or changes a wallet runs one at a time.

## The medium ones, in short

Desktop wallet:

* **Any program on the Tor ports was taken for Tor (W-1).** Now the wallet starts the Tor that
  comes with it first, and trusts a Tor already running only if it is this user's Tor or Tor
  Browser and Tor's own check confirms it.
* **A payment whose answer was lost (W-2).** A payment was undone after any error, even a
  timeout after a node had taken it, so sending again could pay twice. Now a payment is undone
  only when the nodes explicitly refuse it; otherwise it stays sent and the wallet sends the same
  transaction again until it expires.
* **Sending again after leaving a private mode (W-3).** A payment made in a private mode could be
  sent again later without Tor. Now it is sent again only in the same or a more private mode.

Browser extension and node:

* **Two payments at once (E-2).** A payment from the popup and one from a full tab could both go
  through. Now a second payment of the same wallet waits for the first to finish.
* **An older copy saved over a newer one (E-3).** Saving several wallets at once could store an
  older copy of one of them. Now saves run one at a time, each with the wallet's newest state.
* **A contact named like an address (E-4).** A contact whose name was someone else's address
  could change who a payment went to. Now such names are refused, the name is looked up only
  when the text is not an address, and the confirm screen names the contact.
* **An offer that changed while you looked (E-5).** Taking an offer used its current terms, not
  the ones you confirmed. Now the confirmed terms go with the request, and a changed offer is
  refused before anything is reserved.
* **Any extension could use a local node without limits (N-1).** The node's new extension
  access accepted every extension, and requests from this computer had no rate limit. Now each
  extension has its own budget on a local node, only the requests the wallet extension uses are
  allowed, and the node's owner can name the extensions it accepts or refuse them all
  (`--api-extension`, `KRYPTON_API_EXTENSIONS`).

Website:

* **The coin of a payment proof (S-1).** The proof checker on the website, in the wallet and in
  the command line showed a proof's amount as GNR without reading which coin it names. No other
  coin exists on the chain today; now every checker shows the coin.

## The low ones

Twenty-nine smaller issues, all fixed; one fix leaves a rare case (below).

* Desktop wallet: a miner running on a remote node is stopped when a private mode is turned on;
  turning the node on in Fully private needs the password; a privacy setting that cannot be read
  counts as private, not off; the wallet no longer shows a private mode when its Tor gateway
  could not start; "Look and send back" touches the extension's deposits only when asked.
* Extension wallet engine: unlocking an open wallet no longer resets it; a failed transaction no
  longer stops the others of the same batch; secrets are wiped from memory (key derivation
  unchanged, proven by a known-answer test); wrong-password counts survive a restart of the
  browser's worker; a backup asking for too much memory is refused; answers from the offer board
  are capped at 8 MiB; removing a wallet for good can no longer delete another wallet's kept
  copy; a step of a swap that stopped half-way can no longer be sent later.
* Extension pages: the network fee shown is the fee paid, and the total counts every merge
  step; a Bitcoin "max" payment sends the amount confirmed; the Bitcoin node password is kept in
  the encrypted wallet file and shown masked; contacts' addresses, deleting contacts, importing
  them and exporting trades ask for the password; a site permission is asked only after the
  password is accepted; the extension file no longer contains the builder's folder names, a
  stale build is refused, and its files have the same line endings on every system, so builds
  match; the page security policy is stricter.
* Website: a proof can no longer reach the address bar before the page's script runs; a proof
  pasted later is still recognised; the extension link points to the current release.

The informational ones: the extension's notes about swaps and locking now match the code, and
looking up a short address asks only the nodes you chose; five wording and robustness notes in
the desktop wallet; a draft comment and a structured-data escape on the website.

## The miner's new kernels

The CUDA kernel now reads memory with 8 threads per hash, each reading its own 16 bytes of every
128-byte read, as the best Ethash miners did. It was reviewed separately: no critical, high or
medium issue. The hashes are bit for bit those of the processor, every found nonce is still checked
on the processor before it is sent, and nothing in the hash, the dataset or verification changed.
Four low issues were fixed: the start-up self-test now covers several blocks and checks what a
search returns; a card whose lane kernel disagrees with the processor falls back to the previous
kernel instead of stopping; listing devices no longer runs work on a card; and each card's nonce
range is wider. Five informational notes were fixed too. On an RTX 5090 with the mainnet dataset the
new kernel measured 125 MH/s against 58 MH/s for the previous one with other programs using the
card, and 161 against 74 MH/s in a later run with less load.


The GTX 10 kernel was compared with the existing one: only its target differs, built from the
same source, and every share is still checked on the processor before it is sent. On an
RTX 5090 both kernels gave exactly the processor's hashes. No GTX 10 card was available, so the
kernel is new and not yet tested on a real GTX 10 card.

## A rare case left

* **A miner started at the moment a private mode is turned on.** If the miner is started in the
  same instant as the switch, it can start once against a remote node before it is stopped. Rare,
  and it moves no coins.

## Known limits

* The extension trusts its Bitcoin server for the Bitcoin side of a swap, as the desktop wallet
  does, and reads incoming payments in the mempool before they are proven in a block.
* A node can pretend to refuse a payment. A user who then pays again with other coins pays twice;
  the wallet says when a payment's outcome is uncertain.
* On a local node, any extension can still use the allowed requests within its budget unless
  the owner names the extensions it accepts.
* The Exchange SDK is a beta: not production-ready until an independent security review.
* The reviews are internal and AI-assisted. Independent reviews are welcome and will be
  published at genoryn.io/audits.
