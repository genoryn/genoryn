# Genoryn Krypton • Wallet and network review

18 December 2026 · Internal engineering review · 1.0.83 release candidate

## What changed

This review covers the wallet changes relative to d11a49a8bfb47319d075ce0e46ac368bf6948da7, the seven web domains, the separate Talks service and the second public node. It records the state before publication of the combined release. See GitHub Releases for the signed version currently available. Installation does not require moving funds or entering recovery words on a website.

## Wallet funds and Quick Swap

Issue 74 concerned a mismatch between two checks. The Quick Swap budget excluded notes reserved by ended offers even when the individual sell operation could reuse them. Both paths now consider the same eligible notes. Unconfirmed, pending, spent, non-GNR and actively reserved notes remain ineligible. Existing reservations are deducted. Amounts and fees use checked arithmetic.

An isolated Devnet case split a released note across two sell lots. Change retained its hold for ordinary sends. Tests also exercised exact amounts, mixed balances, reserved balances and overflow. A quote is a preflight check. Every lot must still secure its own funds and fragmented inputs can require waiting for confirmation. No live funds were moved during this review.

The recipient field can retain a previously used address even after a payment succeeds. This creates a risk of sending a second payment to the wrong person. The updated form clears the submitted recipient on acceptance, including when confirmation is still pending. Review the recipient and amount for every transfer. Check pending history before retrying a payment.

## Market data and privacy

Desktop Exchange and Swap now show the reference price and distinguish it from the last trade. The display checks freshness and consistency. BTC remains visible when only the dollar rate expires. A proxy outage previously permitted direct background requests for the dollar rate to a third party. That fallback was removed from the desktop and browser market refresh paths. This change leaves explicit Bitcoin services and trading inputs separate.

Android and the browser extension display prices without enabling trading in their payment screens. A public quote request can still expose connection timing and the network address to the service. A market reference is an estimate. It cannot guarantee an execution price.

## Authentication and messaging

Android can offer biometric unlock on opening a locked wallet. Authorizing a transfer remains a separate operation. Direct and Play builds have separate update paths. The Play build omits the package installation permission. Both variants passed unit tests and lint without errors. The lint output includes maintenance suggestions. A physical fingerprint reader and device-specific biometric enrollment changes remain outside this review.

Talks uses one account database with separate host-only sessions. Direct messages require an invitation and acceptance. Private requests are scoped to the signed-in account. Write requests require a same-origin check and a session-bound CSRF token. An authenticated event stream signals changes without broadcasting message bodies. Contact blocking, invitation limits, pausing new requests and text-only messages limit abuse. A server-side check prevents the inviting party from accepting its own invitation after a block and unblock.

Messages are stored on the server without end-to-end encryption. Server operators with database access can read them. Content filters cannot recognize every scam. Do not send funds, recovery phrases, passwords or files. Confirm any financial instructions through an independent channel.

## Network and consensus

The independent mainnet node used the pinned 1.0.71 node binary. Its public peer endpoint is seed.genoryn.net on TCP 30333. Its local API listens on loopback. The public site exposes read-only node information. Two external clients reached the peer port. At observation height 63,831 both nodes reported the same genesis and the same tip hash.

`1cdb53bf2050ebede10ef29002557550f5bcea8f575b1abf645746a0d1345e15`

This is a comparison point. No activation occurred at that height. The wallet adds an extra discovery peer for direct Mainnet connections. Existing seeds and local validation remain in place. The change leaves proof of work, transaction encoding, issuance, mining rewards, consensus validation and protocol activation heights unchanged. Matching tips provide a point-in-time check, not a guarantee about future availability.

## Web services and deployment

The public sites use strict origin certificate checks. The deployment used a verified backup of the Talks database and a separate copy of the previous website for rollback. Only the Talks process was restarted on the primary host. Desktop and mobile browser checks covered the main site, the new domains, the download selector and public feeds. The initial checks caught missing chat history and news routing and a missing network manifest. The routes were corrected. Anonymous inbox and notification-stream requests returned 401 and 403 with private, no-store responses.

## Deployment checks and incident prevention

Both servers deny unsolicited inbound traffic by default. Both nodes run as unprivileged service accounts with strict filesystem protection and local-only RPC listeners. A peer connection is a network discovery route. Operating the second seed does not create a wallet or require recovery words.

We applied eight package upgrades on the primary server and 39 on the secondary. Neither node nor the miner restarted. The secondary host retains an existing provider hold on cloud-init. Its security updates require separate coordination with the hosting provider. We disabled password-based root login on that server and verified a fresh key-based connection. Caddy and nginx passed configuration validation.

The desktop now checks that the active wallet, unlock session, recipient, amount and fee still match the payment under review. A change before submission cancels the old attempt. A late result cannot clear an edited draft or show a receipt in a different wallet.

The Talks service passed 52 tests on the deployment host. Its database backup passed SQLite quick_check before the update. Public chat no longer requests market history on a timer. Exchange activity loads separately and shows completed swaps with on-chain evidence. Browser tests checked that a duplicate delivery did not add a second message and that loading earlier messages preserved the draft and scroll position. News thumbnails allow only approved sources. Loading a third-party thumbnail can disclose the visitor’s IP address to the image host.

The web review included 30 navigation layout checks for visitors and signed-in test accounts. The Apps selector switched across all six platform views in Chromium and WebKit. All six current Community story covers loaded in the test browsers. No production account was needed for the browser tests.

## Evidence and open items

The review included 69 wallet-core tests, 35 desktop board tests, 18 web board tests, 86 Android unit tests across two build variants, 52 Talks tests and 28 packaging tests. Local browser tests covered consent, third-account isolation, forged request rejection, bidirectional messages, blocking, draft preservation and mobile layout. These results cover separate suites and should not be added to workspace totals. The Windows, Linux and macOS download manifests for the previous release were checked against their respective public keys.

An additional local Android native test used a temporary Devnet and the pinned 1.0.71 binaries. It covered a confirmed payment, restart, recovery, encrypted backup import and Max. The test rejected a stale wallet selection and an incorrect password. This exercises the native engine. It does not test a physical Android screen or biometric reader.

Separate local tests exercised the wallet engine against a Devnet node, an exchange between Genoryn Devnet and Bitcoin regtest, and hybrid signing with a disposable test fixture. All three completed successfully. Desktop and extension checks covered cancelled, rejected, accepted and pending payments, edits and delayed responses. The two Android variants passed 86 unit test cases in total after the form change. Their device test sources compiled.

The Windows workspace run recorded 665 passing tests and 13 ignored tests across 53 suites. An additional check of the Linux packaging process verified all 17 regular files inside a candidate Debian package, including the pinned node, miner and CLI. The final package must be rechecked after any build change.

The unfiltered Rust dependency check did not pass. It scanned 643 locked packages against advisory database revision d1dd20eee77ca1ca60ed63d7bc9c0d1db691e284. RUSTSEC-2026-0620 flags curve25519-dalek 4.1.3. The examined stable compiler configuration and X25519 use are outside the reported AVX-512 case. The existing CI exception remains narrowly scoped. Reassess before changing compiler, backend or dependency usage. The lockfile retains warnings for proc-macro-error, ttf-parser and glib. See https://rustsec.org/advisories/RUSTSEC-2026-0620.html and the preceding dependency review.

The new package builds apply local source-path remapping. Older signed engine binaries may retain diagnostic build paths. Those binaries remain pinned and require separate review to replace. The 1.0.82 macOS preview remains a separate signed build. Review all platform-specific signatures before distributing packages.

This is an internal review of the changes, with selected regression and deployment checks. It does not certify every historical release, cryptographic proof, external service or possible attack. It excludes third-party penetration testing, live-value transfers and independent cryptographic certification.
