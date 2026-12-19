# When websites and discovery nodes go offline

Internal engineering review · 18 December 2026

Genoryn full nodes can exchange blocks and transactions directly while they have routes to one another. A website outage alone does not stop an existing peer connection. The network still needs reachable peers, connectivity between regions and miners to produce new blocks. No software can make an isolated installation learn an unknown address without some initial contact.

## What we found

The node packaged with a wallet can be older than the desktop interface. We tested source from the main branch at 04ea554 and an isolated recovery candidate. We did not replace an installed node or turn off any public service. This is a project review, with no independent certification.

The earlier implementation could discard a saved peer after one failed connection. An address book containing only a numeric seed could later replace a more useful file. With a small outbound limit, unreachable seeds could consume every available opportunity to dial. A short interruption on startup could therefore leave a node isolated even after a known peer returned.

## How the candidate recovers

- The node rotates connection attempts between configured seeds, recent peers and other addresses. The normal outbound limit still applies. Both inbound and outbound connections must introduce themselves within 30 seconds.
- Up to 16 eligible addresses from the legacy `peers.txt` file get extra attempts in memory for 30 minutes. The pause starts at 16 seconds, doubles after failures and is capped at ten minutes. The scheduler and available connection slots affect the actual retry time.
- A separate local file holds up to 64 recent public outbound endpoints for up to seven days from an accepted network introduction. There is one address per IP and at most four per IPv4 /16 or IPv6 /32. The node rechecks network identity, age and eligibility. Reading the file does not extend its lifetime.
- The recovery list excludes configured seed targets and local addresses. It is separate from the list sent to other peers. The same public endpoint can also be learned through normal address exchange. Keep the files private because addresses and times reveal connection patterns.
- A configured seed alone cannot replace the old peer book. The recovery file is checked for changes every minute and again on orderly shutdown. A sudden power loss can still lose recent contacts. With `--no-seeds` both disk books are disabled. Explicit `--peer` targets still work.

These changes affect how the node looks for peers. A successful introduction establishes only that the peer announced the expected network. It gives the peer no authority over chain selection. This change leaves the wire format, consensus, genesis, proof of work, transaction rules, chain history and wallet keys untouched.

## Isolated rehearsal

We ran separate temporary Devnet processes on loopback. No public seed, DNS lookup for a remote peer, public website, wallet, transaction or mining job was required. The primary endpoint stayed unavailable. A second endpoint began listening after the first connection attempts. The procedure used the same Devnet genesis throughout.

- Earlier source. An explicit peer reconnected. A cached address that failed at startup did not retry successfully in the 60-second observation window. Restarting after that peer came online worked.
- Recovery candidate. The cached client recovered without restarting, including with one outbound slot. A fresh start with a cached address also worked while the primary remained unavailable. The manual peer control reconnected.
- Negative controls. An empty address book with no reachable contact stayed isolated. A client with disk discovery disabled ignored the saved address. All test processes stopped. No public IP was contacted by the rehearsal.

The candidate passed 15 peer transport tests and 63 full-node tests. Two normally skipped checks cover router discovery and a million-swap stress run. Formatting and strict Clippy checks passed. The isolated rehearsal used a loopback fixture for the old peer book. Separate offline tests covered public address eligibility, age, exclusion, backoff and storage. The rehearsal did not prove internet-wide reachability, adversarial resilience, block production during a partition or settlement across a partition.

## Recovery for operators

1. Leave a connected full node running. Check the peer count, tip height and block hash against independent operators. An isolated local tip alone cannot establish network freshness.
2. Keep the data directory and peer files. If you need first contact, obtain at least two current public P2P addresses from independent operators using channels you already trust. A peer address is not a recovery phrase. Never send a wallet secret to an operator.
3. For a standalone daemon, supply each operator separately with `--peer` HOST:PORT using their actual P2P ports. Direct numeric addresses avoid DNS. Keep the local API bound to loopback. Avoid starting a second daemon on the same data directory.
4. Wait for the node to verify the chain before relying on an incoming payment. While isolated, avoid irreversible trades and wait for confirmation from independently connected sources. Nodes behind restrictive firewalls need at least one reachable route.

## What still depends on services

Android, Chrome and light wallet modes use compatible API endpoints. A mobile wallet needs a reachable trusted HTTPS source under Settings → Nodes. A browser extension can also use an explicitly allowed local node. Desktop full-node and proxy modes have different source requirements. Public order discovery, price feeds, community pages and update checks can go offline independently of the blockchain.

The recovery changes are a candidate for review. An existing signed installation does not gain them by visiting a website. The next node distribution needs compatibility and packaging checks before activation. A separate release-mode proof test ended early on Linux. An isolated reader change is undergoing its own checks. This review does not authorize a mainnet binary release.

## Reproduce the network checks

Use a Windows development machine with an offline Rust toolchain, Python 3.11 or later and psutil. Run from the repository root. The script creates temporary directories and refuses a Devnet with configured seed nodes.

```sh
cargo test --offline --locked -p krypton-p2p -p kryptond
python -B tools/peer-check/rehearse.py
```

[Rehearsal source](../../tools/peer-check/rehearse.py) · [Published review](https://genoryn.io/assets/peer-recovery-review.html)
