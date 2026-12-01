# Security audit of Genoryn Krypton 1.0.63

**Date:** 1 December 2026 · **Code reviewed:** the 1.0.63 release branch and Genoryn Talks 1.2 ·
**Fixes released in:** 1.0.63 and Talks 1.2

*Internal, AI-assisted review of everything 1.0.63 adds or changes. Three independent reviewers
each covered one area in depth: the node (the network map, offer codes, the offer board);
Genoryn Talks (signing a wallet in to the chat, the link filter, flood control, the merge of the
chat rooms); and the desktop wallet with the website (the Talks client, the network map, offer
codes and the market figures, every value from the network that reaches a page). Every finding
was checked against the code before it was fixed, and every fix has a test. The reviews were
read-only. This is not a substitute for an audit by a specialised firm. It follows the
[1.0.53 audit](2026-11-26-system-audit-1.0.53.md).*

## Summary

No issue was found that lets anyone mint coins beyond the schedule, spend someone else's GNR,
break the privacy of transfers, forge a block, or reach a wallet's keys. No consensus rule
changed: the network map and offer codes only read what a node already has, and every node,
wallet and miner of earlier versions keeps working with 1.0.63.

The most serious findings were four of medium severity:

* **An offer code could be copied (N-1).** A code is the first 12 hexadecimal digits of an
  offer's id, and a wallet chooses its own ids, so someone could list an offer under the code
  another person had shared, at a worse price. The board now gives a code to the first offer
  that has it and refuses any other offer with the same code; share links carry the offer's
  whole id; and a code that matches more than one offer shows all of them, with a warning and
  nothing to take.
* **Looking an offer up by its code read the whole board every time (N-2).** It now reads the
  board once per snapshot.
* **A link could get a member to sign in someone else's wallet to the chat (T-1).** The page
  that confirms a wallet filled the code in from its address, so a link someone sent was
  enough. Now the member types the code the wallet shows, the page warns against codes that
  others send, and the profile lists every linked wallet with its own end.
* **Some links still got through the chat's link filter (T-2):** other dot characters, a space
  on one side of the dot, "d0t" and similar words, short-link services, some endings and IP
  addresses written apart. The filter now reads text as a browser would, and all of these are
  refused.

Every finding below is fixed in 1.0.63 (the node, the wallet, the website) or in Genoryn Talks
1.2 (genoryn.io/talks), released together.

## How to stay safe

* **Update to 1.0.63.** Wallets with automatic updates (the default) install it as soon as no swap
  is running. Otherwise: About, Check for updates.
* Take an offer you were sent only from a link with its whole id, and check its amount and price
  before you take it.
* Type a Talks code only when **your own** wallet shows it under Talks. Never type a code someone
  sent you. The sign-in has nothing to do with your wallet or its coins: never share your
  recovery phrase with anyone, there or anywhere.

## Threat model

| Who | Can | Must not be able to |
|---|---|---|
| Anyone reading `/v1/netmap` | Read it from every public node, as often as the limits allow | Learn a peer's address, slow a node, link the two ends of a connection |
| A maker on the board | List any offer, with any id it chooses | List an offer under someone else's code |
| A node a wallet reads from | Send any data | Freeze or crash the wallet, run anything in its page |
| A member of Talks | Write anything, send anyone a link to the site | Post a link of any kind, sign someone else's wallet in, act through a wallet's token beyond the chat |
| A wallet's chat token, if stolen | Write in the chat as its member | Sign in, post in the forum, change a profile, act as the administrator |
| genoryn.io/talks, if it were compromised | Answer the wallet's chat requests | Run anything in the wallet, send it gigabytes, learn its keys or coins |

## Fixed

### The node: offer codes and the network map

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| N-1 | **Medium** | An offer's code is the first 12 hexadecimal digits of its id, and the maker's wallet chooses the id. Anyone could list an offer whose id begins like a shared code; the wallet and the website showed the first match only, sorted by price. | The board refuses an offer whose code an open offer or swap in progress already has (first come, first served), and ids in capitals. Share links carry the whole id. When several offers match a code, both the wallet and the website list them all with a warning and offer nothing to take. Test: `an_offer_code_belongs_to_the_first_offer_that_has_it`. |
| N-2 | **Medium** | `GET /v1/swap/offer/{code}` read the whole board, megabytes with 5,000 offers, for every request. | It reads the board once per snapshot and keeps that copy with the snapshot. |
| N-3 | Low | A node answering the network map with something other than an object made the wallet's handler fail. | The wallet refuses such an answer. |
| N-4 | Low | A dishonest node could send a network map of 64 MB, with a million points, and freeze the wallet's page. | The wallet reads at most 1 MB, and the map draws at most what an honest node sends (400 nodes, 300 miners, 200 payouts), every field checked for its type. Tried with 100,000 peers and wrong types: 404 points drawn. |
| N-5 | Low | While the map was built, every other request for it waited. | One request builds it; the others get the last map meanwhile. |
| N-6 | Low | The second at which a connection started, on both its ends, let someone who reads several nodes' maps match the two ends of a connection. | It is given to the hour, in the map and in `/v1/peers`. |
| N-7 | Info | A peer's software name could carry a sentence ("fix at …"). | It is shown only when it reads like `kryptond/1.0.63`; anything else shows as "other". |
| N-8 | Info | A map that failed to build was served empty for a minute. | It answers "not ready" and is not cached. |

### Genoryn Talks: wallets in the chat, links, floods

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| T-1 | **Medium** | The page that confirms a wallet filled the code in from its address, so a member who followed a link could sign in a stranger's wallet with one click, and the stranger would write in the chat under the member's name. | The member types the code; the page never fills it in, and warns that a code someone sent is not to be typed. The profile lists every linked wallet with when it was linked and last used, and ends each one on its own. |
| T-2 | **Medium** | Links that still got through: other dots (`。`, `｡`, fullwidth `．`), a space on one side of the dot (`scam .com`), `d0t`, `-dot-`, short-link services (`t.co`, `is.gd`, `rb.gy`), endings such as `.pw`, `.lat`, `.onion`, and IP addresses written apart or as IPv6. | The text is read as a browser reads it (compatibility forms and every dot-like character folded), dot words become dots before an ending that is not an everyday word, a space on one side of a dot is joined, more endings and services are known, and IP addresses are looked for in every form. Each case above is in the tests, with ordinary sentences that must still pass. |
| T-3 | Low | A member's name could read as a web address. | Such names are refused. |
| T-4 | Low | A wallet waiting for its code got one answer for a code that does not wait and another for a secret that is not the code's own, which told anyone which codes were waiting. | Both get the same answer. |
| T-5 | Low | Many addresses of one network could ask for so many codes that nobody else could link a wallet. | Codes are limited per network (IPv4 /24, IPv6 /48) and in all. |
| T-6 | Low | Short answers said again ("yes", "gm") counted as a flood, a changed digit got past the copy check, and floods counted toward the filter's three strikes. | Texts under eight letters are never copies, copies are compared by their letters, and floods are counted apart. |
| T-7 | Info | A wallet's member has no CSRF token, and an empty token would have matched an empty header. Nothing used it that way. | An empty token never matches. |
| T-8 | Info | A ban or a deleted account left the member's wallet links in place (they could not write while banned), and links past their time stayed in the database. | Both remove them. |
| T-9 | Info | The cache of anonymous pages looked at the cookie only. Nothing a token reads is cached today. | A request with a token is never cached. |
| T-10 | Info | A deleted chat message stayed in the wallets' feed for up to two seconds. | The feed is made again at once. |
| T-11 | Info | A database of Talks 1.0 brought straight to 1.2 kept an old sentence in the welcome post. | The steps run in the right order. |

### The wallet and the website

W-1 and W-3 were found by two reviewers at once: they are N-1 and N-4 above.

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| W-2 | Low | The wallet read an answer from Talks whole, whatever its size. | At most 512 KB is read. |
| W-4 | Low | The address a test may set for Talks was checked as text, so `http://127.0.0.1:1@other.host/talks` passed. Only someone who controls the wallet's environment could set it. | It is parsed, and only this computer is accepted. |
| W-5 | Info | The file that keeps the chat link was written with default permissions (inside a folder for the user alone). | It is for its user alone. |
| W-6 | Info | Names and messages from Talks could carry invisible and direction-changing characters. | They are removed. |
| W-7 | Info | One button of an older part of the page put an offer id into its action with the wrong kind of escaping (the id was the wallet's own). | The right one is used. |
| W-8 | Info | Copy buttons used ids from the board as they came. | Only hexadecimal digits are copied. |
| W-9 | Info | With a proxy such as Tor, signing in to Talks opened the normal browser, outside the proxy. | The wallet then shows the address to open in a browser that uses the proxy. |

## Checked and found correct

* **Nothing here touches the chain.** The network map and offer codes are reads of what a node
  already holds; no block, transaction, reward or rule changes. Peers are named by a keyed hash
  whose 256-bit key is new at every start and never leaves the node: a peer's address cannot be
  found from its name.
* **What the map shows is public already**: blocks, the miners who sent their shares and the
  addresses blocks paid are on the chain and in the explorer. The website marks nobody; the
  wallet finds its own address on the computer and asks the node for the same map as everyone.
* **The wallet's chat token** can write in the chat and nothing else: it does not sign in, post
  in the forum, change a profile or reach the administrator, whose account cannot be linked.
  Only its SHA-256 is stored on Talks. In the wallet it stays in a file of its own, never in a
  wallet file, and never reaches the page.
* **Nothing a member writes runs in the wallet.** Messages, names and ranks from Talks, and every
  value of the network map and the board, are escaped before they reach the page, and the
  wallet's Talks requests go to genoryn.io only, with redirects off.
* **Signing in**: codes last five minutes and are used once, the wallet's secret is 256 bits and
  compared in constant time, confirming needs the member's session and the page's CSRF token,
  and after signing in a member can only be sent back to this page or the forum.
* **The merge of the chat rooms** runs in one transaction, keeps every message, notification
  and read mark, and changes nothing when run again (tested).
