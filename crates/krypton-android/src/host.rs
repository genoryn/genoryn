//! App-private, durable storage and bounded HTTPS transport. No keys are logged.

use crate::telemetry::Telemetry;
use anyhow::{Context, Result, ensure};
use krypton_web::host::{Host, HttpRequest, HttpResponse};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_STORED: u64 = 64 << 20;
const MAX_HTTP: u32 = 24 << 20;

/// Only request compression on public chain reads, never wallet submissions.
fn compressed_read(method: &str, path: &str) -> bool {
    method == "GET"
        && (matches!(
            path,
            "/v1/compact" | "/v1/info" | "/v1/flyclient" | "/v1/mmrproof"
        ) || path.starts_with("/v1/header/")
            || path.starts_with("/v1/frontier/")
            || path.starts_with("/v1/subtree/"))
}

/// The wire limit is checked while receiving chunks. Check expanded bytes
/// independently, even if a peer returns concatenated gzip members.
fn decompress(bytes: &[u8], limit: u32) -> Result<Vec<u8>> {
    let mut decoded = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(u64::from(limit) + 1)
        .read_to_end(&mut decoded)
        .context("invalid compressed chain response")?;
    ensure!(
        decoded.len() <= limit as usize,
        "node response is too large"
    );
    Ok(decoded)
}

pub(crate) struct Store {
    root: PathBuf,
    // A second process must never overwrite an older wallet snapshot.
    _lease: File,
}

impl Store {
    pub(crate) fn open(data_dir: &Path) -> Result<Self> {
        ensure!(
            data_dir.is_absolute(),
            "wallet data directory must be absolute"
        );
        let root = data_dir.join("engine-v1");
        fs::create_dir_all(&root).context("create private wallet storage")?;
        ensure!(
            !fs::symlink_metadata(&root)?.file_type().is_symlink(),
            "wallet storage must not be a symlink"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        let root = root.canonicalize().context("open private wallet storage")?;
        let lease_path = root.join("engine.lock");
        reject_link(&lease_path)?;
        let mut opts = OpenOptions::new();
        opts.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let lease = opts.open(lease_path).context("open wallet storage lock")?;
        fs4::FileExt::try_lock(&lease)
            .map_err(|_| anyhow::anyhow!("wallet storage is already open"))?;
        Ok(Self {
            root,
            _lease: lease,
        })
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        ensure!(!key.is_empty() && key.len() <= 4096, "invalid storage key");
        // Logical keys are never interpreted as filesystem paths.
        Ok(self.root.join(format!(
            "{}.json",
            hex::encode(Sha256::digest(key.as_bytes()))
        )))
    }

    pub(crate) fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(key)?;
        reject_link(&path)?;
        let f = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("read wallet storage"),
        };
        ensure!(
            f.metadata()?.len() <= MAX_STORED,
            "wallet file is too large"
        );
        let mut bytes = Vec::new();
        f.take(MAX_STORED + 1)
            .read_to_end(&mut bytes)
            .context("read wallet storage")?;
        ensure!(bytes.len() as u64 <= MAX_STORED, "wallet file is too large");
        Ok(Some(bytes))
    }

    pub(crate) fn set(&self, key: &str, value: &[u8]) -> Result<()> {
        ensure!(value.len() as u64 <= MAX_STORED, "wallet file is too large");
        let dest = self.path(key)?;
        reject_link(&dest)?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".write-")
            .tempfile_in(&self.root)
            .context("create wallet storage transaction")?;
        tmp.write_all(value).context("write wallet storage")?;
        tmp.as_file().sync_all().context("flush wallet storage")?;
        // Atomic replacement; never remove the previous file before installing its successor.
        tmp.persist(&dest)
            .map_err(|e| e.error)
            .context("commit wallet storage")?;
        self.sync_directory()
    }

    pub(crate) fn delete(&self, key: &str) -> Result<()> {
        let path = self.path(key)?;
        reject_link(&path)?;
        match fs::remove_file(path) {
            Ok(()) => self.sync_directory(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("remove wallet storage entry"),
        }
    }

    fn sync_directory(&self) -> Result<()> {
        #[cfg(unix)]
        File::open(&self.root)?
            .sync_all()
            .context("flush wallet storage directory")?;
        Ok(())
    }
}

fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) => ensure!(
            m.is_file() && !m.file_type().is_symlink(),
            "wallet storage entry must be a regular file"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e).context("inspect wallet storage"),
    }
    Ok(())
}

pub(crate) struct AndroidHost {
    store: Store,
    client: reqwest::Client,
    pub(crate) telemetry: Arc<Telemetry>,
}

impl AndroidHost {
    pub(crate) fn new(data_dir: &Path) -> Result<Self> {
        let store = Store::open(data_dir)?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .user_agent(if cfg!(target_os = "ios") {
                concat!("Genoryn-iOS/", env!("CARGO_PKG_VERSION"))
            } else {
                concat!("Genoryn-Android/", env!("CARGO_PKG_VERSION"))
            })
            .build()
            .context("initialize secure network client")?;
        Ok(Self {
            store,
            client,
            telemetry: Arc::new(Telemetry::default()),
        })
    }
}

impl Host for AndroidHost {
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
        ensure!(
            krypton_web::request_ok(&req.url),
            "only HTTPS or loopback nodes are allowed"
        );
        ensure!(
            matches!(req.method.as_str(), "GET" | "POST"),
            "unsupported network method"
        );
        ensure!(
            req.max_bytes > 0 && req.max_bytes <= MAX_HTTP,
            "invalid network response limit"
        );
        ensure!(
            req.body
                .as_ref()
                .is_none_or(|b| b.len() <= MAX_HTTP as usize),
            "network request is too large"
        );
        let url = reqwest::Url::parse(&req.url)?;
        let compact = url.path() == "/v1/compact";
        let allow_gzip = compressed_read(&req.method, url.path());
        let activity = self.telemetry.request(compact);
        let timeout = Duration::from_millis(u64::from(req.timeout_ms.clamp(1, 120_000)));
        let mut builder = self
            .client
            .request(req.method.parse()?, url)
            .timeout(timeout);
        if allow_gzip {
            builder = builder.header(reqwest::header::ACCEPT_ENCODING, "gzip");
        }
        for (k, v) in req.headers {
            ensure!(
                k.eq_ignore_ascii_case("content-type") || k.eq_ignore_ascii_case("accept"),
                "unsupported network header"
            );
            builder = builder.header(k, v);
        }
        if let Some(body) = req.body {
            builder = builder.body(body);
        }
        let mut response = builder
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("node request failed"))?;
        ensure!(
            !response.status().is_redirection(),
            "node redirects are refused"
        );
        ensure!(
            response
                .content_length()
                .is_none_or(|n| n <= u64::from(req.max_bytes)),
            "node response is too large"
        );
        let status = response.status().as_u16();
        let mut encoding = response
            .headers()
            .get_all(reqwest::header::CONTENT_ENCODING)
            .iter();
        let compressed = match encoding.next() {
            None => false,
            Some(v) if v.as_bytes().eq_ignore_ascii_case(b"identity") => false,
            Some(v) if allow_gzip && v.as_bytes().eq_ignore_ascii_case(b"gzip") => true,
            _ => anyhow::bail!("unsupported node encoding"),
        };
        ensure!(encoding.next().is_none(), "unsupported node encoding");
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("node response interrupted"))?
        {
            ensure!(
                chunk.len() <= (req.max_bytes as usize).saturating_sub(body.len()),
                "node response is too large"
            );
            activity.received(chunk.len());
            body.extend_from_slice(&chunk);
        }
        if compressed {
            body = decompress(&body, req.max_bytes)?;
        }
        Ok(HttpResponse { status, body })
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.store.get(key)
    }
    async fn set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.store.set(key, value)?;
        if key.contains("/wallet/") {
            self.telemetry.persisted();
        }
        Ok(())
    }
    async fn delete(&self, key: &str) -> Result<()> {
        self.store.delete(key)
    }
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    }
    async fn sleep(&self, ms: u32) {
        tokio::time::sleep(Duration::from_millis(u64::from(ms))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_chain_data_is_decompressed_only_within_the_request_limit() {
        assert!(compressed_read("GET", "/v1/compact"));
        assert!(compressed_read("GET", "/v1/flyclient"));
        assert!(!compressed_read("POST", "/v1/tx"));
        assert!(!compressed_read("GET", "/v1/address/example"));
        let source = vec![42; 2048];
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(&source).unwrap();
        let body = gzip.finish().unwrap();
        assert_eq!(decompress(&body, 2048).unwrap(), source);
        assert!(decompress(&body, 2047).is_err());
        assert!(decompress(&[body.as_slice(), body.as_slice()].concat(), 2048).is_err());
        assert!(decompress(&body[..body.len() - 1], 2048).is_err());
    }

    #[test]
    fn opaque_keys_cannot_escape_and_writes_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        for key in [
            "mainnet/wallet/abc",
            "../../outside",
            "C:\\outside",
            "/absolute",
            "mainnet\\wallet\\abc",
        ] {
            let p = s.path(key).unwrap();
            assert_eq!(p.parent(), Some(s.root.as_path()));
            assert_eq!(p.file_name().unwrap().len(), 69);
            s.set(key, key.as_bytes()).unwrap();
        }
        s.set("mainnet/wallet/abc", b"first").unwrap();
        s.set("mainnet/wallet/abc", b"replacement").unwrap();
        assert!(Store::open(dir.path()).is_err());
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(
            s.get("mainnet/wallet/abc").unwrap().unwrap(),
            b"replacement"
        );
        assert_eq!(s.get("../../outside").unwrap().unwrap(), b"../../outside");
        s.delete("mainnet/wallet/abc").unwrap();
        assert!(s.get("mainnet/wallet/abc").unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        let external = dir.path().join("other");
        fs::write(&external, b"untouched").unwrap();
        std::os::unix::fs::symlink(&external, s.path("wallet").unwrap()).unwrap();
        assert!(s.get("wallet").is_err());
        assert!(s.set("wallet", b"changed").is_err());
        assert!(s.delete("wallet").is_err());
        assert_eq!(fs::read(external).unwrap(), b"untouched");
    }

    #[tokio::test]
    async fn redirects_and_oversized_responses_are_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for reply in [
            "HTTP/1.1 302 Found\r\nLocation: http://example.invalid/\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 8192\r\n\r\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let host = AndroidHost::new(dir.path()).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0; 2048];
                let _ = stream.read(&mut buf).await;
                stream.write_all(reply.as_bytes()).await.unwrap();
            });
            assert!(
                host.http(HttpRequest {
                    method: "GET".into(),
                    url: format!("http://{addr}/"),
                    headers: vec![],
                    body: None,
                    timeout_ms: 1000,
                    max_bytes: 1024,
                })
                .await
                .is_err()
            );
            server.await.unwrap();
        }
    }
}
