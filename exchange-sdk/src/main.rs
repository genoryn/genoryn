#![forbid(unsafe_code)]

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use genoryn_exchange::config::Config;
use genoryn_exchange::secrets::{create_secret_file, read_secret};
use genoryn_exchange::service::{Service, brief, run_loop};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Parser)]
#[command(
    name = "genoryn-exchange",
    version,
    about = "GENORYN Exchange SDK (beta): deposits, withdrawals and payment proofs on your own node"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the deposit service and the local API
    Run {
        #[arg(long, default_value = "genoryn-exchange.toml")]
        config: PathBuf,
    },
    /// Write a config with safe defaults, a new exchange secret and a new API token (the
    /// secrets go to files next to the config and are never printed)
    Init {
        #[arg(long, default_value = "genoryn-exchange.toml")]
        config: PathBuf,
        /// mainnet, testnet or devnet
        #[arg(long, default_value = "mainnet")]
        network: String,
        /// Short name of the exchange (lowercase letters and digits)
        #[arg(long, default_value = "exchange")]
        exchange_id: String,
    },
    /// Check the config, the secrets and the connection to your node, then exit
    Check {
        #[arg(long, default_value = "genoryn-exchange.toml")]
        config: PathBuf,
    },
}

/// Wallet sync and proof verification recurse deeply (more so in debug builds); the 1 MiB
/// main-thread stack of Windows is not enough.
const STACK: usize = 32 << 20;

fn main() -> Result<()> {
    std::thread::Builder::new()
        .name("main".into())
        .stack_size(STACK)
        .spawn(real_main)?
        .join()
        .map_err(|_| anyhow::anyhow!("the main thread panicked"))?
}

fn real_main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,redb=warn".into()),
        )
        .init();
    match Cli::parse().cmd {
        Cmd::Init {
            config,
            network,
            exchange_id,
        } => init(&config, &network, &exchange_id),
        Cmd::Check { config } => check(&config),
        Cmd::Run { config } => run(&config),
    }
}

fn load(path: &Path) -> Result<Config> {
    let (cfg, warnings) = Config::load(path)?;
    for w in warnings {
        tracing::warn!("{w}");
    }
    Ok(cfg)
}

fn init(path: &Path, network: &str, exchange_id: &str) -> Result<()> {
    ensure!(
        !path.exists(),
        "{} exists already; it is not overwritten",
        path.display()
    );
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let net = krypton_core::Network::parse(network)
        .context("network must be mainnet, testnet or devnet")?;
    let c = Config {
        network: network.into(),
        node_url: format!("http://127.0.0.1:{}", net.params().rpc_port),
        exchange_id: exchange_id.into(),
        secret_file: Some("exchange-secret.key".into()),
        wallet_password_file: None,
        api: genoryn_exchange::config::ApiConfig {
            token_file: Some("api-token.txt".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut check = c.clone();
    check.resolve(dir);
    check.validate()?;
    create_secret_file(&dir.join("exchange-secret.key"))?;
    create_secret_file(&dir.join("api-token.txt"))?;
    let text = format!(
        "# GENORYN Exchange SDK configuration. See docs/README.md for every option.\n{}",
        toml::to_string_pretty(&c)?
    );
    std::fs::write(path, text)?;
    println!("wrote {}", path.display());
    println!(
        "wrote {} (keep it secret)",
        dir.join("exchange-secret.key").display()
    );
    println!(
        "wrote {} (keep it secret)",
        dir.join("api-token.txt").display()
    );
    println!(
        "next: set wallet_file, give the wallet password in {} (or wallet_password_file), then run: genoryn-exchange check --config {}",
        c.wallet_password_env,
        path.display()
    );
    Ok(())
}

fn check(path: &Path) -> Result<()> {
    let cfg = load(path)?;
    println!("config ok: {} on {}", cfg.exchange_id, cfg.network);
    read_secret(
        &cfg.api.token_env,
        cfg.api.token_file.as_deref(),
        "API token",
    )?;
    println!("API token found");
    let svc = Service::open(cfg)?;
    match svc.inspect() {
        Ok(v) => {
            println!(
                "database {}: {} deposits, {} withdrawals on record, {} index entries to repair",
                v["db_id"].as_str().unwrap_or("?"),
                v["database"]["deposits"],
                v["database"]["withdrawals"],
                v["database"]["repaired_index_entries"]
            );
            if let Some(why) = v["database_locked"].as_str() {
                println!("DATABASE IN DOUBT, nothing will be sent or credited: {why}");
            }
            println!(
                "synced to block {} (proven tip {}); {} payments not recorded yet; {} withdrawals queued",
                v["synced_height"],
                v["proven_height"],
                v["payments_not_yet_recorded"],
                v["queued_withdrawals"]
            );
            match v["gate"].as_str() {
                None => println!("crediting: allowed"),
                Some(g) => println!("crediting: NOT allowed now ({g})"),
            }
        }
        Err(e) => println!("the check failed, nothing would be credited: {}", brief(&e)),
    }
    println!("(check changes nothing: no credit, no withdrawal, no repair)");
    Ok(())
}

fn run(path: &Path) -> Result<()> {
    let cfg = load(path)?;
    let token = read_secret(
        &cfg.api.token_env,
        cfg.api.token_file.as_deref(),
        "API token",
    )?;
    let listen: std::net::SocketAddr = cfg.api.listen.parse()?;
    tracing::info!(
        "GENORYN Exchange SDK {} (beta) on {}; node {}",
        genoryn_exchange::service::VERSION,
        cfg.network,
        cfg.node_url
    );
    let svc = Arc::new(Service::open(cfg)?);
    let rep = svc.recover()?;
    tracing::info!(
        deposits = rep.deposits,
        withdrawals = rep.withdrawals,
        repaired = rep.repaired_index_entries,
        "database checked"
    );
    let app = genoryn_exchange::api::router(svc.clone(), token)?;
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (svc, stop) = (svc.clone(), stop.clone());
        std::thread::Builder::new()
            .name("cycle".into())
            .stack_size(STACK)
            .spawn(move || run_loop(&svc, &stop))?
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK)
        .build()?;
    let served = rt.block_on(async move {
        let l = tokio::net::TcpListener::bind(listen)
            .await
            .with_context(|| format!("cannot listen on {listen}"))?;
        tracing::info!("API on http://{listen}");
        axum::serve(l, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
                tracing::info!("stopping");
            })
            .await?;
        anyhow::Ok(())
    });
    stop.store(true, Ordering::Relaxed);
    let _ = worker.join();
    rt.shutdown_timeout(std::time::Duration::from_secs(5));
    served
}
