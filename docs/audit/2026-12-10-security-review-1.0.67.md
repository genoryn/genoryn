# Security review of Genoryn Krypton 1.0.67

**Date:** 10 December 2026 · **Code reviewed:** the 1.0.67 release branch · **Fixes released
in:** 1.0.67

*Internal, AI-assisted review of everything 1.0.67 adds or changes, before release. One review of
the whole change, then four independent reviewers, each in one area in depth and from the
attacker's side (vaults and the wallet core; the wallet's local API and pages; the node, the
offer board and the market price; the miner, updates, the website and Talks), then two more
rounds over the fixes, and a last one over the last fixes. Every finding was checked against
the code; every fix has a test that shows the attack failing, written before the fix where it
could be. The reviews were read-only. This is not a substitute for an audit by a specialised
firm. It follows the [1.0.65 review](2026-12-01-security-review-1.0.65.md).*

## Summary

No issue was found that lets anyone mint coins beyond the schedule, spend or redirect someone
else's GNR, break the privacy of transfers, forge a block, or reach a wallet's keys. No
consensus rule changed: nothing under `krypton-core`, the proof-of-work hashing, `krypton-zk`
or `krypton-crypto`. Every node and wallet keeps working with every other: one network.

66 findings: 0 critical, 2 high, 18 medium, 46 low. 65 are fixed in 1.0.67; one low is
reduced (see the end).

The two high ones were in the vaults, both before any release had vaults:

* **A forged vault could hide a swap's GNR (V-1).** A transfer to a wallet named, in its own
  description, the outputs of the victim's swap; the wallet then set those outputs aside as
  part of the forged vault, and the GNR of the swap never showed. Now an output counts as a
  vault's only if it is paid by the transaction that spends that very vault, and the swap's own
  outputs are recognised first.
* **Forged vaults could freeze a wallet (V-2).** Cheap transfers that nobody could ever pay out
  kept the wallet proving them again and again, with the wallet locked meanwhile. Now a vault
  for this wallet is taken in only if it can be paid out, a failing step waits longer each time,
  refunds are proved without holding the wallet, and a vault can be removed from the list (and
  brought back).

## The medium ones, in short

* **Vaults:** a flood of forged vaults could keep a real inheritance out, push it out, or grow
  the wallet file without end; a node could claim that coins of a vault wallet were spent; a
  delivery the heir could not read was lost to the heir; the recipient of a vault could be
  replaced without the password; the vault word rule let guessable words through. Now: no vault
  this wallet follows is ever dropped (one pushed aside is kept and comes back), closed forged
  records are pruned, spends are checked against the verified chain, a vault code brings back a
  delivery, the recipient is set once and with the password, and a vault word is six or more
  different words of the recovery-phrase list, not in list order.
* **Market price:** one small funded offer could decide the middle of a quiet book, one
  self-reported swap could become the anchor, fake takes could pull honest offers out of the
  price, a maker could mark its own offer taken to count the same coins many times, the price
  could stay frozen beyond its band, and failing or very expensive deposit look-ups could keep
  an offer counted. Now: the anchor is the version-2 price with its protections, the middle is
  depth-weighted, the price always stays within half to twice the anchor, a taken offer keeps
  counting for at most six hours with its coins checked, one stack of coins backs one counted
  offer, a deposit counts only if it was found in the last five minutes, and look-ups are
  bounded.
* **Miner:** the payout address could be set from the environment over the address file, and
  a planted `cuda.dll` in the folder the miner was started from would have been loaded. Now the
  wallet clears that environment, the miner refuses an address and a file together, the wallet
  stops a miner that announces another address, and libraries are no longer taken from the
  current folder.
* **Updates:** an installer replaced by someone without the signing key would have been
  downloaded again every five minutes. Now a failed download waits from one hour to a day, and
  the installer is capped and hashed while it is written.
* **Website:** the trades page showed "verified on both chains" from the board's word alone.
  Now the page checks the record itself first.

## The low ones

46, all in the full list kept with the fixes: limits on answers from boards and Talks, the
automatic lock (a long time is now kept in the wallet's encrypted file and needs its password),
backups that could replace each other, the miner's resume after an update (now only for an
unlocked wallet's own address), the node-only update (a program can no longer go missing),
temperature reading (fixed paths, time limits), and smaller ones.

**Reduced, not removed:** the CUDA library the miner uses looks for a few library names before
the NVIDIA driver's own. They are no longer taken from the current folder, but a program that
can already write to the miner's own folder or to a folder of the user's search path could
still plant one. That needs write access to the computer already.

## How to stay safe

* Update: About, Check for updates. Wallets older than 1.0.43 must be updated by hand.
* For a vault word, use the six words the wallet suggests, and write them down apart from the
  24 words. A lost vault word of a time vault loses its coins.
* Choose "never" for the automatic lock only on a computer you alone use.
* Nobody ever needs your 24 words, your vault word or your wallet file.

Security problems can be reported privately: see [SECURITY.md](../../SECURITY.md).
