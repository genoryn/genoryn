# Genoryn Krypton for Android

A native Kotlin/Compose wallet using the existing Rust wallet engine through JNI.
The mobile interface covers GNR balances, send/receive, transaction history, wallet
creation and restoration, encrypted backup files, security and settings. It does not
expose mining, swaps, vaults or full-node controls.

## Multiple wallets

Open **Settings → Wallets → Add a wallet** to create another wallet, restore its
24-word phrase, or import an encrypted backup file. Choose a name and a separate
password for the added wallet, and confirm with the currently open wallet's password.
The app selects the added wallet after success; newly generated recovery words must
be confirmed before sending.

Select a wallet under **Settings → Wallets** to switch. The unlock screen also lists
wallets when more than one exists, so a locked wallet can be selected and opened with
its own password or enrolled biometric credential. Selection clears the prior wallet's
cached history, filters and sensitive forms; late responses from another wallet are
discarded. Balances and history come from the selected wallet's native engine state.

## Node connection

The app uses the main node’s HTTPS API by default. Unlocking shows the last
locally verified balance and the receive address without waiting for the network.
The app requests compressed public chain data where supported, checks proof
of work and scans compact payment data locally using the extension’s Rust engine.
It saves verified progress with the encrypted wallet and resumes from there.
No full node or blockchain is stored on the phone. Spending requires a matching
verified height and node tip. The node never receives a viewing or spending key.
During initial verification, balances and history can be incomplete. If you restore
a phrase and do not know when the wallet was created, keep the scan start at zero
so earlier payments are included.

Tap the status icon in the header for connection details and a refresh button.
Grey means offline. Yellow means connecting, waiting or verifying. Green means
the wallet’s verified height matches the node’s reported tip.

## Unlocking and sending

Scan a recipient’s QR code inside the wallet or paste their address. Moving the
app to the background during a scan still locks the wallet.

Choose **Economy**, **Normal**, **Fast** or **Custom** under **Network fee**.
Enter custom fees in GNR within the displayed range. **Max** uses the selected
wallet’s spendable notes, reserves and estimated consolidation fees. Changing
the fee recalculates Max.

For a GNR deposit, check that the exchange accepts this network. If it requires
a private memo, paste its reference exactly, including any leading zeros, and
verify it on the review screen. The memo accepts up to 128 UTF-8 bytes. If the
exchange requires a different tag mechanism, do not send.

Enable biometrics separately for each wallet in Security. Review the recipient,
amount and fee, then confirm the payment with a fresh biometric prompt or enter the
wallet password. Switching wallets, locking the app or leaving a review invalidates
its authorization. A biometric unlock alone never authorizes a transfer.
If a payment needs several transactions to consolidate funds, the review shows
the fee per transaction and an estimated total. A changed fee plan detected
before submission requires another review.

Payment reviews and transaction details show each fee to eight decimal places
and in whole krypton. The total debited for a sent transaction includes its fee.
An incoming payment normally has no sender fee recorded in the receiving wallet.

Use the button at the top right to switch between dark and light themes.
Under **Settings → Wallet sounds**, you can preview the incoming tone or turn off
all sounds. The wallet plays short tones when you open or leave the app, lock
or unlock the wallet. Sent payments and confirmed receipts have distinct tones
using notification volume. The app observes system volume,
silent mode and Do Not Disturb. A previous choice to mute startup sounds is kept.

Enable **Payment notifications** in **Settings** or **Receive** to get local
Android notifications. On Android 13 or later, allow the notification permission
when prompted. Alerts omit amounts, addresses, wallet names and transaction IDs.
The app checks receipts only while the selected wallet is open and unlocked.
Leaving the app locks the wallet. New payments since the last check can be
reported on the next unlock. A first scan or restoration establishes a quiet
baseline. The app saves a checked height per wallet to prevent duplicate alerts.
It uses no external push service or background wallet keys.

## Build and test

Requirements: JDK 17 or 21, Android SDK 36, NDK 27, Rust Android targets, and
Gradle 8.13. The repository build helper builds and packages the JNI library:

```powershell
tools/android/build.ps1 -Configuration Debug -Checks
```

Debug builds have a separate `io.genoryn.wallet.debug` package and use **devnet**.
Release builds use **mainnet**. Network selection is compiled into the app and cannot
be changed by an Intent or a saved preference. Release signing and publishing are
separate steps; installing a debug build does not replace the signed release.

Run the JVM amount/QR tests with `:app:testDirectDebugUnitTest`. On a disposable emulator,
`tools/android/test.ps1 -Distribution Direct` (or `Play`) exercises the real JNI engine:
create, independent wallet passwords and selection, lock/unlock, restart persistence,
encrypted backup import beside an existing wallet, and 24-word recovery. Its wallets
are generated in dedicated temporary directories and are deleted after the test. It
does not print passwords or recovery phrases. Native devnet tests also exercise
custom fees, multi-note Max planning, an encrypted deposit reference, a Max
transfer and compatibility with the desktop wallet.

On a clean disposable Android 10+ emulator, check the launcher mask, audio tracks
and fee display with a synthetic transaction. Run from the repository root with
`ANDROID_SERIAL` set to the test emulator. Replace `Direct` with `Play` to check
the store build.

```powershell
apps/krypton-android/gradlew.bat -p apps/krypton-android connectedDirectDebugAndroidTest `
  '-PqaScreenshots=true' `
  '-Pandroid.testInstrumentationRunnerArguments.class=io.genoryn.wallet.LauncherIconTest,io.genoryn.wallet.WalletSoundsDeviceTest,io.genoryn.wallet.TransactionFeeTest'
```

Screenshots are disabled by default. `-PqaScreenshots=true` enables capture in a
debug build for disposable QA wallets. The isolated `.preview` package captures actual
empty mainnet wallet screens for store review. Release builds always keep `FLAG_SECURE`.

Use `tools/android/test.ps1 -Preview -QaUnlock` on the disposable emulator to
capture both lock screen themes before password entry and the ten localized
sets after unlock. Never use a personal wallet for screenshots.

## Security boundaries

- Rust handles wallet encryption, address validation, signing, chain checks and persistence.
  Kotlin calls run off the main thread; state reads can continue during a long payment.
- Wallet files and optional biometric ciphertext live under `noBackupFilesDir`.
  Android cloud backup and device transfer are disabled. Manual backup exports use the
  system document picker and a separately chosen encryption password.
- Biometric unlock is optional and per wallet. A Keystore AES-GCM key requires a strong
  biometric for every use; only authenticated ciphertext is saved. Biometric enrollment
  changes invalidate the key. Changing the wallet password removes the stored biometric
  credential. The password and recovery phrase remain the recovery methods.
- The interface masks sensitive content when backgrounded. A running mutation finishes
  before the engine is locked; payments are never silently retried. Passwords and recovery
  phrases are not placed in saved instance state, clipboard, analytics or logs.
- Direct APK updates verify the project's release signature, APK hash, package name, version and
  Android signing certificate. The Android package installer remains responsible for
  installation approval. Automatic checking and verified downloads can be disabled in
  Settings. Automatic attempts are limited to once per six hours, including after errors;
  a failed update never prevents normal wallet use. Play builds leave updates to Google
  Play and expose no APK installation permission or downloader.

This client reuses the project's existing wallet encryption parameters, including a
256 MiB password derivation. Device memory, battery and proof-generation performance
must be checked on the devices supported by a production release. Emulator tests are
not a substitute for a physical-device security review.

## Design and localization

The app uses the existing monochrome dark/light palette and existing semantic status
colors. Font sizes respect Android accessibility scaling. The ten languages are English,
German, French, Spanish, Portuguese, Russian, Turkish, Simplified Chinese, Japanese and
Korean. Rebuild catalogs after changing source translations:

```sh
python apps/krypton-android/tools/sync_catalogs.py
```

The generated assets combine the existing desktop and extension translations with
`tools/mobile_messages.json`. The generator rejects incomplete mobile translations.
