//! GENORYN Exchange SDK (beta).
//!
//! Runs on an exchange's own servers, next to the exchange's own `kryptond` node and its own
//! wallet. It credits deposits by memo reference after N confirmations (fail-closed, with
//! reorganisation handling), sends withdrawals with payment proofs, verifies customers'
//! payment proofs, and offers an optional off-chain sender check. GENORYN itself is not
//! changed in any way: wallets, nodes and consensus are untouched, and the SDK talks to no
//! server but the node the exchange configures.

#![forbid(unsafe_code)]

pub mod api;
pub mod challenge;
pub mod config;
pub mod db;
pub mod deposits;
pub mod node;
pub mod perms;
pub mod reference;
pub mod secrets;
pub mod service;

pub use config::Config;
pub use service::Service;
