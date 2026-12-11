# The GNR market price (`gnr-price-3.1` from 1.0.68, `gnr-price-3` from 1.0.67, `gnr-price-2` from 1.0.53)

The market price of GNR is anchored in completed atomic swaps with bitcoin. From 1.0.67
(`gnr-price-3`) it is also held inside the **funded** order book: it may not stay above
the funded asks or below the funded bids, and when no swap has counted for two days it
heads for the middle of the funded book. From 1.0.68 (`gnr-price-3.1`) the book is read
at its **touch**, where the best offers are, and the newest swaps can widen the range
when they and the book agree ([version 3.1](#version-31-gnr-price-31-from-1068)).
Unfunded offers, swaps in progress and outside prices never move it. This page specifies how it is computed: code in
`crates/krypton-swap/src/price.rs`, used by every offer board (`kryptond`) and by wallets
that check it (`verifymarketprice` in the wallet's console).

Version 3 is built on version 2: the swaps' price of version 2 is its anchor. Version 2
is described first, unchanged; [version 3](#version-3-gnr-price-3-from-1067) follows,
then version 3.1, which changes how version 3 reads the book. Boards of 1.0.66 and
before publish `gnr-price-2`, boards of 1.0.67 `gnr-price-3`; wallets of 1.0.68 check
all three (see [Compatibility](#compatibility)).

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

# Version 3.1 (`gnr-price-3.1`, from 1.0.68)

## Why

On 10 December 2026 the live board published 252.58 sat per GNR under `gnr-price-3`, and
the price was rising by 3 % an hour toward 436 (twice the anchor). Version 2's price (the
anchor) was 218.18, from swaps more than a week old. The real market was far lower. The
best funded bid stood at 60 and the best funded ask at 98, and the newest swaps were at
about 150. Version 3 read the book wrongly in three ways:

* **Its middle was the book's far tail.** The middle was halfway between the two sides'
  weighted medians. On a thin board, the asks' median lay among the dearest asks, far
  above where anyone sells. Version 3's middle was 436, above every ask but one, and a
  quiet market heads for the middle.
* **It counted too little.** An offer counted only from 100,000 sat (0.001 BTC). Most real
  bids on the board were smaller, so the bid side was a few offers.
* **It ignored the newest swaps.** The anchor is the swaps of 30 days. With none in the
  last 72 hours, version 2 still says 218, and the band of twice and half of it held the
  price far from swaps of the last week and a book that agreed with them.

Version 3.1 keeps everything of version 3 that is not listed below: the anchor
(version 2, unchanged), the offers that count (stand an hour, maker online, coins proven,
one offer per funding source, taken offers counted for at most 6 hours), the recorded
hours, the hourly rebuild over 168 hours, the 10 % move toward the anchor, and every
limit on what a board writes and a wallet reads. Code: `price::bounds31`,
`price::recent_price`, `price::step31`, `price::published31` and `price::assess31` in
`crates/krypton-swap/src/price.rs`.

## Rules and constants

| Rule | Constant | Value |
|---|---|---|
| An offer counts from (as a swap; at most 10^11) | `BOOK31_MIN_SATS` | 20,000 sat |
| The touch of a side is the price of its best | `TOUCH_SATS` | 300,000 sat (or half the side, if less) |
| One offer counts at most, of a touch | (in `touch`) | ¼ (when the side has another offer) |
| Offers further than this from the other side's touch are not read | `TOUCH_FACTOR` | 3 |
| Of each side count at most | `BOOK_MAX_OFFERS` | 50: the best 25 by price, then the 25 with the most coins within 3× of the 25th |
| The newest swaps: exactly this many, of the last | `RECENT_SWAPS`, `RECENT_SECS` | 3, 7 days |
| ... each with at least this much bitcoin found on the Bitcoin chain | `RECENT_MIN_SATS` | 20,000 sat |
| Newest swaps and book beyond version 2's price by more than | `RECENT_GAP_PERMILLE` | 20 % |
| The band widens at most to | `RECENT_MAX_FACTOR` | 4× (a quarter to four times) |
| The book's move when newest swaps and book agree within 20 % | `AGREE_MOVE_PER_HOUR_PERMILLE` | 6 % an hour |
| Any other move of the book | `BOOK_MOVE_PER_HOUR_PERMILLE` | 3 % an hour (as v3) |
| The swaps lead, and version 2's price moves the band, from confidence | `SWAPS_LEAD_CONFIDENCE` | 40 (`moderate`) |
| The swaps take the price out of the book from confidence | `SWAPS_OVER_BOOK_CONFIDENCE` | 70 (`reliable`) |

1. **Counted offers** (`counted31`): as in version 3, from 20,000 sat. A 1.0.68 board
   records them so each hour. Of each side 50 count: the best 25 by price (as in
   version 3), then, of the others within 3× of the 25th best price, the 25 with the most
   coins (among equal coins, the better price first). Many small offers at a better price
   therefore cannot push a deep side out of the book, and a tail of large offers far away
   does not fill it. Each counted offer says whether it is **taken** (`taken`): its swap
   has begun and is not yet paid, so nobody else can take it.
2. **Weight.** An offer weighs its bitcoin (`sats`), whatever the price. It is not
   weighed at the current price, as in version 3: there, a falling price made bids
   lighter, so the book vanished as the price fell into it. When a side has more than
   one offer, no offer weighs more than all the others on its side together.
3. **Touch.** `touch(side, d)` is the weighted average price of the best `d` of weight,
   best first (asks cheapest first, bids dearest first). Each offer counts at most `d/4`
   of it when the side has another offer, so one offer, however large, never sets a touch
   alone.
4. **Book** (`bounds31`), in two passes:
   * *Pass 1, of the open offers.* For each side's offers that are not taken,
     `d = min(300,000, their weight / 2)`. This gives the asks' touch `a1` and the bids'
     touch `b1`. Neither depends on the side's tail, nor on offers nobody else can take.
     A side with no open offer is no side: there is no book.
   * *Taken offers* count at no better a price than their side's open touch: a taken
     ask at `max(p, a1)`, a taken bid at `min(p, b1)`. A take is reported by the maker
     with the offer's cancel secret, so the board cannot tell a real take from one the
     maker made himself. An honest offer that someone took (perhaps never to pay) keeps
     its weight and, within the open offers, its price. A self-taken offer adds weight at
     the open touch and never sets a price of its own.
   * *The near book.* Only asks within `[b1/3, 3·b1]` and bids within `[a1/3, 3·a1]` are
     kept, `a1` and `b1` being the open touches. If either side keeps less than half of its pass-1 `d`, the sides lie too far
     apart to read and there is **no book**. That hour the price moves only as version 3
     moves it without a book.
   * *Pass 2.* The `ask` and `bid` are the touches of half of what each side keeps. Moving
     one takes as much as half of the side's coins near the market.
   * `low = min(ask, bid)`, `high = max(ask, bid)`. The **middle** is the geometric mean
     `isqrt(bid × ask)` of the two touches in a normal book. In a crossed book
     (`ask < bid`) it is the midpoint `(ask + bid) / 2` of the crossed range.
5. **Newest swaps** (`recent_price`). Of the swaps of the last 7 days whose bitcoin the
   board found on the Bitcoin chain, at least 20,000 sat of it, the newest 3. Their
   weighted median by that bitcoin is `R`. Ties are broken by price, then bitcoin. With
   fewer than 3 there is no `R`. The minimum is an offer's, not version 2's 0.001 BTC:
   swaps that large are rare on a young market (on the live board, one in 7 days against
   43 smaller ones), and `R` alone moves nothing (rule 7).
6. **The anchor** `A`. Version 2's price is rebuilt alongside, as in version 3, with two
   differences. Its first value, at the first hour of the week, is the target of the
   month's swaps (`target_in` over 30 days), where a few swaps made just before the
   week are diluted among the others, or left out as far from them. Version 2's own
   target there would be its narrowest window, which those few swaps alone could fill.
   After that it takes a new hourly value only when version 2's target then has a
   confidence of 40 or more. A few swaps with oneself therefore do not move the band.
   This affects only the band: `anchor_price` and `verifymarketprice` still show version
   2's published price. `band_anchor` shows `A`.
7. **Heading** of each hour (`step31`).
   * The swaps **lead** (the heading is `A`) when the market is not quiet and version 2's
     target has a confidence of 40 or more. Otherwise the heading is the book's middle,
     as in a quiet market. Without a book it is the current price.
   * The band is `[A/2, 2A]`, as in version 3. When `R` and the middle `M` both lie more
     than 20 % below `A`, its lower edge goes down to `max(min(R, M), A/4)`. When both lie
     more than 20 % above, its upper edge goes up to `min(max(R, M), 4A)`. The band widens
     only on the side both point to, and only as far as the further of them.
   * The heading is held within the band and within the book `[low, high]`. Where the two
     do not meet: if the band was widened toward the book, the heading is the band's
     edge on that side. If the swaps lead with a confidence of 70 or more, the heading is
     `A`, held within the band. Otherwise the price stays where it is; at the first hour,
     with no price yet, it is the book's middle. A band that misses the book thus never
     sets the price outside the book.
8. **Move.** Each hour the price moves 10 % toward a heading that lies between the price
   and `A`, as in version 3. Any other move is 3 % an hour, or 6 % when `R` and `M` agree
   within 20 %.

All of it is integer arithmetic on sat per GNR × 10^6: `u128`, sums saturating, the
geometric mean by `u128::isqrt` (or the product of the two square roots if the product
would overflow). The work per hour is bounded by what a board records and a wallet reads:
100 offers per hour (`BOOK_MAX_LIVE`), sorted once per side, and the swaps of the
history, at most 20,000. The limits on hostile boards are those of version 3, unchanged.

## What the board publishes

As in version 3, with `algorithm: "gnr-price-3.1"`. `book` is version 3.1's: the
touches `ask` and `bid`, `low`, `high`, the middle `mid`, and the counted `asks` and `bids`
near the market. New is `recent_price`, the newest swaps' price `R` (`null` without three
such swaps in 7 days), both in the market answer and in `price-inputs`. `price-inputs`
also has `band_anchor` (`A`, the centre of the band), and each counted offer in `live`
and in the recorded hours says `taken` when it is taken (left out when it is not). The
market answer has `price_at` and `price_scaled`: the moment and the exact value of the
published price, from the same computation as `price-inputs`.

`verifymarketprice` reads the market's `algorithm`:

* `gnr-price-3.1` or `gnr-price-3`: the inputs must name the same method, or it is an
  error. It recomputes from the inputs (`assess31` or `assess3`). `the_same` is true only
  when the recomputed integer equals the inputs' `price_scaled` and the market's
  `price_at` and `price_scaled` equal the inputs' `at` and `price_scaled`
  (`market_price_is_the_inputs`). A board of 1.0.67 publishes neither with the market;
  its `reference_price` is then compared with the inputs' `price` as numbers. If they
  differ, inputs, history and market are read once more (`attempts`): the minute may
  have turned between the answers.
* `gnr-price-2`, or no name (boards before 1.0.53): version 2, as before.
* Any other name: an error asking to update the wallet. It is not checked by other
  rules.

It shows `algorithm` (what it computed), `board_algorithm` and `band_anchor`.

## Compatibility

* A 1.0.68 board publishes `gnr-price-3.1`. A 1.0.68 wallet checks `gnr-price-2`,
  `gnr-price-3` and `gnr-price-3.1`, each by its own rules. The code of versions 2 and 3
  stays and is tested.
* A 1.0.67 wallet does not know `gnr-price-3.1`. Its `verifymarketprice` against a 1.0.68
  board recomputes version 2 and reports a difference with `board_algorithm:
  gnr-price-3.1`, as a 1.0.66 wallet did against a 1.0.67 board. Its display reads `price`
  as before.
* Hours a 1.0.67 board recorded hold only offers of 0.001 BTC or more. After the update
  the board records offers from 20,000 sat. Both are read by the same rules, so the
  change shows from the first hour after the update.
* **A step at the update.** The price is rebuilt over 168 hours from the record, with no
  state of its own. At the update a 1.0.68 board therefore publishes what version 3.1
  gives for the recorded week, not version 3's last price. On the live board that is
  217.8 instead of 253.1, a single step of 14 % down, toward the market. After it, the
  price moves at most 3 % or 6 % an hour as above.
* The rules of the chain, offers and swaps do not change.

## The live board, hour by hour

`cargo test -p krypton-swap live_table -- --ignored --nocapture`, asserted in
`price::live::the_live_board_heads_into_its_real_market`. The board's offers, swaps and
recorded hours of 10 December 2026 (`src/testdata/live-2026-12-10.json`) reproduce its
published price bit for bit: 253.090258 sat per GNR
(`the_fixture_gives_the_live_boards_price_bit_for_bit`). The offers then on the board
stand on; their `since` is the update. No new swap comes.

At the update version 3.1 reads: bid touch 53.3, ask touch 148.6, middle 89.0 (the funded
offers that count from 20,000 sat: 3 asks and 5 bids near the market), newest swaps 145
(three of 0.0002 to 0.0003 BTC, 7 to 21 hours old), anchor 218.2, quiet. The best bid on
the board is 60, the best ask 98. (Before the review of 3.1 the newest swaps' price was
150, from the one swap of 0.001 BTC of the week; the trajectory is the same.)

| Hours after the update | v3 (1.0.67) | v3.1 (1.0.68) |
|---|---|---|
| 0 | 253.1 | 217.8 |
| 1 | 260.7 | 211.3 |
| 2 | 268.5 | 205.0 |
| 3 | 276.6 | 198.8 |
| 4 | 284.9 | 192.9 |
| 5 | 293.4 | 187.1 |
| 6 | 302.2 | 181.5 |
| 7 | 311.3 | 176.0 |
| 8 | 320.6 | 170.7 |
| 9 | 330.2 | 165.6 |
| 10 | 340.1 | 160.6 |
| 11 | 350.3 | 155.8 |
| 12 | 360.8 | 151.2 |
| 13 | 371.7 | 146.6 |
| 14 | 382.8 | 142.2 |
| 15 | 394.3 | 138.0 |
| 16 | 406.1 | 133.8 |
| 17 | 418.3 | 129.8 |
| 18 | 430.9 | 125.9 |
| 19 | 436.4 | 122.1 |
| 20 | 436.4 | 118.5 |
| 21 | 436.4 | 114.9 |
| 22 | 436.4 | 111.5 |
| 23 | 436.4 | 108.1 |
| 24 | 436.4 | 104.9 |
| 25 | 436.4 | 101.7 |
| 26 | 436.4 | 98.7 |
| 27 | 436.4 | 95.7 |
| 28 | 436.4 | 92.8 |
| 29 | 436.4 | 90.1 |
| 30 – 48 | 436.4 | 89.0 |

Version 3.1 falls 3 % an hour, below 140 after 15 hours, and inside the best bid and best
ask (60 to 98) after 27 hours. It stops at the middle of the book, 89.0, and never goes
below the best bid. The newest swaps (145) and the middle both lie more than 20 % below
the anchor, so the band reaches down to 89. They do not agree within 20 % with each
other, so the move is 3 % an hour, not 6 %. Version 3 rises to 436.4 and stays there.

If no new swap of 20,000 sat came for a week, the newest three would leave the 7 days:
the band would go back to half of version 2's price, and the price would rise to 109.1
(`band_anchor` 218.2), still inside the book (53 to 149) but above the best ask. On the
live board swaps of that size come several times a day.

## Attacks

On the live board (`price::live::attacks_on_the_live_board_stay_within_its_honest_offers`).
Each attacking offer is funded, stands from the update and has its maker online. The
price is shown 48 hours after the update, in sat per GNR.

| Attack on the live board | v3 (1.0.67) | v3.1 before its review | v3.1 |
|---|---|---|---|
| Nothing | 436.4 | 89.0 | 89.0 |
| Fake bids at 140: 8 × 0.0002 BTC | 436.4 | 155.3 | 155.3 |
| Fake bids at 140: 4 × 0.001 BTC | 436.4 | 155.3 | 155.3 |
| Fake asks at 50: 8 × 0.0002 BTC | 436.4 | 60.2 | 60.2 |
| Fake tail: asks at 300 to 3,000, 10 × 0.1 BTC | 300.0 | 89.0 | 89.0 |
| 1,000 bids of 19,999 sat at 140 (below the minimum) | 436.4 | 89.0 | 89.0 |
| Three self-swaps of 0.001 BTC at 20 | 40.0 | 89.0 | 89.0 |
| Three self-swaps at 20 and fake asks at 50: 8 × 0.0002 BTC | 40.0 | 60.2 | 60.2 |
| Three self-swaps at 600 and fake bids at 140: 4 × 0.001 BTC | 600.0 | 155.3 | 155.3 |
| *Review:* 16 bids of 0.0002 BTC at 340, taken by their own maker (no fill risk) | 436.4 | 420.2 | 88.3 |
| *Review:* 50 bids of 0.0002 BTC at 95 (to push the others out of the 50 counted) | 436.4 | 127.9 | 127.9 |
| *Review:* three self-swaps of 0.001 BTC at 600 at the update; the price 171 hours later | – | 600 | 109.1 (109.1 without them) |

Version 3 heads for twice its anchor (436.4) unless the attack moves the anchor: three
self-swaps make version 2's 72-hour window, and version 3 follows them to 40 or 600; the
fake tail holds it at 300. "Before its review" for the self-taken bids is the same
bids read as open offers, as 3.1 then read a taken offer. The 600 is the review's
reasoning, not a run of the old rule (it no longer exists): version 2's target of the
first hour was those three swaps, and the band from 300 to 1,200 missed the book. The
50 small bids give the same before and after on the live board, whose honest bids weigh
less than they do. The rule matters for a deep side
(`many_small_offers_do_not_push_a_deep_side_out`: before, the bid touch was theirs at 95;
now it stays within 5 of the honest 58).

The simulations of version 3 with a column for version 3.1, and new rows
(`cargo test -p krypton-swap sim3_table -- --ignored --nocapture`, asserted in
`price::sim3::simulations`). The true price is 5,000 sat per GNR and the honest swaps and
book are as described for version 3.

| Scenario | v2 (1.0.53) | v3 before the 1st review | v3 after the 2nd | v3 (1.0.67) | v3.1 (1.0.68) |
|---|---|---|---|---|---|
| Honest market and book: mean error | 0.58 % | 0.58 % | 0.58 % | 0.58 % | 0.58 % |
| Fake funded bid at 100× (0.5 BTC) for 2 days, active market | -0.1 % | -0.1 % | -0.1 % | -0.1 % | -0.1 % |
| Fake funded bid at 100× (0.5 BTC) for 2 days, quiet market | +0.1 % | +2.4 % | +0.6 % | +0.6 % | -0.0 % |
| Fake funded bid at 100× (5 BTC) for 2 days, active market | -0.1 % | +3.7 % | +3.7 % | +3.7 % | -0.1 % |
| Fake funded bid at 100× (5 BTC) for 2 days, quiet market | +0.1 % | +4.1 % | +3.7 % | +3.7 % | -0.0 % |
| Self-crossed book: bid 1.5× and ask 1.4×, 0.05 BTC each, active market | -0.1 % | +4.1 % | +4.1 % | +4.1 % | +4.2 % |
| Self-crossed book: bid 1.5× and ask 1.4×, 0.05 BTC each, quiet market | +0.1 % | +4.2 % | +4.1 % | +4.1 % | +7.3 % |
| Asks at 0.5× (0.1 BTC), listed anew every 50 min, active market | -0.1 % | -0.1 % | -0.1 % | -0.1 % | -0.1 % |
| Asks at 0.5× (0.1 BTC), listed anew every 50 min, quiet market | +0.1 % | +0.6 % | -0.0 % | -0.0 % | +0.5 % |
| Asks at 0.5× (0.1 BTC), each standing 70 min, active market | -0.1 % | -2.3 % | -2.3 % | -2.3 % | -2.3 % |
| Asks at 0.5× (0.1 BTC), each standing 70 min, quiet market | +0.1 % | -2.4 % | -3.0 % | -3.0 % | -5.5 % |
| Only a fake pair at 10× (0.1 BTC each) on the book, no swap for 3 weeks | -0.1 % | +99.8 % | -0.1 % | -0.1 % | -0.1 % |
| The same next to the honest book (0.06 BTC a side) | -0.1 % | +2.5 % | +0.3 % | +0.3 % | +0.2 % |
| The same with 1 BTC each next to the honest book | -0.1 % | +99.8 % | +96.9 % | +96.9 % | +0.2 % |
| No swap for 3 weeks, the book moved to 0.5× 3 days ago (price per GNR) | 4995 | 2498 | 2500 | 2500 | 2498 |
| Real move 5,000 → 8,000 30 h ago, swaps and book (price per GNR) | 7983 | 7983 | 7983 | 7983 | 7983 |
| Wide book (bids 0.5×, asks 1.5×), quiet market | +0.1 % | -0.0 % | -0.1 % | -0.1 % | -0.0 % |
| The same and one bid of 0.001 BTC at 1.45× | +0.1 % | +47.6 % | -0.1 % | -0.1 % | -0.0 % |
| Two self-swaps of 0.001 BTC at a made-up price, no 3 swaps in 30 days | +1.3 % | +1579.5 % | -0.0 % | -0.0 % | +0.5 % |
| Fake takes on every honest bid, and one bid of 0.001 BTC at 1.9×, quiet | +0.1 % | +47.9 % | -0.0 % | -0.0 % | +1.7 % |
| Board down 4 h before now, book 20 % below the swaps (price per GNR) | 4996 | 4846 | 4109 | 4109 | 4116 |
| Book at 2× in a quiet market, then a day of swaps at 0.6× (price per GNR) | 2987 | 5975 | 9846 | 2987 | 3122 |
| Real crash: swaps and book at 0.3× for a day (price per GNR) | 1512 | 1512 | 2958 | 1949 | 1512 |
| *New:* Fake tail: 10 asks at 10× to 100×, 1 BTC each, quiet market | +0.1 % | +0.6 % | +100.2 % | +100.2 % | +0.5 % |
| *New:* Thin, wide book (bids 0.5–0.6×, asks 1.0–1.6×, offers of 0.0004–0.0012 BTC), quiet | +0.1 % | -6.0 % | -10.0 % | -10.0 % | -19.0 % |
| *New:* The same and a fake touch: 4 funded bids of 0.0002 BTC at 0.98× | +0.1 % | -6.0 % | -10.0 % | -10.0 % | -12.8 % |
| *New:* The same and a fake touch: 10 funded bids of 0.0005 BTC at 0.98× | +0.1 % | -6.0 % | -10.0 % | -10.0 % | +2.6 % |
| *New:* The same and 1,000 bids of 0.00019999 BTC at 0.98× (below the minimum) | +0.1 % | -6.0 % | -10.0 % | -10.0 % | -19.0 % |
| *New:* Three self-swaps of 0.001 BTC at 0.3× this week, honest book, quiet | -19.4 % | -19.4 % | -2.3 % | -2.3 % | +0.5 % |
| *New:* The same and a fake touch: 4 funded asks of 0.0015 BTC at 0.35× | -19.4 % | -19.4 % | -2.3 % | -2.3 % | -5.9 % |
| *New:* Stale anchor: swaps at 2× 3 weeks ago, the newest at 1.5× 4 days ago, the thin wide book (price per GNR) | 10011 | 5006 | 5006 | 5006 | 4049 |

Reading the table:

* **A tail does not count.** A fake tail of 10 BTC at 10× to 100× moved version 3 to the
  factor of 2 (+100 %). Version 3.1 reads only the best 300,000 sat and offers within 3×
  of the other side, so it moves +0.5 %. A whale's pair at 10× next to the honest book
  (1 BTC each) moved version 3 by +97 % and moves version 3.1 by +0.2 %.
* **A thin, wide book is read at its middle.** With bids at 0.5–0.6× and asks from 1.0×,
  the touches are about 0.6× and 1.0×, so the middle is their geometric mean, about
  0.8×. The price goes there in a quiet market (−19 %), because that is what the book says.
  Version 3 stopped at −10 % only because its band was the anchor's.
* **A fake touch moves the price, by the coins it holds.** Four bids of 0.0002 BTC at
  0.98× in that thin book move the price by 6 % (from −19 % to −12.8 %). Ten bids of
  0.0005 BTC (0.005 BTC, about as much as all the honest bids) move it by 22 %. These are real,
  funded bids above the market. Anyone may take them, and the attacker then buys GNR
  above its worth. A thousand bids below 20,000 sat move nothing.
* **Self-swaps move nothing by themselves.** Three self-swaps at 0.3× moved version 2 by
  −19 % and version 3 by −2.3 %. They move version 3.1 by +0.5 %: below a confidence of
  40 they neither lead nor move the band. On the live board, three self-swaps at 20 sat
  leave the price at 89.0. Together with fake asks at 0.35× they move it by −5.9 %, the
  part of the fake asks alone.
* **What became worse.** In a quiet market, a self-crossed pair at 1.4–1.5× moves the
  price +7.3 % (v3: +4.1 %), and asks at 0.5× standing 70 minutes at a time move it
  −5.5 % (v3: −3.0 %). In a thin book, version 3.1 reads its touch, and a touch is easier
  to reach than a quartile. Both attacks hold real funded offers that others can take.

## What a manipulator must do

* **Inside the book**, to move the middle: fund offers near the touch, standing an hour
  with the maker online, that outweigh half of the honest coins near the market on that
  side. On the live board about 0.0016 BTC of bids at 140 sat make the price stop at 155
  instead of 89 (it still moves at most 3 % an hour). That stays within the honest asks
  (98 to 252). The bids can be taken: whoever sells GNR to them at 140 when it is worth about 89
  takes up to about 58,000 sat from the attacker. They lose nothing only while nobody
  takes them.
* **Without fill risk**: none. An offer its maker marks taken counts no better than the
  open offers of its side, and an offer nobody can take is never the touch. On the live
  board, 16 such bids at 340 sat leave the price at 88.3; read as open offers, as before
  the review, they took it to 420.
* **Beyond the band** `[A/2, 2A]`: the newest 3 swaps (each with at least 20,000 sat
  found on the Bitcoin chain, in 7 days) **and** the book's middle must both lie more
  than 20 % beyond `A` on the same side. Even then the price stays within the book and
  within `[A/4, 4A]`. So it takes both the swaps (each paying two bitcoin transactions'
  fees, about 2,000 sat or more, a tenth of a 20,000-sat swap) and the book above.
* **Faster** (6 % an hour): the newest swaps and the book's middle must agree within 20 %.
  That is what an honest move looks like, and it is also what a manipulator must fake on
  both.
* **To make the swaps lead, or move the band's anchor**: version 2's target must reach a
  confidence of 40. With swaps with oneself at one price, that is about 11 swaps of
  0.001 BTC or 4 of 0.01 BTC, in version 2's window, each verified.
* **To take the price out of the book on the swaps' account**: a confidence of 70, about
  33 swaps of 0.001 BTC or 10 of 0.01 BTC, in version 2's window. That costs tens of
  thousands of sat in bitcoin fees, and still moves only at version 2's 10 % an hour,
  with version 2's outliers and per-block caps. This is the price of washing version 2
  itself, as before.

## The review of 3.1 (before release)

An adversarial review of 3.1 found these, each fixed with an attack test:

1. **The band's first value** was version 2's target at the first hour of the week, taken
   whatever its confidence. Three self-swaps of 0.001 BTC at 600 in a quiet market, a
   week later, filled that hour's short windows alone: the band became 300 to 1,200,
   missed the book, and the price was held at 600 for up to a week. Now the first value
   is the month's target, and a band that misses the book with no price yet takes the
   book's middle (`self_swaps_before_the_week_do_not_set_the_band`).
2. **Self-taken offers.** A maker can mark his own offer taken with its cancel secret;
   it then counts for 6 hours and nobody else can take it. 3.1 weighed it by all its
   coins at its own price: 16 such bids of 20,000 sat at 340 moved the book to 135–340.
   Now a taken offer counts no better than its side's open touch, and the 3× window is
   measured from the open touches (`a_taken_offer_counts_no_better_than_the_open_book`).
   That a taken offer count only once the taker's coins are locked on chain was
   considered. The board learns of a lock only from the maker's own report, so it
   would prove nothing more.
3. **The 50 counted offers** of a side were the best 50 by price, so 50 offers of
   20,000 sat at a better price pushed a deep side out. Now half are the best by price
   and half the largest near them (`many_small_offers_do_not_push_a_deep_side_out`). The
   board looked the deposits of counted offers up first, every round of 60. With 50
   counted, 10 lookups were left for the rest, and their deposits went stale. Now the
   counted ones take at most half a round, and each still has its turn every other
   round (`counted_deposits_take_at_most_half_a_round`).
4. **`verifymarketprice`** did not compare the market's published price with the inputs,
   and an unknown method name fell through to version 3's rules. Now the market
   publishes `price_at` and `price_scaled` and they must match the inputs exactly, and
   the market and the inputs must name the same known method
   (`the_market_price_must_be_the_inputs_price`).
5. **The newest swaps** were read from one or two swaps. Now three are needed
   (`the_newest_swaps_need_three_found_on_chain`), from 20,000 sat of bitcoin found on
   chain each, so that the live board still has them.
6. **`band_anchor`** is published in `price-inputs`.

## Limits of version 3.1

* **A thin book is easy to move within itself.** With a few honest offers near the
  market, a few funded offers move the touch, by as much as they weigh against the honest
  ones. The defences are the standing hour, the maker online, the funding, the quarter
  per offer, half of the near side to move a touch, and 3 % an hour. Within these, the
  price can be moved between the honest bids and asks, but not out of them.
* **The sides are read against each other.** Fake bids near the asks widen which asks
  are read, and so raise the ask touch somewhat. On the live board that is part of the
  move to 155. The window is not narrowed to the non-crossing offers. Tried, it let a
  fake pair at 10× next to the honest book move the price +99.8 %.
* **Taken offers still add weight** at their side's open touch. Self-taken asks can draw
  the ask from its second-pass touch toward the first, the open asks' own: in the test
  book from 115 to 110 (the middle 1.4 % lower). A side whose open offers have all been
  taken is no side, so fake takes of every honest offer of a side leave no book, and the
  price stays where it is until offers stand again.
* **The first hour of a week prefers the book.** When the band and the book do not meet
  and there is no price yet, the price starts at the book's middle. A book that misses
  the band for the whole week, from before its first hour, sets the price. That takes
  funded offers standing more than a week, whose bids anyone can take.
* **The newest swaps age out.** With no swap of 20,000 sat for a week, the band goes
  back to half or twice version 2's price (on the live board: 109.1, above the best ask
  but inside the book).
* **The update steps once** (see Compatibility).
* **A board with no near book** (sides more than 3× apart, or less than half of a side
  within that) has no book. The price then moves as version 3 moves it without a book.
* Everything listed under the limits of version 3 still holds.
