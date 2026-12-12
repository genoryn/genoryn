//! What the Exchange needs from the wallet engine ([`crate::exchange::ExchangeWallet`]).

use crate::Engine;
use crate::exchange::{ExchangeWallet, MASK, split_secret, with_secret};
use crate::host::Host;
use crate::node::{Chunk, Node};
use anyhow::{Context, Result};
use krypton_core::types::Transaction;
use krypton_core::{Hash32, Network};
use krypton_crypto::field::Digest;
use krypton_wallet_core::Wallet;

impl<H: Host> ExchangeWallet for Engine<H> {
    type H = H;

    fn host(&self) -> &H {
        &self.host
    }

    fn network(&self) -> Network {
        self.network
    }

    fn wallet_id(&self) -> Option<String> {
        let id = self.active_id();
        (self.st.borrow().open.contains_key(&id) && !self.expired(&id)).then_some(id)
    }

    fn has_wallets(&self) -> bool {
        !self.st.borrow().reg.wallets.is_empty()
    }

    fn with_wallet<T>(&self, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
        self.check_open()?;
        let mut st = self.st.borrow_mut();
        let id = st.reg.active.clone();
        let s = st.open.get_mut(&id).context("wallet locked")?;
        f(&mut s.wallet)
    }

    async fn save_wallet(&self) -> Result<()> {
        self.persist().await
    }

    async fn sync_wallet(&self) -> Result<()> {
        let id = self.active_id();
        self.sync_full(&id).await
    }

    async fn confirm_password(&self, password: &str) -> Result<()> {
        Engine::confirm_password(self, password).await.map(|_| ())
    }

    fn node_urls(&self) -> Vec<String> {
        self.nodes()
    }

    async fn gnr_witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        let u = self.pick().await?;
        Node::new(&self.host, &u)?
            .chunk(Chunk::index(pos))
            .await?
            .witness(pos)
    }

    async fn gnr_submit(&self, tx: &Transaction) -> Result<Hash32> {
        self.broadcast(std::slice::from_ref(tx)).await?;
        Ok(tx.txid())
    }

    async fn gnr_block_txs(&self, height: u64) -> Result<Vec<Transaction>> {
        let u = self.pick().await?;
        Ok(Node::new(&self.host, &u)?.raw_block(height).await?.txs)
    }

    async fn gnr_mempool(&self) -> Result<Vec<Transaction>> {
        Ok(self.st.borrow().pool.values().cloned().collect())
    }

    async fn sleep(&self, ms: u32) {
        self.host.sleep(ms).await
    }

    /// With the node's password put back from where it is kept (see
    /// [`Engine::set_exchange_settings`]); masked while it is not known.
    async fn exchange_settings(&self) -> crate::exchange::Settings {
        let (backend, btc_network, share_prices) = {
            let st = self.st.borrow();
            (
                st.settings.btc_backend.clone(),
                st.settings.btc_network.clone(),
                st.settings.share_prices,
            )
        };
        let btc_backend = backend.map(|b| match self.rpc_password(&b) {
            Some(pw) => {
                // Known from this session only: kept in the wallet's file from now on.
                let _ = self.keep_rpc_password(Some(&b), Some(&pw));
                with_secret(&b, &pw)
            }
            None => b,
        });
        crate::exchange::Settings {
            btc_backend,
            btc_network,
            share_prices,
        }
    }

    /// Into the settings in memory as well (a later `/api/settings` writes them whole). A
    /// Bitcoin Core node's password never goes into the plain settings: they keep the URL
    /// masked, the password goes into the active wallet's encrypted file (and memory).
    async fn set_exchange_settings(&self, s: &crate::exchange::Settings) -> Result<()> {
        let (shown, secret) = match &s.btc_backend {
            Some(b) => {
                let (m, p) = split_secret(b);
                (
                    Some(m),
                    p.filter(|p| p != MASK).map(zeroize::Zeroizing::new),
                )
            }
            None => (None, None),
        };
        self.keep_rpc_password(shown.as_deref(), secret.as_deref().map(String::as_str))?;
        let was = {
            let mut st = self.st.borrow_mut();
            let was = (
                st.settings.btc_backend.clone(),
                st.settings.btc_network.clone(),
            );
            st.settings.btc_backend = shown;
            st.settings.btc_network = s.btc_network.clone();
            was
        };
        let r = self.save_settings().await;
        if r.is_err() {
            let mut st = self.st.borrow_mut();
            (st.settings.btc_backend, st.settings.btc_network) = was;
        }
        r.context("saving the Bitcoin connection")
    }
}

/// Where the active wallet keeps a Bitcoin Core node's password (encrypted with it).
pub(crate) const RPC_SECRET_KEY: &str = "btc_rpc_secret";

impl<H: Host> Engine<H> {
    /// The password of the masked connection `masked`: from the active wallet's file, else
    /// from memory (this session).
    pub(crate) fn rpc_password(&self, masked: &str) -> Option<String> {
        if !masked.contains(&format!(":{MASK}@")) {
            return None;
        }
        let from_file = self
            .with_active(|w| {
                Ok(w.app_data(RPC_SECRET_KEY)
                    .filter(|v| v["backend"] == masked)
                    .and_then(|v| v["password"].as_str().map(str::to_string)))
            })
            .ok()
            .flatten();
        from_file.or_else(|| {
            let st = self.st.borrow();
            st.rpc_secret
                .as_ref()
                .filter(|(b, _)| b == masked)
                .map(|(_, p)| p.to_string())
        })
    }

    /// Keeps (or, with `None`, forgets) the password of the masked connection `masked`: in
    /// memory, and in the active wallet's file while it is open.
    pub(crate) fn keep_rpc_password(
        &self,
        masked: Option<&str>,
        password: Option<&str>,
    ) -> Result<()> {
        let keep = match (masked, password) {
            (Some(m), Some(p)) => Some((m.to_string(), zeroize::Zeroizing::new(p.to_string()))),
            // The same connection as shown: the password it had stays.
            (Some(m), None) if m.contains(&format!(":{MASK}@")) => return Ok(()),
            _ => None,
        };
        let v = keep
            .as_ref()
            .map(|(m, p)| serde_json::json!({"backend": m, "password": p.as_str()}));
        let open = self.st.borrow().open.contains_key(&self.active_id());
        if open {
            self.with_active(|w| {
                if w.app_data(RPC_SECRET_KEY) != v.as_ref() {
                    w.set_app_data(RPC_SECRET_KEY, v.clone().unwrap_or(serde_json::Value::Null))?;
                }
                Ok(())
            })?;
        }
        self.st.borrow_mut().rpc_secret = keep;
        Ok(())
    }
}
