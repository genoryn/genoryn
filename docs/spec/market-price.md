# The GNR market price (`gnr-price-3` from 1.0.67, `gnr-price-2` from 1.0.53)

The market price of GNR is anchored in completed atomic swaps with bitcoin. From 1.0.67
(`gnr-price-3`) it is also held inside the **funded** order book: it may not stay above
the funded asks or below the funded bids, and when no swap has counted for two days it
heads for the middle of the funded book. Unfunded offers, swaps in progress and outside
prices never move it. This page specifies how it is computed: code in
`crates/krypton-swap/src/price.rs`, used by every offer board (`kryptond`) and by wallets
that check it (`verifymarketprice` in the wallet's console).

Version 3 is built on version 2: the swaps' price of version 2 is its anchor. Version 2
is described first, unchanged; [version 3](#version-3-gnr-price-3-from-1067) follows.
Boards of 1.0.66 and before publish `gnr-price-2`; wallets check both (see
[Compatibility](#compatibility)).

# Version 2 (`gnr-price-2`, from 1.0.53)

## Inputs

A swap counts once its GNR claim is on the GNR chain and the board has found its bitcoin
on the Bitcoin chain: paid into the swap's contract and taken out with the swap's secret.
For each swap the inputs are:

* `at`: when the board recorded it (seconds);
* `gnr`, `sats`: the amounts its wallets reported (amounts are private on the GNR chain);
* `paid`: the bitcoin the board found taken out of the contract (0 if none).

The bitcoin a swap counts for is `moved = min(paid, sats)`. Only swaps with
`moved ≥ 100,000` sat (0.001 BTC) count: many tiny swaps between one's own wallets cannot
carry the price, and each swap pays two Bitcoin network fees. Swaps whose two wallets
reported different amounts count for nothing.

The board publishes these inputs: `GET /v1/swap/history` lists every swap with `at`,
`gnr`, `sats` and `paid_sats`.

## Arithmetic

Every quantity is an integer, so the same swaps give the same price, bit for bit, on any
computer:

* price `p = sats × 10^8 × 10^6 / gnr` (sat per GNR × 10^6, integer division);
* weights in satoshi (times integer factors);
* ratios in parts per million.

The API shows prices divided by 10^6.

## The target: what the swaps of a window say

For a time `τ` and a window of `W` seconds, take the swaps with `τ − W < at ≤ τ`:

1. **Decay.** `w = moved × (2W − (τ − at)) / (2W)`: a swap at the window's end weighs half
   as much as a new one.
2. **Outliers by factor.** With weights capped as in step 5, take the weighted median `m`.
   Swaps with `p > 4m` or `p < m/4` are left out (typos and fake reports).
3. **Outliers by spread.** Recompute `m`. Then take each swap's deviation
   `d = |p − m| × 10^6 / m` and their weighted median, the MAD. A swap is left out if
   `d > max(5 × MAD, 500,000)`, unless that would leave fewer than 3 swaps. A swap within
   ±50 % is therefore never left out, so a real move is not suppressed.
4. **Worth.** A swap weighs no more than its GNR is worth at the median:
   `w ≤ gnr × m / 10^14`. An odd price cannot buy weight with one large side.
5. **Share cap.** No swap weighs more than a fifth of the total. The cap is the largest
   `c` with `c ≤ (Σ min(w, c)) / 5`, found by iteration. With five swaps or fewer, every
   swap weighs as little as the least.
6. **Block cap (new in v2).** Swaps are grouped in six-hour blocks (`at / 21,600`). No
   block weighs more than a quarter of the total; its swaps are scaled down if it would.
   With four blocks or fewer, every block weighs as much as the lightest. A burst of
   swaps in a few hours, large or small, cannot outweigh the rest of the window. A move
   that lasts collects weight block after block.
7. **Median.** The target is the weighted median of `p`. Swaps are sorted by price; the
   target is the first price where the running weight reaches half the total. If it
   reaches exactly half, the target is the midpoint with the next price.

The window is the narrowest of these that has enough swaps:

* 24 hours, only when they hold at least 8 swaps in at least 3 of the day's six-hour
  blocks (a busy market);
* otherwise 72 hours, then 7 days, then 30 days, each needing 3 swaps.

## The published price

The price is rebuilt hour by hour over the last 7 days, starting from the hour boundary
7 days back. Each hour it moves toward that hour's target, by at most 10 % of the
current price. The last, partial hour moves by its share of that. An hour without a
target leaves the price where it is and saves no larger move for later. The price is
`None` until some hour has a target. Restarts change nothing: anyone with the same swaps
gets the same price.

## Confidence and status

Confidence, 0 to 100, multiplies four factors, each between 0 and 1:

| Factor | Formula | One half at |
|---|---|---|
| Liquidity | `sats / (sats + 1,000,000)`, over the bitcoin behind the target | 0.01 BTC |
| Effective swaps | `ESS / (ESS + 3)`, with `ESS = (Σw)² / Σw²` (Kish) | 3 swaps |
| Agreement | `0.15² / (0.15² + MAD²)` | 15 % spread |
| Freshness | 1 while the newest swap is under 6 h old, falling linearly to 0.2 at 72 h | about 47 h |

The status names the weakest point:

| Status | When |
|---|---|
| `unavailable` | no swap's bitcoin was ever found |
| `insufficient` | no window has 3 swaps of at least 0.001 BTC |
| `stale` | the newest such swap is more than 72 hours old |
| `low_liquidity` | less than 0.005 BTC, or fewer than 3 effective swaps, behind the target |
| `low_confidence` | confidence below 40 |
| `moderate` | confidence 40 to 69 |
| `reliable` | confidence 70 and above |

While there is no published price, the board still shows an estimate as before 1.0.48
(`status: forming`): the volume-weighted median of the verified swaps, or the average of
the reported ones. Its confidence is 0 and its depth `thin`, and Quick Swap keeps to
10 % of it.

## What the board shows

`GET /v1/swap/market` keeps every field of earlier versions and adds:

* `algorithm`, `reference_price`, `market_status`;
* `confidence_score` (0–100; `confidence` is the same divided by 100);
* `change_24h` (percent), `freshness_secs`;
* `ess`, `window_secs`;
* `verified_volume_24h` (sat), `spread` (best ask over best bid, percent).

`price` is the published price when there is one. `last_price`, `best_ask` and
`best_bid` are what they say. None of them is the price you can actually trade at: that
is the best offer on the side you take.

## Comparison and simulations

The simulator in `price.rs` (`cargo test -p krypton-swap sim_table -- --ignored --nocapture`)
builds deterministic random markets with a known true price of 5,000 sat per GNR. Honest
swaps come once an hour on average, with 0.002 to 0.01 BTC each and 2–3 % noise. Attacks
come from a swapper trading with himself during the last six hours. The table shows each
method's price after the scenario: the error on an honest market, the price 30 hours
after a real move, or the move an attack causes.

| Scenario | VWAP 72h | TWAP 72h | median 72h | vw median 72h | v1 (1.0.48) | v2 (1.0.53) |
|---|---|---|---|---|---|---|
| Honest market: mean error | 0.29 % | 0.25 % | 0.33 % | 0.34 % | 0.36 % | 0.75 % |
| Real move 5,000 → 8,000, 30 h later | 5928 | 6336 | 5114 | 5086 | 5644 | 7984 |
| Wash trading: 300 × 0.001 BTC at 2× | +24.9 % | +81.3 % | +100.0 % | +2.4 % | +1.8 % | +3.4 % |
| Micro-trades: 3,000 × 0.0009 BTC at 10× | +0.2 % | +0.1 % | +0.4 % | +0.5 % | +0.5 % | +0.8 % |
| One whale: 1 × 0.5 BTC at 2× | +35.6 % | +1.6 % | +0.4 % | +100.0 % | +1.3 % | +1.4 % |
| Ten swaps: 10 × 0.05 BTC at 1.5× | +21.2 % | +6.4 % | +0.7 % | +50.0 % | +47.7 % | +2.8 % |
| Outliers: 5 × 0.002 BTC at 100× | +2.4 % | +669.0 % | +0.6 % | +0.6 % | +0.5 % | +0.8 % |

What this shows:

* **Plain averages are easy to move.** VWAP and TWAP move by tens of percent under every
  attack, and TWAP by 669 % under five outliers.
* **Count-based medians are slow and fall to many small swaps.** The plain median is
  moved +100 % by 300 swaps of 0.001 BTC.
* **Bitcoin-weighted medians fall to a few large swaps.** v1 is moved +47.7 % by ten
  swaps of 0.05 BTC. A swapper trading with himself only pays network fees for that,
  because the same bitcoin is reused.
* **v2 resists all of these.** Every attack moves it by less than 4 %, and a real move
  shows within a day (7,984 after 30 hours; v1: 5,644). The 24-hour window of a busy
  market and the block cap make this possible.
* **The cost is a little noise.** On a quiet honest market v2 errs by 0.75 % instead of
  0.36 %, because a busy day's window holds fewer swaps.

**Calibration of the confidence.** Over 400 random markets (0.05 to 3 swaps an hour,
1–30 % noise, 0–60 hours since the last swap), the mean error of the target falls with
confidence:

| Confidence | 0–19 | 20–39 | 40–59 | 60–79 | 80–100 |
|---|---|---|---|---|---|
| Mean error | 7.0 % | 3.1 % | 2.2 % | 1.2 % | 0.5 % |
| Markets | 54 | 64 | 41 | 51 | 20 |

The score therefore means what it says, and the wallet and genoryn.io show it. The test
suite asserts that this order holds (`simulations`).

**On the real board** (26 November 2026: 13 swaps, 7 of them verified, 2 of at least
0.001 BTC), v2 gives no published price yet (`insufficient`). The shown estimate stays
120 sat per GNR, as before. The confidence falls from v1's 0.996 (`deep`) to 0 (`thin`):
v1 counted GNR volume, and at a low price much GNR is little bitcoin.

## Limits

* **Wash trading cannot be fully told from trading.** In a permissionless, private
  market, anyone can trade with themselves through real contracts and pay only network
  fees. The defences limit how much this buys:
  * the 0.001 BTC minimum and the share and block caps;
  * the 10 %-an-hour limit;
  * statuses that say when a price rests on little.

  A swapper who trades with himself steadily for days, with more bitcoin than everyone
  else, moves the price. Such trading is indistinguishable from demand and pays fees
  every hour.
* **Amounts are reported by the two wallets of a swap.** The board checks the bitcoin
  on the Bitcoin chain. The GNR amount is private on the GNR chain and is taken from the
  report; the outlier rules and the worth cap bound what a false one can do.
* **The board records the swaps.** Any board can compute the price from its own
  records, and anyone can recompute a board's price from its history (`verifymarketprice`).
  Two boards with different records may show different prices.
* **Dollar values** come from the bitcoin price of mempool.space through genoryn.io
  (`/v1/btc-price`). They are shown only as a convenience and never enter the GNR price.
  Swaps and the board work without them.

# Version 3 (`gnr-price-3`, from 1.0.67)

## Why

Completed swaps are rare. Version 2 then keeps an old price (in December 2026 about
0.11 dollars per GNR), while the offers, which now have their coins proven in advance,
stand far away from it (asks about 0.03, bids about 0.07). Version 3 keeps the swaps as
the anchor but does not let the price stay where no funded offer is: a price above
every funded ask, or below every funded bid, is not a market price.

## What a funded offer is, and what it is not

What the board has proven of an open offer (`crates/krypton-swap/src/board.rs`,
`apps/kryptond/src/swapboard.rs`):

* **Sell offer** (`backed`): a proof of funds, a shielded transfer of the offer's amount
  to a note fixed by the offer that can never be mined (`check_reserve`). The board
  checks its zero-knowledge proof, that its note tree root is one of its own chain, that
  its two nullifiers are unspent and not in the mempool, and that no other offer or swap
  in progress uses them. It then looks the nullifiers up again (at most every 10 seconds)
  and takes the offer down when one is spent. **The GNR is not locked on chain**: it stays
  in the seller's wallet, which keeps it for the offer by its own rule. It is locked only
  when a buyer takes the offer.
* **Buy offer** (`deposited`): the bitcoin is at a deposit address of the buyer's own
  wallet, whose key signed the offer (`check_funding`); the board found the offer's
  amount there, confirmed and unspent, before listing it. It looks every deposit up
  again (every 2 minutes, 60 at a time) and takes the offer down when the bitcoin was
  missing twice in a row. **The bitcoin is not in escrow**: the buyer can move it at any
  time; the offer then goes within minutes.
* `funded` and `funded_height` on the board belong to swaps, not offers: a swap in
  progress whose bitcoin is in its contract, and the Bitcoin block of a completed swap's
  payment. `Prepaid` is a buyer's signed word inside a request, which a seller's wallet
  shows the board before it locks GNR (`Promise`).

**Can anybody take a funded offer at its price, and can it be withdrawn the moment
someone does?** A taker sends a sealed `take` message to the maker's inbox. The maker's
wallet answers it by itself, without approval, while it is online; the whole offer, or a
part of a Quick Swap offer at the offer's price (`part_ok`). But nothing forces it to:

* the board cannot read the messages, so it never sees a take or a refusal;
* the maker can cancel the offer at any moment with its cancel secret
  (`/v1/swap/offers/cancel`), also right after a take arrived;
* a maker who runs other software can leave every take unanswered, and its offer stays
  listed and funded.

So the economic argument (a funded bid above the true price can be taken by any seller
at a profit, a funded ask below it by any buyer) holds for makers who run the wallet as
it is, and **not for a manipulator**, who keeps his coins and refuses. Version 3 therefore
never treats an offer as firm. It counts an offer only after it has stood for an hour,
only while its maker is online, only by what its coins weigh against everyone else's on
the same side, moves the price by at most 3 % an hour on the book's account, and never
more than to double or half what the swaps say. Moving the price then needs real coins,
proven, standing, larger than the rest of the book on that side, for hours or days,
and gets at most a factor of two; honest makers, whose offers can be taken, keep the
economic argument on their side.

## Inputs

* The swaps, as in version 2.
* **The funded book of each hour.** Once in each hour (when the board is written, every
  few seconds, or at the first request), the board records the offers that count at the
  start of that hour, `τ = hour × 3600`. An offer is a candidate when it has not expired,
  its coins are proven as above (a buy offer's deposit was not missed at its last look),
  and its maker was seen within the last 10 minutes. A taken offer stays a candidate
  until its swap's bitcoin is paid into the contract, and at most 6 hours after the take.
  A take costs the taker nothing and holds an honest offer for about 5 hours when it is
  never paid, so it must not take the offer off the price. A take is also only the
  maker's word (its cancel secret is all the board asks for), so the board looks a taken
  offer's coins up again just as an open offer's: the notes of a sell offer, and the
  deposit of a buy offer. Once they are gone (spent, or missed once), the offer no longer
  counts; the swap itself goes on. Later reports of the maker do not lengthen the 6
  hours. **One stack of coins backs one counted offer:** when two candidates share a
  deposit address or a nullifier, only the one listed first counts. The deposits of the
  buy offers that count are looked up again every round (every 2 minutes), before the
  others take their turns. They take turns among themselves at the front too, since an
  offer's id is its maker's choice, and a server that keeps failing never ends their part
  of the round. **A buy offer counts only while its deposit was found by a look that
  answered within the last 5 minutes** (about two rounds). A deposit that cannot be
  looked up, because the server never answers or refuses to list the address's unspent
  outputs (as servers do for addresses with very many payments), therefore stops counting;
  it is taken off the board only after two clear misses, as before. Each look at a deposit
  costs at most 8 requests to the Bitcoin server, never one per output, and a round at
  most 120. For each candidate the board keeps `side`,
  `gnr`, `sats` and `since`, when it was listed. A moved offer (a following offer is
  listed again at its new price) is a new offer. The board keeps 194 hours (a week, and
  the day before for the change over 24 hours) on disk with the board. Offers read back
  from a board file without `since` count from when the board read them.
* **After a restart**, a maker counts as online only once it has shown itself again (its
  wallet pings every few minutes), and no hour is recorded in the first 10 minutes. A
  deposit that was missed at its last look stays missed, because the misses are kept on
  disk.
* **Hours the board did not record** (it was down) read the last hour it did record.
  Before the first recorded hour there is no book.
* **The live book**: the offers that count at the moment the price is computed.

## Rules and constants

All quantities are integers as in version 2: a price is sat per GNR × 10^6, a weight is
satoshi.

| Rule | Constant | Value |
|---|---|---|
| An offer counts once it has stood | `STAND_SECS` | 3,600 s |
| ... and is for at least (as a swap) | `BOOK_MIN_SATS` | 100,000 sat |
| Of each side the best count | `BOOK_MAX_OFFERS` | 50 |
| A side's bound is where this share of its weight is reached, best first | `1/BOOK_DEPTH_DIV` | 1/4 |
| The middle: between each side's weighted median | (`depth`, ½) | ½ |
| The swaps behind version 2's target older than this: quiet | `QUIET_SECS` | 172,800 s (2 days) |
| A move toward the anchor, per hour | `MOVE_PER_HOUR_PERMILLE` | 10 % (as v2) |
| Any other move (the book's), per hour | `BOOK_MOVE_PER_HOUR_PERMILLE` | 3 % |
| The heading stays within this factor of the anchor | `BOOK_MAX_FACTOR` | 2 |
| Rebuilt hour by hour over | `REBUILD_HOURS` | 168 (as v2) |
| Hours of book kept and read; offers per hour and live at most | `BOOK_HOURS`, `BOOK_MAX_LIVE` | 194, 100 |

The **anchor** `A` is version 2's published price, rebuilt in the same loop exactly as
`published` rebuilds it, with all of version 2's protections: at least 3 swaps of 0.001 BTC
in the window, outliers left out, each swap's weight capped by its GNR's worth. A single
swap, whatever it reports, is never an anchor. Without an anchor nothing moves: there is
no price until version 2 has one, and none from the book alone.

1. **Counted offers** (`counted`). At `τ`: `since + 3600 ≤ τ`, `100,000 ≤ sats ≤ 10^11`,
   `gnr > 0`. Asks are sorted cheapest first, bids dearest first (ties: more bitcoin
   first, then fewer GNR, then older); the best 50 of each side count.
2. **Weight.** An offer's price is `p = sats × 10^14 / gnr`. It weighs its smaller leg at
   the current price `P` (the published price of the hour before, or the anchor):
   `w = max(1, min(sats, gnr × P / 10^14))`. An offer at `k` times the price weighs a
   `k`th of the coins it must hold in the direction that would move the price (a bid
   above, an ask below). Without a current price, `w = sats`.
3. **Bounds** (`bounds`). Each side's bound is the price of the offer at which the
   running weight, best first, reaches a quarter of that side's total weight
   (`acc × 4 ≥ total`). There are bounds only when both sides have counted offers. The
   interval is `low = min(ask, bid)`, `high = max(ask, bid)`: in a normal book from the bid
   to the ask, in a crossed book (`ask < bid`) from the ask to the bid.
4. **Middle.** Halfway between the ask side's weighted median and the bid side's (the
   price at which half of each side's weight is reached, best first), held within
   `[low, high]`. Moving it takes half of a side's weight: a small offer, however close
   it stands to the other side, does not move it. Before the review of 1.0.67 it was the
   weighted median of both sides together, each weighing half. In a book where every bid
   is below every ask, that is exactly half after all the bids, so it was the midpoint of
   the innermost bid and ask, whatever their size.
5. **Heading** of each hour `τ` (`step`).
   * Not quiet: the heading is the anchor `A`.
   * Quiet (the swaps behind version 2's target are more than 2 days old, or there is no
     target): the heading is the middle of the book; without a book the price stays
     where it is (old swaps no longer pull it back). A swap that version 2 leaves out,
     such as an outlier or anything outside its window, does not end a quiet market.
   * The heading is kept within both `[low, high]` and `[A/2, 2A]`. Where the two do not
     meet (a book wholly beyond twice or half the anchor), the book is not read: in an
     active market the heading is `A`, in a quiet one the price stays where it is. Either
     way the heading is held within `[A/2, 2A]`, so the band always wins. After the second
     review the price stayed where it was even when that was more than twice from `A`.
     Real swaps then left it stuck at the top of the band they had already left.
6. **Move.** The price is rebuilt hour by hour over the last 168 hours as in version 2,
   each hour with that hour's recorded book (at the last, partial step the live book).
   It starts at the first heading. Each hour it moves toward the heading by at most 10 %
   of itself if the heading lies between the price and `A`, otherwise by at most 3 %; the
   last, partial hour by its share of that.

The price reads no swap older than 30 days before the first hour of its week; a
wallet reads the history from `(at / 3600 − 168) × 3600 − 30 days`. Without a recorded
book, and in a market that is not quiet, version 3 gives exactly the price of version 2
(tested). The forming estimate shown before there is a published price (see version 2)
does not read the book: it has no price of its own to hold the book's moves to 3 % an
hour and a factor of two.

## What the board publishes, and how a wallet checks it

`GET /v1/swap/market` keeps every field and has `algorithm: "gnr-price-3"`;
`reference_price` is version 3's published price. New: `anchor_price` (version 2's
published price, the swaps alone), `book` (`ask`, `bid`, `low`, `high`, `mid` in sat per
GNR, `crossed`, and the counted `asks` and `bids`), `quiet`. `target` is version 3's
heading, and `volatile` says the heading is more than 15 % from the price.
`market_status`, `confidence` and the statuses are version 2's, of the swaps.

`GET /v1/swap/price-inputs` (new) publishes what the price was computed from besides the
swaps: `at` (the moment), `price` and `price_scaled` (exactly, sat per GNR × 10^6 as a
decimal string), `anchor_price`, `target`, `quiet`, `book`, `live` (the counted offers
at `at`, each with its `id`, `side`, `gnr`, `sats`, `since`) and `samples` (each recorded
hour: `hour` and its counted `offers`). `GET /v1/swap/offers` shows each offer's `listed`.

`verifymarketprice` reads the board's `algorithm`. For `gnr-price-3` it reads the inputs
and the swap history and recomputes the price at `at`; `the_same` is true when its
integer equals `price_scaled` bit for bit. It also looks each counted offer up on the
board's offer list (`offers_counted_still_on_board`: same id, amounts and `listed`). The
recorded hours of the past cannot be checked against offers that are gone; a wallet
checks that they give the published price, and the live hour against the board.

A wallet reads no more than a price reads and a board writes (`price::trim_book`). It
refuses a board time (`now`, `at`) more than a day ahead of its own clock or before the
network's genesis. It reads only the recorded hours from 194 hours before `at` up to the
hour of `at`, taking the first entry for an hour given twice, and only the first 100
offers (`BOOK_MAX_LIVE`) of each hour and of `live`. It reports what it left out in
`book_hours_left_out` and `book_offers_left_out`, which are 0 for an honest board. It
looks the offer list up by id, where the first offer with an id counts. The board applies
the same limits to what it records, reads back from its file and publishes. Every loop
bound in both versions that comes from such data uses saturating arithmetic, so a time
near the end of u64 still gives the 168 hourly steps. The history is read in pages of
200. A page with more swaps than that is refused, only swaps between the start of the
window and `at` are kept, and at most 20,000 are read in all. Each answer is read by the
wallet itself and must arrive in full within 20 seconds, each read within 5. Each is
also capped at a size above the largest honest one: 1 MiB for the market and for a
history page (an honest page of 200 swaps is about 110 KB), 2 MiB for the inputs (at most
195 hours of 100 offers, about 1.6 MB), and 32 MiB for the offer list (every offer
carries its 3 KB key). The offers that counted are looked up among the open offers (same
id, amounts and `listed`) and among the swaps in progress (same id, side and `listed`).
`in_progress` shows each taken offer's `listed`, which the board keeps on disk. If the
recomputed price differs, the wallet reads the inputs and the history once more and
compares again (`attempts`): a swap whose bitcoin the board finds between the two
answers changes the inputs. The whole command takes at most 2 minutes, whatever the
board sends.

The board computes the price again at most once a minute. It does so at once when
anything it reads changes: a digest of every swap and of what was found of its bitcoin,
and the recorded hours.

Anyone can pay to an address. Every look at an address a stranger chose or can pay is
therefore bounded (`BtcChain::unspent_within`, at most 64 requests). This covers the
buyer's deposit that a seller's wallet looks at before it locks GNR, and a swap's own
contract when its extra payments are refunded. A server's refusal to list the address
is not followed by a request per output.

## Compatibility

* Boards of 1.0.66 and before publish `gnr-price-2` and have no `price-inputs`;
  `verifymarketprice` then checks version 2 exactly as before. The version 2 code stays.
* Wallets of 1.0.66 and before read `price` and the fields they knew; they ignore the new
  ones. Their `verifymarketprice` against a 1.0.67 board recomputes version 2 and compares
  it with `reference_price`, so it reports a difference and shows `board_algorithm:
  gnr-price-3`; `anchor_price` is what they would have computed.
* The rules of the chain, offers and swaps do not change.

## Simulations

`cargo test -p krypton-swap sim3_table -- --ignored --nocapture` (asserted in
`price::sim3::simulations`). True price 5,000 sat per GNR. Honest swaps of 0.002 to
0.01 BTC about once an hour with 2 % noise; an honest book of ten asks 1 to 6 % above
and ten bids 1 to 6 % below, 0.002 to 0.01 BTC each (about 0.06 BTC a side). "Active":
swaps until now; "quiet": the last swap three days ago. The cells are the published
price's error after the scenario. Two earlier versions of `gnr-price-3` are kept in the
simulator to show what each attack the independent reviews of 1.0.67 found did to them.
"Before the 1st review" is the first version (`sim3::before`). "After the 2nd" is the
version after the second review, before the third (`sim3::second`).

| Scenario | v2 (1.0.53) | v3 before the 1st review | v3 after the 2nd | v3 (1.0.67) |
|---|---|---|---|---|
| Honest market and book: mean error | 0.58 % | 0.58 % | 0.58 % | 0.58 % |
| Fake funded bid at 100× (0.5 BTC) for 2 days, active market | -0.1 % | -0.1 % | -0.1 % | -0.1 % |
| Fake funded bid at 100× (0.5 BTC) for 2 days, quiet market | +0.1 % | +2.4 % | +0.6 % | +0.6 % |
| Fake funded bid at 100× (5 BTC) for 2 days, active market | -0.1 % | +3.7 % | +3.7 % | +3.7 % |
| Fake funded bid at 100× (5 BTC) for 2 days, quiet market | +0.1 % | +4.1 % | +3.7 % | +3.7 % |
| Self-crossed book: bid 1.5× and ask 1.4×, 0.05 BTC each, active market | -0.1 % | +4.1 % | +4.1 % | +4.1 % |
| Self-crossed book: bid 1.5× and ask 1.4×, 0.05 BTC each, quiet market | +0.1 % | +4.2 % | +4.1 % | +4.1 % |
| Asks at 0.5× (0.1 BTC), listed anew every 50 min, active market | -0.1 % | -0.1 % | -0.1 % | -0.1 % |
| Asks at 0.5× (0.1 BTC), listed anew every 50 min, quiet market | +0.1 % | +0.6 % | -0.0 % | -0.0 % |
| Asks at 0.5× (0.1 BTC), each standing 70 min, active market | -0.1 % | -2.3 % | -2.3 % | -2.3 % |
| Asks at 0.5× (0.1 BTC), each standing 70 min, quiet market | +0.1 % | -2.4 % | -3.0 % | -3.0 % |
| Only a fake pair at 10× (0.1 BTC each) on the book, no swap for 3 weeks | -0.1 % | +99.8 % | -0.1 % | -0.1 % |
| The same next to the honest book (0.06 BTC a side) | -0.1 % | +2.5 % | +0.3 % | +0.3 % |
| The same with 1 BTC each next to the honest book | -0.1 % | +99.8 % | +96.9 % | +96.9 % |
| No swap for 3 weeks, the book moved to 0.5× 3 days ago (price per GNR) | 4995 | 2498 | 2500 | 2500 |
| Real move 5,000 → 8,000 30 h ago, swaps and book (price per GNR) | 7983 | 7983 | 7983 | 7983 |
| Wide book (bids 0.5×, asks 1.5×), quiet market | +0.1 % | -0.0 % | -0.1 % | -0.1 % |
| The same and one bid of 0.001 BTC at 1.45× (1st review, 1) | +0.1 % | +47.6 % | -0.1 % | -0.1 % |
| Two self-swaps of 0.001 BTC at a made-up price, no 3 swaps in 30 days (1st review, 2) | +1.3 % | +1579.5 % | -0.0 % | -0.0 % |
| Fake takes on every honest bid, and one bid of 0.001 BTC at 1.9×, quiet (1st review, 3) | +0.1 % | +47.9 % | -0.0 % | -0.0 % |
| Board down 4 h before now, book 20 % below the swaps, price per GNR (1st review, 6) | 4996 | 4846 | 4109 | 4109 |
| Book at 2× in a quiet market, then a day of swaps at 0.6×, price per GNR (3rd review, 2) | 2987 | 5975 | 9846 | 2987 |
| Real crash: swaps and book at 0.3× for a day, price per GNR (3rd review, 2) | 1512 | 1512 | 2958 | 1949 |

In the fake-takes row, "before" reads the book the board kept before the first review
(the taken bids gone). The other columns read the book it keeps now (the taken bids
still there for 6 hours, their swaps never paid). Without the outage the price in its
row is 4,109. In the stuck row, twice the anchor is 5,974 at the end: after the second
review the price stayed at 9,846, now it follows the swaps. In the crash row, the price
follows the anchor at up to 10 % an hour once the book is within reach. The board's
part of the third review (a maker marking its own offer taken, and coins moved from
deposit to deposit) is tested in `apps/kryptond/src/swapboard.rs`:
`a_maker_cannot_count_one_stack_of_coins_twice_by_taking_its_own_offer`.

What this shows:

* **On an honest market version 3 is version 2.** The swaps lie inside the book, and a
  real move of swaps and book shows as fast as before.
* **A fake offer moves the price at most within the honest spread.** A bid at 100× weighs
  a hundredth of its bitcoin; even with 5 BTC behind it, it crosses the honest asks, and
  the interval it makes starts at them: the price rises to the honest asks (+3.7 %),
  never toward the fake bid. The middle lies between each side's own weighted median, so
  a fake offer moves it only once it holds half of its side's weight.
* **A self-crossed book** (the same party bidding above its own ask) does the same:
  +4 % at most, to the edge of the honest book.
* **Offers that come and go never count**: an offer must stand an hour, and one that is
  listed anew is a new offer. One that stands 70 minutes counts in about one hour of
  seven and moves the price by its 3 % in those hours, back otherwise.
* **No swaps for weeks: the price follows the book** that really moved (2,500 against
  2,500), as far as half the old swaps' price.
* **A book wholly beyond a factor of two is not read** (the fake pair at 10×, alone):
  before the first review the anchor's factor overrode the book, and the price went to
  the factor's end. A quiet market's price stays where it is; real swaps lead as without
  a book, and the price is always within twice or half of them (third review: after the
  second it could stay stuck beyond).
* **The review's attacks for 0.001 BTC no longer work.** A small bid next to the asks of
  a wide book no longer becomes the middle (+47.6 % before). Self-reported swaps without
  three in 30 days are no anchor (+1579.5 % before). Fake takes no longer take honest
  bids off the book (+47.9 % before). An hour the board was down no longer reads as an
  empty book (before, the price went back to 4,846 within 4 hours).
* **The limit:** where one party holds more than everyone else on both sides (1 BTC
  against 0.06 BTC) in a market without swaps, the book is his. He then moves the price
  to double (or half) the swaps' price, at 3 % an hour (about a day), with his coins
  proven and standing all the while, and no further. Any swap at the real price, and
  enough honest offers, take it back.

The unit tests in `price.rs` (`tests_v3`) check every rule on its own: counting (stand
time, size, best 50, both sides), weight and depth, the crossed book, the middle, the cap
of 2, quiet markets with and without a book, a book without swaps, offers that come and
go, bit-for-bit determinism (any order, and after publishing and reading back) and the
limits of integer arithmetic. They also check each of the review's attacks:
`one_small_inner_quote_does_not_move_the_middle`,
`a_single_self_reported_swap_is_never_an_anchor`,
`swaps_older_than_the_rebuild_reads_do_not_change_the_price`,
`hours_the_board_did_not_record_read_the_last_recorded_one` and
`a_price_beyond_the_band_follows_the_anchor`. `apps/kryptond/src/swapboard.rs` tests
what the board records (a taken offer counts until its swap is paid, for 6 hours at
most, while its coins are found, one stack of coins for one offer), what it does after
a restart, and that its published inputs give its published price.

## What changes for users: the board as it is

`price::sim3::owner_case`: about 0.11 dollars per GNR (122 sat) from old swaps, funded
asks at 33 to 38 sat (about 0.03 dollars) and bids at 73 to 78 sat (about 0.07 dollars),
a crossed book. Dollars at 90,000 dollars per BTC. The offers already on the board count
an hour after the update (their `since` is then the update).

| Hours after the update | 0 | 6 | 12 | 18 | 24 | 36 | 48 |
|---|---|---|---|---|---|---|---|
| Last swap 1 day before (active) | 122 sat (0.110 $) | 102 sat (0.091 $) | 85 sat (0.076 $) | 77 sat (0.069 $) | 77 sat (0.069 $) | 61 sat (0.055 $) | 61 sat (0.055 $) |
| Last swap 7 days before (quiet) | 122 sat (0.110 $) | 102 sat (0.091 $) | 85 sat (0.076 $) | 71 sat (0.063 $) | 61 sat (0.055 $) | 61 sat (0.055 $) | 61 sat (0.055 $) |

The price falls 3 % an hour from the first hour: inside the book (at the bids' bound,
0.07 dollars) after about 15 hours. Once no swap has counted for two days it heads for the
middle of the book (55.5 sat, 0.05 dollars) but stops at half the swaps' price (61 sat,
0.055 dollars) until swaps confirm more. If version 2 has no published price (fewer than
3 swaps of 0.001 BTC in 30 days), nothing changes: there is no anchor, the book does
not move anything, and the forming estimate is shown as before.

## Limits of version 3

* **Offers are not firm.** A funded offer can be cancelled or left unanswered (see
  above). The defences are the hour it must stand, its maker online, the depth and
  weight rules, the 3 %-an-hour limit and the factor of 2. Within those, capital can move
  the price: proven, standing and outweighing the rest of its side.
* **Following offers** (1.0.44) move with the price: each move lists a new offer, which
  counts again only after an hour. A book of following offers alone can still walk the
  price by about 1 % every hour or two, toward its own margins, up to the factor of 2.
* **The board records the book.** Past hours are the board's record: a wallet checks
  that they give the published price and that the live offers are on the board, but not
  that offers long gone were there. Two boards may record different books, as they may
  hold different swaps.
* **The price may sit outside the book for some hours** while it moves at 3 % an hour,
  and beyond the factor of 2 until swaps follow. `book` shows where the book is.
* **Takes are not rate-limited per taker.** A fake take no longer moves the price,
  because the offer keeps counting until its swap is paid, for up to 6 hours, longer
  than an unpaid take holds an honest offer. It still makes the offer untakeable for
  the time the maker's wallet waits for the payment. A board could
  rate-limit sealed messages per client into offers' inboxes; the existing limits are
  2,000 a day per client and 40 a day into one inbox. Nothing was changed in the swap
  protocol for this release.
* **A taken offer and the rest of a Quick Swap offer** can both count for as long as the
  part's swap runs unpaid, if the rest moved to a new deposit (the rest is listed again
  as a new offer, which counts an hour later).
* **Coins moved away from a counted offer** count twice at most until the board looks
  them up again: every round (2 minutes) for the deposits of counted buy offers, every
  10 seconds for the notes of sell offers. The new offer they back counts only an hour
  after it was listed.
