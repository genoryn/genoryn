### Wallets, Quick Swap and a second Mainnet seed

- Quick Swap can reuse eligible GNR from ended sell offers. Active offers keep their reservations. This addresses issue #74.
- Exchange and Swap show the GNR market reference. Stale price data clears. Android and Chrome show the reference without adding trading controls.
- Find mining controls near the top, track mining and node status on the dashboard, and explore the new contacts, vaults and guides.
- Android can offer biometric unlock when the wallet opens. Payment authorization stays separate.
- Direct Mainnet connections have an additional discovery peer. Consensus and the pinned 1.0.71 node, miner and CLI binaries remain unchanged.

[Wallets](https://genoryn.app/) · [Full-size gallery](https://github.com/genoryn/genoryn/blob/v1.0.83/docs/gallery.md) · [Mainnet](https://genoryn.live/) · [Community](https://genoryn.community/) · [Security review](https://genoryn.io/audits#ecosystem)

Direct messages require consent and are stored on the server without end-to-end encryption. Never send money, files, passwords or recovery words in chat.

### Release verification

Source commit `{{COMMIT}}`

Verify the ML-DSA-87 and SLH-DSA-SHAKE-256s signature on SHA256SUMS with the pinned public key before comparing file hashes. macOS remains on its separately signed preview until its next build is available.

```text
{{SUMS}}
```
