# Genoryn Krypton for Android

A native Kotlin/Compose wallet using the existing Rust wallet engine through JNI.
The mobile interface covers GNR balances, send/receive, transaction history, wallet
creation and restoration, encrypted backup files, security and settings. It does not
expose mining, swaps, vaults or full-node controls.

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

Run the JVM amount/QR tests with `:app:testDebugUnitTest`. On a disposable emulator,
`:app:connectedDebugAndroidTest` exercises the real JNI engine: create, wrong-password
rejection, lock/unlock, encrypted backup export/import, and 24-word recovery. Its wallets
are generated in dedicated temporary directories and are deleted after the test. It
does not print passwords or recovery phrases. Native devnet tests also exercise funded
send/receive and compatibility with the desktop wallet.

Screenshots are disabled by default. `-PqaScreenshots=true` enables capture only in a
debug build for disposable QA wallets. Release builds always keep `FLAG_SECURE`.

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
- Updates verify the project's release signature, APK hash, package name, version and
  Android signing certificate. The Android package installer remains responsible for
  installation approval. Automatic checking and verified downloads can be disabled in
  Settings. Automatic attempts are limited to once per six hours, including after errors;
  a failed update never prevents normal wallet use.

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
