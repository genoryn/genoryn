# Security review of Genoryn Krypton 1.0.65

**Date:** 1 December 2026 · **Code reviewed:** the 1.0.65 release branch · **Fixes released
in:** 1.0.65

*Internal, AI-assisted review of everything 1.0.65 adds or changes. Three independent reviewers
each covered one area in depth: the peer-to-peer layer with the router port mapping (one
connection out to each address, `--portmap`, what the public map shows); the new
`GET /v1/reach` endpoint and the wallet's use of it; and the wallet's own node (switching every
wallet to a full node, settings without the password, when the wallet reads from its node, the
watchdog, the "Your node" page). Every finding was checked against the code before it was
fixed, and every fix has a test or was tried on a test network. The reviews were read-only.
This is not a substitute for an audit by a specialised firm. It follows the
[1.0.63 audit](2026-12-01-system-audit-1.0.63.md).*

## Summary

No issue was found that lets anyone mint coins beyond the schedule, spend someone else's GNR,
break the privacy of transfers, forge a block, or reach a wallet's keys. No consensus rule
changed: blocks, transactions and the peer-to-peer messages are as before, and nodes of every
version stay on the one network.

Two findings were of high severity, both fixed before release:

* **A seed could be starved (P-1).** The two built-in seeds lead to one node. The first version
  of "one connection out to each address" turned the second name away while the first was
  being tried, so if the first failed, the second was never tried at all. A second target on
  an address now waits for the attempt in flight and is tried if that one failed.
* **A wallet behind Tor could relay its own transactions from its real address (W-1).** The own
  node has no proxy. Behind a proxy the wallet now never switches its node on by itself, asks
  for the password after a warning before it does, lets nobody in, asks the router for
  nothing, and keeps reading and sending through the proxy even while its node runs.

Six were of medium severity: an address skipped by the rule above was forgotten (P-2); the
reachability check believed a proxy header from any program on the node's own computer (R-1),
could be asked again and again by a wallet (R-2) and from any website (R-3); a lying node could
decide when a wallet reads from its own node (W-2); and every wallet now listens and asks its
router by default (W-3, a decision of the project, made clearer, see below).

## How to stay safe

* **Update to 1.0.65.** Wallets with automatic updates (the default) install it as soon as no swap
  is running. Otherwise: About, Check for updates.
* If you use Tor for the wallet, keep it in light mode. Your own node, if you turn it on, is
  seen by other nodes at this computer's address.
* On a metered line, or a laptop that is rarely on, switch off "Let other nodes connect to it"
  under Your node.

## Threat model

| Who | Can | Must not be able to |
|---|---|---|
| A peer, or many | Connect, send any message, gossip any address | Keep a node away from the seeds, fill its handshake slots, make it forget honest addresses |
| A device on the home network | Answer NAT-PMP and UPnP | Make the node open any port but its own TCP port, on any router but the one toward the internet |
| Anyone on the internet | Ask a public node `/v1/reach` | Make it dial any address or port but the asker's own P2P port, use it as a prober, use it up for others |
| A website the owner visits | Run script in the owner's browser | Learn whether the visitor runs a node, drive the node's or the wallet's API |
| A light-mode node, or a peer | Report any height | Keep a wallet off its own node forever, or make it read from nothing |
| The owner's choice of a proxy (Tor) | Hide the wallet's address from the servers it talks to | Be undone by the wallet's own node |

## Fixed

### The peer-to-peer layer and the router

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| P-1 | **High** | "One connection out to each address" refused a second target on an address while the first was tried. The literal seed always took the turn first, so when it failed (a closed or filtered port), the seed by name was never tried. | A second target waits for the attempt in flight, under a turn held until the peer is in the table and given back by a guard however the attempt ends; it is tried if the first failed and skipped if a connection now exists. Test: `one_connection_out_to_an_address_and_the_second_name_still_tried`. |
| P-2 | **Medium** | A target skipped for that reason was treated as unreachable and removed from the address book, so other nodes behind one address, or honest addresses next to forged ones, were forgotten. | Dialing tells connected, skipped and failed apart; only a failure forgets an address. Same test. |
| P-3 | Low | The turn was given back by a statement after an await, not by a guard: a future panic or cancelled dial would have kept an address undialable for good. | A guard gives it back (P-1). |
| P-4 | Low | With 8 connections per address, 8 addresses could hold every one of the 64 handshake slots. | At most 2 handshakes pending from one public address. |
| P-5 | Low | The router mapping started whether or not the node's listener had bound its port, so another program on that port could have been opened to the internet. | The mapping waits until the node's own listener holds the port, and is never asked for loopback or port 0. The API is bound before the peer-to-peer layer starts. |
| P-6 | Low | Without a router on the interface toward the internet, the node fell back to the default gateway, and UPnP accepted any private responder. Behind a VPN, the home router could have been opened, showing the address the VPN hides. | Only the router of the interface that carries traffic to the internet is asked, and only when it is private; without one, nothing is asked. |
| P-7 | Low | UPnP trusted the first device in the router's /24 that answered. | The answer must come from the router itself. |
| P-8 | Low | The lifetime the router granted was ignored, and a mapping stayed up to an hour after the node stopped or the option was turned off. | 20-minute leases, renewed at half the granted time (between 1 and 10 minutes), and taken back when the node stops. |
| P-9 | Low | The public map showed whether a node's router mapping worked, how, and how many addresses it knew. | The public map is as before 1.0.65. The wallet asks its own node in `GET /v1/node/self`, which answers only programs on the node's computer. |
| P-10 | Info | The rule compared raw addresses; an IPv4 address written as IPv6, or two addresses of one IPv6 /64, counted twice. | It compares the same key as the inbound limits. |
| P-11 | Info | Two dials racing could still open two connections to one address. | The turn is held until the peer is in the table. |
| P-12 | Info | With port 0, taking back a mapping to another port would have asked the router to drop every mapping of the computer. | Port 0 is never mapped. |
| P-13 | Info | The full-node page still said the wallet's node accepts no incoming connections. | Corrected, with what 1.0.65 does and how to switch it off. |

### The reachability check

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| R-1 | **Medium** | `X-Real-IP` was believed from any program on the node's computer. A page reaching a home node's API by DNS rebinding, or a local tunnel passing the header on, could have made the node dial any public address on the P2P port. | The endpoint is off unless the node runs with `--reach` (a public node behind a proxy that sets the header, as genoryn.io); a request with more than one `X-Real-IP` is refused. |
| R-2 | **Medium** | The wallet asked again every 10 seconds after any answer other than a check (an older node, IPv6, a busy moment). | Every outcome waits its time (15 minutes, 3 after a busy moment); the question goes over IPv4 and without any proxy; an answer for another port is ignored; old answers expire after an hour. |
| R-3 | Medium | Any website could trigger a check from its visitors' browsers and read whether they run a node, and use up the server's slots. | Only requests with the wallet's header `X-Krypton-Reach: 1` and without a foreign `Origin` or a cross-site fetch are answered; a browser cannot send that header to another site without permission, which the node does not give. |
| R-4 | Low | A busy moment still spent the asker's minute; a full table refused newcomers and scanned 20,000 entries per request; a few hundred addresses could hold all 16 slots. | The slot is taken first; two generations of addresses instead of one table (constant work); at most 8 checks a minute toward one /24; 3 seconds to connect. |
| R-5 | Low | The wallet read an answer of up to 64 MiB. | At most 4 KiB. |
| R-6 | Info | A wallet of one network asking a node of another got a wrong "not reachable". | Only a light-mode node of the wallet's network is asked, and the port is compared. |

### The wallet's own node

| ID | Severity | What was wrong | Fix |
|---|---|---|---|
| W-1 | **High** | Behind a proxy (Tor), the own node relayed the wallet's transactions from the real address, listened, and could ask the router; turning the node on there needed no password; a new install or a later toggle was not covered by the one-time switch's exception. | Behind a saved or active proxy: no switch by itself, the password after a warning to turn it on, `--no-listen` and no mapping, and the wallet reads and sends through the light-mode nodes over the proxy even while the node runs. Tried on a test network. |
| W-2 | **Medium** | The network's tip came from a light-mode node's word, or else from peers' handshake heights, which any peer can set: a peer claiming a huge height kept a wallet off its own node while genoryn.io was away, and then the wallet read from nothing. | Peers' heights are not used. Without an answer from a light-mode node of this network, the last tip known counts, else the own node's own height, so the wallet reads from its node rather than from nothing. Tests: `the_tip_comes_from_light_nodes_never_from_peers`, `the_wallet_reads_from_its_node_only_at_a_known_tip`. |
| W-3 | **Medium** | Every wallet now accepts incoming connections and asks its router by default, so its address becomes known to the network, and the upgrade notice did not say so. | Kept, by the project's decision: every wallet helps carry the network. The notice now says that other nodes connect and that the router is asked, shows on every wallet including new ones, and names the three switches; nothing is asked behind a proxy; only the router toward the internet, for 20 minutes at a time. |
| W-4 | Low | A crashed node stayed "in sync" until the next look, and a slow light-mode node could hold every look for a minute. | Stop and light mode clear it at once; looks use 5-second answers. |
| W-5 | Low | A node that kept ending was started every 10 seconds forever. | It waits longer each time it ends within 2 minutes of starting, up to 5 minutes. Test: `a_node_that_keeps_ending_is_started_less_often`. |
| W-6 | Low | A Stop or a Quit could be followed by the watchdog starting the node again. | The node is started only while wanted, checked under the node's lock; Quit clears it first. |
| W-7 | Low | Unknown free space counted as plenty; the settings file was not written atomically, so a full disk could have cost the owner's proxy setting. | Unknown space counts as none; the file is replaced whole. |
| W-8 | Info | The wallet asked a light-mode node every 10 seconds even in light mode with no node; the whole-network map fell back to genoryn.io for owners who had listed only their own node; `localhost` was not recognised as the own node; peers' self-chosen names reached the page as sent. | No questions while no node is wanted or running; no fallback; `127.0.0.1`, `localhost` and `[::1]` are the own node (test `localhost_is_the_own_node_too`); names are kept to letters, digits and `./-_` (test `peers_name_themselves_within_limits`). |

## Not changed in 1.0.65

* **Switching the node, letting nodes in and the router need no password.** The owner's choice:
  these protect the network and the owner can see and undo them on one page. Behind a proxy,
  turning the node on needs the password (W-1).
* **A light-mode node the owner chose can still say a higher tip than there is**, which keeps the
  wallet reading from that node (whose headers the wallet checks itself) instead of its own.
* **A program on the owner's own computer** that takes the node's API port while the node is
  restarting is believed. Software on the same computer is outside this review.
* One item of low severity in code older than 1.0.65 is planned for a later release and is not
  described until it is fixed.

## Checked and found correct

* **Nothing here touches the chain.** The peer-to-peer messages, blocks, transactions, rewards
  and the checkpoint are unchanged. A node of any earlier version connects to a 1.0.65 node and
  the other way round.
* **Router mapping** maps only the node's own P2P port over TCP, to the same port, never UDP or
  a range; NAT-PMP answers are read into a fixed 16-byte buffer from the router's address and
  port only, with version, operation and result checked; a router without a public outside
  address is left alone; UPnP answers are size-limited by the library and checked against the
  router's address; only fixed sentences are logged or shown.
* **The reachability check** dials only the asker's own public IPv4 address, only on the
  network's P2P port, with a node handshake that sends nothing but fresh keys and closes at
  once; nothing in the request chooses the address or the port; the answer is three fields.
* **The wallet's endpoints** are behind its per-start token and its Host check; the password is
  still required whenever the node list or the proxy changes, compared exactly as stored.
* **The page** puts nothing from a node or a peer into HTML unescaped.
