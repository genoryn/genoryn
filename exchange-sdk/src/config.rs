//! The SDK's own configuration file (TOML). Every field has a safe default; unknown fields
//! are refused so a typo cannot silently fall back to a default.

use anyhow::{Context, Result, bail, ensure};
use krypton_core::Network;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

pub const DEFAULT_NODE_URL: &str = "http://127.0.0.1:30334";
pub const DEFAULT_API_LISTEN: &str = "127.0.0.1:30360";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// mainnet, testnet or devnet. The wallet and the node must be on the same network.
    pub network: String,
    /// The exchange's own node. Loopback by default; hosts outside this computer and its
    /// private network are refused unless `allow_remote_node` is set.
    pub node_url: String,
    pub allow_remote_node: bool,
    /// The HTTP client would send the node traffic through a proxy named in the
    /// environment (HTTP_PROXY and the like); that is refused unless this is set.
    pub allow_proxy_env: bool,
    /// Short name of the exchange (lowercase letters and digits), bound into challenges.
    pub exchange_id: String,
    pub wallet_file: PathBuf,
    /// The wallet password is read from this environment variable, else from
    /// `wallet_password_file`. It is never written to a log.
    pub wallet_password_env: String,
    pub wallet_password_file: Option<PathBuf>,
    /// The SDK's database and lock file live here.
    pub data_dir: PathBuf,
    /// The exchange's own secret (at least 32 characters) that authenticates challenges:
    /// from this environment variable, else from `secret_file`.
    pub secret_env: String,
    pub secret_file: Option<PathBuf>,
    pub deposits: DepositConfig,
    pub withdrawals: WithdrawalConfig,
    pub challenges: ChallengeConfig,
    pub api: ApiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DepositConfig {
    /// Blocks (the deposit's own included) before a deposit is credited.
    pub confirmations: u64,
    /// After crediting, a deposit's block is re-checked for this many more blocks.
    pub reorg_watch_blocks: u64,
    pub poll_secs: u64,
    /// Nothing is credited while the node has fewer peers than this.
    pub min_peers: usize,
    /// Nothing is credited while the node is more blocks than this behind its peers: the
    /// median of its peers' heights, or the highest height a peer claims once the proven
    /// tip has not moved for `behind_grace_secs` (one peer alone cannot stall crediting).
    pub max_behind_blocks: u64,
    pub behind_grace_secs: u64,
    /// Nothing is credited while the tip is older than this (0: no limit).
    pub max_tip_age_secs: u64,
    /// Smaller payments (in krypton, 1 GNR = 100,000,000) are recorded as dust, never credited.
    pub min_amount: u64,
    /// Deposit references start with this (letters and digits, at most 8).
    pub reference_prefix: String,
    /// New deposits taken in per cycle; the rest follow in the next cycles.
    pub max_new_per_cycle: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WithdrawalConfig {
    /// Fee per withdrawal in krypton; 0 takes the own node's estimate.
    pub fee: u64,
    /// Largest single withdrawal in krypton (default 1,000 GNR; 0 explicitly: no limit).
    pub max_amount: u64,
    pub max_queue: usize,
    pub max_per_cycle: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChallengeConfig {
    pub enabled: bool,
    pub ttl_secs: u64,
    /// The payment must carry at least this much (krypton).
    pub min_amount: u64,
    pub min_confirmations: u64,
    /// Open challenges kept at most.
    pub max_open: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiConfig {
    pub listen: String,
    /// Listening on anything but loopback must be asked for explicitly.
    pub allow_non_loopback: bool,
    pub token_env: String,
    pub token_file: Option<PathBuf>,
    pub max_body_bytes: usize,
    pub rate_per_sec: u32,
    pub rate_burst: u32,
    pub request_timeout_secs: u64,
    /// Requests that ask the node to verify a proof, run at the same time at most.
    pub max_heavy: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            network: "mainnet".into(),
            node_url: DEFAULT_NODE_URL.into(),
            allow_remote_node: false,
            allow_proxy_env: false,
            exchange_id: "exchange".into(),
            wallet_file: "exchange.wallet".into(),
            wallet_password_env: "GENORYN_EXCHANGE_WALLET_PASSWORD".into(),
            wallet_password_file: None,
            data_dir: "genoryn-exchange-data".into(),
            secret_env: "GENORYN_EXCHANGE_SECRET".into(),
            secret_file: None,
            deposits: DepositConfig::default(),
            withdrawals: WithdrawalConfig::default(),
            challenges: ChallengeConfig::default(),
            api: ApiConfig::default(),
        }
    }
}

impl Default for DepositConfig {
    fn default() -> Self {
        Self {
            confirmations: 10,
            reorg_watch_blocks: 100,
            poll_secs: 15,
            min_peers: 1,
            max_behind_blocks: 0,
            behind_grace_secs: 600,
            max_tip_age_secs: 7200,
            min_amount: 1,
            reference_prefix: "GX".into(),
            max_new_per_cycle: 5000,
        }
    }
}

impl Default for WithdrawalConfig {
    fn default() -> Self {
        Self {
            fee: 0,
            max_amount: 1_000 * krypton_core::emission::COIN,
            max_queue: 1000,
            max_per_cycle: 4,
        }
    }
}

impl Default for ChallengeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ttl_secs: 1800,
            min_amount: 1,
            min_confirmations: 1,
            max_open: 10_000,
        }
    }
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            listen: DEFAULT_API_LISTEN.into(),
            allow_non_loopback: false,
            token_env: "GENORYN_EXCHANGE_API_TOKEN".into(),
            token_file: None,
            max_body_bytes: 16 * 1024,
            rate_per_sec: 20,
            rate_burst: 50,
            request_timeout_secs: 120,
            max_heavy: 2,
        }
    }
}

impl Config {
    /// Reads and checks a config file; relative paths are taken from the file's folder.
    /// Returns the config and the warnings the operator must see.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>)> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read config {}", path.display()))?;
        ensure!(text.len() <= 256 * 1024, "config file too large");
        let mut c: Config = toml::from_str(&text).context("invalid config file")?;
        let base = path.parent().unwrap_or(Path::new("."));
        c.resolve(base);
        let w = c.validate()?;
        Ok((c, w))
    }

    pub fn resolve(&mut self, base: &Path) {
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        fix(&mut self.wallet_file);
        fix(&mut self.data_dir);
        for p in [
            &mut self.wallet_password_file,
            &mut self.secret_file,
            &mut self.api.token_file,
        ]
        .into_iter()
        .flatten()
        {
            fix(p);
        }
    }

    pub fn network(&self) -> Result<Network> {
        Network::parse(&self.network).context("network must be mainnet, testnet or devnet")
    }

    /// Checks every value; returns warnings for allowed but risky choices.
    pub fn validate(&self) -> Result<Vec<String>> {
        let mut warn = Vec::new();
        let net = self.network()?;
        warn.extend(check_node_url(&self.node_url, self.allow_remote_node)?);
        ensure!(
            !self.exchange_id.is_empty()
                && self.exchange_id.len() <= 16
                && self
                    .exchange_id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
            "exchange_id: 1 to 16 lowercase letters or digits"
        );
        let d = &self.deposits;
        ensure!(
            (1..=10_000).contains(&d.confirmations),
            "deposits.confirmations must be 1 to 10000"
        );
        if net == Network::Mainnet && d.confirmations < 10 {
            warn.push(format!(
                "deposits.confirmations = {} is below the recommended 10 for mainnet",
                d.confirmations
            ));
        }
        ensure!(
            d.reorg_watch_blocks <= 100_000,
            "deposits.reorg_watch_blocks at most 100000"
        );
        ensure!(
            (1..=3600).contains(&d.poll_secs),
            "deposits.poll_secs must be 1 to 3600"
        );
        if d.min_peers == 0 {
            warn.push("deposits.min_peers = 0: a node without peers cannot know it is behind; use only for tests".into());
        }
        ensure!(d.min_amount >= 1, "deposits.min_amount must be at least 1");
        ensure!(
            !d.reference_prefix.is_empty()
                && d.reference_prefix.len() <= 8
                && d.reference_prefix
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
            "deposits.reference_prefix: 1 to 8 uppercase letters or digits"
        );
        ensure!(
            (1..=100_000).contains(&d.max_new_per_cycle),
            "deposits.max_new_per_cycle must be 1 to 100000"
        );
        ensure!(
            (60..=86_400).contains(&d.behind_grace_secs),
            "deposits.behind_grace_secs must be 60 to 86400"
        );
        let w = &self.withdrawals;
        if w.max_amount == 0 {
            warn.push("withdrawals.max_amount = 0: no limit on a single withdrawal".into());
        }
        ensure!(
            w.fee == 0
                || (krypton_wallet_core::MIN_FEE..=krypton_wallet_core::MAX_FEE).contains(&w.fee),
            "withdrawals.fee must be 0 (node estimate) or between {} and {}",
            krypton_wallet_core::MIN_FEE,
            krypton_wallet_core::MAX_FEE
        );
        ensure!(
            (1..=100_000).contains(&w.max_queue),
            "withdrawals.max_queue must be 1 to 100000"
        );
        ensure!(
            (1..=64).contains(&w.max_per_cycle),
            "withdrawals.max_per_cycle must be 1 to 64"
        );
        let ch = &self.challenges;
        ensure!(
            (60..=86_400).contains(&ch.ttl_secs),
            "challenges.ttl_secs must be 60 to 86400"
        );
        ensure!(
            ch.min_amount >= 1,
            "challenges.min_amount must be at least 1"
        );
        ensure!(
            ch.min_confirmations >= 1,
            "challenges.min_confirmations must be at least 1 (a payment in the mempool is not final)"
        );
        ensure!(
            (1..=1_000_000).contains(&ch.max_open),
            "challenges.max_open must be 1 to 1000000"
        );
        let a = &self.api;
        let listen: SocketAddr = a
            .listen
            .parse()
            .context("api.listen must be an IP address and port, e.g. 127.0.0.1:30360")?;
        if !listen.ip().is_loopback() {
            ensure!(
                a.allow_non_loopback,
                "api.listen {} is not loopback; set api.allow_non_loopback = true to allow it",
                a.listen
            );
            warn.push(format!(
                "the API listens on {}, not only on this computer: keep it behind a firewall and TLS",
                a.listen
            ));
        }
        ensure!(
            (1024..=1024 * 1024).contains(&a.max_body_bytes),
            "api.max_body_bytes must be 1024 to 1048576"
        );
        ensure!(
            (1..=10_000).contains(&a.rate_per_sec) && a.rate_burst >= 1,
            "api.rate_per_sec must be 1 to 10000 and api.rate_burst at least 1"
        );
        ensure!(
            (1..=600).contains(&a.request_timeout_secs),
            "api.request_timeout_secs must be 1 to 600"
        );
        ensure!(
            (1..=64).contains(&a.max_heavy),
            "api.max_heavy must be 1 to 64"
        );
        Ok(warn)
    }
}

/// Where a node may be. Loopback and private networks are the exchange's own; anything else
/// only when allowed, with a warning. genoryn.io is never a node of an exchange.
pub fn check_node_url(s: &str, allow_remote: bool) -> Result<Vec<String>> {
    let u = url::Url::parse(s).context("node_url is not a valid URL")?;
    ensure!(
        matches!(u.scheme(), "http" | "https"),
        "node_url must start with http:// or https://"
    );
    ensure!(
        u.username().is_empty() && u.password().is_none(),
        "node_url must not contain a user name or password"
    );
    ensure!(
        u.query().is_none() && u.fragment().is_none(),
        "node_url must not have a query or fragment"
    );
    let host = u.host().context("node_url has no host")?;
    let local = match host {
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            if d == "genoryn.io" || d.ends_with(".genoryn.io") {
                bail!(
                    "node_url points to genoryn.io: the SDK uses only the exchange's own node, never a shared one"
                );
            }
            d == "localhost"
        }
        url::Host::Ipv4(ip) => private_ip(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => private_ip(IpAddr::V6(ip)),
    };
    if local {
        return Ok(vec![]);
    }
    ensure!(
        allow_remote,
        "node_url {s} is not on this computer or a private network; run your own node, or set allow_remote_node = true if this is your own node elsewhere"
    );
    Ok(vec![format!(
        "node_url {s} is outside this computer and its private network: it must be the exchange's own node (never a public or shared one); use https"
    )])
}

/// Proxy variables the HTTP client would follow, among those `set` says are set.
pub fn proxy_vars(set: impl Fn(&str) -> bool) -> Vec<&'static str> {
    [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .into_iter()
    .filter(|k| set(k))
    .collect()
}

/// Loopback, RFC 1918, link-local and IPv6 unique-local addresses.
pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return private_ip(IpAddr::V4(m));
            }
            let s = v.segments()[0];
            v.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_url_policy() {
        for ok in [
            "http://127.0.0.1:30334",
            "http://localhost:30334/",
            "http://10.1.2.3:30334",
            "http://192.168.1.5:30334",
            "http://172.16.0.9:30334",
            "http://[::1]:30334",
            "http://[fd00::5]:30334",
        ] {
            assert!(check_node_url(ok, false).unwrap().is_empty(), "{ok}");
        }
        for bad in [
            "http://8.8.8.8:30334",
            "http://example.com:30334",
            "http://172.32.0.1:30334",
            "http://[2001:db8::1]:30334",
            "http://127.0.0.1.evil.example/",
        ] {
            assert!(check_node_url(bad, false).is_err(), "{bad}");
            assert_eq!(check_node_url(bad, true).unwrap().len(), 1, "{bad}");
        }
        for never in [
            "https://genoryn.io",
            "https://seed.genoryn.io:30334",
            "https://GENORYN.IO.",
        ] {
            assert!(check_node_url(never, true).is_err(), "{never}");
        }
        assert!(check_node_url("http://u:p@127.0.0.1:30334", false).is_err());
        assert!(check_node_url("http://127.0.0.1:1@evil.example/", true).is_err());
        assert!(check_node_url("ftp://127.0.0.1", false).is_err());
        assert!(check_node_url("http://127.0.0.1:30334/?x=1", false).is_err());
    }

    #[test]
    fn proxy_variables_are_noticed() {
        assert!(proxy_vars(|_| false).is_empty());
        assert_eq!(proxy_vars(|k| k == "https_proxy"), ["https_proxy"]);
        assert_eq!(proxy_vars(|_| true).len(), 6);
    }

    #[test]
    fn defaults_are_safe_and_valid() {
        let c = Config::default();
        let w = c.validate().unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.node_url, DEFAULT_NODE_URL);
        assert_eq!(c.deposits.confirmations, 10);
        assert!(c.api.listen.starts_with("127.0.0.1:"));
        assert!(!c.allow_remote_node && !c.api.allow_non_loopback);
    }

    #[test]
    fn risky_values_are_refused_or_warned() {
        let mut c = Config {
            api: ApiConfig {
                listen: "0.0.0.0:30360".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(c.validate().is_err());
        c.api.allow_non_loopback = true;
        assert_eq!(c.validate().unwrap().len(), 1);
        let mut c = Config::default();
        c.deposits.confirmations = 3;
        assert_eq!(c.validate().unwrap().len(), 1);
        c.deposits.confirmations = 0;
        assert!(c.validate().is_err());
        let c = Config {
            exchange_id: "My-Exchange".into(),
            ..Default::default()
        };
        assert!(c.validate().is_err());
        let mut c = Config::default();
        c.challenges.min_confirmations = 0;
        assert!(c.validate().is_err());
        assert!(toml::from_str::<Config>("node_urll = \"x\"").is_err());
    }

    #[test]
    fn example_config_is_the_defaults() {
        let text = include_str!("../genoryn-exchange.example.toml");
        let c: Config = toml::from_str(text).unwrap();
        assert!(c.validate().unwrap().is_empty());
        let d = Config::default();
        assert_eq!(
            (
                c.node_url.as_str(),
                c.deposits.confirmations,
                c.api.listen.as_str()
            ),
            (
                d.node_url.as_str(),
                d.deposits.confirmations,
                d.api.listen.as_str()
            )
        );
        assert_eq!(
            serde_json::to_value(&c.deposits).unwrap(),
            serde_json::to_value(&d.deposits).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&c.challenges).unwrap(),
            serde_json::to_value(&d.challenges).unwrap()
        );
    }

    #[test]
    fn relative_paths_follow_the_config_file() {
        let mut c: Config = toml::from_str(
            "wallet_file = \"w.wallet\"\nsecret_file = \"s.key\"\n[api]\ntoken_file = \"t\"",
        )
        .unwrap();
        c.resolve(Path::new("/srv/gx"));
        assert_eq!(c.wallet_file, Path::new("/srv/gx").join("w.wallet"));
        assert_eq!(c.secret_file.unwrap(), Path::new("/srv/gx").join("s.key"));
        assert_eq!(c.api.token_file.unwrap(), Path::new("/srv/gx").join("t"));
    }
}
