//! kryptond: the Genoryn Krypton full node.

mod guard;
mod history;
mod mempool;
mod netmap;
mod node;
mod portmap;
mod reach;
mod recovery;
mod rpc;
mod stats;
mod swapboard;
mod watcher;

use anyhow::{Context, Result};
use clap::Parser;
use krypton_core::Network;
use krypton_p2p::{Config, Net};
use krypton_store::Chain;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(test)]
mod tests {
    #[test]
    fn the_address_book_is_kept_for_the_next_start() {
        let d = std::env::temp_dir().join(format!("krypton-book-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("peers.txt");
        assert!(super::load_book(&f).is_empty(), "no file yet");
        super::save_book(
            &f,
            &["203.0.113.5:30333".into(), "198.51.100.7:30333".into()],
        );
        assert_eq!(
            super::load_book(&f),
            vec!["203.0.113.5:30333", "198.51.100.7:30333"]
        );
        // An empty book never replaces a full one.
        super::save_book(&f, &[]);
        assert_eq!(super::load_book(&f).len(), 2);
        // A huge file is read only so far.
        std::fs::write(&f, "203.0.113.9:30333\n".repeat(100_000)).unwrap();
        assert!(super::load_book(&f).len() <= 1000);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[derive(Parser, Debug)]
#[command(name = "kryptond", version, about = "Genoryn Krypton full node")]
struct Args {
    /// mainnet, testnet or devnet
    #[arg(long, default_value = "mainnet", env = "KRYPTON_NETWORK")]
    network: String,
    /// Data directory (default: ~/.genoryn-krypton/<network>)
    #[arg(long, env = "KRYPTON_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// P2P listen address (default 0.0.0.0:<network port>)
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Do not accept inbound peers
    #[arg(long)]
    no_listen: bool,
    /// Open the P2P port on the home router (NAT-PMP, then UPnP), so other nodes can connect
    /// to this node behind it. For a node at home; a server has its port open already.
    #[arg(long)]
    portmap: bool,
    /// Answer GET /v1/reach: try to connect back to the asking node and say whether that
    /// worked. For a public node behind a proxy that sets X-Real-IP to the client's address.
    #[arg(long)]
    reach: bool,
    /// API listen address (default 127.0.0.1:<network rpc port>)
    #[arg(long)]
    rpc: Option<SocketAddr>,
    /// Extra peers to connect to (host:port), repeatable
    #[arg(long = "peer")]
    peers: Vec<String>,
    /// Disable built-in seeds and disk peer caches. Explicit --peer targets still work.
    #[arg(long)]
    no_seeds: bool,
    #[arg(long, default_value_t = 8)]
    max_outbound: usize,
    #[arg(long, default_value_t = 64)]
    max_inbound: usize,
    /// Host names the API also answers to when a reverse proxy on this computer passes no
    /// X-Real-IP (better: let the proxy set X-Real-IP to the client's address)
    #[arg(long = "api-host", env = "KRYPTON_API_HOSTS", value_delimiter = ',')]
    api_hosts: Vec<String>,
    /// Browser extensions (Chrome extension ids, 32 letters a to p; repeatable or
    /// comma-separated) that may use this node's API from this computer: the Genoryn Krypton
    /// extension's wallet. Not given: any extension (each has a request budget of its own);
    /// `none`: no extension
    #[arg(
        long = "api-extension",
        env = "KRYPTON_API_EXTENSIONS",
        value_delimiter = ','
    )]
    api_extensions: Vec<String>,
}

pub fn default_data_dir(network: Network) -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join("GenorynKrypton"))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".genoryn-krypton")))
        .unwrap_or_else(|| PathBuf::from(".genoryn-krypton"));
    base.join(network.as_str())
}

/// DLLs load from the system folder only, not from the folder the node is started from or
/// the search path. The node loads no library of its own at run time; this keeps one that
/// a part of Windows asks for by name from being taken from such a folder.
#[cfg(windows)]
fn system_dlls_only() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(flags: u32) -> i32;
    }
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    // SAFETY: a plain Win32 call with a constant flag; it only changes the search order.
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    #[cfg(windows)]
    system_dlls_only();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,redb=warn".into()),
        )
        .init();
    let a = Args::parse();
    let network = Network::parse(&a.network).context("unknown network")?;
    let extensions = rpc::Extensions::parse(&a.api_extensions).map_err(anyhow::Error::msg)?;
    let _ = rpc::API_EXTENSIONS.set(extensions);
    let p = network.params();
    let dir = a
        .data_dir
        .clone()
        .unwrap_or_else(|| default_data_dir(network));
    tracing::info!(
        "{} node {} starting, data in {}",
        p.name,
        env!("CARGO_PKG_VERSION"),
        dir.display()
    );
    let trades = dir.join("swap-trades.json");
    let book = dir.join("peers.txt");
    let recovery = Arc::new(recovery::Book::new(&dir, p.magic));
    watcher::set_path(dir.join("swap-watch.json"));
    let chain = Arc::new(tokio::task::spawn_blocking(move || Chain::open(&dir, network)).await??);
    let tip = chain.tip();
    tracing::info!(height = tip.height(), tip = %hex::encode(tip.hash), genesis = %hex::encode(chain.genesis.hash()), "chain loaded");

    // The API first: a node whose port is taken ends here, before it dials anyone or asks the
    // router for anything.
    let rpc_addr = a
        .rpc
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], p.rpc_port)));
    let listener = tokio::net::TcpListener::bind(rpc_addr)
        .await
        .context("bind API")?;
    reach::ON.store(a.reach, std::sync::atomic::Ordering::Relaxed);

    let listen = if a.no_listen {
        None
    } else {
        Some(
            a.listen
                .unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], p.p2p_port))),
        )
    };
    let mut seeds: Vec<String> = a.peers.clone();
    if !a.no_seeds {
        seeds.extend(p.seeds.iter().map(|s| s.to_string()));
    }
    let (net, rx) = Net::start(Config {
        magic: p.magic,
        listen,
        seeds,
        max_outbound: a.max_outbound,
        max_inbound: a.max_inbound,
        // A home or an office has one address for all its computers: room for eight of them.
        max_per_ip: 8,
    });
    // Only for a node listening on this computer's network address (all of them, or one),
    // never on loopback: nobody outside could reach it there.
    if a.portmap
        && let Some(l) = listen
        && l.port() != 0
        && !l.ip().is_loopback()
    {
        tokio::spawn(portmap::run(l.port(), net.clone()));
    }
    // Keep retry candidates separate from the public GetAddr sample.
    let book_net = if !a.no_seeds {
        net.restore_recovery(recovery.read());
        net.restore_book(load_book(&book));
        let (n, f, r) = (net.clone(), book.clone(), recovery.clone());
        tokio::spawn(async move {
            let mut ticks = 0;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                ticks = (ticks + 1) % 10;
                let (n, f, r) = (n.clone(), f.clone(), r.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    r.checkpoint(&n);
                    if ticks == 0 {
                        save_book(&f, &n.persistent_book());
                    }
                })
                .await;
            }
        });
        Some((net.clone(), book, recovery))
    } else {
        None
    };
    let node = node::Node::new(chain, net, listen.map(|l| l.port()).unwrap_or(0));
    node.board.set_path(trades);
    let n2 = node.clone();
    tokio::spawn(async move { n2.run(rx).await });
    tokio::spawn(watcher::run(node.clone()));
    // The swap board is written in the background, never on the request that changed it.
    let n3 = node.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let n = n3.clone();
            let _ = tokio::task::spawn_blocking(move || n.board.flush()).await;
        }
    });
    let last = node.clone();

    let _ = rpc::API_HOSTS.set(
        a.api_hosts
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect(),
    );
    tracing::info!("API on http://{rpc_addr} (REST /v1, JSON-RPC /rpc, WebSocket /v1/ws)");
    axum::serve(
        listener,
        rpc::router(node).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        stop_signal().await;
        tracing::info!("shutting down");
        portmap::release().await;
        if let Some((n, f, r)) = &book_net {
            r.checkpoint(n);
            save_book(f, &n.persistent_book());
        }
        let n = last.clone();
        let _ = tokio::task::spawn_blocking(move || n.board.flush()).await;
        // Open subscriptions do not hold the node up for long.
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            tokio::task::block_in_place(|| last.board.flush());
            std::process::exit(0);
        });
    })
    .await?;
    Ok(())
}

/// The address book as the node left it: at most 1,000 lines of a small file, each checked
/// again as any peer's list is (public addresses on unprivileged ports, few per network).
fn load_book(f: &std::path::Path) -> Vec<String> {
    use std::io::Read;
    let mut s = String::new();
    if let Ok(file) = std::fs::File::open(f) {
        let _ = file.take(64 * 1024).read_to_string(&mut s);
    }
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(1000)
        .map(str::to_string)
        .collect()
}

/// Keeps the address book for the next start (replaced whole, never half written).
fn save_book(f: &std::path::Path, list: &[String]) {
    if list.is_empty() {
        return;
    }
    let _ = recovery::atomic_write(f, (list.join("\n") + "\n").as_bytes());
}

/// Ctrl-C, or (on Unix) the service manager's stop.
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
