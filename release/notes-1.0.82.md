Genoryn Krypton 1.0.82 adds an offline cryptographic inventory for developers and improves privacy in browser extension diagnostics.

### What changes for you

- Keep your existing wallet, address and recovery phrase. No transfer, reset, rescan or change to mining is required by this update.
- Extension diagnostics now keep timing, status and operation categories without request paths, hostnames, storage keys or raw exception text. Permissions stay the same.
- The new developer tool checks 19 purposes, known algorithm IDs, historical transaction gates and the original Mainnet genesis hash. The Devnet rehearsal uses a test-only proof condition. No new Mainnet algorithm or activation is scheduled.
- Mixed-version Devnet wallets transferred funds both ways and recovered the same history. The higher-work branch retained both payments after a test reorganization. Local performance measurements are in the [internal security review](https://github.com/genoryn/genoryn/blob/v1.0.82/docs/audit/2026-12-17-cryptographic-agility.md).

[Cryptographic inventory](https://github.com/genoryn/genoryn/blob/v1.0.82/CRYPTOGRAPHIC_AGILITY.md) · [Upgrade guide](https://github.com/genoryn/genoryn/blob/v1.0.82/PROTOCOL_UPGRADE_GUIDE.md)

### Installation

Use the existing verified updater or the matching Windows or Linux package. Install the direct APK over the existing Android app. For the browser extension, keep the same profile and extension identity when updating. Keep a secure offline backup. Never give recovery words to a website.

[Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.82/genoryn-krypton-1.0.82-android.apk) · [Browser extension](https://github.com/genoryn/genoryn/releases/download/v1.0.82/genoryn-extension-1.0.82.zip) · [Download guide](https://genoryn.io/download)

The node, miner and command-line wallet in the desktop packages remain the signed 1.0.71 binaries. See the review for their separate dependency history. The [Hive OS package](https://genoryn.io/mining#hiveos) is signed separately. macOS has its own build and signing process. Use the last verified [Mac downloads](https://genoryn.io/download#macos) with their matching SHA256SUMS-macOS and [Mac public key](https://github.com/genoryn/genoryn/blob/v1.0.82/docs/macos-release-key.pub).

### Release verification

Source commit `{{COMMIT}}`

Verify the combined ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` with the pinned public release key before comparing the following SHA-256 digests.

```text
{{SUMS}}
```
