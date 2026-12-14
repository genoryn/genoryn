//! Local activity counters, readable while the engine verifies on its own thread.
//! No URLs, addresses, balances, bodies or keys are retained here. Download counters
//! are deliberately separate from the wallet's authenticated `synced_height`.
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct Telemetry {
    requests: AtomicU64,
    bytes: AtomicU64,
    compact_requests: AtomicU64,
    compact_bytes: AtomicU64,
    inflight: AtomicU64,
    activity: AtomicU64,
    persisted: AtomicU64,
    rounds: AtomicU64,
    active: AtomicBool,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

impl Telemetry {
    pub(crate) fn request(&self, compact: bool) -> Request<'_> {
        self.requests.fetch_add(1, Relaxed);
        self.inflight.fetch_add(1, Relaxed);
        self.activity.store(now_ms(), Relaxed);
        if compact {
            self.compact_requests.fetch_add(1, Relaxed);
        }
        Request {
            counters: self,
            compact,
        }
    }

    pub(crate) fn round(&self) -> Option<Round<'_>> {
        self.active
            .compare_exchange(false, true, Relaxed, Relaxed)
            .ok()?;
        Some(Round(self))
    }

    pub(crate) fn completed(&self) {
        self.rounds.fetch_add(1, Relaxed);
    }

    pub(crate) fn persisted(&self) {
        self.persisted.store(now_ms(), Relaxed);
    }

    pub(crate) fn snapshot(&self) -> Value {
        let active = self.active.load(Relaxed);
        let inflight = self.inflight.load(Relaxed);
        let bytes = self.bytes.load(Relaxed);
        let phase = if inflight > 0 {
            if bytes == 0 {
                "connecting"
            } else {
                "downloading"
            }
        } else if active {
            "verifying"
        } else {
            "idle"
        };
        json!({
            "mode": "light", "phase": phase, "round_active": active,
            "session_requests": self.requests.load(Relaxed), "session_bytes": bytes,
            "compact_requests": self.compact_requests.load(Relaxed),
            "compact_bytes": self.compact_bytes.load(Relaxed),
            "inflight_requests": inflight, "last_activity_ms": self.activity.load(Relaxed),
            "completed_rounds": self.rounds.load(Relaxed),
            "last_persist_ms": self.persisted.load(Relaxed),
        })
    }
}

pub(crate) struct Request<'a> {
    counters: &'a Telemetry,
    compact: bool,
}

impl Request<'_> {
    pub(crate) fn received(&self, size: usize) {
        self.counters.bytes.fetch_add(size as u64, Relaxed);
        if self.compact {
            self.counters.compact_bytes.fetch_add(size as u64, Relaxed);
        }
        self.counters.activity.store(now_ms(), Relaxed);
    }
}

impl Drop for Request<'_> {
    fn drop(&mut self) {
        self.counters.inflight.fetch_sub(1, Relaxed);
    }
}

pub(crate) struct Round<'a>(&'a Telemetry);
impl Drop for Round<'_> {
    fn drop(&mut self) {
        self.0.active.store(false, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_is_real_and_never_claims_verified_height() {
        let t = Telemetry::default();
        assert_eq!(t.snapshot()["phase"], "idle");
        let round = t.round().unwrap();
        assert!(t.round().is_none());
        let request = t.request(true);
        assert_eq!(t.snapshot()["phase"], "connecting");
        request.received(4096);
        assert_eq!(t.snapshot()["phase"], "downloading");
        assert_eq!(t.snapshot()["compact_bytes"], 4096);
        drop(request);
        assert_eq!(t.snapshot()["phase"], "verifying");
        t.persisted();
        t.completed();
        drop(round);
        let s = t.snapshot();
        assert_eq!(s["phase"], "idle");
        assert_eq!(s["session_requests"], 1);
        assert_eq!(s["completed_rounds"], 1);
        assert!(s.get("synced_height").is_none());
        assert!(s["last_persist_ms"].as_u64().unwrap() > 0);
    }
}
