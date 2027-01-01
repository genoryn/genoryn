"""SEO metadata for genoryn.io: canonical URLs, Open Graph, Twitter cards, JSON-LD,
sitemap and web manifest. Used by build.py; all claims mirror visible page content."""
import datetime
import json
import pathlib
import re

SITE = "https://genoryn.io"
NAME = "Genoryn Krypton"
VERSION = "1.0.87"
# The download links and structured data must describe the same Mac release.
MAC_DIR = pathlib.Path(__file__).resolve().parent.parent / "release" / "macos"
MAC_VERSION = max((d.name for d in MAC_DIR.iterdir()
                   if re.fullmatch(r"\d+\.\d+\.\d+", d.name)
                   and tuple(map(int, d.name.split("."))) <= tuple(map(int, VERSION.split(".")))
                   and (d / "SHA256SUMS-macOS").is_file()
                   and (d / "SHA256SUMS-macOS.sig").is_file()),
                  key=lambda v: tuple(map(int, v.split("."))))
# The first release with the browser extension: older builds neither link nor describe its zip.
EXTENSION_SINCE = (1, 0, 69)
ANDROID_SINCE = (1, 0, 72)


def released(since):
    return tuple(int(x) for x in VERSION.split(".")) >= since

OG = SITE + "/assets/og.png"
INDEXNOW_KEY = "4cd0c3283a0fa22bc5f39f8d68fb4209"

PAGES = {
    "home": {"path": "/", "file": "index.html", "priority": "1.0", "freq": "daily",
             "og_title": "Genoryn Krypton (GNR): quantum-resistant, private money you can mine today",
             "og_desc": "Fair launch, no premine, 21,000,000 GNR. zk-STARK shielded transfers, ML-KEM encryption, GPU and CPU mining, light wallet that verifies everything."},
    "explorer": {"path": "/explorer", "file": "explorer.html", "priority": "0.8", "freq": "always",
                 "og_title": "Genoryn Krypton explorer: live blocks and network stats",
                 "og_desc": "Live Genoryn Krypton blocks, transactions, supply and hashrate. Shielded transfers reveal no amounts or addresses."},
    "mining": {"path": "/mining", "file": "mining.html", "priority": "0.9", "freq": "weekly",
               "og_title": "Mine Genoryn Krypton (GNR) on GPU or CPU",
               "og_desc": "5 GNR per block, fair launch, no premine. KryptoHash is GPU-first and CPU-capable: start mining from the wallet in one click."},
    "get": {"path": "/get", "file": "get.html", "priority": "0.9", "freq": "daily",
            "og_title": "Get Genoryn Krypton (GNR): mine it today",
            "og_desc": "No premine, no presale: mine GNR on a GPU or CPU, or swap bitcoin for it on the offer board at the live market price."},
    "swap": {"path": "/swap", "file": "swap.html", "priority": "0.9", "freq": "always",
             "og_title": "Swap bitcoin and GNR in one click: Quick Swap",
             "og_desc": "Buy or sell any amount of GNR with bitcoin from your own wallet. Every part is an atomic swap: the seller's GNR is locked on chain first. No exchange, no custody."},
    # Served at /exchange from 1.0.68 (it was /market; the old address redirects).
    "exchange": {"path": "/exchange", "file": "market.html", "priority": "0.9", "freq": "always",
                 "og_title": "GNR exchange: live offers and price of Genoryn Krypton",
                 "og_desc": "Exchange bitcoin and GNR wallet to wallet: the live offer board and the market price from atomic swaps. No middleman, no custody: people set the price."},
    "trades": {"path": "/trades", "file": "trades.html", "priority": "0.8", "freq": "always", "crumb": "Trade history",
               "og_title": "GNR trade history: every completed swap with bitcoin",
               "og_desc": "Every completed GNR atomic swap with bitcoin: prices, volume and swaps day by day, in charts and in full, each with its proof on the GNR chain."},
    "live": {"path": "/live", "file": "live.html", "priority": "0.8", "freq": "daily",
            "og_title": "Genoryn Live", "og_desc": "Explore recent blocks, network activity, hashrate and difficulty on Genoryn mainnet."},
    "apps": {"path": "/apps", "file": "apps.html", "priority": "0.8", "freq": "daily",
            "og_title": "Genoryn Apps", "og_desc": "Choose a Genoryn Krypton wallet, verify the download and set up your first account."},
    "community": {"path": "/community", "file": "community.html", "priority": "0.8", "freq": "daily",
                  "og_title": "Genoryn Community", "og_desc": "Read project news, explore articles and join the discussion on Genoryn Talks."},
    "hub": {"path": "/hub", "file": "hub.html", "priority": "0.8", "freq": "daily",
            "og_title": "Genoryn", "og_desc": "Find wallets, network data, guides and discussions in one place."},
    "seed": {"path": "/seed", "file": "seed.html", "priority": "0.8", "freq": "daily",
             "og_title": "Genoryn Network", "og_desc": "Check the independent seed node and learn how Genoryn peers connect."},
    "download": {"path": "/download", "file": "download.html", "priority": "0.9", "freq": "weekly",
                 "og_title": "Download the Genoryn Krypton (GNR) Wallet for Windows, Linux, macOS and Android",
                 "og_desc": "Download Genoryn Krypton for Windows, Linux, macOS and Android. The Mac preview includes Exchange and a full node without mining."},
    "docs": {"path": "/docs", "file": "docs.html", "type": "article", "priority": "0.8", "freq": "weekly",
             "og_title": "Genoryn Krypton documentation",
             "og_desc": "Wallet, security, cryptography, emission and scarcity, mining, atomic swaps with bitcoin, the market price, light clients, the P2P network, node operation, API, SDKs and integration."},
    "faq": {"path": "/faq", "file": "faq.html", "priority": "0.9", "freq": "weekly", "type": "article",
            "og_title": "Genoryn Krypton (GNR) FAQ: quantum security, privacy, mining, swaps",
            "og_desc": "Straight answers about Genoryn Krypton: what it is, how it resists quantum computers, what is private, how to mine and buy GNR, wallets, fees, audits and who controls it."},
    "quantum": {"path": "/quantum", "file": "quantum.html", "priority": "0.9", "freq": "monthly", "type": "article",
                "og_title": "Quantum-resistant cryptocurrency: what quantum computers break, and what they do not",
                "og_desc": "Which cryptography a quantum computer breaks (elliptic curves), which it does not (hashes, ML-KEM), what that means for Bitcoin and privacy coins, and how Genoryn Krypton is built against it."},
    "updates": {"path": "/updates", "file": "updates.html", "priority": "0.8", "freq": "daily",
                "og_title": "Genoryn Krypton updates: every release and change since launch",
                "og_desc": "Every update to Genoryn Krypton (GNR) since the mainnet launch, newest first: releases of the wallet, node and miner, and changes to genoryn.io."},
    "about": {"path": "/about", "file": "about.html", "type": "article", "priority": "0.9", "freq": "monthly",
              "og_title": "What is Genoryn Krypton (GNR)? Quantum-resistant, private money with Bitcoin's monetary design",
              "og_desc": "21 million coins and halvings like Bitcoin, funds protected by hash-based zk-STARKs instead of elliptic curves, every transfer shielded, fair GPU/CPU mining, atomic swaps with bitcoin."},
    "features": {"path": "/features", "file": "features.html", "type": "article", "priority": "0.9", "freq": "monthly", "crumb": "Features",
                 "og_title": "Genoryn Krypton features: validation, privacy, quantum security, wallet and node",
                 "og_desc": "Full validation of every rule, payments private by default, cryptography a quantum computer does not break, a wallet with a console, and a node that helps the network."},
    "validation": {"path": "/validation", "file": "validation.html", "type": "article", "priority": "0.8", "freq": "monthly", "crumb": "Validation",
                   "og_title": "Validation: how a Genoryn Krypton full node protects your GNR",
                   "og_desc": "A full node checks every block, proof and coin against every rule. What it checks, what the light wallet checks, and which attacks each one stops."},
    "privacy": {"path": "/privacy", "file": "privacy.html", "type": "article", "priority": "0.8", "freq": "monthly", "crumb": "Privacy",
                "og_title": "Privacy in Genoryn Krypton: what is hidden, and from whom",
                "og_desc": "Every transfer hides sender, recipient and amount. What the chain shows, what a node can learn about you, what is public on purpose, and what no software can hide."},
    "requirements": {"path": "/requirements", "file": "requirements.html", "type": "article", "priority": "0.7", "freq": "monthly", "crumb": "Requirements",
                     "og_title": "Requirements for the Genoryn Krypton wallet, a full node and mining",
                     "og_desc": "The light wallet needs no chain download; a full node needs about 0.5 GB of disk today; mining wants a graphics card. Measured numbers for disk, memory and network."},
    "interface": {"path": "/interface", "file": "interface.html", "type": "article", "priority": "0.7", "freq": "monthly", "crumb": "User interface",
                  "og_title": "User interface: wallet, console, command line and API of Genoryn Krypton",
                  "og_desc": "The desktop wallet with its miner, swap board and read-only console, the command-line wallet, the full node, its REST API, JSON-RPC and WebSocket, and the SDKs."},
    "network": {"path": "/network", "file": "network.html", "type": "article", "priority": "0.7", "freq": "monthly", "crumb": "Network support",
                "og_title": "Network support: how a Genoryn Krypton full node helps everyone",
                "og_desc": "A full node relays blocks and transactions over links encrypted against quantum computers, serves nodes that are syncing, and makes the network harder to split or censor."},
    "full-node": {"path": "/full-node", "file": "full-node.html", "type": "article", "priority": "0.9", "freq": "weekly", "crumb": "Running a full node",
                  "og_title": "Running a full node: Genoryn Krypton on Linux, Windows and macOS",
                  "og_desc": "Why a full node matters, what it costs, and step-by-step instructions for Linux, Windows and macOS: install, first sync, opening port 30333, tuning, the console and the API."},
    "help": {"path": "/help", "file": "help.html", "priority": "0.7", "freq": "monthly", "crumb": "Get help",
             "og_title": "Get help with Genoryn Krypton",
             "og_desc": "What to check first, where to ask, what to include, how to stay safe from people who pretend to help, and how to help others."},
    "bug-reports": {"path": "/bug-reports", "file": "bug-reports.html", "priority": "0.6", "freq": "monthly", "crumb": "Bug reports",
                    "og_title": "Bug reports: how to report a problem in Genoryn Krypton",
                    "og_desc": "Where to report a bug in the wallet, miner, node or website, what to include, what never to post, and how vulnerabilities are reported privately."},
    "netmap": {"path": "/network-map", "file": "network-map.html", "priority": "0.7", "freq": "always", "crumb": "Network map",
               "og_title": "Genoryn Krypton network map: the network, live in 3D",
               "og_desc": "The latest block, the miners of the last hour, the addresses each block paid and the nodes connected right now, as a live 3D graph updated every minute."},
    "audits": {"path": "/audits", "file": "audits.html", "type": "article", "priority": "0.7", "freq": "monthly", "crumb": "Security audits",
               "og_title": "Security audits of Genoryn Krypton: what was checked, and what was fixed",
               "og_desc": "Each report describes the checks, fixes and remaining risks for the wallets, network and web services."},
    "integrate": {"path": "/integrate", "file": "integrate.html", "type": "article", "priority": "0.8", "freq": "monthly", "crumb": "Integrate GNR",
                  "og_title": "Integrate GNR: a guide for exchanges, wallets and services",
                  "og_desc": "The facts of Genoryn Krypton (GNR), running a node, accepting deposits with payment proofs, confirmations, withdrawals, the node API and the official logo files. Anyone may integrate it."},
    "real-gnr": {"path": "/real-gnr", "file": "real-gnr.html", "type": "article", "priority": "0.8", "freq": "monthly", "crumb": "GNR exists only on its own chain",
                 "og_title": "GNR exists only on its own chain: tokens on other chains are not GNR",
                 "og_desc": "Tokens called Genoryn or GNR on Solana or other chains are not GNR and are not backed by it. How to recognize real GNR: gnr1 addresses, the official wallet and signed releases."},
    "contribute": {"path": "/contribute", "file": "contribute.html", "priority": "0.7", "freq": "monthly", "crumb": "Contribute",
                   "og_title": "Contribute to Genoryn Krypton: code, documentation, translations",
                   "og_desc": "Build and test the code, send a change, review what matters most, improve the documentation, and where translations stand. Open source under MIT or Apache-2.0."},
    "exchanges": {"path": "/exchanges", "file": "exchanges.html", "type": "article", "priority": "0.8", "freq": "monthly",
                  "crumb": "Can GNR be listed on exchanges?", "parent": ("Integrate GNR", "/integrate"), "published": "2026-12-12",
                  "og_title": "Can GNR be listed on exchanges? Yes, by any exchange, without permission",
                  "og_desc": "Any exchange can list Genoryn Krypton (GNR): run a node and a wallet, credit deposits by memo after 10 confirmations, pay withdrawals with a memo, settle disputes with payment proofs. No fee, no gatekeeper."},
    "legal": {"path": "/legal", "file": "legal.html", "priority": "0.5", "freq": "monthly", "crumb": "Legal and terms",
              "og_title": "Genoryn Krypton | Legal and terms",
              "og_desc": "Terms for hosted services, risk and liability, wallet custody, network operation, anti-money laundering rules and legal review status."},
    "articles": {"path": "/articles", "file": "articles.html", "priority": "0.7", "freq": "monthly", "crumb": "Articles",
                 "og_title": "Genoryn guides and explainers",
                 "og_desc": "Explore wallets, payment proofs and trade history, then learn how mining and post-quantum cryptography work."},
    "news": {"path": "/news", "file": "news.html", "priority": "0.8", "freq": "daily", "crumb": "News",
             "og_title": "Genoryn News",
             "og_desc": "Read stories, watch videos and follow announcements from the Genoryn community."},
    "evolution": {"path": "/protocol-evolution", "file": "protocol-evolution.html", "type": "article",
                  "priority": "0.8", "freq": "monthly", "published": "2026-12-17", "crumb": "Protocol evolution",
                  "og_title": "Changing the code while preserving the chain",
                  "og_desc": "How Genoryn tested modular cryptography, replayed 61,851 blocks and verified payments between old and new wallets without changing Mainnet rules."},
    "agility": {"path": "/cryptographic-agility", "file": "cryptographic-agility.html", "type": "article",
                "priority": "0.8", "freq": "monthly", "published": "2026-12-17", "crumb": "Cryptographic agility",
                "og_title": "How Genoryn prepares for new cryptography",
                "og_desc": "How Genoryn plans to test new algorithms, verify historical transactions and preserve access to existing wallets."},
    "verification": {"path": "/quantum-verification", "file": "quantum-verification.html",
                     "priority": "0.9", "freq": "daily", "crumb": "Quantum Security Verification",
                     "og_title": "Quantum Security Verification | Genoryn Krypton",
                     "og_desc": "Check the mainnet launch, real transfers, mining distribution and GNR issuance. Reproduce the checks using source code and your own node."},
}

# Long-form articles, served under /articles/ (featured first). Each has an Article, a FAQPage
# and a three-level BreadcrumbList; its questions are shown on the page from ARTICLE_FAQ.
ARTICLES = {
    "art-century": {"path": "/articles/built-for-a-hundred-years", "file": "article-built-for-a-century.html",
                    "crumb": "Built for a hundred years", "published": "2026-12-17",
                    "og_title": "Built for a hundred years: every Mainnet block, checked again",
                    "og_desc": "We replayed every Mainnet block from genesis and tested how the code can change while the consensus rules stay the same. Here is how the tests went.",
                    "about": ["consensus", "cryptographic agility", "long-term security"]},
    "art-android": {"path": "/articles/send-gnr-on-android", "file": "article-send-gnr-on-android.html",
                    "crumb": "How to send GNR on Android", "published": "2026-12-15",
                    "og_title": "How to send GNR on Android",
                    "og_desc": "Scan a QR code, choose a network fee and check the memo before sending GNR to an exchange.",
                    "about": ["Android", "GNR", "QR code", "network fees", "exchange deposit"]},
    "art-quantum": {"path": "/articles/quantum-resistant-cryptocurrency", "file": "article-quantum-resistant.html",
                    "crumb": "What is a quantum-resistant cryptocurrency?", "published": "2026-12-12",
                    "og_title": "What is a quantum-resistant cryptocurrency?",
                    "og_desc": "What a quantum computer could do to today's coins, what makes a cryptocurrency quantum-resistant, and how Genoryn Krypton protects coins and privacy with hashes and NIST post-quantum standards.",
                    "about": ["quantum-resistant cryptocurrency", "post-quantum cryptography", "Shor's algorithm", "zk-STARK", "ML-KEM"]},
    "art-pqc": {"path": "/articles/post-quantum-vs-classical-cryptography", "file": "article-pqc-vs-classical.html",
                "crumb": "Post-quantum cryptography vs today's crypto", "published": "2026-12-12",
                "og_title": "Post-quantum cryptography vs today's crypto: what breaks and what does not",
                "og_desc": "Algorithm by algorithm: which cryptography a quantum computer breaks (RSA, elliptic curves), which it only weakens (hashes, symmetric keys) and which is built to resist it (ML-KEM, ML-DSA, SLH-DSA, STARKs).",
                "about": ["post-quantum cryptography", "elliptic-curve cryptography", "Grover's algorithm", "ML-DSA", "SLH-DSA"]},
    "art-private": {"path": "/articles/private-cryptocurrency-explained", "file": "article-private-cryptocurrency.html",
                    "crumb": "Private cryptocurrency explained", "published": "2026-12-12",
                    "og_title": "Private cryptocurrency explained: shielded payments, zk-STARKs, what is hidden and what is not",
                    "og_desc": "How shielded payments work, what a zk-STARK proves without showing anything, what stays hidden in Genoryn Krypton, what is public on purpose, and what no software can hide.",
                    "about": ["private cryptocurrency", "shielded transactions", "zk-STARK", "nullifier", "payment proof"]},
    "art-buy": {"path": "/articles/buy-gnr-without-an-exchange", "file": "article-buy-without-exchange.html",
                "crumb": "How to buy GNR without an exchange", "published": "2026-12-12",
                "og_title": "How to buy GNR without an exchange: atomic swaps with bitcoin",
                "og_desc": "Buy Genoryn Krypton (GNR) with bitcoin from your own wallet: how an atomic swap works step by step, why the seller's GNR is locked first, how long it takes and what happens if someone stops.",
                "about": ["atomic swap", "Bitcoin", "Genoryn Krypton", "hash time-locked contract", "peer-to-peer trading"]},
    "art-mining": {"path": "/articles/mining-a-post-quantum-coin", "file": "article-mining-post-quantum.html",
                   "crumb": "Mining a post-quantum coin on CPUs and GPUs", "published": "2026-12-12",
                   "og_title": "Mining a post-quantum coin on CPUs and GPUs",
                   "og_desc": "How KryptoHash works, why graphics cards are faster than processors, measured hashrates, how every miner is paid by its share of the work without a pool, and how to start.",
                   "about": ["cryptocurrency mining", "GPU mining", "CPU mining", "KryptoHash", "proof of work"]},
    "art-proof": {"path": "/articles/share-a-payment-proof", "file": "article-share-a-payment-proof.html",
                  "crumb": "How to share a GNR payment proof", "published": "2026-12-15",
                  "og_title": "How to share a GNR payment proof",
                  "og_desc": "A recipient asks about a missing payment. Find the transfer in History and check what a proof will disclose before sharing it.",
                  "about": ["payment proof", "GNR", "transaction history"]},
    "art-swap": {"path": "/articles/check-a-completed-swap", "file": "article-check-a-completed-swap.html",
                  "crumb": "How to check a completed swap", "published": "2026-12-15",
                  "og_title": "How to check a completed swap",
                  "og_desc": "Read the execution price in Trade history, then open Proof to follow the GNR claim and the Bitcoin transactions.",
                  "about": ["atomic swap", "Bitcoin", "GNR"]},
    "art-wallet": {"path": "/articles/choose-a-gnr-wallet", "file": "article-choose-a-gnr-wallet.html",
                  "crumb": "Which GNR wallet fits your needs?", "published": "2026-12-15",
                  "og_title": "Which GNR wallet fits your needs?",
                  "og_desc": "Choose a wallet for everyday payments or trading. Check which features are available before moving funds.",
                  "about": ["wallet", "GNR", "Android"]},
    "art-map": {"path": "/articles/read-network-hashrate", "file": "article-read-network-hashrate.html",
                  "crumb": "Reading network hashrate and difficulty", "published": "2026-12-15",
                  "og_title": "Reading network hashrate and difficulty",
                  "og_desc": "The home page shows estimated network work per second and the difficulty of finding the next block. These figures measure different things.",
                  "about": ["hashrate", "difficulty", "proof of work"]},
    "art-dates": {"path": "/articles/find-trades-by-date", "file": "article-find-trades-by-date.html",
                  "crumb": "Find trades by local date", "published": "2026-12-15",
                  "og_title": "Find trades by local date",
                  "og_desc": "Use Today, Yesterday or a custom date range in Trade history on the website and in the desktop wallet.",
                  "about": ["trade history", "calendar dates", "CSV"]},
}
for _k, _a in ARTICLES.items():
    PAGES[_k] = dict(_a, type="article", priority="0.8", freq="monthly", parent=("Articles", "/articles"))

ORG = {"@type": "Organization", "@id": SITE + "/#org", "name": NAME, "alternateName": "Genoryn",
       "url": SITE + "/", "foundingDate": "2026-11-03", "founder": {"@type": "Person", "name": "Zarazi Sokani"},
       "knowsAbout": ["post-quantum cryptography", "quantum-resistant cryptocurrency", "zk-STARK", "ML-KEM", "privacy coin",
                      "proof of work", "GPU mining", "atomic swap", "Bitcoin"],
       "logo": {"@type": "ImageObject", "url": SITE + "/assets/icon-512.png", "width": 512, "height": 512},
       "sameAs": ["https://github.com/genoryn/genoryn", "https://github.com/genoryn"],
       "description": "Genoryn Krypton (GNR) is a quantum-resistant, private-by-default proof-of-work cryptocurrency with Bitcoin's monetary design."}
# The native coin, its publisher and downloadable software are distinct entities.
GNR = {"@type": "Thing", "@id": SITE + "/#gnr", "name": NAME, "alternateName": ["GNR", "Genoryn Krypton (GNR)"],
       "description": ORG["description"], "url": SITE + "/about"}
CODE = {"@type": "SoftwareSourceCode", "@id": SITE + "/#code", "name": "Genoryn Krypton",
        "codeRepository": "https://github.com/genoryn/genoryn", "programmingLanguage": "Rust",
        "license": "https://opensource.org/licenses/MIT", "author": {"@type": "Person", "name": "Zarazi Sokani"},
        "description": "Full node, miner, wallets and swap engine of Genoryn Krypton: zk-STARK shielded transfers, ML-KEM encryption, KryptoHash proof of work, light clients and atomic swaps with bitcoin."}
WEBSITE = {"@type": "WebSite", "@id": SITE + "/#website", "name": NAME, "alternateName": ["Genoryn", "GNR"], "url": SITE + "/",
           "description": "Genoryn Krypton (GNR): quantum-resistant, private-by-default proof-of-work cryptocurrency with Bitcoin's monetary design.",
           "inLanguage": "en", "publisher": {"@id": SITE + "/#org"}}
APP = {"@type": "SoftwareApplication", "@id": SITE + "/#wallet", "name": "Genoryn Krypton Wallet",
       "applicationCategory": "FinanceApplication", "applicationSubCategory": "Cryptocurrency wallet and miner",
       "operatingSystem": "Windows 10, Windows 11, Linux", "softwareVersion": VERSION,
       "downloadUrl": SITE + "/download", "url": SITE + "/download",
       "image": OG, "screenshot": SITE + "/assets/shots/wallet-v1.0.86.png", "license": "https://opensource.org/licenses/MIT",
       "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
       "featureList": ["Quantum-resistant zk-STARK shielded transfers", "Hybrid X25519 + ML-KEM-1024 encryption",
                       "GPU and CPU mining on Windows and Linux", "Verified light sync without a full node", "Optional full node"],
       "publisher": {"@id": SITE + "/#org"}}
MAC = {"@type": "SoftwareApplication", "@id": SITE + "/#mac-wallet", "name": APP["name"],
       "applicationCategory": APP["applicationCategory"], "operatingSystem": "macOS 14+",
       "softwareVersion": MAC_VERSION, "url": SITE + "/download#macos",
       "downloadUrl": f"https://github.com/genoryn/genoryn/releases/download/v{MAC_VERSION}/GenorynKrypton-{MAC_VERSION}-macOS-Universal.dmg",
       "screenshot": SITE + "/assets/shots/macos-market-v1.0.86.png",
       "offers": APP["offers"], "publisher": APP["publisher"]}
ANDROID = {"@type": "MobileApplication", "@id": SITE + "/#android-wallet", "name": "Genoryn Krypton",
           "applicationCategory": "FinanceApplication", "applicationSubCategory": "Cryptocurrency wallet",
           "operatingSystem": "Android 9+", "softwareVersion": VERSION,
           "downloadUrl": f"https://github.com/genoryn/genoryn/releases/download/v{VERSION}/genoryn-krypton-{VERSION}-android.apk",
           "url": SITE + "/download#android", "image": OG, "license": "MIT OR Apache-2.0",
           "screenshot": [SITE + f"/assets/shots/android-{view}-v1.0.86.png" for view in ("home", "send", "history")],
           "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
           "featureList": ["Multiple wallets", "Send privately", "Receive payments", "Transaction history", "Payment proofs"],
           "publisher": {"@id": SITE + "/#org"}}
EXTENSION = {"@type": "SoftwareApplication", "@id": SITE + "/#extension", "name": "Genoryn Krypton browser extension",
             "applicationCategory": "FinanceApplication", "applicationSubCategory": "Cryptocurrency wallet",
             "operatingSystem": "Chrome, Brave, Microsoft Edge", "softwareVersion": VERSION,
             "downloadUrl": f"https://github.com/genoryn/genoryn/releases/download/v{VERSION}/genoryn-extension-{VERSION}.zip",
             "screenshot": SITE + "/assets/shots/extension-tab-v1.0.86.png",
             "url": SITE + "/download#extension", "image": OG, "license": "MIT OR Apache-2.0",
             "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
             "featureList": ["Light wallet in the browser", "Private sends and receipts", "Payment proofs", "Multiple wallets"],
             "publisher": {"@id": SITE + "/#org"}}


def crumbs(name, path, parent=None):
    trail = [("Home", "/")] + ([parent] if parent else []) + [(name, path)]
    return {"@type": "BreadcrumbList", "itemListElement": [
        {"@type": "ListItem", "position": i + 1, "name": n, "item": SITE + p} for i, (n, p) in enumerate(trail)]}


def faq(pairs):
    return {"@type": "FAQPage", "mainEntity": [
        {"@type": "Question", "name": q, "acceptedAnswer": {"@type": "Answer", "text": strip_tags(a)}} for q, a in pairs]}


HOME_FAQ = [
    ("Is Genoryn Krypton really quantum-resistant?", "Spends rely on zk-STARKs (hash functions only), note encryption uses ML-KEM-1024 (FIPS 203) combined with X25519, peers use ML-KEM-768. Shor's algorithm breaks none of these. The code has not had an independent audit yet."),
    ("Was there a premine or an early bonus?", "No. The genesis block issues nothing and every block pays the same schedule: 5 GNR halving every 2,100,000 blocks. The mainnet genesis commits to the hash of Bitcoin block 974,438, the newest Bitcoin block at launch, so no Genoryn Krypton block could be mined before it."),
    ("Do I need to download the whole blockchain?", "No. The light wallet verifies the chain with MMR proofs (FlyClient-style sampling) and checks every block it reads against its header."),
    ("Should I mine with a GPU or a CPU?", "A GPU is many times faster per device (an RTX 5090 about 90 times a 24-thread CPU, measured with 1.0.69). CPUs still work, which is useful on cloud servers; the miner can cap CPU usage."),
    ("Do small miners earn anything?", "Yes. Every block's reward is shared among all miners by the work they did: about 32 shares per block each earn an equal slice, so 1 % of the hashrate earns about 1 % of the rewards, without a pool."),
    ("Who controls the project?", "Nobody. It was created by the pseudonymous Zarazi Sokani, whose identity will never be revealed. No one can change the rules without the nodes that run them."),
]

ABOUT_FAQ = [
    ("What is Genoryn Krypton?", "A quantum-resistant, private-by-default proof-of-work cryptocurrency (ticker GNR) with Bitcoin's monetary design: 21 million coins, halvings, mining and a fair launch with no premine."),
    ("Is Genoryn Krypton a fork of Bitcoin?", "No. It is an independent network with its own code and chain. It follows Bitcoin's monetary rules, its launch is tied to a Bitcoin block hash, and it trades with bitcoin through atomic swaps, but it shares no code or coins with Bitcoin."),
    ("What makes it quantum-resistant?", "Funds are protected by zk-STARK proofs over hash functions, not by elliptic curves, so Shor's algorithm does not apply. Payment data is encrypted with hybrid X25519 + ML-KEM-1024, and releases are signed with ML-DSA and SLH-DSA."),
    ("Is it anonymous?", "Shielded transfers hide amounts, senders, recipients and memos on the chain. Fees, timing, mining payouts and network activity can still reveal information about you."),
    ("How is it different from Monero and Zcash?", "Monero and Zcash protect funds with elliptic-curve cryptography; GNR uses hash-based zk-STARKs and post-quantum encryption. Unlike Zcash, every GNR transfer is shielded; unlike Monero, supply is capped at 21 million."),
    ("How can I get GNR?", "Mine it with a GPU or CPU from the wallet, or buy it with bitcoin through an atomic swap on the offer board. There was no presale and GNR is not listed on exchanges."),
    ("Who created it, and who controls it?", "It was created by the pseudonymous Zarazi Sokani. Nobody controls the protocol: rules change only when node operators choose to run new software."),
    ("Has it been audited?", "It has had an internal audit and a privately reported external review, whose findings are fixed. A full independent audit has not been done yet."),
]



# Shown on /faq (build.py renders them) and mirrored in its JSON-LD. Answers may hold links.
FAQ_GROUPS = [
    ("basics", "The basics", [
        ("What is Genoryn Krypton (GNR)?", "Genoryn Krypton, ticker GNR, is a quantum-resistant, private-by-default proof-of-work cryptocurrency with Bitcoin's monetary design: at most 21,000,000 coins, halvings about every four years, mining and a fair launch with no premine. Coins are protected by hash-based zk-STARK proofs instead of elliptic curves, and every transfer is shielded. <a href=\"/about\">More about it</a>."),
        ("When did it launch?", "Mainnet started on 3 November 2026. Its genesis block commits to the hash of Bitcoin block 974,438, the newest Bitcoin block at that moment, so no GNR could be mined earlier, not even by its author."),
        ("How many GNR will ever exist?", "At most 21,000,000 GNR, enforced by every node. A block is found about every 60 seconds and pays 5 GNR; the reward halves every 2,100,000 blocks, about every four years."),
        ("What is a krypton?", "The smallest unit of GNR: 1 GNR = 100,000,000 krypton, as a satoshi is to a bitcoin."),
        ("Is it a fork of Bitcoin, or a token on another chain?", "Neither. It is an independent layer-1 network with its own code, written in Rust, and its own chain. It follows Bitcoin's monetary rules and trades with bitcoin through atomic swaps, but shares no code or coins with it."),
        ("Who created it, and who controls it?", "It was created by the pseudonymous Zarazi Sokani, whose identity will never be revealed. No company, foundation or person controls the protocol: rules change only when the people who run nodes choose to run new software."),
        ("Is it open source?", "Yes. The node, miner, wallets and swap engine are open source under MIT or Apache-2.0 at <a href=\"https://github.com/genoryn/genoryn\">github.com/genoryn/genoryn</a>."),
    ]),
    ("quantum", "Quantum security", [
        ("Why are quantum computers a threat to cryptocurrencies?", "Almost every cryptocurrency protects coins with elliptic-curve signatures. A large enough quantum computer running Shor's algorithm could compute a private key from its public key and spend other people's coins. It could also decrypt private transactions that were recorded years earlier. <a href=\"/quantum\">The full explanation</a>."),
        ("What makes Genoryn Krypton quantum-resistant?", "No elliptic curve protects coins or privacy. Spending is a zk-STARK proof over hash functions, payment data is encrypted with hybrid X25519 + ML-KEM-1024 (NIST FIPS 203), peers connect over X25519 + ML-KEM-768, and releases are signed with ML-DSA-87 and SLH-DSA (FIPS 204 and 205). Shor's algorithm breaks none of these."),
        ("Is Bitcoin quantum-safe?", "Not today. Bitcoin's coins are guarded by ECDSA and Schnorr signatures on the secp256k1 curve, which Shor's algorithm breaks. Coins whose public key is already visible on chain (early pay-to-public-key outputs, reused addresses, Taproot outputs) are the most exposed. No quantum computer can do this yet, and Bitcoin's developers are discussing post-quantum upgrades."),
        ("What does \"harvest now, decrypt later\" mean?", "Encrypted data recorded today can be stored and decrypted once a quantum computer exists. For a privacy coin that relies on elliptic curves this means past transactions could be exposed later, and no upgrade can undo it. GNR encrypts payment data with post-quantum ML-KEM from its first block."),
        ("Do quantum computers break hash functions or mining?", "No. Grover's algorithm gives at most a quadratic speed-up against hashes, so a 256-bit hash keeps a 128-bit security margin. Proof of work adjusts its difficulty to whatever hardware mines."),
    ]),
    ("privacy", "Privacy", [
        ("Is GNR anonymous?", "Every transfer is shielded: amounts, senders, recipients and memos are hidden for everyone, always. There is no transparent mode. Mining payouts are public per miner, as on every chain; mine to a separate wallet to keep them unlinked."),
        ("Can anyone see my balance?", "No. A balance can be computed only by a wallet that holds the keys."),
        ("Can I prove that I paid someone?", "Yes. The wallet creates a payment proof for one payment, which shows that payment to whoever you give it to and reveals nothing else."),
    ]),
    ("mining", "Mining", [
        ("How do I mine GNR?", "Install the wallet, create a wallet, open the Mining tab, choose your GPU or CPU and press Start mining. No account, no pool and no configuration files are needed. <a href=\"/mining\">Mining guide</a>."),
        ("Should I mine with a GPU or a CPU?", "A GPU is many times faster: an RTX 5090 does about 125 MH/s (measured with 1.0.69) and a 24-core CPU about 1.4 MH/s. NVIDIA cards mine with CUDA (from the GTX 10 series on), AMD and Intel cards with OpenCL. CPUs work too, and the miner can cap their usage."),
        ("Do I need a mining pool?", "No. Every block's reward is shared among all miners by the work they did: about 32 shares per block each earn an equal slice. With 1 % of the hashrate you earn about 1 % of the rewards, with no pool operator in between."),
        ("When are mining rewards paid?", "Every 360 blocks, about every six hours, each miner receives one payout, which can be spent 100 blocks later."),
        ("Was there a premine, a presale or a developer fee?", "No. The genesis block issues nothing, there was no presale, and every block pays miners only, under the same schedule since block 1."),
    ]),
    ("trading", "Getting and trading GNR", [
        ("How can I buy GNR?", "In the wallet, with bitcoin, through an atomic swap with another person: Quick Swap on the Swap tab buys any amount in one click, or take a sell offer or publish a buy offer on the Exchange tab. There is no exchange, no account and no custody. <a href=\"/get\">How to get GNR</a>."),
        ("Is GNR listed on an exchange?", "Not yet. GNR is earned by mining or exchanged with bitcoin directly between wallets. Any exchange may list it without asking anyone: <a href=\"/exchanges\">how an exchange can list GNR</a>."),
        ("Is there a GNR token on Solana or another chain?", "No. GNR exists only on its own chain, and the project has never issued a token anywhere else. Tokens called Genoryn or GNR on other chains, such as a pump.fun token on Solana, are not GNR and are not backed by it: never buy GNR as a token on another chain. Real GNR addresses begin with gnr1 or gnrs1. <a href=\"/real-gnr\">How to recognize real GNR</a>."),
        ("Where does the GNR price come from?", "From completed swaps whose bitcoin the board found on the Bitcoin chain (the last 24 hours when the market is busy, otherwise up to 30 days): the market price is where half of that bitcoin changed hands below and half above (a weighted median), with a confidence from 0 to 100. From 1.0.67 it is also held inside the funded offers, whose coins the board has proven, and heads for their middle when no swap has counted for two days. Swaps in progress and offers without proven coins never move it. <a href=\"/exchange\">The live exchange</a>."),
        ("Why swap bitcoin for GNR?", "Bitcoin's coins are guarded by elliptic-curve signatures, which a large quantum computer could break. A swap moves value into a system guarded by hash-based proofs, directly from your own wallet."),
        ("Can someone offer GNR they do not have?", "No. A sell offer is listed only after its GNR is set aside in a note of its own and the offer board has checked a zero-knowledge proof that the seller can spend it. The board takes the offer down the moment that GNR moves, and the same GNR cannot back two offers. <a href=\"/exchange#rules\">The rules of an offer</a>."),
        ("Why is my GNR held after I cancel a sell offer?", "Publishing a sell offer commits its GNR for 7 days, so that offers are made in earnest. Within that time the GNR can be sold or put into another sell offer at once, but not sent, also after you cancel or the offer runs its time. It can be sent again 7 days after the day you published."),
        ("Can someone take my sell offer and never pay?", "Not if the offer is for buyers whose bitcoin is already deposited, which is the default from 1.0.43: your wallet checks on the Bitcoin chain that the buyer's bitcoin is waiting before it locks any GNR, and the buyer's wallet pays by itself. If you open an offer to every buyer, one who never pays can keep your GNR locked until its refund block, about 21 hours; your wallet locks for at most two such buyers at a time."),
        ("My swap says the GNR is locked and nothing happens. Is it stuck?", "No. When a buyer takes a sell offer, the seller's GNR is locked on chain for them. If the buyer never pays, nobody can open that lock before its refund block, about 21 hours later; then the seller's wallet takes the GNR back by itself. The swap card shows that block and how long it is. Nothing is lost and nothing needs doing, except keeping the wallet running at that time."),
        ("Where is the bitcoin of a buy offer?", "At an address of the buyer's own wallet. A bitcoin contract has to name the seller's key and the hash of the seller's secret, and neither exists before a seller takes the offer, so the bitcoin cannot wait in the contract. Instead the buyer pays it to an address only their wallet has the key of; the offer board checks on the Bitcoin chain that it is there and marks the offer. When a seller's GNR is locked and confirmed, the wallet pays the contract by itself. If nobody sells, it sends the bitcoin back. <a href=\"/exchange#rules\">The rules of an offer</a>."),
        ("I opened the same wallet on two computers. Why does only one show my swap?", "A swap is run by the wallet that started it, and its record is in that wallet's own file, not on the chain. The other computer shows your balance and the GNR that is locked in the swap, with the block at which it returns, but not the swap's progress. Run the offers and swaps of one wallet on one computer."),
        ("Can a swap cheat me?", "Both sides lock their coins under the same hash lock with a time lock. The seller's GNR is locked on chain before the buyer pays, taking the bitcoin reveals the secret that releases the GNR, and if anyone stops, both sides are refunded after the time locks."),
    ]),
    ("wallet", "Wallet", [
        ("Which systems does the wallet run on?", "Windows 10 and 11 (x64), Linux (Ubuntu 24.04, Debian 13 or newer), and Android 9+ (64-bit). The Android wallet stores GNR and provides balances, sending, receiving and transaction history. The macOS 14+ preview includes Exchange and a full node without mining. iOS is in development. <a href=\"/download\">Download</a>."),
        ("Do I need to download the whole blockchain?", "No. The light wallet verifies the chain itself with proofs of work and Merkle Mountain Range proofs, and checks every block it reads. A full node is optional."),
        ("How do I back up my wallet?", "Write down the 24-word recovery phrase with its numbers when you create the wallet. The phrase restores the wallet on any computer. Nobody can recover coins without the phrase, or the wallet file and its password."),
        ("What does a transfer cost?", "A small fee paid to miners, about 0.00003 GNR when the network is not busy."),
        ("How do I know a download is genuine?", "Every release publishes SHA256SUMS signed with the project's hybrid post-quantum release key (ML-DSA-87 + SLH-DSA). The wallet checks that signature before it installs an update."),
    ]),
    ("trust", "Project and trust", [
        ("Has the code been audited?", "It has had an internal audit and a privately reported external review, whose findings are fixed. A full independent audit has not been done yet; the zk-STARK spend circuit and the consensus code are original work and should be reviewed before significant value is trusted to them."),
        ("What happened to the earlier Genoryn Mainnet 1.0?", "Genoryn Krypton is a new chain with different cryptography, started from block 1 with no premine. Balances of the earlier Mainnet 1.0 are not migrated; see the <a href=\"https://github.com/genoryn/genoryn/issues/1\">published policy</a>."),
        ("Is GNR an investment?", "Nothing here is investment advice. Mining or holding GNR is not a promise of value."),
        ("How do I report a security problem?", "Privately, through a <a href=\"https://github.com/genoryn/genoryn/security/advisories/new\">GitHub security advisory</a>. Please do not post vulnerabilities in public issues."),
    ]),
]

QUANTUM_FAQ = [
    ("What is a quantum-resistant cryptocurrency?", "A cryptocurrency whose coins cannot be stolen, and whose private data cannot be decrypted, by a quantum computer running the known quantum algorithms. In practice it must not rely on elliptic curves or RSA for ownership, privacy or network encryption."),
    ("Which cryptocurrencies are quantum-resistant?", "Bitcoin, Ethereum, Monero and Zcash protect funds with elliptic-curve cryptography and are not quantum-resistant today. A few newer networks are built on post-quantum cryptography. Genoryn Krypton (GNR) is one of them: no elliptic curve protects its coins or its privacy, spends are zk-STARK proofs over hash functions, and payment data is encrypted with ML-KEM."),
    ("When will quantum computers break Bitcoin?", "Nobody knows. No quantum computer today can break a 256-bit elliptic curve. NIST's transition plan proposes to stop using quantum-vulnerable public-key algorithms by 2035, and data recorded now can be attacked later."),
    ("Can an existing coin simply upgrade later?", "Signatures can be replaced if every holder moves their coins in time; coins that are lost or never moved stay exposed. Privacy cannot be repaired afterwards: transactions already recorded with elliptic-curve encryption stay decryptable."),
]

EXCHANGES_FAQ = [
    ("Can any exchange list GNR?", "Yes. Genoryn Krypton is open source and has no listing process: any exchange can run its own node and wallet and list GNR without asking anyone, paying anyone or signing anything."),
    ("Does the project charge for listings or arrange them?", "No. There is no listing fee and nobody arranges listings. Anyone who offers to arrange a GNR listing for money does not speak for the project."),
    ("Will exchanges get a transparent mode or viewing keys?", "No. Every GNR transfer stays shielded. An exchange sees the deposits paid to its own wallet, as any recipient does, and a customer can show one payment with a payment proof. Nothing else about anyone's wallet is disclosed."),
    ("Which exchanges list GNR today?", "None yet. GNR is mined, or exchanged with bitcoin wallet to wallet through atomic swaps. A listing would be announced on genoryn.io."),
]

ART_QUANTUM_FAQ = [
    ("Is any cryptocurrency fully quantum-proof?", "Nobody can prove that. Quantum-resistant means resistant to the quantum algorithms known today, Shor's and Grover's. That is why Genoryn Krypton combines its post-quantum encryption with X25519 and gives every algorithm a version number, so that a weakened one can be replaced."),
    ("Does a quantum-resistant coin need a quantum computer?", "No. Post-quantum cryptography runs on ordinary computers. A Genoryn Krypton wallet builds the zk-STARK proof of a payment on a desktop processor in about half a second."),
    ("Why are post-quantum transactions bigger?", "Hash-based proofs and post-quantum keys are larger than elliptic-curve signatures. A Genoryn Krypton transfer is about 97 KB, most of it the 92 KB proof, and a full address is about 2,600 characters because it carries a post-quantum public key. A short address form exists for everyday use."),
    ("Are mining and proof of work affected?", "Hardly. Grover's algorithm gives at most a quadratic speed-up against hash functions, and proof of work adjusts its difficulty to whatever hardware mines."),
]

ART_PQC_FAQ = [
    ("Does Shor's algorithm break SHA-256?", "No. Shor's algorithm attacks the mathematical structure of RSA and elliptic curves. Against hash functions only Grover's algorithm applies, and it leaves a 256-bit hash with a 128-bit security margin."),
    ("Why combine X25519 with ML-KEM instead of using ML-KEM alone?", "Hybrid encryption stays secret as long as either part holds. ML-KEM protects against a quantum computer; X25519 is a well-studied fallback in case a flaw is ever found in the newer standard."),
    ("Are 256-bit symmetric keys safe against quantum computers?", "As far as anyone knows, yes. Grover's algorithm square-roots a brute-force search, so a 256-bit key keeps about 128 bits of security. Genoryn Krypton encrypts payment data and wallet files with 256-bit keys."),
    ("What are FIPS 203, 204 and 205?", "The first post-quantum standards of the US National Institute of Standards and Technology (NIST), published in August 2024: ML-KEM for key exchange (FIPS 203), ML-DSA for signatures (FIPS 204) and SLH-DSA, a hash-based signature (FIPS 205)."),
]

ART_PRIVATE_FAQ = [
    ("Can anyone see my GNR balance?", "No. A balance can only be computed by a wallet that holds the keys: it finds its own payments by trying to decrypt each new one on your computer."),
    ("Are mining rewards private?", "No. Shares and payouts are public per miner, as block rewards are on every chain, so that every node can check they are fair. Spending mined coins later is as private as any other spend. Mine to a separate wallet if you want your mining unlinked from the address you give to others."),
    ("How do I prove a payment if everything is hidden?", "With a payment proof: your wallet makes a gnrpay1 text for one payment you sent. Whoever checks it sees that payment's amount, memo, recipient, block and confirmations, and nothing else."),
    ("Does a private coin hide my IP address?", "Not by itself. The servers a light wallet talks to see your address, as any website does. From 1.0.69 the desktop wallet sends its connections through Tor with one click in its Privacy Center. A full node of your own does not use Tor: its peers see your address."),
]

ART_BUY_FAQ = [
    ("Do I need an account to swap?", "No. A swap runs between two wallets. There is no account, and the offer board sees one-time keys, never your address."),
    ("What if the seller never locks the GNR?", "Then your bitcoin does not move: your wallet pays only after the seller's GNR is locked on chain and confirmed. Quick Swap replaces a part that does not start with another offer."),
    ("What if I close the wallet during a swap?", "From wallet 1.0.62 a swap finishes even when a wallet is closed: each wallet hands the other one, and the nodes that watch swaps, what finishes its step. Keeping the wallet running still finishes it soonest."),
    ("How long does a swap take?", "About 10 to 20 minutes for a small part, mostly the wait for the bitcoin confirmation."),
]

ART_MINING_FAQ = [
    ("Can I mine GNR with only a CPU?", "Yes. A 24-thread Core Ultra 9 285K does about 1.37 MH/s. A graphics card is much faster, but every share earns the same, and the miner can cap how much of the processor it uses."),
    ("Do I need a mining pool?", "No. About 32 shares are found per block, and each earns its miner an equal slice of a reward pool held by consensus. There is no pool operator and no pool fee."),
    ("When can I spend what I mined?", "Payouts arrive as one note every 360 blocks, about every six hours, and can be spent 100 blocks later."),
    ("Which graphics cards work?", "NVIDIA cards through CUDA from compute capability 6.0, the GTX 10 series, and newer (GTX 10 support is new in 1.0.69 and not yet tested on a real GTX 10 card); older NVIDIA cards, and AMD and Intel cards, through OpenCL. krypton-miner --list-devices tests each card and says whether it is usable."),
]

# Questions shown on a page (<!--FAQ:key--> in its source) and in its FAQPage JSON-LD.
PAGE_FAQ = {"exchanges": EXCHANGES_FAQ, "art-quantum": ART_QUANTUM_FAQ, "art-pqc": ART_PQC_FAQ,
            "art-private": ART_PRIVATE_FAQ, "art-buy": ART_BUY_FAQ, "art-mining": ART_MINING_FAQ,
    "art-android": [("Why does Max change when I choose another fee?",
                     "Max reserves the network fee before filling in the amount. Check both numbers again if you change the fee.")],
    "art-proof": [("What if the proof says pending?",
                   "The transfer has yet to enter a block. Check its status again before considering another payment.")],
    "art-swap": [("Why does the current price differ?",
                   "The market estimate uses several recent verified swaps. A single trade keeps its original execution price.")],
    "art-wallet": [("Does switching wallets move funds?",
                   "No. Switching changes which wallet you see. Each wallet needs its own backup.")],
    "art-century": [("Does Genoryn need a consensus change to keep running?",
                     "No. Issuance, difficulty, block limits and capacity work unchanged for more than a century: new GNR alone is created for about 116 years."),
                    ("Did the test touch the live network or any wallet?",
                     "No. It replayed a saved copy of Mainnet in memory and used disposable test wallets on a private Devnet.")],
    "art-map": [("Can the map count mining machines?",
                   "No. Machines run at different speeds, and one node can serve many miners.")],
    "art-dates": [("Why is a known trade missing?",
                   "Check the date range and the verification filter. Reset the dates and compare verified swaps with all reported swaps.")],
}


def strip_tags(html):
    return re.sub(r"<[^>]+>", "", html).replace("&amp;", "&")


def faq_html(pairs):
    return "\n".join(f'      <details class="glass"><summary>{q}</summary><p>{a}</p></details>' for q, a in pairs)


def faq_page_html():
    toc = " ".join(f'<a class="chip" href="#{gid}">{title}</a>' for gid, title, _ in FAQ_GROUPS)
    out = [f'    <nav class="faq-toc" aria-label="Topics">{toc}</nav>']
    for gid, title, pairs in FAQ_GROUPS:
        out.append(f'    <section id="{gid}" class="faq">\n      <h2>{title}</h2>\n{faq_html(pairs)}\n    </section>')
    return "\n".join(out)


_ICONS = {"art-century": "n-check", "art-quantum": "n-explorer", "art-pqc": "n-check", "art-private": "n-eye", "art-buy": "n-swap", "art-mining": "n-mining",
    "art-android": "n-wallet",
    "art-proof": "n-check",
    "art-swap": "n-swap",
    "art-wallet": "n-wallet",
    "art-map": "n-explorer",
    "art-dates": "n-docs",
}


def read_minutes(key):
    """Reading time of an article's text, at about 220 words a minute."""
    doc = (_HERE / PAGES[key]["file"]).read_text(encoding="utf-8")
    body = doc[doc.find("<article"):doc.find("</article>")]
    words = len(re.sub(r"<[^>]+>", " ", body).split())
    return max(1, round(words / 220))


def articles_html():
    """The cards of /articles, one per article."""
    out = []
    for k, a in ARTICLES.items():
        out.append(f'      <a class="glass pg-card art-card" href="{a["path"]}"><span class="pg-ic"><svg aria-hidden="true"><use href="#{_ICONS[k]}"/></svg></span>'
                   f'<h3>{a["og_title"]}</h3><p>{a["og_desc"]}</p>'
                   f'<span class="pg-go">{read_minutes(k)} min read<svg aria-hidden="true"><use href="#n-arrow"/></svg></span></a>')
    return "\n".join(out)


HOWTO = {"@type": "HowTo", "name": "How to mine Genoryn Krypton (GNR)", "totalTime": "PT5M",
         "tool": [{"@type": "HowToTool", "name": "NVIDIA or AMD GPU, or any x86-64 CPU"}],
         "step": [
             {"@type": "HowToStep", "name": "Install the wallet", "text": "Download the Genoryn Krypton wallet for Windows or Linux.", "url": SITE + "/download"},
             {"@type": "HowToStep", "name": "Create a wallet", "text": "Choose a password and write down the 24-word recovery phrase with its numbers."},
             {"@type": "HowToStep", "name": "Choose your hardware", "text": "In the Mining tab select Automatic, NVIDIA (CUDA), AMD/Intel (OpenCL) or CPU and set a CPU limit."},
             {"@type": "HowToStep", "name": "Start mining", "text": "Press Start mining. You earn in proportion to your hashrate; rewards are paid every 360 blocks and mature after 100 blocks."}]}


# Keep /swap as an input link and catalog key. The origin serves its guide
# separately, while the interactive view reuses its localized metadata.
QUICK = "quick-desk"
TRADING = {"exchange": "Exchange", QUICK: "Quick Swap"}


def metadata(page):
    if page == "swap":
        return dict(PAGES[page], path="/swap-guide")
    return PAGES["swap" if page == QUICK else page]


def graph(page, lang="en"):
    p = metadata(page)
    url = local_url(p["path"], lang)
    modified = lastmod(page, lang)
    coin = {"@id": GNR["@id"]}
    items = [ORG, WEBSITE]
    if p["path"] in PORTALS:
        # Each portal has its own homepage, with language variants on that origin.
        root = local_url(p["path"], "en")
        website = {"@type": "WebSite", "@id": root + "#website", "url": root,
                   "name": TRADING.get(page, p["og_title"]), "description": p["og_desc"],
                   "publisher": {"@id": ORG["@id"]}}
        items = [ORG, GNR, website,
                 {"@type": "WebPage", "@id": url + "#page", "url": url, "name": p["og_title"],
                  "description": p["og_desc"], "inLanguage": "en", "dateModified": modified,
                  "isPartOf": {"@id": website["@id"]},
                  "about": [coin, "Bitcoin", "atomic swaps"] if page in TRADING else coin}]
    elif page == "home":
        items += [GNR, APP, CODE, faq(HOME_FAQ),
                  {"@type": "WebPage", "@id": url + "#page", "url": url, "name": p["og_title"], "inLanguage": "en",
                   "isPartOf": {"@id": WEBSITE["@id"]}, "description": p["og_desc"], "mainEntity": coin,
                   "about": [coin, "post-quantum cryptography", "proof of work"],
                   "mentions": [{"@id": APP["@id"]}, {"@id": CODE["@id"]}],
                   "primaryImageOfPage": {"@type": "ImageObject", "url": OG}, "dateModified": modified}]
    elif page == "download":
        apps = [APP, MAC]
        if released(ANDROID_SINCE):
            apps.append(ANDROID)
        if released(EXTENSION_SINCE):
            apps.append(EXTENSION)
        items += apps + [crumbs("Download", p["path"]),
                         {"@type": "WebPage", "url": url, "name": p["og_title"], "inLanguage": "en",
                          "dateModified": modified, "isPartOf": {"@id": SITE + "/#website"},
                          "mainEntity": [{"@id": app["@id"]} for app in apps]}]
    elif page == "mining":
        items += [HOWTO, crumbs("Mining", p["path"])]
    elif page == "docs":
        items += [{"@type": "TechArticle", "headline": "Genoryn Krypton documentation", "url": url, "inLanguage": "en",
                   "dateModified": modified, "author": {"@type": "Person", "name": "Zarazi Sokani"},
                   "publisher": {"@id": SITE + "/#org"}, "image": OG,
                   "about": ["post-quantum cryptography", "zk-STARK", "cryptocurrency mining", "light clients"]},
                  crumbs("Documentation", p["path"])]
    elif page == "about":
        items += [GNR, {"@type": "Article", "mainEntity": coin, "headline": "What is Genoryn Krypton?", "url": url, "inLanguage": "en",
                   "dateModified": modified, "author": {"@type": "Person", "name": "Zarazi Sokani"},
                   "publisher": {"@id": SITE + "/#org"}, "image": OG, "mainEntityOfPage": url,
                   "about": ["Genoryn Krypton", "quantum-resistant cryptocurrency", "privacy coin", "post-quantum cryptography", "Bitcoin"]},
                  CODE, faq(ABOUT_FAQ), crumbs("About", p["path"])]
    elif page == "faq":
        items += [faq([qa for _, _, pairs in FAQ_GROUPS for qa in pairs]), crumbs("FAQ", p["path"])]
    elif page == "quantum":
        items += [{"@type": "Article", "headline": "Quantum-resistant cryptocurrency: what quantum computers break, and what they do not",
                   "url": url, "inLanguage": "en", "datePublished": "2026-11-18", "dateModified": modified,
                   "author": {"@type": "Person", "name": "Zarazi Sokani"}, "publisher": {"@id": SITE + "/#org"},
                   "image": OG, "mainEntityOfPage": url,
                   "about": ["quantum-resistant cryptocurrency", "post-quantum cryptography", "Shor's algorithm", "Bitcoin",
                             "zk-STARK", "ML-KEM", "harvest now, decrypt later"]},
                  faq(QUANTUM_FAQ), crumbs("Quantum security", p["path"])]
    elif page == "swap":
        items += [{"@type": "WebPage", "url": url, "name": p["og_title"], "inLanguage": "en",
                   "isPartOf": {"@id": WEBSITE["@id"]}}, crumbs("Swap", url[len(SITE):])]
    elif page == "updates":
        import updates
        items += [{"@type": "CollectionPage", "url": url, "name": p["og_title"], "isPartOf": {"@id": SITE + "/#website"},
                   "dateModified": updates.UPDATES[0]["date"],
                   "mainEntity": {"@type": "ItemList", "itemListElement": [
                       {"@type": "ListItem", "position": i + 1, "url": f"{url}#{updates._anchor(u)}",
                        "name": ("Genoryn Krypton " + u["v"] + ": " if "v" in u else "") + u["title"]}
                       for i, u in enumerate(updates.UPDATES[:20])]}},
                  crumbs("Updates", p["path"])]
    elif page == "get":
        items += [{"@type": "WebPage", "url": url, "name": p["og_title"], "isPartOf": {"@id": SITE + "/#website"}},
                  crumbs("Get GNR", p["path"])]
    elif page == "explorer":
        items += [{"@type": "WebPage", "url": url, "name": p["og_title"], "isPartOf": {"@id": SITE + "/#website"}},
                  crumbs("Explorer", p["path"])]
    elif page == "full-node":
        items += [{"@type": "TechArticle", "headline": p["og_title"], "url": url, "inLanguage": "en", "dateModified": modified,
                   "author": {"@type": "Person", "name": "Zarazi Sokani"}, "publisher": {"@id": SITE + "/#org"}, "image": OG,
                   "mainEntityOfPage": url, "about": ["full node", "blockchain validation", "Genoryn Krypton", "kryptond"]},
                  crumbs(p["crumb"], p["path"])]
    elif page == "news":
        items += [{"@type": "CollectionPage", "url": url, "name": p["og_title"], "description": p["og_desc"],
                   "inLanguage": "en", "isPartOf": {"@id": SITE + "/#website"}},
                  crumbs(p["crumb"], p["path"])]
    elif page == "articles":
        items += [{"@type": "CollectionPage", "url": url, "name": p["og_title"], "description": p["og_desc"], "inLanguage": "en",
                   "isPartOf": {"@id": SITE + "/#website"}, "mainEntity": {"@type": "ItemList", "itemListElement": [
                       {"@type": "ListItem", "position": i + 1, "url": SITE + a["path"], "name": a["og_title"]}
                       for i, a in enumerate(ARTICLES.values())]}},
                  crumbs(p["crumb"], p["path"])]
    elif page in ("agility", "evolution"):
        parent = ("Security audits", "/audits") if page == "evolution" else ("News", "/news")
        items += [{"@type": "TechArticle", "headline": p["og_title"], "description": p["og_desc"],
                   "url": url, "inLanguage": "en", "datePublished": p["published"], "dateModified": modified,
                   "author": {"@id": SITE + "/#org"}, "publisher": {"@id": SITE + "/#org"},
                   "image": SITE + "/assets/agility-cover.webp" if page == "agility" else OG,
                   "mainEntityOfPage": url, "isPartOf": {"@id": SITE + "/#website"}},
                  crumbs(p["crumb"], p["path"], parent)]
    elif page in PAGE_FAQ:
        items += [{"@type": "Article", "headline": p["og_title"], "description": p["og_desc"], "url": url, "inLanguage": "en",
                   "datePublished": p["published"], "dateModified": modified,
                   "author": {"@type": "Person", "name": "Zarazi Sokani"}, "publisher": {"@id": SITE + "/#org"},
                   "image": OG, "mainEntityOfPage": url, "isPartOf": {"@id": SITE + "/#website"},
                   **({"about": p["about"]} if "about" in p else {})},
                  faq(PAGE_FAQ[page]), crumbs(p["crumb"], p["path"], p.get("parent"))]
    elif "crumb" in p:
        kind = "Article" if p.get("type") == "article" else "WebPage"
        entry = {"@type": kind, "url": url, "name": p["og_title"], "isPartOf": {"@id": SITE + "/#website"},
                 "inLanguage": "en", "dateModified": modified}
        if kind == "Article":
            entry.update({"headline": p["og_title"], "author": {"@type": "Person", "name": "Zarazi Sokani"},
                          "publisher": {"@id": SITE + "/#org"}, "image": OG, "mainEntityOfPage": url})
        items += [entry, crumbs(p["crumb"], p["path"])]
    # Inside <script>, "</" could end the element early.
    return json.dumps({"@context": "https://schema.org", "@graph": items}, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/")


ENGLISH = "en"
PORTALS = {"/hub": "org", "/apps": "app", "/community": "community", "/live": "live", "/seed": "net",
           "/exchange": "exchange", "/swap": "trade"}


def local_url(path, lang):
    if path in PORTALS:
        origin = "https://genoryn." + PORTALS[path]
        return origin + ("/" if lang == "en" else f"/{lang}" + path)
    return SITE + (path if lang == "en" else f"/{lang}" + ("/" if path == "/" else path))


def alternates(page, langs):
    import i18n
    path = metadata(page)["path"]
    out = [f'<link rel="alternate" hreflang="{i18n.INFO[c]["lang"]}" href="{local_url(path, c)}">' for c in langs]
    return out + [f'<link rel="alternate" hreflang="x-default" href="{local_url(path, ENGLISH)}">']


def head(page, lang="en", langs=("en",)):
    import i18n
    p = metadata(page)
    url = local_url(p["path"], lang)
    poster = page == "agility"
    image = SITE + "/assets/agility-cover.webp" if poster else OG
    site_name = p["og_title"] if p["path"] in PORTALS else NAME
    if page in TRADING:
        site_name = "Genoryn " + TRADING[page]
    image_alt = p["og_title"] if poster else "Genoryn Krypton: quantum-resistant, private money"
    t = lambda s: s.replace("&", "&amp;").replace('"', "&quot;")
    return "\n".join([
        f'<link rel="canonical" href="{url}">',
        '<meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1">',
        '<meta name="author" content="Zarazi Sokani">',
        '<meta name="application-name" content="Genoryn Krypton">',
        '<meta name="theme-color" content="#000000" media="(prefers-color-scheme: dark)">',
        '<meta name="theme-color" content="#f5f5f5" media="(prefers-color-scheme: light)">',
        *alternates(page, langs),
        '<link rel="manifest" href="/site.webmanifest">',
        '<link rel="icon" href="/favicon.ico" sizes="any">',
        '<link rel="apple-touch-icon" href="/assets/apple-touch-icon.png">',
        f'<meta property="og:type" content="{p.get("type", "website")}">',
        f'<meta property="og:site_name" content="{t(site_name)}">',
        f'<meta property="og:locale" content="{i18n.INFO[lang]["og"]}">',
        *[f'<meta property="og:locale:alternate" content="{i18n.INFO[c]["og"]}">' for c in langs if c != lang],
        f'<meta property="og:url" content="{url}">',
        f'<meta property="og:title" content="{t(p["og_title"])}">',
        f'<meta property="og:description" content="{t(p["og_desc"])}">',
        f'<meta property="og:image" content="{image}">',
        f'<meta property="og:image:width" content="{1672 if poster else 1200}">',
        f'<meta property="og:image:height" content="{941 if poster else 630}">',
        f'<meta property="og:image:alt" content="{t(image_alt)}">',
        '<meta name="twitter:card" content="summary_large_image">',
        f'<meta name="twitter:title" content="{t(p["og_title"])}">',
        f'<meta name="twitter:description" content="{t(p["og_desc"])}">',
        f'<meta name="twitter:image" content="{image}">',
        f'<meta name="twitter:image:alt" content="{t(image_alt)}">',
        '<link rel="alternate" type="application/atom+xml" title="Genoryn Krypton releases" href="https://github.com/genoryn/genoryn/releases.atom">',
        f'<script type="application/ld+json">{graph(page, lang)}</script>',
    ])


_HERE = pathlib.Path(__file__).resolve().parent
# Read the first-party screenshots actually embedded in the assembled page, including
# shared galleries. Keep versioned filenames, dropping only the build cache query.
_PAGE_IMAGE = re.compile(r'<img\b[^>]*?\ssrc="(/assets/(?:shots/[a-zA-Z0-9._-]+|agility-cover)\.(?:png|webp|jpe?g))(?:\?[^"]*)?"')


def sitemap_images(path):
    dist = _HERE / "dist"
    page = dist / ("index.html" if path == "/" else path.lstrip("/") + ".html")
    images = ["/assets/og.png"] if path == "/" else []
    if page.is_file():
        images.extend(_PAGE_IMAGE.findall(page.read_text(encoding="utf-8")))
    return [img for img in dict.fromkeys(images) if (dist / img.lstrip("/")).is_file()]


def lastmod(key, lang="en"):
    """The day the page's own source last changed (search engines ignore a date that is always today)."""
    if key == QUICK:
        return max(lastmod("exchange", lang), lastmod("swap", lang))
    files = [_HERE / PAGES[key]["file"]]
    if lang != "en":
        files.append(_HERE / "locales" / lang / (key + ".json"))
    if key in ("faq", "quantum", "articles") or key in PAGE_FAQ:
        files.append(_HERE / "seo.py")
    if key == "articles":
        files += [_HERE / a["file"] for a in ARTICLES.values()]
    if key in ("updates", "home"):
        files.append(_HERE / "updates.py")
    t = max(f.stat().st_mtime for f in files if f.exists())
    return datetime.datetime.fromtimestamp(t, datetime.timezone.utc).date().isoformat()


def sitemap(langs=("en",), portal=None):
    """One sitemap per host. Never advertise the /swap and /exchange aliases on .io."""
    import i18n
    urls = ""
    for key in (*PAGES, QUICK):
        p = metadata(key)
        if PORTALS.get(p["path"]) != portal:
            continue
        origin = "https://genoryn." + portal if portal else SITE
        file_path = "/" + QUICK if key == QUICK else PAGES[key]["path"]
        imgs = "".join(f"<image:image><image:loc>{origin}{i}</image:loc></image:image>"
                       for i in sitemap_images(file_path))
        alts = "".join(f'<xhtml:link rel="alternate" hreflang="{i18n.INFO[c]["lang"]}" href="{local_url(p["path"], c)}"/>' for c in langs)
        alts += f'<xhtml:link rel="alternate" hreflang="x-default" href="{local_url(p["path"], ENGLISH)}"/>' if len(langs) > 1 else ""
        for c in langs:
            urls += (f"<url><loc>{local_url(p['path'], c)}</loc><lastmod>{lastmod(key, c)}</lastmod>"
                     f"<changefreq>{p['freq']}</changefreq><priority>{p['priority']}</priority>{alts}{imgs if c == 'en' else ''}</url>")
    return ('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" '
            'xmlns:xhtml="http://www.w3.org/1999/xhtml" '
            f'xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">{urls}</urlset>\n')


_BOTS = ["Googlebot", "Google-Extended", "Bingbot", "GPTBot", "OAI-SearchBot", "ChatGPT-User", "ClaudeBot",
         "Claude-SearchBot", "Claude-User", "PerplexityBot", "Perplexity-User", "Applebot", "Applebot-Extended",
         "DuckDuckBot", "YandexBot", "CCBot", "Meta-ExternalAgent", "Amazonbot", "cohere-ai", "MistralAI-User"]
ROBOTS = ("# Search engines and AI assistants are welcome. A plain-text summary for language models:\n"
          f"# {SITE}/llms.txt (and the full version at {SITE}/llms-full.txt)\n\n"
          + "".join(f"User-agent: {b}\n" for b in _BOTS)
          + "Allow: /\nDisallow: /v1/\nDisallow: /rpc\n\n"
          "User-agent: *\nAllow: /\nDisallow: /v1/\nDisallow: /rpc\n\n"
          f"Sitemap: {SITE}/sitemap.xml\n")

SECURITY_TXT = ("Contact: https://github.com/genoryn/genoryn/security/advisories/new\n"
                "Policy: https://github.com/genoryn/genoryn/blob/main/SECURITY.md\n"
                "Preferred-Languages: en\n"
                f"Canonical: {SITE}/.well-known/security.txt\n"
                "Expires: " + (datetime.date.today() + datetime.timedelta(days=365)).isoformat() + "T00:00:00Z\n")

MANIFEST = json.dumps({
    "name": NAME, "short_name": "Genoryn", "description": "Quantum-resistant, private money.",
    "start_url": "/", "display": "standalone", "background_color": "#000000", "theme_color": "#000000",
    "icons": [{"src": "/assets/icon-192.png", "sizes": "192x192", "type": "image/png"},
              {"src": "/assets/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable"}]}, indent=1)
