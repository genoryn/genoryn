//! What the engine needs from where it runs: the network, a key-value store and the clock.
//! The browser extension implements it in JavaScript (`fetch`, `chrome.storage.local`); native
//! tests implement it with an HTTP client and memory, so the same engine runs in both.

use anyhow::Result;
use std::future::Future;

/// One HTTP request. Only `https://` URLs, or `http://` to this computer, are sent.
#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// The request is given up after this many milliseconds.
    pub timeout_ms: u32,
    /// The largest answer read, in bytes; a longer one is an error.
    pub max_bytes: u32,
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// The engine runs on one thread (the extension's service worker), so nothing here is `Send`.
pub trait Host {
    fn http(&self, req: HttpRequest) -> impl Future<Output = Result<HttpResponse>>;
    fn get(&self, key: &str) -> impl Future<Output = Result<Option<Vec<u8>>>>;
    fn set(&self, key: &str, value: &[u8]) -> impl Future<Output = Result<()>>;
    fn delete(&self, key: &str) -> impl Future<Output = Result<()>>;
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// Resolves after `ms` milliseconds (a payment that merges notes waits for blocks).
    fn sleep(&self, ms: u32) -> impl Future<Output = ()>;
}
