//! A bounded local retry list, independent of the sample sent to peers.
//! It contains public socket addresses only, never block data or credentials.
use krypton_p2p::Net;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 8192;

pub struct Book {
    path: PathBuf,
    network: [u8; 4],
    last: parking_lot::Mutex<Option<String>>,
}

impl Book {
    pub fn new(dir: &Path, network: [u8; 4]) -> Self {
        Self {
            path: dir.join("peer-recovery-v1.txt"),
            network,
            last: parking_lot::Mutex::new(None),
        }
    }
    fn header(&self) -> String {
        format!("gnr-p2p-v1 {}", hex::encode(self.network))
    }
    // The P2P layer reapplies public routing, diversity, age and capacity checks.
    pub fn read(&self) -> Vec<(String, u64)> {
        let mut s = String::new();
        let Ok(meta) = self.path.symlink_metadata() else {
            return Vec::new();
        };
        if !meta.is_file()
            || meta.len() > MAX_BYTES
            || std::fs::File::open(&self.path)
                .and_then(|f| f.take(MAX_BYTES + 1).read_to_string(&mut s))
                .is_err()
            || s.len() as u64 > MAX_BYTES
            || !s.ends_with('\n')
        {
            return Vec::new();
        }
        let mut lines = s.lines();
        if lines.next() != Some(self.header().as_str()) {
            return Vec::new();
        }
        *self.last.lock() = Some(s.clone());
        lines
            .take(64)
            .filter_map(|line| {
                let (stamp, addr) = line.split_once(' ')?;
                let socket = addr.parse::<std::net::SocketAddr>().ok()?;
                if !krypton_p2p::routable(socket.ip()) || socket.port() < 1024 {
                    return None;
                }
                Some((socket.to_string(), stamp.parse().ok()?))
            })
            .collect()
    }
    pub fn checkpoint(&self, net: &Net) {
        let mut last = self.last.lock();
        let mut peers = net.recovery_addrs();
        // An empty first observation cannot repair an unreadable or foreign book.
        if peers.is_empty() && last.is_none() {
            return;
        }
        peers.sort_unstable();
        let mut text = self.header() + "\n";
        for (addr, stamp) in peers {
            text.push_str(&format!("{stamp} {addr}\n"));
        }
        if last.as_ref() != Some(&text) && atomic_write(&self.path, text.as_bytes()).is_ok() {
            *last = Some(text);
        }
    }
}

// Random, exclusively-created files avoid following existing temp links.
// On an I/O failure the previous book remains usable.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{:016x}.tmp", rand::random::<u64>()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_local_file_is_network_specific_and_keeps_original_time() {
        let temp = tempfile::tempdir().unwrap();
        let book = Book::new(temp.path(), [1, 2, 3, 4]);
        assert!(book.read().is_empty());
        let valid = "1700000000 8.8.4.4:30333\n";
        let input = format!(
            "{}\n{valid}1 127.0.0.1:30333\n1 [::1]:30333\n0 example.org:30333\n0 8.8.8.8:443\n0 10.0.0.1:30333\nmalformed\n",
            book.header()
        );
        atomic_write(&book.path, input.as_bytes()).unwrap();
        assert_eq!(book.read(), vec![("8.8.4.4:30333".into(), 1700000000)]);
        assert!(Book::new(temp.path(), [1, 2, 3, 5]).read().is_empty());
        for bad in [input.trim_end().as_bytes(), &[0xff; 5], &[b' '; 8193]] {
            atomic_write(&book.path, bad).unwrap();
            assert!(book.read().is_empty());
        }
        let full = format!("{}\n{}", book.header(), valid.repeat(128));
        atomic_write(&book.path, full.as_bytes()).unwrap();
        assert_eq!(book.read().len(), 64);
    }
    #[test]
    fn failed_replace_does_not_clobber_an_existing_directory() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("original");
        std::fs::create_dir(&path).unwrap();
        assert!(atomic_write(&path, b"demo").is_err());
        assert!(path.is_dir());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}
