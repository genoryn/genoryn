# Vaults: GNR locked until a date

Status: **implemented in the desktop wallet (1.0.67)**, on mainnet and devnet. Vaults use
the lock notes of atomic swaps ([atomic-swaps.md](atomic-swaps.md)) and nothing else:
**no consensus change, no fork**. A node or wallet of any version sees ordinary
transactions and lock spends. Code: `crates/krypton-wallet-core/src/vaults.rs` (with tests),
`apps/krypton-wallet/src/locks.rs` (API, background round), the Vaults card under Security.

## What the chain gives us

A lock note (`crates/krypton-core/src/lock.rs`) has public terms
`(hash, refund_height, claim_outputs[2], refund_outputs[2])` and two ways out, both fixed by
consensus:

* **claim**: reveals a 32-byte `s` with `SHA-256(s) = hash`; must expire before
  `refund_height`; pays exactly `claim_outputs`;
* **refund**: valid from `refund_height` on; pays exactly `refund_outputs`.

There is no upper limit on `refund_height`. Lock spends are active from `lock_height`: block
3,300 on mainnet, 0 on devnet, never yet on testnet (vaults are refused there). Anyone who
knows the terms and the openings of the pinned outputs (a `SpendHelp`) can build a spend,
but it pays only those outputs. Nobody can spend a lock note with an ordinary transaction.

Everything below is built from these two rules.

## The kinds

| Kind | Claim (before the date) | Refund (from the date) |
|---|---|---|
| **Time vault** | impossible: its hash has no known preimage | to the owner (or the owner's vault wallet) |
| **Time vault, early with word** | with a secret derived from the vault word, to the vault wallet | to the vault wallet |
| **Scheduled transfer** | the owner's cancel, back to the owner (or vault wallet) | to the recipient |
| **Inheritance** | the owner's cancel; a renewal is a cancel and a new lock | to the heir |

* **Dead hash.** A time vault without early withdrawal uses
  `hash = SHA3("Genoryn/vault/no-claim", seed, index)`. It is a hash *output*, not
  `SHA-256` of anything: claiming it takes a SHA-256 preimage. Its claim outputs pay the
  owner anyway, so even that would only open it early, not move it elsewhere.
* **Cancel secret.** `s = SHA3("Genoryn/vault/cancel", seed, index)`: only the owner's
  seed knows it. A claim publishes `s`; it is never reused (every vault has its own random
  index).
* **Outputs.** Every spend makes two notes, `value − fee` and 0. Their randomness derives
  from the seed and the vault's **numbers** (`Genoryn/vault/rcm`), except a recipient's
  (below).
* **Numbers** (`Seq`, derivation 1, the default from the second review on): the random
  32-bit index **and** the refund height and the value. Two copies of a wallet (two
  computers, a restore) that draw the same index then still make other secrets and
  outputs; two equal outputs would leave the wallet seeing only one of them. Vaults made
  before (derivation 0: the index alone) stay readable: the memos carry the derivation
  (byte 109).

## The vault word and the vault wallet

A vault word moves everything the owner can receive from a vault into a **vault wallet**:

```
K       = Argon2id(word, salt = SHA3("Genoryn/vault/word-salt", seed), 256 MiB, 3 passes)
sk      = SHAKE256("Genoryn/vault/spend", K ‖ seed) → field
s_early = SHA3("Genoryn/vault/early", K, numbers)
```

`seed` is the wallet's swap seed (from the 24 words and the network). The vault wallet's
notes are encrypted to the ordinary wallet's key, so the wallet sees them (and their amount)
without the word, but their owner tag is `owner(sk)`: spending them needs the 24 words
*and* the word. With a word:

* the claim needs `s_early` (an early withdrawal, a cancel, a renewal), and pays the vault
  wallet;
* a time vault's refund pays the vault wallet too;
* a transfer's or inheritance's refund still pays its recipient.

Taking GNR out of the vault wallet is an ordinary transfer signed with `sk` ("Move to this
wallet"). It empties the **whole** vault wallet of that word, one transaction a note: after
an early withdrawal or the cancel of a word vault the wallet does so a block later (to this
wallet, or to the `to` address the API was given), so what other vaults of the same word put
there moves too.

**Why not the 24-word passphrase wallet (`keys.rs`).** `seed_of(words, passphrase)` gives a
hidden wallet, and the first design sent the vault's funds there. But the passphrase there
is a fast SHAKE256 input: someone with the 24 words would test a guess in microseconds
against the vault's outputs, whose terms they can read (see the threat model). Here every
guess costs one Argon2id run (a quarter of a gigabyte, about a second), with a salt that only
the seed knows, so no one can precompute anything, and an outsider without the 24 words
cannot even start: the public hash and outputs are SHA3/Rescue of `K` and the seed.

**Which words.** A vault word is **six or more different words of the BIP-39 English list**
(the list of recovery phrases), like the suggestion. Only capitals and spaces are evened
out: leading and trailing spaces go, runs of spaces and tabs become one space, ASCII
capitals become small letters. Anything else (another script, an accent, a digit, a
symbol, a word not on the list) is refused, not changed, with one message: "use six or more
different words from the word list, like the suggestion". So is a word used twice, and a
run of three or more words that stand next to each other in the list (`abandon ability
able`, or backwards); two neighbours in a row are chance and allowed. So are words read off
the list in order: all of them in list (alphabetical) order, forwards or backwards (which
every progression of positions is, `abandon able above absorb absurd access`), or all
within 64 positions of one another. The suggestion is drawn again until it passes (it
fails one time in 360). Six random distinct
list words, in their order, are 2048·2047·…·2043 ≈ 2⁶⁶ choices. A person's own sentence of list words is
weaker than random ones, which is why the suggestion is recommended, but the rule refuses
every pattern it can name and no form of a word maps to another. The public strength check
(`/api/vaults/word/check`, the session token alone) answers from this rule only. That
the word must not hold two or more of the recovery phrase's own words is checked only when
the vault is made, with the password, and then said only as "choose another vault word":
the check cannot be used to find out which words the phrase has.

Vaults made with interim test builds (before this rule) whose word had other letters
(non-ASCII, digits, symbols) cannot be opened with this release: the word is refused before
the key is derived. Only the developer's own devnet test wallets had such words; every word
of ASCII letters and spaces gives the same key as before (the old normalisation lowered
ASCII the same way).

Cost of guessing, for someone who already has the 24 words: one Argon2id per guess. A large
attacker (1,000 high-end GPUs, about 100 guesses a second each, memory-bound) makes about
2⁴¹ guesses a year: the suggested 66 bits hold for tens of millions of years.

**Losing the word loses the money.** There is no recovery: not the wallet, not the
project, not a node. The UI says so before every word vault is made. What still happens
without the word:

| Kind | Without the word |
|---|---|
| Time vault with word | opens at its date into the vault wallet, and stays there for good |
| Early-withdrawal vault | same; it cannot be opened early |
| Transfer / inheritance with word | cannot be cancelled or renewed; the recipient receives it at the date |

So a word inheritance whose word is lost is not lost: it goes to the heir. The safe
alternative for owners who fear losing a word is a vault without a word (it protects
against nobody with the 24 words, see below), or an inheritance with a word (losing the word
then only means the heir gets it).

The word is never stored. Its keys are kept in memory for at most 30 minutes, only for a
step that waits for a block (moving an early withdrawal out of the vault wallet, the new
lock of a renewal), and dropped at once when the wallet is locked (by hand, by its timer, or
on removal) or another wallet is made active; they are wiped as they drop. Five wrong words
in a row pause further tries for five minutes.

## Transfers and inheritances: what the recipient gets

The recipient's two outputs use randomness from a **share key**
`TK = SHA3("Genoryn/vault/share", seed, plan)` and the vault's numbers. The lock note itself
is encrypted to the **recipient's** address, and its memo carries the terms the recipient
needs (hash, refund height, fee, index, derivation, both claim output commitments, and a
12-byte tag of the recipient's full address, encryption key included), while the note's
randomness field carries `TK`. The recipient's wallet (1.0.67 on) rebuilds the terms from
them, checks that they give exactly this lock's commitment, that the tag is its own
address's, and that the vault is one someone can pay (see "What a forged vault cannot do"),
and then:

* shows the vault as coming ("Inheritance for you", with its date);
* sends the refund to itself from the date on (2 blocks after, so the owner's goes first);
* sees each renewal as a new vault (the same `TK`, `plan` stays, a new index).

**The heir needs nothing but his address** and a wallet of 1.0.67 or later that runs
some time after the date. Who sends the refund once the owner is gone:

1. the heir's own wallet, by itself;
2. the nodes, if the owner's wallet handed the vault over (below);
3. anyone holding the **inheritance code**.

**Inheritance code** (`gkv1…`, `VaultCode`): the terms, the amount, the lock's position and
the help that opens the recipient's outputs (the recipient's full address, the two
randomness values, the fee). With it any wallet can send the refund at the date; it pays
the recipient only (a code changed to pay someone else is refused: its help must open the
pinned outputs). It is a fallback for when the heir's wallet cannot find the vault itself
(for example it was restored with a birthday after the vault was made). It is shown only with
the password, and changes with every renewal: an old code then says the vault was spent.
Privacy: whoever holds it learns the heir's address, the amount and the date, and can do
nothing else.

**Nodes.** Within 18,000 blocks (about 12.5 days) of the date, the owner's wallet hands
each transfer and inheritance to the nodes it uses (`POST /v1/swap/watch`, a swap watch with
the refund's help only). A node that watches swaps sends the refund 20 blocks after the date.
Limits of today's watcher (`apps/kryptond/src/watcher.rs`, unchanged): only nodes with a
Bitcoin server watch; they take locks that end within 20,000 blocks and keep a watch at most
40 days; at most 5,000 watches. So the hand-over needs the owner's wallet to be open in the
last ~12 days before the date. The node learns the recipient's address and the amount; the
owner can turn the hand-over off for a vault ("let the nodes send it").

## Recovery from the 24 words

Every key, secret and output derives from the seed and the vault's index (and the word).
What is not derivable is in the **change note** of the transaction that locks, encrypted
to the owner (`GKV1` memo, 128 bytes): hash, claim owner, refund owner, kind and flags,
index, plan, fee, refund height, value. A wallet restored from its 24 words scans the chain
as always; for each such change note it rebuilds the terms, and registers the vault only if
the rebuilt lock commitment is an output of the same block. A note sent by someone else
with a forged memo cannot pass: the terms contain output commitments made with the owner's
seed. Then:

* every vault is found with its exact terms, its state (open, claimed, refunded) and its
  outputs, which the wallet recognizes by their commitments whoever sent the spend;
* word vaults are found without the word, marked as needing it; given the word, the vault
  wallet's notes are spendable again (spends made before the restore are looked up at the
  node by their nullifiers);
* a transfer's or inheritance's **recipient address** is not recoverable (an address is
  2.6 KB; only its 32-byte owner tag is in the memo). Cancelling and renewing need no
  address; sending the refund from the restored wallet does: the wallet asks for the
  address and checks it against the tag. The recipient's wallet, nodes and the code send it
  without.
* the name of a vault is not recovered. The "let the nodes send it" choice is in the memo
  (byte 127: 1 nodes may get it, 2 kept from them); a memo without it (made before the
  flag) recovers as kept from them.
* the recipient's address is given back once, with the password, and never replaced: the
  owner tag in the terms does not fix an address's encryption key.

Tested: `vaults::tests::transfers_inheritance_and_recovery` and `time_vault_and_vault_word`
(restore, then the word), and in the desktop wallet on devnet (every vault of a wallet found
again in a fresh wallet folder, and a transfer cancelled from there).

## What a forged vault cannot do

Anyone can make a lock note with any terms, send a "transfer to you" with any memo, or hand
out a code naming any outputs (a swap's counterparty knows the commitments, and holds the
help, of the other side's swap outputs). The wallet therefore takes in an output as a
vault's only when it is one of the two outputs of the transaction that **spends that
vault**: every transaction lists as many nullifiers as outputs, in the same order, and a
lock spend's outputs stand where its nullifiers stand, the lock note's first. It must also
be an output this wallet can open, of the path its role allows: a recipient or a helper has
no claim to take in, so a vault for us never looks at its claim outputs. Everything else
goes on to the ordinary paths (swap outputs first, then trial decryption). An imported code
is taken only with the password, if its lock is in the wallet's verified note tree where the
code says, and if its help opens exactly the refund outputs.

**Vaults nobody can pay are not taken in.** A "transfer to you" (or a code) is followed only
if its fee is within fixed bounds (`VAULT_FEE_FLOOR`..`VAULT_FEE_CEIL`, 0.0000128 to 0.1 GNR,
today's relay floor and fee limit, pinned so that a release changing those does not drop
older vaults), it
holds at least 0.01 GNR, its date is after the block that carries it and at most ten years
later, and its claim outputs are two distinct notes other than its refund outputs. Without
that anyone with the address could send notes whose refund no node relays, and the wallet
would make a proof for each, every round, for good.

**A flood does not keep a real one out, and does not delete one.** At most 512 open vaults
for this wallet are counted as open; when that many wait, the least valuable (and of those
the one due last) makes room for a more valuable new one. Only unspent ones count: one
claimed back no longer takes a place. A new one worth no more than all open ones goes
dormant itself. The one that makes room is **not deleted**: it is
kept, dormant ("Kept aside" on its card), still found when it is spent and still refunded to
this wallet at its date, and it counts as open again by itself as soon as there is room
(the most valuable dormant first). Up to 2,048 dormant ones are kept. **An open vault is
never dropped**: with both lists full a newcomer is refused, whatever it is worth, and its
lock note is recorded (where it is, its nullifier, which is followed so that a spend is
seen, its value and date; up to 4,096, of which only one already spent makes room). Once
there is room again the wallet takes the recorded ones in, the most valuable first, from
their own blocks of its verified chain (32 a sync), and refunds them at their date. One
refused when even that record is full is not lost: the wallet notes the block, and once
there is room it looks at every block from there again (50 a sync, linked to one another,
the first and the last in the proven chain, each checked against its header). Forging costs
locking real GNR (the forger can claim it back, but must lock it for every entry). A debug
build (never a release) takes a smaller open limit from `KRYPTON_VAULT_MAX_INCOMING`, so
that a flood can be tried on a live devnet.

**The list does not grow without end.** Vaults for this wallet (not its own, not from a
code) that their sender cancelled are dropped 30 blocks after the cancel: nothing of them
was for this wallet. Of the closed vaults that are not this wallet's own, the newest 256 are
kept; this wallet's own vaults are always kept. A loop of locks and claims-back therefore
leaves at most a few hundred records, and every output and nullifier of a block is checked
against an index by commitment and by nullifier (`VaultIndex`), so a block costs the same
however many vaults there are. A test runs 2,000 such cycles and checks both.

**Removing has an undo.** The user can remove a vault for him from the list ("Remove", with
the password); it is not taken in again by itself, and it is kept under "Show removed"
(the newest 256), where "Restore" (with the password) brings it back. A vault spent while it
was removed is marked so from the verified chain when it is restored. A reorganisation or
a chain-state reset rolls the removed vaults back like the listed ones, so one restored
later carries no stale chain facts.

**Proofs are rationed.** The background round proves at most two refunds a round, without
holding the wallet's lock (taken to prepare a spend and again to send it, if the vault is
still as it was), and a step that failed waits a minute, then twice as long each time, up to
six hours, before it is tried again; its card says why it failed. Only a failure of the step
itself waits longer (a proof that failed, a transaction the node refused). A failure is
harmless, and tried again next round, only by its own type, never by its words (an error
text can be a node's): this wallet's request reached no node or had no answer in time, or
the chain moved on under the step (the note tree root, or the vault spent meanwhile,
`vaults::Retry`). Five harmless failures in a row back off too, so a node that keeps
failing the same way costs no proofs. The refunds of a round go to the vaults in turn,
starting after the last one that had its turn, so one that fails every round does not keep
the others waiting. A renewal and a move out of a vault wallet are at most one each a round, and a
move out of a vault wallet leaves the note an inheritance being renewed waits for.

**A delivery the heir cannot read.** Anyone with a refund's help (a node, a code holder)
can send it with a ciphertext encrypted to some other key: the note is the heir's, but the
heir's wallet finds it only by its commitment, through its record of the vault. A heir
without the record (restored late, or the vault pushed out) imports the code: if the vault
was already sent, the wallet takes the nullifier's block from a node, checks it against its
verified chain (the block's header is in the proven chain, its outputs and nullifiers match
the header) and finds its refund outputs there, at positions it checks against its verified
note tree. A code's own help is never used to deliver to the importing wallet: its own full
address is.

**A node's word that something was spent** (a vault wallet's note after a restore, a note
recovered from a code) is taken only if the verified block at that height has the
nullifier.

A vault's spend fee is the one in its terms, whatever fee limits a later release has: the
spend proves against the pinned outputs only (`SpendHelp::open`).

A chain-state reset (a relaunch, unreadable checkpoints) keeps every vault record with what
only this wallet knows of it, and forgets where it stands and whether and how it was spent
(also for vault wallet notes) until the rescan finds that again. After a reorganisation a
vault whose locking transaction left the chain is kept as long as that transaction could
still be mined (its own expiry), then dropped.

**Renewals check their fee first.** A renewal is refused before anything is cancelled
unless the inheritance, less its spend fee and twice today's fee, still holds a vault. If the
new lock fails anyway (fees rose a lot, a note went missing), the wallet tries again, and the
card says that the GNR is back in the wallet and not locked for the heir.

## Threat model

| Who has what | Time vault | Time vault + word | Transfer / inheritance | … + word |
|---|---|---|---|---|
| **The wallet file** (no password) | safe | safe | safe | safe |
| **The 24 words** (or file + password) | cannot move it before the date; races the owner for it after | cannot move it before or after (it opens into the vault wallet); can only guess the word offline, one Argon2id per guess | **can cancel and take it** | cannot cancel; it reaches the recipient |
| **24 words + vault word** | everything | everything | everything | everything |
| **Malware on this computer** | as the 24 words once the wallet is unlocked; sees a word while it is typed | idem | idem | idem |
| **Coercion of the owner** | cannot open early: real protection | the word opens it early (early-withdrawal vaults only) | can be cancelled | the word cancels it |
| **Owner's death** | opens to the owner's wallet; the heirs need the 24 words | needs the word too | a transfer is delivered | idem |
| **Lost vault word** | — | lost | — | cancel/renew impossible, recipient receives it |
| **A node or the network** | cannot redirect anything; can delay by not mining (any miner can include it later) | idem | idem | idem |

What a vault does **not** protect against:

* someone with the 24 words, for a vault without a word, at or after its date (they can send
  the refund to the wallet and spend from it as fast as the owner);
* someone with the 24 words cancelling a transfer or inheritance without a word;
* malware that reads the word while it is typed;
* a miner who censors the owner's renewal until the date: the heir then receives it. Renew
  well before the date (the UI shows the countdown).

## Fees

* Locking: one ordinary transfer fee, from the wallet.
* The vault's own claim or refund: `SPEND_FEE` = 0.00128 GNR (fifty times today's usual
  fee), fixed in the terms when it is locked and paid out of the vault, so that a spend
  years later is still mined if fees rise. If fees rose above it, the spend still has a
  valid fee (any fee is valid in a block) but could wait in the mempool.
* Moving GNR out of a vault wallet: one ordinary fee per note.
* Renewing an inheritance: the vault's spend fee plus one ordinary fee for the new lock.

## What the chain shows

* Locking is an ordinary shielded transfer: nothing tells it from a payment.
* A spend of a vault is a lock spend: it publishes the terms (hash, refund height, output
  commitments) and, for a claim, the secret. From the terms anyone can compute the lock
  note's key and so find its creation in the note tree: **the vault's duration becomes
  public when it is spent**, and that it was a lock. Amounts, the owner and the recipient
  stay hidden (output commitments with secret randomness). A vault word cannot be guessed
  from what is published: everything public is derived from `K` and the seed.
* A time vault's refund at a refund height months after its creation does not look like a
  swap (swaps last at most a week): it is recognizable as a vault.
* The recipient's wallet sees the vault, its amount, its date and every renewal from the
  moment it is locked (the lock note is encrypted to it). It cannot cancel it.

## Limits

* **A delay after every withdrawal request** ("each withdrawal waits a week, so a thief can
  be stopped") is **not possible** without a covenant: a rule that lets a coin fix where its
  *next* spend may go. Lock notes fix the outputs of one spend, and those outputs are
  ordinary notes. It would need a consensus change, so it is not built.
* A date is a block height. At 60 seconds a block the date shown is an estimate; blocks found
  faster open the vault earlier than the date, slower ones later.
* Longest vault: about 10 years (5,256,000 blocks) by the wallet's rule; shortest: 60 blocks
  (10 on devnet). Smallest: 0.01 GNR.
* The watcher hand-over covers only the last ~12 days before the date (see Nodes).
* A wallet older than 1.0.67 that opens the same wallet file drops its vault records when it
  saves; a 1.0.67 wallet finds them again on the chain (rescan).
* Vaults need lock spends: not on testnet until its `lock_height` is set.

* **What forged vaults can still do.** Someone who locks real GNR in many forged "transfers
  to you", each worth more than a real one, can make a real one dormant (kept and still
  refunded, shown as kept aside); with more than 2,560 such vaults open at once, a new real
  one waits, refused, until the flood ends, and is taken in then (if its date passed
  meanwhile it is refunded at once; its sender's wallet, the nodes and its code still
  deliver it too). A flood past the 4,096 records makes the wallet read blocks again once it
  ends, 50 a sync. A forged vault
  whose fee and date are sane but whose refund a node refuses for another reason costs at
  most a proof a few times a day. A node or code holder can deliver a refund with a
  ciphertext the recipient cannot read: a recipient with the vault's record finds it by its
  commitment, one without it needs the code.
* **A chosen vault word is only as strong as the choice.** The rule refuses repeats, runs
  and list-ordered or clustered words, but six list words a person picks (a sentence) are
  easier to guess than six
  random ones: the suggested six words are the safe choice.

## Decisions for the owner

1. Vaults live in the **Security** tab (a card), not a tab of their own: a new tab would
   change the list of sections the window code knows.
2. The recipient's wallet sees an inheritance from the start (amount, date, renewals). The
   alternative (a viewing key in the inheritance code) hides it until the code is given, but
   the heir's wallet then needs the code and a rescan. Chosen: visibility, so the heir needs
   nothing.
3. Nodes get transfers and inheritances near their date by default (opt-out per vault).
4. Custom vault words are allowed only as six or more different words of the BIP-39 list
   (coordinator's decision); the six-word suggestion is recommended.
5. `SPEND_FEE` 0.00128 GNR, 10-year maximum, 60-block minimum, 0.01 GNR minimum.
6. No automatic renewal: renewing is the owner's proof of life.
