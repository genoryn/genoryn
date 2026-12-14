Genoryn Krypton 1.0.76 brings the new Talks view to desktop, adds date filters and improves payments on Android and in the browser.

- **Talks on desktop and web** shows completed swaps with the execution price, a separate market quote when available and proof details. React to a member's message with 👍 or 👎. Talks supports early development and contact with Zarazi Sokani. See the [current countdown](https://genoryn.io/about) for the closure time on 5 May 2027. The network runs independently.
- **Android** shows the last verified local balance while checking for new payments. Sending waits for verification. Turn on payment alerts in Settings and allow notifications. The phone detects incoming payments while unlocked. It checks payments received while locked on the next unlock. The first scan is silent.
- **Payments** have distinct sending and receiving tones. Desktop button sounds can be muted in Settings.
- **Trade history** has inclusive start and end dates in local time on the website and desktop. The wallet exports the selected period.
- **Browser extension** is now for GNR payments. Use desktop to trade. Settings still provides access to existing swaps, offer cancellation, refunds, vault recovery and Bitcoin withdrawals. Update the unpacked extension in place to preserve browser storage. Make an encrypted backup before updating.

[Download the signed Android APK](https://github.com/genoryn/genoryn/releases/download/v1.0.76/genoryn-krypton-1.0.76-android.apk) for Android 9+ on 64-bit ARM or x86 devices. Android may ask you to confirm installation. The Play bundle is for future submission.

The node, miner and command-line wallet remain byte-for-byte identical to signed 1.0.71. Consensus and transaction rules are unchanged. See [Hive OS installation](https://genoryn.io/mining#hiveos) for the separately signed 1.0.71 package.

### Release verification

Source commit `{{COMMIT}}`

Verify the hybrid ML-DSA-87 and SLH-DSA-SHAKE-256s signature in `SHA256SUMS.sig` against the project's pinned public key before checking these file hashes.

```text
{{SUMS}}
```
