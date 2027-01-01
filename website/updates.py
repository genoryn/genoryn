"""Everything that changed in Genoryn Krypton, newest first: the source of genoryn.io/updates,
its Atom feed and the repository's CHANGELOG.md.

To record an update, add an entry at the top of UPDATES and run `python website/build.py`:

* a release: {"v": "1.0.41", "date": "2026-11-20", "title": ..., "tags": [...], "items": [...]}
* a change to the site or the repository only: the same without "v".

Write what changed for the person using it, in plain words, one fact per item. Dates are UTC.
An item may name its kind, ("Fixed", "text"), from CATEGORIES; CHANGELOG.md then groups the
items of that update under those headings. Entries written before categories stay as they were.
"""
import datetime
import html as _html

SITE = "https://genoryn.io"
RELEASES = "https://github.com/genoryn/genoryn/releases/tag/v"

UPDATES = [
    {"v": "1.0.87", "date": "2027-01-02", "title": "Faster payment alerts on desktop",
     "tags": ["Wallet"],
     "items": [
         ("Performance", "An unlocked desktop wallet can show incoming GNR sooner when connected directly to a local node. Remote and proxy connections keep their usual refresh schedule."),
         ("Changed", "Incoming payments stay pending until the wallet verifies their block. Confirmation times and network rules are unchanged."),
         ("Security", "The wallet checks that the same wallet is still unlocked before sending and uses the fee per transaction shown in the review."),
         ("Fixed", "The wallet distinguishes payments of the same amount and avoids repeating the alert when a pending payment confirms."),
     ]},
    {"v": "1.0.86", "date": "2026-12-18", "title": "Exchange in one window",
     "tags": ["Wallet", "Android"],
     "items": [
         ("Changed", "Exchange shows both balances and one order book. Use Settings to mute exchange sounds."),
         ("Added", "Quick Swap shows offers. Open wallet lets you continue on Windows."),
         ("Changed", "On Android, find offer review and balance preview in Settings."),
     ]},
    {"v": "1.0.85", "date": "2026-12-18", "title": "Desktop wallet unlock fix",
     "tags": ["Wallet"],
     "items": [
         ("Fixed", "The desktop wallet now shows the unlock screen when version 1.0.84 would leave a blank window below the toolbar."),
         ("Documentation", "Close the wallet and install 1.0.85 over the existing version. Keep your wallet data. This update does not require your recovery phrase."),
     ]},
    {"v": "1.0.84", "superseded": True, "date": "2026-12-18", "title": "Exchange and balance preview",
     "tags": ["Wallet", "Exchange", "Android", "Extension", "Website"],
     "items": [
         ("Added", "The Exchange terminal shows a GNR/BTC chart, recent orders and completed swaps."),
         ("Added", "Open an offer from the website and review the amounts and fees in the desktop wallet before confirming."),
         ("Security", "Balance preview is optional on desktop, Android and Chrome. Check all ten characters of the code in your own browser before sharing."),
         ("Changed", "On Windows, mining can resume after a restart when you unlock the same payout wallet. You can turn this off in Mining."),
     ]},
    {"v": "1.0.83", "date": "2026-12-18", "title": "Quick Swap and wallet guides",
     "tags": ["Wallet", "Exchange", "Android", "Extension", "Website"],
     "items": [
         ("Fixed", "Quick Swap counts eligible GNR from ended sell offers. Active reservations and ordinary transfers keep their existing rules."),
         ("Fixed", "After a payment is accepted, the wallet clears the recipient address. Saved contacts and payment history stay available."),
         ("Added", "Exchange and Swap show the GNR market price. Android and Chrome show the price without enabling trading."),
         ("Changed", "Android can prompt for biometrics on opening. Desktop puts mining controls first and adds wallet guides."),
     ]},
    {"v": "1.0.82", "date": "2026-12-17", "title": "Cryptographic agility and extension privacy",
     "tags": ["Wallet", "Extension", "Website"],
     "items": [
         ("Added", "An offline tool lists 19 uses of cryptography. Mainnet rules, mining and access to existing wallets stay the same."),
         ("Security", "Extension diagnostics omit request paths, server addresses, storage keys and error messages."),
         ("Documentation", "On Windows and Linux, use the verified updater. Install the Android APK over the existing app. Keep the same browser profile and extension ID."),
         ("Performance", "In eight local Devnet comparisons, median times rose about 5% for proof generation and 6% for compact verification. Background load varied."),
     ]},
    {"v": "1.0.81", "date": "2026-12-16", "title": "Market depth and capitalization",
     "tags": ["Wallet", "Exchange", "Website"],
     "items": [
         ("Changed", "The highest bid and the lowest ask come first. Totals cover all online offers before fees."),
         ("Added", "Compare the value of issued GNR, the BTC offered by buyers and the prices sellers ask."),
     ]},
    {"v": "1.0.80", "date": "2026-12-16", "title": "Desktop order book layout",
     "tags": ["Wallet", "Exchange"],
     "items": [
         ("Fixed", "The desktop order book keeps each price and total on one line so the digits stay together. Trading rules are unchanged."),
     ]},
    {"v": "1.0.79", "date": "2026-12-16", "title": "Exchange prices and wallet updates",
     "tags": ["Wallet", "Exchange", "Website"],
     "items": [
         ("Changed", "The order book shows the latest 30 online offers on each side, lowest price first. You can show offline offers at the bottom."),
         ("Changed", "Prices appear in USD first when a rate is available. The BTC amounts stay visible. Last swap shows the latest completed swap."),
         ("Added", "A red label marks offers at least twice the current market price."),
         ("Fixed", "The desktop wallet checks your node against the bundled node version. A wallet-only update no longer triggers a false warning."),
         ("Security", "The wallet prevents overlapping node updates and checks file hashes to avoid repeating the same verified update."),
     ]},
    {"v": "1.0.78", "date": "2026-12-15", "title": "Android payments and QR scanning",
     "tags": ["Wallet", "Website"],
     "items": [
         ("Fixed", "Scan a QR code in the Android wallet without switching apps. The wallet still locks in the background."),
         ("Added", "Choose a network fee and use Max to fill in the spendable amount. Check the memo before sending GNR to an exchange."),
         ("Changed", "Tap the status light to check the node connection. The balance stays in place during sync."),
     ]},
    {"v": "1.0.77", "date": "2026-12-15", "title": "Payment proofs and order book totals",
     "tags": ["Wallet", "Exchange", "Website"],
     "items": [
         ("Added", "Open an eligible sent payment in History to get its proof on desktop, Android or the extension."),
         ("Added", "Review a whole side of the order book on desktop. Check BTC totals and estimated fees. Swaps start separately and some may not start."),
         ("Added", "Choose Today or Yesterday in trade history on the website and desktop."),
         ("Changed", "Community opens Talks in your browser. Release notes stay in the wallet under Updates. Right-click a message on the site to react."),
         ("Fixed", "The desktop balance fits before the first frame appears."),
     ]},
    {"v": "1.0.76", "date": "2026-12-15", "title": "Talks, payment alerts and trade history",
     "tags": ["Wallet", "Exchange", "Website"],
     "items": [
         ("Added", "The site and desktop wallet show completed swaps with proof in Talks. React to a message with a thumbs up or down."),
         ("Added", "Filter trades by date on the site and desktop. The wallet exports the selected dates."),
         ("Changed", "Android shows saved balances while checking the network. Enable payment alerts in Settings. Payment sounds have been updated across wallets."),
         ("Changed", "Use the desktop wallet to trade. The extension keeps recovery tools for previous swaps and vaults."),
     ]},
    {"v": "1.0.75", "date": "2026-12-14", "title": "Android launcher icon, precise fees and Hive OS installation links",
     "tags": ["Wallet", "Mining", "Website"],
     "items": [
         ("Fixed", "The Android launcher icon leaves more space around the G in standard and themed icons."),
         ("Changed", "Android shows network fees to eight decimal places. Payment reviews and transaction details also show whole krypton. Sent totals already include the fee."),
         ("Added", "Android has optional sounds for opening and leaving the app, locking, unlocking and sending a payment. Preview or mute them in Settings. Existing mute choices are kept."),
         ("Fixed", "The mining guides now link directly to the signed Hive OS package 1.0.71. Working Flight Sheets need no change for this wallet update."),
         ("Changed", "This release preserves the 1.0.71 node, miner and command-line wallet binaries. Consensus and transaction rules are unchanged."),
     ]},
    {"v": "1.0.73", "date": "2026-12-14", "title": "Biometric payment confirmation and clearer light wallet sync on Android",
     "tags": ["Wallet", "Security", "Exchange"],
     "items": [
         ("Added", "On Android, set up biometrics for each wallet to unlock it and confirm a payment after reviewing the details. You can still use your wallet password."),
         ("Changed", "Android shows light wallet verification progress and resumes from saved progress. Restoring a wallet may require checking older payments. The phone does not store a full node database."),
         ("Changed", "Android has a smaller logo, a new unlock screen, a theme switch at the top right and an optional startup sound."),
         ("Fixed", "On desktop, GNR stays beside the amount. The full warning about unfinished swaps now appears in the swap section."),
         ("Changed", "This release reuses the node and miner binaries from 1.0.71. It changes no chain rules, node behavior or mining behavior."),
     ]},
    {"v": "1.0.72", "date": "2026-12-14", "title": "A native Android wallet and a clearer design across Genoryn",
     "tags": ["Wallet", "Extension", "Website", "Talks", "Security"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Added", "A native Android wallet for storing GNR, sending and receiving payments, scanning payment QR codes and viewing transaction history. It uses the same 24-word recovery phrase and supports the same ten languages as the desktop wallet."),
         ("Added", "Android: encrypted backup export and import, recovery phrase verification, optional biometric unlock, automatic locking and dark and light themes. Password unlock remains available."),
         ("Added", "Android checks for updates automatically when enabled. Before installation it verifies the project release signatures, the APK checksum and the Android signing certificate. Installation still needs approval in the Android installer."),
         ("Changed", "The website, desktop wallet and browser extension have clearer navigation, spacing, cards and loading screens, with their existing colors and functions preserved. The layouts adapt to narrow screens and respect reduced-motion preferences."),
         ("Added", "Talks has an emoji picker in the desktop wallet and on the website. It inserts emoji at the cursor, preserves the draft and supports the keyboard without sending a message."),
         ("Changed", "This release reuses the node and miner binaries from 1.0.71. It changes no chain rules, node behavior or mining behavior."),
     ]},
    {"v": "1.0.71", "date": "2026-12-13", "title": "The desktop wallet no longer freezes a few minutes after it starts",
     "tags": ["Wallet", "Exchange"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Fixed", "The desktop wallet of 1.0.69 and 1.0.70 could freeze a few minutes after it started: the order book went empty, the Bitcoin server seemed not to answer, syncing stopped and Quit did nothing. The wallet's connection gate now runs on its own, so the wallet's other work can no longer hold it up. Thanks to minertes for the exact report and the tested fix."),
         ("Changed", "In the order book, sell offers are listed from the highest price to the lowest, so the best sell and buy offers meet at the market price. Thanks to minertes for the suggestion."),
     ]},
    {"v": "1.0.70", "date": "2026-12-12", "title": "Quick Swap shows every offer, Tor no longer stalls the wallet, and the browser extension syncs on mainnet",
     "tags": ["Wallet", "Extension", "Exchange", "Privacy"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Changed", "Quick Swap lists every offer on the board for the amount you type, best price first: the price per GNR in BTC and dollars, how much it fills, the total and how far it is from the market price. You pick one and confirm once. If the offer changed after you saw it, nothing is paid and the new terms are shown."),
         ("Fixed", "With Tor on, the wallet could stop syncing and show only \"GET /v1/header/0\". It now waits until Tor is ready, takes a new Tor circuit after a failure, waits longer for answers through Tor and tries again, and says what is happening. Nothing is ever sent around Tor."),
         ("Fixed", "When a buy offer ran its time while nothing else was happening in the exchange, its bitcoin could stay at the offer's deposit address. Once the wallet has updated, it sends that bitcoin back to the wallet's own Bitcoin balance by itself, even for offers that ended weeks ago."),
         ("Fixed", "The browser extension could not sync a wallet on mainnet, so balances did not show: a check refused the long request that verifies the chain. Please use the extension of 1.0.70 instead of the one in 1.0.69."),
         ("Changed", "The browser extension opens every time: it shows a loading screen at once and recovers by itself when the browser has stopped it in the background. Its design is refined, and the full tab uses the whole width."),
         ("Added", "Short sounds when the wallet opens and closes, each of which can be turned off. The site, the wallet and the extension now show their text in the Inter typeface as intended, and the proof of a swap is easier to read."),
     ]},
    {"v": "1.0.69", "date": "2026-12-12", "title": "A browser extension wallet, one-click Tor, sounds, CUDA for GTX 10 cards and an SDK for exchanges",
     "tags": ["Wallet", "Extension", "Privacy", "Mining", "Exchange", "Website"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Added", "The Genoryn Krypton browser extension for Chrome, Brave and Edge: several wallets, private send and receive, history, contacts, payment proofs, vaults and the exchange with Quick Swap, in a popup or a full tab. It checks the chain as the light wallet does and locks itself after the time you choose. It does not mine, run a node or include Talks; for every feature, install the desktop wallet. It is installed from the release's zip file; a Chrome Web Store listing comes later."),
         ("Added", "Privacy Center: Tor with one click and no proxy to type in. Fully private turns the wallet's own node off so every connection goes through Tor; Private with my node keeps the node running while the wallet's connections use Tor. On Windows the wallet starts the official Tor that comes with its installer."),
         ("Fixed", "Closing the wallet right after a payment no longer leaves its change shown as on its way until the payment expires: the wallet keeps the signed transaction, sends it again if the network does not have it, and frees its coins once it has expired."),
         ("Added", "Sounds for a payment received or sent, a swap done, a block found, a vault unlocked and errors, each of which can be turned off. Talks can be turned off entirely, with its own switches for the chat sound and notifications, and unread messages are counted on the menu."),
         ("Added", "A News page in the wallet, charts and a timeline on the Vaults page, a compact Bitcoin balance card and an Exchanges section in the Developer Center."),
         ("Added", "Mining: a second CUDA kernel for NVIDIA cards of compute capability 6.0 to 7.4, so GTX 10 series cards can mine with CUDA. It is new and not yet tested on a real GTX 10 card; reports are welcome. The CUDA kernel also reads memory with 8 threads per hash now: an RTX 5090 measured 125 MH/s against 58 MH/s with the previous kernel in the same test."),
         ("Added", "The Exchange SDK (exchange-sdk in the repository) for exchanges and services: deposits through their own node, withdrawals and payment-proof checks, with privacy unchanged and nothing added to the chain. It still needs an independent review before production use."),
         ("Added", "genoryn.io: an Exchanges page, a lookup for transactions and payment proofs on the home page, the extension on the Download page, a readable updates feed and new guides in every language. The network map now says the miner count is an estimate from the hashrate."),
     ]},
    {"v": "1.0.68", "date": "2026-12-11", "title": "Refunds with proofs, contacts, a Privacy Center and an exchange price that follows the real offers",
     "tags": ["Wallet", "Swap", "Security", "Talks", "Website"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Added", "Refunds: every bitcoin on its way back to you from an offer or a swap that did not complete, where it is now (in the wallet's Bitcoin balance, sent, or waiting for its time lock), the transaction, the address and the block. Each one has a proof anyone can check against the Bitcoin chain, and the wallet checks proofs others paste."),
         ("Fixed", "Look and send back now looks at the wallet's Bitcoin balance address and at swap contracts too, and says where the bitcoin is: an ended buy offer and a swap refund go back to that balance. Bitcoin paid into a contract after its refund is now sent back as well."),
         ("Changed", "The market price (gnr-price-3.1) is read from the offers nearest the market and the newest swaps, so a few far-off offers can no longer pull it up. Offers count from 20,000 sat. It still moves by at most a few percent an hour, and every wallet can check it with verifymarketprice."),
         ("Added", "Contacts: save the people you pay by name and pick them when you send. They are kept in the wallet's encrypted file and never leave this computer."),
         ("Added", "Privacy Center: whether your IP address can be seen, the proxy and Tor, how every connection is protected, what each server sees, and the privacy settings in one place. Developer Center: the node's API, JSON-RPC, live events, the SDK and a read-only console for calls to your own node."),
         ("Changed", "The menu is grouped: Wallet, Exchange, Security, Network, Mining, Community and Tools. Market is now called Exchange, Vaults has its own page, and swap prices are shown in US dollars first."),
         ("Changed", "Talks: one live chat with no room name, messages of up to 4,000 characters, and swap and refund proofs shared as cards that every reader can check. The forum has a members panel and topic cards."),
         ("Fixed", "Restore: the button no longer stays greyed out after the password question is cancelled."),
         ("Added", "genoryn.io: the Exchange page (the old Market address still leads there), a guide for exchanges, wallets and services (Integrate GNR), a page on telling real GNR from tokens that use its name on other chains, prices in dollars and a new 3D network map."),
     ]},
    {"v": "1.0.67", "date": "2026-12-09", "title": "Vaults, a market price that follows the funded offers, and every graphics card at once",
     "tags": ["Wallet", "Swap", "Mining", "Security", "Website"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Added", "Vaults, under Security, built on the hash and time locks the chain already has. A time vault cannot be moved by anyone before its date. A vault word (six or more different words of the recovery-phrase word list; the wallet suggests six) sends what the vault pays to a wallet that only the 24 words and the word together can spend, so a thief with the 24 words alone cannot take it. A scheduled transfer pays an address at a date and can be cancelled before. An inheritance goes to an heir unless you renew it in time. A wallet restored from the 24 words finds its vaults again. Losing the vault word of a time vault loses its coins: the wallet says so before every one."),
         ("Changed", "The market price (gnr-price-3) stays within the funded offers: an offer counts once it has stood for an hour with its coins proven, and only by what its coins weigh. When no swap has counted for two days, the price heads for the middle of those offers, by at most 3 % an hour and never beyond twice or half the price of the swaps. Completed swaps stay its anchor, and every wallet can check it with verifymarketprice."),
         ("Changed", "Mining: every graphics card of one miner now works at the same time (before, they took turns). The wallet shows each card's hashrate, temperature and power, pauses a card that reaches a temperature limit (85 °C unless you choose another or none), works out what the electricity costs against what the mining earns, and has a full-screen mining mode that shows no balance and no address. After an update, mining resumes when you unlock the wallet it pays."),
         ("Changed", "Market: the order book and the Buy and Sell ticket on one screen, the price small above them; a Quick Swap that uses more than one offer shows its average price. GNR is the large figure wherever the Bitcoin balance stands beside it."),
         ("Changed", "Wallet home: the GNR balance first with Send, Receive and Swap under it; a payment on its way shows calm steps, a bar and the confirmations counting up instead of yellow text."),
         ("Added", "Security: choose when unlocked wallets lock themselves: after 1 hour, 24 hours (the default), 1 week, or never, with a clear warning; 1 week and never ask for the wallet's password and are kept in that wallet's encrypted file. The 24 words of one wallet, shown after its own password, and a backup file of one wallet, encrypted with a password you choose, to bring it back on this computer or another."),
         ("Added", "History: a payment's details, with the recipient's full address to copy (for payments made from this version on). Trade history: the proof of a swap shows both chains clearly and can be copied as text."),
         ("Added", "Your node: one switch between full node and light, and a health check that says what is wrong and what to do. Talks shows each writer's picture, in the wallet and on genoryn.io."),
         ("Changed", "Security: this release was reviewed four times by independent reviewers before it was published, with attacks written as tests; everything they found is fixed. The report is on genoryn.io/audits."),
         ("Changed", "genoryn.io: the network map has a network health panel (versions, agreement on the latest block, block time, mining power), and the trades page shows the proof of each swap on both chains."),
     ]},
    {"v": "1.0.66", "date": "2026-12-03", "title": "A swap no longer stops to say that the Bitcoin server missed an answer",
     "tags": ["Swap", "Wallet", "Node", "Website"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Fixed", "A swap showed \"the Bitcoin server did not answer\" as soon as mempool.space missed one answer, although nothing was wrong with the swap. Now blockstream.info stands in when mempool.space does not answer (and the other way round), each request is tried twice round, and a swap says that the server is away only after two minutes without an answer. Nothing was ever lost by it: a swap carries on by itself."),
         ("Changed", "A payment the Bitcoin network already has counts as sent, so a send whose answer was lost is not reported as refused."),
         ("Changed", "A Bitcoin server of your own, set under Swap, Bitcoin connection, stays the only one asked: the wallet's swap addresses are shown to no server but yours. The two public servers, mempool.space and blockstream.info, stand in for each other whichever of them is set."),
         ("Changed", "Updates arrive at once. The wallet looks for a release every ten minutes instead of every hour and installs it the moment no swap runs and no offer is open. While one does, the wallet cannot restart (it would start locked), so the node and the miner are updated on their own at once, by the same signed installer, and the wallet itself follows when it is free. Automatic updates stay a switch under About."),
         ("Added", "How many nodes there are: a node counts the addresses whose nodes introduced themselves to it in the last 24 hours (nodes_24h in /v1/netmap). No node can count the whole network; this is the part of it that met that node. genoryn.io shows an estimate of the computers and servers in the network instead, worked out from its hashrate."),
         ("Fixed", "The wallet's About page showed a fee of 0.002 GNR per transfer. A transfer costs from 0.0000128 GNR, and About now shows the fee the wallet uses. It also names the contracts the chain has: hash and time locks, as in Bitcoin."),
         ("Changed", "genoryn.io: Talks opens the live chat at once, with the forum one click away in the menu, and the home page opens with the live network map."),
     ]},
    {"v": "1.0.65", "date": "2026-12-01", "title": "Every wallet is a node, and every node joins the one network",
     "tags": ["Node", "Wallet", "Network"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Fixed", "A new node in a home or an office where other nodes already ran could not connect to genoryn.io and stayed at block 0. A node took two of the public node's places for one address, because both built-in seed names lead to it, and the public node took four connections from one address at most. Now a node opens one connection to each public address, and a node takes eight from one address."),
         ("Fixed", "A wallet in full-node mode whose own node had not caught up said the node's chain ends before the release's checkpoint. Until your node is at the tip, the wallet reads from genoryn.io, then from your node by itself; the miner too uses your node only once it is at the tip."),
         ("Changed", "Every wallet runs its own full node and helps the network. At the first start of this version the wallet switches its node on once and says so; one switch under Your node goes back to light mode. It stays in light mode with less than 5 GB of free disk (the chain is about 1 GB today), and behind a proxy such as Tor, where a node would show this computer's address."),
         ("Added", "Your node, a section of its own: watch your node on a map of its own with the nodes it is connected to, or the whole network around genoryn.io; see whether it is starting, looking for nodes, syncing (with its progress) or in sync, and which node the wallet reads from. The header and the Wallet page show it too. The nodes this wallet reads from and the proxy moved there from Settings."),
         ("Added", "Your node asks your home router to open its port (NAT-PMP or UPnP), so nodes on the internet can connect to it too: only the node's own port, for 20 minutes at a time and renewed while it runs, only on the router on the way to the internet, never behind a proxy. One switch turns it off."),
         ("Added", "Your node finds out whether the internet can reach it: when the wallet asks, genoryn.io tries to connect back to the wallet's own address on the node port (GET /v1/reach, on nodes run with --reach), at most once a minute for each address."),
         ("Changed", "Other nodes may connect to the wallet's node unless you switch it off, so new nodes can sync from yours and the network grows through its nodes. A node that stops while the wallet runs is started again."),
     ]},
    {"v": "1.0.64", "date": "2026-12-01", "title": "The network map glows in black and white, and Talks is one big chat",
     "tags": ["Wallet", "Website", "Talks"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Changed", "The network map in the black and white of genoryn.io: every point glows softly and signals run along its lines, like between neurons, and a new block sends a burst out of the middle. In the wallet, only you are green."),
         ("Added", "Point at anything on the map and a card beside the pointer says what it is: a block, a miner, a node, an address it paid. In the wallet the console beside the map shows it too."),
         ("Changed", "On genoryn.io the network map has a section of its own on the home page, large."),
         ("Changed", "Genoryn Talks: the live chat is one big chat. Beside it, the people who take part, with when each was last active, and who is here now. The forum's boards carry genoryn.io's own icons."),
         ("Fixed", "In the wallet's Talks, the Creator badge was white on white."),
     ]},
    {"v": "1.0.63", "date": "2026-12-01", "title": "The network live in 3D, offer codes, and Genoryn Talks in the wallet",
     "tags": ["Wallet", "Website", "Market", "Talks", "Node"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Added", "The network map: the latest block, the miners of the last hour, the addresses the block paid and the nodes, live in 3D and about a minute late. On genoryn.io/network-map, small on the home page, and in the wallet: next to the Bitcoin balance, as a section of its own with a console of what happens, and on the Mining page with the most active miners. In the wallet, your own wallet and node are bright green; the website shows nobody's."),
         ("Added", "Nodes answer GET /v1/netmap: one snapshot a minute, the same for every visitor, with nodes named without their address."),
         ("Added", "Offer codes: every offer has a code like GNR-7F3A-92D0-11BC and a link to share. Paste a code into the Market, on the website or in the wallet, to find the offer. Nodes answer GET /v1/swap/offer/{code}."),
         ("Added", "The market shows what you can sell for right now (the best buy offer), what you can buy for right now (the best sell offer), and the last swap with its amounts, in dollars and in bitcoin."),
         ("Added", "Genoryn Talks in the wallet: the live #General chat, to read without an account. To write, link the wallet with a code you confirm on genoryn.io. The link can only write in the chat; it has nothing to do with the wallet or its coins."),
         ("Changed", "Publishing an offer takes four clear steps, and the price and Quick Swap are chosen separately: ticking Quick Swap no longer switches on Follow the market."),
         ("Changed", "Genoryn Talks: one chat room, #General, with every message of the old rooms in it. Links of any kind are never posted, also written apart, so nobody is led away to a scam. Flooding mutes the writer for a while. The forum's front page uses the whole screen."),
     ]},
    {"v": "1.0.62", "date": "2026-11-30", "title": "A swap finishes even when a wallet is closed",
     "tags": ["Swap", "Wallet", "Node"],
     "items": [
         "No change to the rules of the chain: nodes and miners on older versions keep working with this one. Coins, wallets and offers carry over.",
         ("Fixed", "A buyer whose wallet was closed when the seller took the bitcoin, and stayed closed until the GNR lock ended, could lose the GNR: only the buyer's own wallet could claim it, and after the lock ended the seller's wallet refunded it. Now each wallet hands the other one what finishes its step, and the swap finishes even while one of them, or both, are closed."),
         ("Added", "Once the seller's wallet has taken the bitcoin, it sends the buyer's GNR to the buyer itself. The buyer's wallet finds it by itself when it opens again."),
         ("Added", "If the seller's wallet did not take the bitcoin in time, it sends the buyer's own signed refund, so the buyer's bitcoin comes back while the buyer's wallet is closed."),
         ("Added", "When a GNR lock has ended unclaimed and the secret never appeared, the buyer's wallet sends the seller's GNR back, so the seller has it while the seller's wallet is closed."),
         ("Added", "Nodes that watch swaps: a node with a Bitcoin server finishes these steps for wallets that are away. Wallets hand their swaps to genoryn.io and to every node they use, so a swap never depends on one server. Every step can only pay the address the swap fixed, and no key leaves a wallet."),
         ("Added", "If the GNR of a swap comes back to a seller that already took the bitcoin, the seller's wallet sends it to the buyer, who paid for it."),
         ("Changed", "Swaps run only between wallets of 1.0.62 or later, since an older wallet cannot finish a swap for the other side. A request or accept from an older wallet is refused before anything is locked or paid."),
         ("Changed", "A locked wallet with a swap that is not finished says so, on the unlock screen and inside the app, and automatic updates wait until every swap of every wallet is finished."),
     ]},
    {"v": "1.0.61", "date": "2026-11-28", "title": "A network split for hours heals by itself",
     "tags": ["Node", "Network"],
     "items": [
         "No change to the rules of the chain: which chain counts is decided exactly as before, by the most work. Nodes, wallets and miners on older versions keep working with this one. Coins, wallets, offers and swaps in progress carry over.",
         ("Fixed", "When the network was split for more than about 500 blocks (eight hours or more) and both parts kept mining, a node on the lighter part could stay on it after the parts met again: it downloaded the first 500 blocks of the heavier branch, and asked for the same 500 again and again instead of the rest. Its miners went on mining a branch that could not win. A node now asks for the next blocks after the ones it already holds, and moves to the heavier chain once it has enough of it. In a test, a split of 1,500 against 1,600 blocks healed by itself within about three minutes; with older nodes it did not heal."),
         ("Fixed", "A node sends the blocks a peer asks for in the order it asked for them. They could leave out of order, arrive before their parents and be fetched twice; while catching up on a long branch, the peer could even be disconnected for it. Blocks a node asked for are no longer held against the peer that sends them."),
         ("Changed", "To heal such a split, the lighter part needs nodes of 1.0.61. A node of 1.0.61 on the lighter part also heals with older nodes on the heavier part."),
     ]},
    {"v": "1.0.60", "date": "2026-11-28", "title": "Nodes on different branches agree at once, also at the same height",
     "tags": ["Node", "Network"],
     "items": [
         "No change to the rules of the chain: which chain counts is decided exactly as before, by the most work. Nodes, wallets and miners on older versions keep working with this one. Coins, wallets, offers and swaps in progress carry over.",
         ("Fixed", "Two nodes that met on different branches of the same height did not exchange them: a node asked a peer for its chain only when the peer had more blocks. They agreed only when the next block was found, usually within a minute. A node now also asks when the peer's latest block is one it does not have and the peer is at most 100 blocks below it, so the heavier branch is found at once, also when it has fewer blocks because it was mined at a higher difficulty."),
         ("Changed", "Such a request is made at most three times for the same block, so a peer is never asked again and again. The blocks that arrive are checked as always; a branch with the same work as the node's own changes nothing."),
         ("Changed", "Mixed networks work: a node of this version finds the heavier branch from older nodes as well. An older node still waits for the next block, as before."),
     ]},
    {"v": "1.0.59", "date": "2026-11-28", "title": "The wallet on several screens, and a miner that stops without freezing the display",
     "tags": ["Wallet", "Mining"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets, offers and swaps in progress carry over.",
         ("Added", "Any section of the wallet opens in a window of its own: Mining on one screen, Swap on another, the Wallet on a third. Right-click a section in the list and choose Open in a separate window, or press the small button at the foot of the list or the one beside the page's title; Ctrl+click and the middle mouse button do the same. Every window is the same live wallet: what you do in one shows in the others at once, and they share the theme, the language and the lock."),
         ("Added", "A section's window shows that section alone, without the list; its menu button brings the list in when you want it. There is one window per section: asked for again, it comes to the front."),
         ("Added", "The wallet remembers where its windows were and which sections were open, and opens them there again at the next start, after an update as well. A window whose screen is no longer attached opens on a screen that is."),
         ("Changed", "Closing the main window leaves the sections' windows open. With no window left, the wallet keeps running only while it has work (the miner, an offer, a swap), as before. The desktop icon shows the main window of the wallet that is running."),
         ("Fixed", "Stopping the miner froze the display for a moment and could leave a blank, white window. The wallet ended the miner's process by force in the middle of its work on the graphics card, and the display driver recorded an error each time. The miner is now told to stop: it finishes the batch that is running (about a tenth of a second), releases the card and ends by itself. The same holds when the wallet quits, when Start is pressed again and when an update is installed. On the card we test with, an NVIDIA RTX 5090, the driver logged its error when the miner was ended by force and none when it was told to stop."),
         ("Changed", "The update from 1.0.58 to this version still ends a running miner the old way, one last time: it is the old wallet that does it."),
         ("Changed", "The Stop button says that the miner is stopping until it has ended, and the miner's status then reads stopped, without a line of its progress after it."),
         ("Fixed", "A new window is dark from its first moment; it used to be white until its page had drawn."),
         ("Changed", "krypton-miner has a new option, --stdin-control: with it the miner ends in order when the line stop arrives on its standard input. The wallet starts its miner this way. Without the option nothing changes, so a miner on a rig or under Hive OS runs as before."),
     ]},
    {"date": "2026-11-27", "title": "How many addresses mine in each block, and room at the end of every page",
     "tags": ["Site", "Mining"],
     "items": [
         ("Added", "The Mining page shows, live from the blockchain, how many payout addresses have shares in each block: the average over the last hour's blocks, the latest block, a bar for every block, and how many different addresses mined in the last 60 and 1,440 blocks. An address is where rewards are paid, not a person or a machine."),
         ("Added", "The explorer says the same for every block: the list of latest blocks has a column Addresses, and a block's page says how many addresses it credits."),
         ("Changed", "The payment proof page says what becomes of a proof: it is not on the blockchain, it shows one payment to whoever has the text, and the page sends it to the node only to be checked. Its two fields have their labels above them."),
         ("Fixed", "Every page ends with the same room above the footer. The explorer's pages of a proof, a block, a transaction and an address ended in a card that touched the footer, and several other pages left only a few pixels."),
         ("Fixed", "On a touch screen the figure of a chart's point stays after a tap, until the next tap elsewhere; it used to vanish as the finger lifted."),
     ]},
    {"v": "1.0.58", "date": "2026-11-27", "title": "Payments you can follow, addresses that are checked, and swaps you can prove on both chains",
     "tags": ["Wallet", "Swap", "Market"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets, offers and swaps in progress carry over.",
         ("Added", "A payment that merges coins first shows what it is doing. When your coins are in many small notes, the wallet merges them before it can pay. Instead of a line of text there is now a count of the transactions that are left, a bar, and the three steps: merge, next block, send. The payment follows by itself; keep the wallet open until it is sent."),
         ("Added", "A payment is in the list at once. As soon as it is sent it stands there as on its way, and as confirmed once it is in a block. A window shows the amount and the recipient, with Copy payment proof and a link to the explorer, so the proof is at hand without a walk through History."),
         ("Changed", "The balance says what is moving instead of one figure called pending: what is on its way out, the change that comes back with the next block, and what is coming in. A payment to you counts in the balance once it is in a block. If a payment of yours does not get into a block in time, the wallet says so and that the amount is back in your balance."),
         ("Added", "The latest five transactions on the Wallet page, below Send and Receive and above the charts. A payment of yours has Copy proof, every other row its transaction ID or its block, and each opens in the explorer."),
         ("Changed", "Receive shows your full address first, with its QR code. A full address works always, straight from wallet to wallet. The short address is one press away and has its own QR code, with a note on what it depends on: a node has to know it. A small (i) in Receive and in Send explains the two."),
         ("Security", "An address is checked where you use it. After Copy the wallet reads the clipboard back and says whether it holds exactly your address, so a program that swaps addresses in the clipboard is noticed. In Send, the recipient is checked as you type or paste: a valid full address, a short address the nodes know, an address of another network, or not an address at all."),
         ("Added", "Your Bitcoin addresses are in the Bitcoin card, on the Wallet tab and on the Swap tab: the address of the balance, and the deposit address of each buy offer that is open, each with Copy and a QR code."),
         ("Added", "A completed swap can be checked on both chains. In the trade history, in the wallet and on genoryn.io/trades, a swap opens to its proof: the claim of the GNR and its block, the hash lock, the secret, the Bitcoin payment into the swap's contract and the Bitcoin transaction that took it with the secret, with links to public explorers. The page works out SHA-256 of the secret itself and shows that it is the hash lock. Nodes on 1.0.58 write the two Bitcoin transactions down for every swap whose bitcoin they find; older swaps show the GNR side, the secret and the mark that the bitcoin was found."),
         ("Changed", "/v1/swap/history and the swaps of /v1/market have a new field btc for a verified swap: funding (transaction and output), funded_height and claim. Fields that were there stay as they are."),
         ("Changed", "Buy GNR comes first, in Publish an offer and in Quick Swap, and is what the form opens with. Max is on both sides: on the GNR you can sell and on the bitcoin you can spend, less the fees, in every unit. The market's filter takes a ceiling in bitcoin as well as in GNR."),
         ("Fixed", "The command-line wallet accepts an address that was pasted with line breaks or in capitals, as the wallet window does, and reports a merge with its steps."),
         ("Fixed", "With a Bitcoin Core node as the wallet's Bitcoin server, a look at the balance that met another look failed at once, because Bitcoin Core scans for one caller at a time. The wallet now waits a few seconds for its turn."),
         ("Fixed", "On genoryn.io the headings of number columns are translated in every language, and on the market page the total of the swaps in progress has room on a phone."),
     ]},
    {"v": "1.0.57", "date": "2026-11-27", "title": "A swap your wallet pays never asks you to pay, change is shown as change, and a Refresh button",
     "tags": ["Swap", "Security", "Wallet"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over. The market's rules of 1.0.56 stay as they are.",
         ("Fixed", "A swap that your wallet pays from the Bitcoin balance could, for a moment, tell you to pay its contract yourself and show the contract's address. It happened when two purchases were paid one after the other: right after the first payment the Bitcoin server did not list the change yet, the wallet took the balance for empty, and the page offered a payment by hand until the wallet looked again and paid by itself. With a Bitcoin Core node as the wallet's Bitcoin server that lasted until the first payment's block. Anyone who had followed it would have paid a second time. No bitcoin was lost: a second payment into a contract comes back when the contract's lock ends. The wallet now knows the change of its own payments without asking a server, so the next payment follows at once."),
         ("Security", "A swap the wallet pays never shows where to pay. Its card has no contract address, no payment details and no Pay now, in any state. If the balance cannot pay, the wallet says that it pays by itself as soon as the bitcoin is there, and that otherwise the swap ends, nothing is paid and the seller's GNR returns to them."),
         ("Fixed", "Change is shown as change. When your wallet pays with a coin, what is left of it comes back to the balance as a new coin, and that coin waits for a block like any other. The balance showed it as confirming, like a deposit someone had sent, with a note about its sender. It now says that this is your change, on its way into a block, and what your own payment pays."),
         ("Changed", "What change can do before its block: swaps that are already running are paid from it at once, and a buy offer can be published from it. A new purchase starts once it is in a block, usually within about ten minutes, because a seller's wallet counts only bitcoin it can see in a block. When a block is all that is missing, the wallet says so and no longer asks you to add bitcoin."),
         ("Added", "Refresh: a small button in the top bar loads everything again, now. You stay on the same tab and at the same place, and what you typed stays. F5 and Ctrl+R do the same. A page that is loaded anew, as after choosing another language, comes back on the tab it was on."),
     ]},
    {"v": "1.0.56", "date": "2026-11-27", "title": "A strict market: every offer has its coins behind it, and nobody buys on a promise",
     "tags": ["Swap", "Security", "Wallet", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over. What changes is what the offer board lists and what a wallet agrees to.",
         ("Security", "A buy offer is listed only when its bitcoin is there. Publishing one pays its bitcoin from your Bitcoin balance to an address of your own wallet made for that offer; the board looks the address up on the Bitcoin chain and lists the offer once the amount is there, confirmed and unspent. A buy offer with nothing behind it is refused. Until now one could be published without any bitcoin."),
         ("Security", "A buy offer whose bitcoin leaves its address is taken down. The board looks every deposit up again every few minutes; when the bitcoin is clearly gone, the offer comes off the board and its wallet shows it as ended and says why. A Bitcoin server that does not answer takes nothing down."),
         ("Security", "Buying is paid from the wallet's Bitcoin balance, and from nowhere else. Add bitcoin to the balance once; every purchase then starts and completes by itself. When the balance is short the wallet starts nothing, says how much is missing and offers to add bitcoin. Bitcoin that a running purchase still has to pay is kept aside: it cannot buy a second time and cannot be sent out."),
         ("Security", "A seller's wallet locks GNR only for a buyer whose bitcoin it has seen itself on the Bitcoin chain, in the buyer's own wallet, and only if the board does not count that bitcoin as promised to another seller. This holds for offers on the board and for swaps by codes."),
         ("Changed", "Paying by hand is gone. The dialog that takes an offer no longer offers to pay to a new address or to pay by hand after the seller's GNR is locked, and a seller can no longer open an offer to any buyer. Someone could use those to have a seller's GNR locked for a day and never pay: it cost the seller time, never coins, and it cost the taker nothing."),
         ("Changed", "Buy offers that were on the board without bitcoin were removed when the node updated. Sell offers, which already had to prove their GNR, stayed, and so did swaps in progress. A swap that was running when you update finishes the way it started."),
         ("Fixed", "Market totals say what is there. For sale is now an amount of GNR, with its share of all GNR issued and its worth at the market price. It used to show, in dollars beside a GNR coin, the sum of what sellers ask, which read as if more GNR were offered than exists. All of it is GNR its sellers have proven. Wanted is the bitcoin on deposit. /v1/swap/offers returns the sums as for_sale_gnr, wanted_sats and issued."),
         ("Added", "A bitcoin deposit that waits says why. Under the Bitcoin balance the wallet shows how long the payment has been seen, the fee its sender paid, what blocks take now, and within about how many blocks that fee is enough. The bar is the time waited against that. When the fee is below what blocks take, the wallet says that it waits until fees fall, and the bar does not pretend to fill."),
         ("Added", "Speed up: when a deposit's sender paid too little, the wallet can pay the difference. It sends the waiting bitcoin on to the balance's own address with a fee that makes miners take both payments together. The exact fee is shown first, the wallet's password is asked, the fee is never more than a twentieth of the deposit, and nothing leaves the wallet but the fee."),
         ("Fixed", "The wallet fits every window width. In a window narrower than a wide monitor the History table squeezed the recipient into a column one letter wide, and the total of all wallets was cut to three dots. The history now turns into a list when seven columns have no room, and bars, tables and figures give way before they are squeezed."),
         ("Fixed", "The top bar measures itself: when it does not fit it drops the words on its buttons, then the hashrate, then the total of all wallets, instead of pushing the page sideways. This showed with two or more wallets on a 1366-pixel screen."),
         ("Changed", "Market: buy offers come first and sell offers second, in the wallet and on genoryn.io."),
         ("Added", "Send: a Max button fills in the most one payment can send. Coins that sit in many small notes are merged first, and each merge pays the fee; the amount allows for that. GNR set aside for an open sell offer is not part of it."),
         ("Fixed", "The menu of a wallet in the list of wallets (Rename, Copy short address, Delete) opens above the list instead of being cut off by it."),
         ("Changed", "Addresses are shown by their two ends, as in gnrs1k7q2m9x4…y0u1i2, in the list of wallets, the wallet switcher and the history."),
         ("Fixed", "genoryn.io on phones: tables in the documentation and on the help pages turn into cards with each column named, figures are no longer cut to three dots, and a label the light theme made unreadable can be read again."),
         ("Changed", "For node operators: a node lists buy offers only if it can read the Bitcoin chain (KRYPTON_BTC_API: an Esplora address, or rpc: and a Bitcoin Core address on the same computer). Without it the board lists sell offers only. Nothing else changes for a node."),
     ]},
    {"v": "1.0.55", "date": "2026-11-26", "title": "A new design, a trade history that shows verified swaps first, and a new Genoryn Talks",
     "tags": ["Wallet", "Site", "Swap"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Changed", "A new design for the wallet, genoryn.io and Genoryn Talks: solid surfaces divided by thin lines, tighter corners, larger numbers. The colours are the same: black, white and grey."),
         ("Changed", "The wallet has a top bar with its statuses, its tabs down the left edge, and a new look for every tab, every dialog and the unlock screen. What the wallet does with your keys and coins did not change."),
         ("Added", "Search with Ctrl+K. On genoryn.io it finds a page, a block, a transaction or an address. In the wallet it goes to a tab, locks the wallet or switches the theme; it never sends, swaps or signs."),
         ("Fixed", "Trade history: the figures and charts show verified swaps first, the ones whose bitcoin was found on the Bitcoin chain. A few early reports at odd prices no longer stretch the charts or move the low, the high and the median: they are counted apart, and one switch shows them."),
         ("Changed", "Trade history charts keep a place for every day, also a day without a swap, and a few swaps are set out one after another, so one to five swaps read clearly. The price chart on the home page follows the same rule."),
         ("Changed", "Nodes keep, for every day, the figures of the verified swaps alone; /v1/swap/history/summary returns them as verified_figures next to the fields it had."),
         ("Added", "Genoryn Talks: a live chat like a messenger (rooms with what is new in each, the members' pictures, answers shown with what they answer, members named with @, messages over several lines, who is in the room), a picture for every member, notifications under a bell, and a channel that collects everything Zarazi Sokani writes."),
         ("Fixed", "Genoryn Talks: the administrator's session lasts while it is in use, so an open chat no longer signs him out after eight hours."),
         ("Added", "genoryn.io: a new home page, and a section about the author, Zarazi Sokani, with his portrait. The portrait is an illustration: a figure in a hood, the face in shadow."),
     ]},
    {"v": "1.0.54", "date": "2026-11-26", "title": "Swap refunds that do not get stuck, and bitcoin paid twice comes back",
     "tags": ["Swap", "Security", "Wallet"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Changed", "Swaps: a buyer's bitcoin refund that waits for a block is sent again with more fee as the blocks go by, so it is in a block in time."),
         ("Added", "Bitcoin paid into a swap contract a second time, or short of the amount, comes back to the buyer by itself once the contract's lock ends, also after the swap completed."),
         ("Security", "Answers from the offer board and to the miner are read only up to a limit, the node caps how many new addresses its directory takes a day, and the command-line wallet prints memos without control characters."),
         ("Changed", "The documentation says what the board's sealed swap messages are: relayed from wallet to wallet by the nodes. No e-mail is involved."),
     ]},
    {"v": "1.0.53", "date": "2026-11-26", "title": "Light wallets that check every block, a sturdier market price, trade history and Tor",
     "tags": ["Security", "Swap", "Wallet", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Security", "A new review of the whole system: the swaps with bitcoin, the node and its network, the desktop wallet, cryptography and the light client. Every finding it lists is fixed in this release; what was checked and what was fixed is at genoryn.io/audits."),
         ("Security", "Light wallets check every block above the release checkpoint as a full node does: its proof of work, the difficulty the rule sets and its time. A node you add can no longer show your wallet blocks nobody worked for."),
         ("Security", "Adding a wallet next to yours, switching between light and full mode and letting other nodes connect need the wallet's password."),
         ("Security", "Nodes check their peers' transactions outside their message loop and share their attention fairly, so one peer can no longer slow a node down for the others."),
         ("Added", "Trade history in the wallet: every completed swap of the board, newest first, with charts, your own trades and a CSV export. It loads in parts, so it stays quick with millions of swaps; genoryn.io/trades shows the whole history."),
         ("Added", "A sturdier market price (method 2): the shortest window with enough verified swaps, swaps far from the rest left out, limits per swap and per six hours, and a confidence from 0 to 100 with a status. The market page shows the depth of the board, and anyone can recompute the price with verifymarketprice in the wallet's console."),
         ("Added", "Confirmations before every payment and swap: a bitcoin payment is checked first and shows the fee, the total and what stays; taking an offer or a Quick Swap shows what goes and what comes, the price against the market, the fees, the confirmations the seller waits for and what happens if the swap does not complete."),
         ("Added", "Connect through Tor: an optional SOCKS5 proxy for all of the wallet's own connections, in Settings, Connection mode."),
         ("Changed", "Swaps: the seller takes the bitcoin only with ten blocks of its lock left, and a claim waiting in a busy Bitcoin network is sent again every block with more fee. A seller whose buyer never claims the GNR gets it back when the lock ends."),
         ("Changed", "Nodes keep the whole trade history on disk and answer /v1/swap/history in pages."),
         ("Added", "Research: what a transaction still shows on chain, measured on mainnet, and why Sietch-style dummy outputs are not needed here: every transaction already has two inputs and two outputs."),
     ]},
    {"v": "1.0.52", "date": "2026-11-26", "title": "A full security audit, and trading straight from your Bitcoin balance",
     "tags": ["Security", "Swap", "Wallet", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Security", "A full audit of the whole system: the wallet, the swaps with bitcoin, Bitcoin keys and signing, the node and updates, consensus, the website and the forum. Every finding it lists is fixed in this release; what was checked and what was fixed is at genoryn.io/audits."),
         ("Security", "Swaps with bitcoin are safer at the step where a wallet decides that a Bitcoin transaction has done its job: a refund or a claim counts only once it is in a block, a dropped one is sent again, and a refund overtaken by the other side's claim still gets you your GNR."),
         ("Security", "Changing the nodes or the Bitcoin connection needs the wallet's password, and the 24-hour lock waits while your coins are in a swap."),
         ("Added", "Trade from your Bitcoin balance: take an offer and pay from the balance at once, publish a buy offer paid from it, and have what you sell paid into it. No address to type, no transfer each time."),
         ("Added", "Swap, Market, Publish an offer and Your swaps are one Trade group, with your GNR and Bitcoin balances at the top of each page. Publishing an offer has a page of its own."),
         ("Added", "Delete a wallet from this computer: with its password, never while a swap or an offer of it is open; keep an encrypted copy or erase it for good."),
         ("Changed", "A new Wallet page with the Bitcoin balance beside your GNR, a QR code to receive and a clearer send form; a console that looks like a terminal; a bigger About page with Genoryn Talks and the security audits; a start animation and a lock animation."),
         ("Changed", "The number of miners is no longer shown anywhere: it cannot be measured honestly. The hashrate and the difficulty are."),
         ("Fixed", "The totals on the History page no longer run into each other with long numbers."),
         ("Added", "genoryn.io: a Trade menu, the latest completed swaps on the home page, the security audits page, and a SHA-256 under every download button."),
     ]},
    {"v": "1.0.51", "date": "2026-11-23", "title": "Swap and Market, each on a tab and a page of its own",
     "tags": ["Swap", "Wallet", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Changed", "The wallet has a Market tab of its own: the GNR price, the offer board and publishing an offer. The Swap tab keeps Quick Swap, your Bitcoin balance and your swaps."),
         ("Changed", "A cleaner design for both: in Quick Swap what you pay stands above what you get, with a button between them that switches between buying and selling; the order book shows the market price between its sell and buy offers; the board's totals stand in one row, and its long explanation folds away."),
         ("Added", "genoryn.io/swap: Quick Swap on a page of its own, with the live price and what the board can swap right now. genoryn.io/market keeps the price, the order book, the price history and every completed swap."),
     ]},
    {"v": "1.0.50", "date": "2026-11-22", "title": "Swaps that ended elsewhere close, and each wallet shows its own Bitcoin balance and miner",
     "tags": ["Swap", "Wallet"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Fixed", "A sale whose GNR came back through another copy of the wallet (a second computer, or the wallet restored from its phrase) no longer waits forever under Your swaps: it ends as refunded. The GNR was never lost; it was back in the wallet."),
         ("Fixed", "Switching wallets shows the new wallet's Bitcoin balance and Quick Swap at once, not the last wallet's."),
         ("Added", "The Mining tab says by name which wallet the miner pays, and offers to show it when you are looking at another wallet."),
         ("Changed", "Your own Quick Swap offers are not counted as ready to swap in your own wallet (you cannot swap with yourself); the wallet says they are listed for others."),
     ]},
    {"v": "1.0.49", "date": "2026-11-22", "title": "The offer board's sell and buy tables no longer overlap",
     "tags": ["Wallet"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Fixed", "In the Swap tab, the sell and buy offers no longer run into each other: they stand side by side only where both fit, otherwise one under the other, and amounts of GNR are written shorter."),
     ]},
    {"v": "1.0.48", "date": "2026-11-21", "title": "Quick Swap stays near the market price, and a burst of swaps cannot jump the price",
     "tags": ["Swap", "Wallet", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one. Coins, wallets and swaps in progress carry over.",
         ("Added", "Price guard: Quick Swap takes no offer more than 20 % from the market price (10 % while the price is forming or the market is thin), and waits while the price is catching up with fast swaps. Offers further away stay on the board, marked far from the market, and can still be taken by hand."),
         ("Changed", "The market price comes only from swaps whose bitcoin was found on the Bitcoin chain, of at least 0.001 BTC each, newer ones weighing more, and it moves at most 10 % an hour. Until there are three such swaps it is shown as forming."),
         ("Added", "Quick Swap offers follow the market price by default: at the market price or a margin above or below it, never past your limit, and taken off the board by themselves when the market reaches a trigger price you set."),
         ("Added", "The offer board shows how far each offer is from the market price, how much can be swapped within 2, 5, 10 and 20 % of it, and the bitcoin buyers have deposited."),
         ("Fixed", "\"Ready to buy\" counts only what Quick Swap can really swap near the market price, not offers at many times the price."),
         ("Fixed", "More of the wallet's messages are translated (Quick Swap, offers, passwords, updates)."),
     ]},
    {"v": "1.0.47", "date": "2026-11-20", "title": "The wallet and genoryn.io in ten languages, Hive OS for mining rigs",
     "tags": ["Wallet", "Mining", "Site"],
     "items": [
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one.",
         ("Added", "The wallet and genoryn.io in ten languages: English, Deutsch, Français, Español, Português, Русский, Türkçe, 简体中文, 日本語 and 한국어. Choose the wallet's language in the new Settings tab. Recovery-phrase words, addresses and swap codes are never translated. The translations are machine translations for now; corrections are welcome."),
         ("Added", "Hive OS: a custom miner package for GPU rigs that checks the miner's SHA-256 checksum before it starts, with a setup guide. Reports from real rigs are welcome."),
         ("Added", "Check your miner on genoryn.io/mining: enter your address to see whether its shares are reaching the network, an estimate of its hashrate, the rewards accruing and the next payout."),
         ("Added", "The wallet's Mining tab shows rejected shares, the last share, how long the miner has been running and its average hashrate over 24 hours."),
         ("Added", "The miner accepts the short address (gnrs1…) as its payout address and checks it against the full address the node returns; its JSON output includes its version, uptime and the time of the last share."),
         ("Changed", "Display and connection settings moved from the Network tab to the new Settings tab."),
         ("Fixed", "About one swap in 256 could not start (\"lock commitment mismatch\"); such swaps now start like any other. No coins were at risk: nothing was locked."),
         ("Fixed", "On phones, the Network tab no longer scrolls sideways."),
         ("Documentation", "Guides for miners: how native rewards work and are calculated, mining compared with pools, security and a FAQ. A contributing guide for translations and mining integrations, a security policy with response times, and a roadmap."),
     ]},
    {"v": "1.0.46", "date": "2026-11-20", "title": "Quick Swap: buy or sell any amount of GNR in one click",
     "tags": ["Swap", "Wallet", "Site"],
     "items": [
         "Quick Swap, at the top of the Swap tab: say how much you want to buy or sell, in dollars, bitcoin or GNR, and press one button. The wallet finds the best prices on the board and swaps exactly that amount across up to three offers whose makers are online, each part its own atomic swap. The seller's GNR is still locked on chain before any bitcoin moves.",
         "A part that cannot start (someone else took that offer a moment earlier, or its maker went offline) is replaced by another offer, never at a worse price than the one you accepted.",
         "Your Bitcoin balance for Quick Swap: an address of the wallet's own, from your 24 words. Buying pays from it at once, selling is paid into it, and you can send bitcoin out of it at any time.",
         "Quick Swap offers: tick Quick Swap when you publish, and anyone can buy (or sell you) any part of the offer, from its smallest part up to all of it, at your price. It is listed as up to three lots so several people can swap at once, and after a part the rest goes back on the board by itself.",
         "The board adds up what a buyer's deposit is promised to across all sellers, so bitcoin for one swap cannot have the GNR of many sellers locked at once.",
         "Buying at the market price is clearer: you set only the bitcoin you spend, and the wallet shows the GNR you get now and the least you get at your limit.",
         "genoryn.io/market shows Quick Swap live: what can be bought and sold right now, how many parts are swapping, and what an amount would get.",
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one, and see Quick Swap offers as ordinary offers.",
     ]},
    {"v": "1.0.45", "date": "2026-11-19", "title": "Old 24-word recovery phrases restore as people wrote them down",
     "tags": ["Wallet"],
     "items": [
         "A recovery phrase written down with the positions the wallets show next to each word (1. abandon, 2. ability …) restores as it is, one word per line or on one line, with or without commas. Before, the positions made the wallet expect a numbered Krypton phrase and refuse it.",
         "A phrase of 24 words without numbers, as Genoryn Mainnet 1.0 and other wallets made them, restores as before, and the wallet now says what that means: it finds what those words received on Genoryn Krypton. Mainnet 1.0 was a separate chain and its coins are not on Krypton.",
         "When a phrase mixes words with and without numbers, the wallet explains the two kinds of phrase instead of only asking for a number.",
         "No change to the rules of the chain or to swaps.",
     ]},
    {"v": "1.0.44", "date": "2026-11-19", "title": "A console in the wallet, offers that follow the market, a market price that rests on bitcoin really paid",
     "tags": ["Wallet", "Swap", "Site"],
     "items": [
         "The wallet has a Console: type a command and read the answer, as in Bitcoin's wallet. It completes commands as you type, keeps earlier lines, and `help` lists everything: blocks, transactions, peers, addresses, the supply, your balance. It only reads: no command can send GNR or show a recovery phrase or a key.",
         "History links straight to the explorer: View opens a payment's transaction on genoryn.io, Block the block that holds it. The explorer never shows an amount or who paid whom.",
         "An offer can follow the market price. A sell offer keeps its GNR and a buy offer its bitcoin; what is asked for it moves with the market, at most every ten minutes and by at most 5 % at a time. It never passes the limit you set: a sell offer never asks less, a buy offer never pays more.",
         "The market price now rests on bitcoin found on the Bitcoin chain. A swap's report names its bitcoin contract and is signed by one of the swap's two wallets; the board looks the payment up. With three such swaps the price is their volume-weighted median, and no single swap weighs more than a fifth. Reports nobody proved weigh nothing then.",
         "genoryn.io has a guide to running a full node on Linux, Windows and macOS, pages on validation, privacy, requirements, the user interface and network support, and pages for getting help, reporting bugs and contributing.",
         "The Linux service script works from the release packages (its line endings broke it before), finds the programs the package installed, and no longer switches a firewall on that was off.",
         "No change to the rules of the chain: nodes and wallets on older versions keep working with this one.",
     ]},
    {"v": "1.0.43", "date": "2026-11-19", "title": "Offers only for buyers whose bitcoin is ready, faster swaps, one wallet on two computers",
     "tags": ["Swap", "Wallet"],
     "items": [
         "A sell offer can be for buyers whose bitcoin is already deposited (the default). The seller's wallet checks on the Bitcoin chain that the bitcoin is waiting before it locks any GNR, so nobody can take the offer and leave the GNR locked unpaid.",
         "For other buyers a wallet locks GNR for at most two at a time who have not paid.",
         "Fewer confirmations before a buyer pays, by the size of the payment: 3 GNR blocks up to 0.001 BTC, 6 up to 0.01 BTC, 15 up to 0.1 BTC, 30 above. A small swap now starts in about three minutes instead of fifteen.",
         "Shorter locks when both wallets are on this version: GNR of a swap nobody pays comes back after about 21 hours instead of 32, and the bitcoin lock is about 3 hours instead of 6.",
         "One wallet on two computers: each shows the swaps the other runs, with their progress, and can carry a swap on if the other computer is switched off or lost.",
         "Updates install by themselves while no swap is running, unless you turn that off under About. Linux nodes update with one command.",
     ]},
    {"v": "1.0.42", "date": "2026-11-18", "title": "A sell offer commits its GNR for a week; nothing waits without saying why",
     "tags": ["Swap", "Wallet"],
     "items": [
         "Publishing a sell offer commits its GNR for 7 days. Within that time it can be sold or put into another sell offer at once, but not sent, also after you cancel or the offer runs its time. The wallet shows this before you publish.",
         "A seller whose buyer did not pay sees the block at which the GNR returns and about how many hours that is. The GNR is safe; nobody can open such a lock sooner, and the wallet takes it back by itself.",
         "Taking a buy offer that the other wallet does not answer is shown while it waits and ends by itself after ten minutes. Before, it stayed open without being shown.",
         "A swap that ran out ends even while the Bitcoin server cannot be reached, and a swap that waits for that server says so.",
         "A seller whose bitcoin claim lost to the buyer's refund takes the GNR back at its refund block.",
     ]},
    {"v": "1.0.41", "date": "2026-11-18", "title": "Buy offers with the bitcoin deposited: the swap completes by itself",
     "tags": ["Swap", "Security", "Wallet"],
     "items": [
         "A buy offer is now paid in advance, to an address of the buyer's own wallet. The wallet shows the address and the amount, and publishes the offer by itself once the bitcoin has one confirmation.",
         "The offer board checks on the Bitcoin chain that the bitcoin is there and marks the offer with a ✓. It keeps the address to itself.",
         "When a seller takes the offer, the buyer does nothing: once the seller's GNR is locked and confirmed, the buyer's wallet pays the swap contract from the deposit, exactly the agreed amount, and then claims the GNR.",
         "Buying from a sell offer works the same way: pay once, to an address of your wallet, and the swap starts and completes by itself. The seller's GNR is locked only once the buyer's bitcoin is there.",
         "If the offer is cancelled, nobody sells, or the offer you wanted is gone, the wallet sends the bitcoin back to your address. What was set aside for the network fee and not used comes back too.",
         "A wallet restored from its 24 words finds bitcoin left from buy offers again: Swap, Bitcoin connection.",
         "The same wallet open on two computers: the second one now shows GNR that the first has locked in a swap, with the block at which it returns, and takes it back itself if the first is gone when the lock ends. Offers of two copies no longer share a mailbox.",
         "A seller whose buyer cancelled or did not pay is told so, with the block at which the GNR returns.",
     ]},
    {"v": "1.0.40", "date": "2026-11-18", "title": "Sell offers prove their GNR",
     "tags": ["Swap", "Security", "Site"],
     "items": [
         "A sell offer is listed only after its GNR is set aside in a note of its own and the offer board has checked a zero-knowledge proof that it is there. Nobody can offer GNR they do not have.",
         "The board takes an offer down the moment the GNR behind it moves. The same GNR cannot back two offers, or an offer and a swap in progress.",
         "The wallet shows the rules before you publish. GNR of a cancelled sell offer is free again 24 hours later (or when the offer would have ended, if sooner) and can go into a new offer at once.",
         "A take locks exactly the GNR that was set aside, so a seller's lock no longer waits for notes to be merged.",
         "GNR set aside for an offer that ran its time, or whose swap ended, is free again by itself, also while the board cannot be reached.",
         "A swap accepted just before the wallet was closed carries on when the wallet starts again.",
         "The offer board was cleared when it switched to these rules: every offer on it now follows them.",
         "The market shows offers that were taken but not paid apart from swaps whose bitcoin has been paid; only the latter count as running.",
         "Miners: next to the addresses mining in the last 6 hours, the number active in 24 hours.",
         "This page: every update since the launch, with a feed.",
     ]},
    {"v": "1.0.39", "date": "2026-11-18", "title": "The balance in krypton, totals in money, a tidier history",
     "tags": ["Wallet", "Site"],
     "items": [
         "The balance is shown in GNR and in krypton, its smallest unit.",
         "Swap tab: the bitcoin price and the totals on the board in dollars (for sale, wanted, in progress, completed).",
         "A payment that needs several notes says so before you confirm and shows its progress; the history lists the merging as one line per step.",
         "Only one wallet runs per network, and switching wallets no longer flashes the password form.",
         "genoryn.io: a new home page with live charts and a preview of every page; price history on the market page.",
     ]},
    {"date": "2026-11-18", "title": "Questions and answers, quantum security explained, contributor guides",
     "tags": ["Site", "GitHub"],
     "items": [
         "New pages: questions and answers (/faq) and what quantum computers break and what they do not (/quantum).",
         "Shorter page titles and descriptions, structured data on every page, a sitemap with real modification dates.",
         "The repository has a contributing guide, a code of conduct, issue forms and a pull request template; its automatic checks pass on Linux, Windows and macOS.",
     ]},
    {"v": "1.0.38", "date": "2026-11-18", "title": "A new wallet design, a two-sided order book, the krypton",
     "tags": ["Wallet", "Swap", "Security"],
     "items": [
         "A modern wallet layout: navigation in a sidebar, a title on every page, a larger scale.",
         "Swap: sell offers and buy offers side by side; a completed swap is shown as a receipt.",
         "The smallest unit of GNR is named the krypton: 1 GNR = 100,000,000 krypton.",
         "Quantum tokens (planned, not live) replace what was announced as quantum coins.",
         "Security hardening from the miner to the network: the miner checks that its work pays its own address; JSON-RPC has the same limits as the REST API.",
     ]},
    {"v": "1.0.37", "date": "2026-11-14", "title": "Quantum coins move to a future release",
     "tags": ["Network"],
     "items": [
         "The activation of coins on mainnet was called off before it took effect: nothing was deployed and no coin exists.",
         "Nodes refuse coin transactions until a future release activates them.",
     ]},
    {"v": "1.0.36", "date": "2026-11-14", "title": "A rebuilt Coins tab and a cleaner design",
     "tags": ["Wallet"],
     "items": [
         "The Coins tab was rebuilt (overview, send, market, issue) in the wallet's monochrome design.",
         "Coins were postponed with 1.0.37, later the same day.",
     ]},
    {"v": "1.0.35", "date": "2026-11-14", "title": "Quantum coins announced",
     "tags": ["Network", "Wallet"],
     "items": [
         "Design and code for coins anyone can issue on Genoryn Krypton: private transfers, and every power of an issuer declared up front.",
         "Postponed with 1.0.37; planned now as quantum tokens.",
     ]},
    {"v": "1.0.34", "date": "2026-11-14", "title": "Offers for a week, a month or a year; a new market page; full documentation",
     "tags": ["Swap", "Site"],
     "items": [
         "An offer can stay on the board from one hour to one year; longer offers need a little more proof of work.",
         "While a maker's wallet is offline, its offers stay listed but cannot be taken, for up to a week.",
         "The market page has a cleaner summary and an order book with depth; the documentation doubled to 37 sections.",
     ]},
    {"v": "1.0.33", "date": "2026-11-14", "title": "Security fixes, a fair market price, free offer prices",
     "tags": ["Security", "Swap"],
     "items": [
         "Light wallets follow the chain with the most proof of work.",
         "Swap secrets are never reused, even in a wallet restored from its recovery phrase.",
         "The market price is the plain average of the swaps completed in the last 72 hours; any price may be offered.",
     ]},
    {"date": "2026-11-14", "title": "What is Genoryn Krypton, in one page",
     "tags": ["Site", "GitHub"],
     "items": [
         "A new /about page: definition, key facts, the relation to Bitcoin and a comparison with Bitcoin, Monero and Zcash.",
         "Plain-text summaries for language models (llms.txt), real 404 pages, and a README that is a full guide.",
     ]},
    {"v": "1.0.32", "date": "2026-11-12", "title": "Scarcity models in Mining",
     "tags": ["Wallet", "Mining"],
     "items": [
         "The Mining tab shows how scarce GNR becomes with each halving, and what-if calculators, labelled as calculations and not forecasts.",
     ]},
    {"v": "1.0.31", "date": "2026-11-12", "title": "What your computers would mine",
     "tags": ["Wallet", "Mining"],
     "items": [
         "Reads the network's hashrate live and shows what any number of GPUs would mine now, and by year as the reward halves.",
     ]},
    {"v": "1.0.30", "date": "2026-11-12", "title": "The mining calculator moves to Mining",
     "tags": ["Wallet", "Mining"],
     "items": [
         "What one computer mines, now and in any year, with the halvings taken from the block height.",
     ]},
    {"v": "1.0.29", "date": "2026-11-12", "title": "GPUs that will not mine say why",
     "tags": ["Mining"],
     "items": [
         "A GPU that cannot mine now says why, and the miner names the device it picked.",
         "`krypton-miner --list-devices` tests every GPU.",
     ]},
    {"v": "1.0.28", "date": "2026-11-07", "title": "Faster swaps, the payment pops up",
     "tags": ["Swap"],
     "items": [
         "Small swaps need fewer confirmations, and the buyer is shown where to pay as soon as the seller's GNR is locked.",
     ]},
    {"v": "1.0.27", "date": "2026-11-07", "title": "Keep the wallet open during a swap",
     "tags": ["Swap"],
     "items": [
         "The Swap tab explains why the wallet must stay open during a swap; closing the window keeps it working in the background.",
     ]},
    {"v": "1.0.26", "date": "2026-11-07", "title": "Only offers you can take",
     "tags": ["Swap"],
     "items": ["The offer board shows only offers whose maker is online, so every offer listed can be taken at once."]},
    {"v": "1.0.25", "date": "2026-11-07", "title": "The miner keeps running",
     "tags": ["Mining"],
     "items": ["A watchdog restarts the miner if it stops, and closing the window never stops mining."]},
    {"v": "1.0.24", "date": "2026-11-07", "title": "A tidy offer board",
     "tags": ["Swap"],
     "items": ["Choose how long an offer stays up; the board lists only live offers."]},
    {"v": "1.0.23", "date": "2026-11-07", "title": "The GNR is locked before anyone pays",
     "tags": ["Swap", "Security"],
     "items": [
         "Swaps run GNR first: the seller's GNR is locked on chain before the buyer pays, so nobody pays for coins that are not there.",
         "No swap lasts longer than a week, and the GNR price is the market price only.",
     ]},
    {"v": "1.0.22", "date": "2026-11-07", "title": "Offers cannot fake the price; prices in BTC",
     "tags": ["Swap"],
     "items": ["Joke offers no longer set the market price, and prices are shown in bitcoin."]},
    {"v": "1.0.21", "date": "2026-11-07", "title": "A real swap counts",
     "tags": ["Swap"],
     "items": ["The market price no longer drops a real swap because of a single offer."]},
    {"v": "1.0.20", "date": "2026-11-07", "title": "Instant swaps, a smarter price, a richer Mining tab",
     "tags": ["Swap", "Mining"],
     "items": [
         "Taking an offer starts the swap within seconds, with no approval: the maker's wallet answers by itself.",
         "GNR in open sell offers is reserved in the maker's wallet.",
     ]},
    {"v": "1.0.19", "date": "2026-11-06", "title": "A fairer market median", "tags": ["Swap"],
     "items": ["When volume is split evenly, the market price is the midpoint of the two middle prices instead of the lower one."]},
    {"v": "1.0.18", "date": "2026-11-06", "title": "Swaps in progress on the board", "tags": ["Swap"],
     "items": ["Taken offers stay on the board as in progress while their swaps run."]},
    {"v": "1.0.17", "date": "2026-11-06", "title": "The offer board keeps its offers", "tags": ["Swap"],
     "items": ["Offers and sealed messages on the board survive a node restart or update."]},
    {"v": "1.0.16", "date": "2026-11-06", "title": "A smoother wallet and a clearer market", "tags": ["Wallet", "Swap"],
     "items": [
         "Switching wallets updates everything at once; the total of all wallets is in the header.",
         "A redesigned Swap tab: a market header, an order book with depth bars, a trading panel that stays in view.",
     ]},
    {"v": "1.0.15", "date": "2026-11-05", "title": "Clearer buttons before swaps start", "tags": ["Swap"],
     "items": ["Buy and Sell on the offer board explain when swaps start instead of being disabled."]},
    {"v": "1.0.14", "date": "2026-11-05", "title": "The GNR market", "tags": ["Swap", "Site"],
     "items": [
         "A price set by people, and a live market page on genoryn.io.",
         "The wallet values GNR at the market price only.",
     ]},
    {"v": "1.0.13", "date": "2026-11-05", "title": "Atomic swaps go live at block 3,300", "tags": ["Swap", "Network"],
     "items": [
         "BTC and GNR are swapped between wallets from block 3,300 on.",
         "The offer board: anonymous offers, and the wallets pass the swap codes through sealed mailboxes by themselves.",
     ]},
    {"v": "1.0.12", "date": "2026-11-05", "title": "Wallet fixes", "tags": ["Wallet"],
     "items": ["Fixes to the wallet switcher and the balance card."]},
    {"v": "1.0.11", "date": "2026-11-05", "title": "BTC and GNR atomic swaps, built in", "tags": ["Swap"],
     "items": [
         "The Swap tab: two people exchange bitcoin and GNR with three codes; timeouts refund both sides.",
         "GNR lock notes in consensus, not active on mainnet yet.",
     ]},
    {"v": "1.0.10", "date": "2026-11-04", "title": "Get GNR; atomic swaps begin", "tags": ["Site", "Swap"],
     "items": ["A Get GNR page, and the Bitcoin side of atomic swaps."]},
    {"v": "1.0.9", "date": "2026-11-04", "title": "See payments before the next block", "tags": ["Wallet"],
     "items": ["Payment proofs work the moment you send, and incoming payments show up before they are in a block."]},
    {"v": "1.0.8", "date": "2026-11-04", "title": "Reliable payments between your wallets, in-app dialogs", "tags": ["Wallet"],
     "items": [
         "Sending to a short address that nobody had published now works between your own wallets.",
         "In-app dialogs replace the browser's boxes; the send confirmation shows the total.",
     ]},
    {"v": "1.0.7", "date": "2026-11-04", "title": "Security audit fixes and a fee market", "tags": ["Security", "Network"],
     "items": [
         "Fixes from the security audit in the desktop wallet, light wallets, the 24-hour lock, updates and the public node.",
         "Fees are a market: Economy, Normal, Fast or Custom, from the node's live estimate.",
     ]},
    {"v": "1.0.6", "date": "2026-11-04", "title": "One Wallet tab for all your wallets", "tags": ["Wallet"],
     "items": ["Every wallet on one tab, with a selector at the top; built for dozens or hundreds of wallets."]},
    {"v": "1.0.5", "date": "2026-11-04", "title": "Many wallets, paged history, a bigger Network tab", "tags": ["Wallet"],
     "items": ["A paged history, eight live network figures, new charts, the emission schedule and a full About page."]},
    {"v": "1.0.4", "date": "2026-11-04", "title": "Live overview; short addresses that resolve everywhere", "tags": ["Wallet"],
     "items": ["An overview on the Wallet tab; mining keeps running when you close the window."]},
    {"v": "1.0.3", "date": "2026-11-04", "title": "Several wallets, one total", "tags": ["Wallet"],
     "items": ["Several wallets, each with its own password, a 24-hour unlock, and one total."]},
    {"date": "2026-11-03", "title": "Explorer: addresses, mining activity, payment proofs", "tags": ["Site"],
     "items": ["The explorer shows address pages with their mining activity and verifies payment proofs."]},
    {"v": "1.0.2", "date": "2026-11-03", "title": "Security release", "tags": ["Security", "Network"],
     "items": [
         "Fixed: altered block bodies could split nodes off the network, and anchors could disappear after a reorganization.",
         "Network hardening against peers that send bad data.",
     ]},
    {"v": "1.0.1", "date": "2026-11-03", "title": "Network dashboard and automatic updates", "tags": ["Wallet", "Network"],
     "items": ["Updates verified against the release signature, a network dashboard, and the number of estimated miners."]},
    {"v": "1.0.0", "date": "2026-11-03", "title": "Mainnet", "tags": ["Network"],
     "items": [
         "Genoryn Krypton launches. The genesis block commits to Bitcoin block 974,438, so no GNR could be mined before that moment.",
         "No premine: 5 GNR per block, halving every 2,100,000 blocks, 21,000,000 GNR at most.",
     ]},
]


CATEGORIES = ["Added", "Changed", "Fixed", "Security", "Performance", "Documentation"]


def _text(i):
    return i[1] if isinstance(i, tuple) else i


def _date(s):
    return datetime.date.fromisoformat(s)


def _long(d):
    return f"{d.day} {d.strftime('%B %Y')}"


def _anchor(u):
    return "v" + u["v"].replace(".", "-") if "v" in u else "u-" + u["date"] + "-" + "".join(
        c if c.isalnum() else "-" for c in u["title"].lower())[:40].strip("-")


def _inline(s):
    """Escapes text; `code` becomes <code>."""
    out, parts = "", s.split("`")
    for i, p in enumerate(parts):
        out += f"<code>{_html.escape(p)}</code>" if i % 2 else _html.escape(p)
    return out


def latest():
    return next(u for u in UPDATES if "v" in u)


def has(version):
    return any(u.get("v") == version for u in UPDATES)


def page_html():
    """The timeline: one heading per day, one card per update."""
    out, day = [], None
    for u in UPDATES:
        d = _date(u["date"])
        if d != day:
            if day is not None:
                out.append("    </section>")
            day = d
            out.append(f'    <section class="up-day" id="{u["date"]}">\n      <h2><time datetime="{u["date"]}">{_long(d)}</time></h2>')
        tags = "".join(f"<i>{_html.escape(t)}</i>" for t in u.get("tags", []))
        badge = f'<span class="up-v">{u["v"]}</span>' if "v" in u else '<span class="up-v up-site">Site</span>'
        items = "".join(f"<li>{_inline(_text(i))}</li>" for i in u["items"])
        link = (f'<a class="up-link" href="{RELEASES}{u["v"]}" rel="noopener">Release notes and downloads'
                '<svg class="ic" aria-hidden="true"><use href="#u-arrow"/></svg></a>') if "v" in u and not u.get("superseded") else ""
        out.append(f'      <article class="glass up" id="{_anchor(u)}"><header>{badge}<h3>{_inline(u["title"])}</h3>'
                   f'<span class="up-tags">{tags}</span></header><ul>{items}</ul>{link}</article>')
    out.append("    </section>")
    return "\n".join(out)


def latest_html():
    """One line for the home page: the newest release."""
    u = latest()
    return (f'<a class="glass lp-update reveal" href="/updates#{_anchor(u)}"><span class="up-v">{u["v"]}</span>'
            f'<span class="lp-update-t"><em>Latest update · {_long(_date(u["date"]))}</em><b>{_inline(u["title"])}</b></span>'
            '<span class="lp-update-go">All updates<svg class="ic" aria-hidden="true"><use href="#i-arrow"/></svg></span></a>')


def markdown():
    """CHANGELOG.md for the repository."""
    out = ["# Changelog", "",
           "Everything that changed in Genoryn Krypton, newest first. The same list, with a feed, is at",
           f"[genoryn.io/updates]({SITE}/updates). This file is written by `website/build.py` from",
           "`website/updates.py`; edit that file, not this one.", ""]
    for u in UPDATES:
        head = f"[{u['v']}]({RELEASES}{u['v']})" if "v" in u else "Site"
        if u.get("superseded"):
            head = u["v"] + " (superseded)"
        out.append(f"## {head} · {u['date']}: {u['title']}")
        out.append("")
        plain = [f"- {i}" for i in u["items"] if not isinstance(i, tuple)]
        if plain:
            out += plain + [""]
        for c in CATEGORIES:
            kind = [_text(i) for i in u["items"] if isinstance(i, tuple) and i[0] == c]
            if kind:
                out += [f"### {c}", ""] + [f"- {t}" for t in kind] + [""]
    return "\n".join(out)


XHTML = 'xmlns="http://www.w3.org/1999/xhtml"'


def atom():
    """An Atom feed of the updates. A browser shows it as a page: through updates.xsl where
    the browser still has XSLT, otherwise through updates.css (Chrome dropped XSLT in 158)."""
    def entry(u):
        url = f"{SITE}/updates#{_anchor(u)}"
        title = (f"Genoryn Krypton {u['v']}: " if "v" in u else "") + u["title"]
        links = f'<a href="{url}">Read on genoryn.io</a>' + (
            f' · <a href="{RELEASES}{u["v"]}">Release notes and downloads</a>' if "v" in u and not u.get("superseded") else "")
        body = ("<ul>" + "".join(f"<li>{_inline(_text(i))}</li>" for i in u["items"]) + "</ul>"
                f'<p class="links">{links}</p>')
        return (f"<entry><title>{_html.escape(title)}</title><link href=\"{url}\"/><id>{url}</id>"
                f"<updated>{u['date']}T00:00:00Z</updated>"
                f"<content type=\"xhtml\"><div {XHTML}>{body}</div></content></entry>")
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<?xml-stylesheet type="text/xsl" href="/updates.xsl"?>\n'
            '<?xml-stylesheet type="text/css" href="/updates.css"?>\n'
            '<feed xmlns="http://www.w3.org/2005/Atom">'
            f"<title>Genoryn Krypton updates</title>"
            f"<subtitle type=\"xhtml\"><div {XHTML}>Every release and change since the mainnet launch, newest first. "
            f"This is a feed: paste its address into a feed reader to follow it, or read the updates on "
            f"<a href=\"{SITE}/updates\">genoryn.io/updates</a>.</div></subtitle>"
            f"<link href=\"{SITE}/updates\"/>"
            f"<link rel=\"self\" type=\"application/atom+xml\" href=\"{SITE}/updates.xml\"/><id>{SITE}/updates</id>"
            f"<icon>{SITE}/assets/icon-192.png</icon>"
            f"<updated>{UPDATES[0]['date']}T00:00:00Z</updated><author><name>Zarazi Sokani</name></author>"
            + "".join(entry(u) for u in UPDATES) + "</feed>\n")


if __name__ == "__main__":
    print(markdown())
