### Genoryn Krypton 1.0.87 · Faster payment alerts on desktop

**Receiving GNR.** When your desktop wallet is unlocked and connected directly to a local node, a new transaction or block prompts it to check for incoming payments. This happens automatically. If the event connection drops, the wallet checks periodically. Remote and proxy connections keep their usual refresh schedule.

**Pending payments.** A pending amount stays separate from your spendable balance. It can disappear before a block includes it. Wait for the wallet to verify the block and check the confirmation count you require before treating a payment as settled. This release leaves block times, mining, transaction formats and consensus rules unchanged.

**Sending GNR.** The desktop wallet can check the recipient and estimate the payment plan at the same time. You still review the payment and confirm it with your password. The wallet checks that the same wallet file and unlock session are active before sending. It uses the reviewed fee per transaction. A payment that needs to merge several notes can still take multiple blocks and incur additional fees.

**Local measurements.** In one Windows test on an isolated Devnet, the recipient saw a pending payment 1.369 seconds after the sender clicked **Send now**. Two separate tests in opposite directions measured 1.223 and 1.347 seconds from the start of the wallet request to pending detection. These are individual observations on local nodes. Mainnet latency and time to confirmation can vary.

**Dependency update.** The release candidate was rebuilt with [fips204 0.5.2](https://rustsec.org/advisories/RUSTSEC-2026-0707.html) after the dependency audit flagged 0.5.1. This applies to newly built components. Previously signed binaries retained in the bundle have not been recompiled.

**Packages.** The Windows and Linux bundles retain the verified 1.0.71 node, miner and command-line wallet. The new payment alerts apply to the desktop wallet. The macOS build and signing are pending separately. Keep your wallet data when updating. No recovery phrase is required.

[Download guide](https://genoryn.io/download) · [Internal reviews](https://genoryn.io/audits) · [Updates](https://genoryn.io/updates#v1-0-87)

### Verification

Source commit `{{COMMIT}}`

Verify the hybrid signature on `SHA256SUMS` with the trusted release public key before comparing your download with its listed hash.

```text
{{SUMS}}
```
