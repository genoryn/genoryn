### Genoryn Krypton 1.0.85 · Desktop unlock fix

**If 1.0.84 opens to an empty window below the toolbar, close the wallet and install 1.0.85 over the existing installation. Keep your wallet data folder. This fix does not require recovery words, a new wallet or a new blockchain download.** If an automatic update is unavailable, use the signed installer below.

The desktop wallet wrote its lock policy into the mining status area and removed a control before drawing the password form. The lock policy now has its own element. The password form opens before optional mining controls are updated. The fix preserves the wallet file format, consensus rules, peer protocol, mining rules and GNR/BTC settlement.

This version replaces the withdrawn 1.0.84 release. Users upgrading from 1.0.83 also get the integrated GNR/BTC offer form, improved price limit checks and the revised mobile browser controls. Review the final amounts and fees locally before accepting an offer. Never enter recovery words or passwords on a website.

[Download guide](https://genoryn.io/download) · [Internal review](https://genoryn.io/audits#desktop-unlock) · [Exchange](https://genoryn.exchange/) · [Quick Swap](https://genoryn.trade/) · [Gallery](https://github.com/genoryn/genoryn/blob/v1.0.85/docs/gallery.md)

### Verification

Source commit `{{COMMIT}}`

Verify the ML-DSA-87 and SLH-DSA-SHAKE-256s signature on `SHA256SUMS` with the trusted project public key before comparing your download. Windows and Linux retain the signed 1.0.71 node, miner and command-line wallet. Mac packages are built and signed separately.

```text
{{SUMS}}
```
