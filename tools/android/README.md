# Android build and local signing

Build both real native wallet ABIs and check the release build:

```powershell
./tools/android/build.ps1 -Configuration Release -Checks
```

The Linux/macOS equivalent is `bash tools/android/build.sh --configuration Release
--checks`. The fixed toolchain uses Gradle 8.13, Android build-tools 36.0.0, NDK
27.0.12077973, minimum API 28 and 16 KiB native load-segment alignment. Debug builds
use the isolated devnet application ID; they cannot be signed as a release by the
following script.

On the authorized Windows PC, under the original Windows user account:

```powershell
./tools/android/sign.ps1
```

This creates the Android signing identity **once**, in the gitignored
`.local/android-signing/` directory. The RSA-3072 keystore uses a cryptographically
random password protected with Windows DPAPI for this account and PC. Passwords
reach keytool/apksigner through a temporary environment variable, never command
arguments or output. The directory is restricted to the current user and SYSTEM.
No administrator rights are required when the checkout belongs to this user.
Signing refuses junctions, links, partial key state, a changed public fingerprint,
or an existing release stage; an interrupted first initialization must be recovered
locally and must never trigger generation of a replacement identity.

Keep this identity for every future update. Losing it prevents installation of
updates over the existing Android application. Arrange a protected offline backup
of this Windows system/user profile, including this signing directory and DPAPI
recovery context, with a tested restoration procedure. The DPAPI password file by
itself is not a portable recovery backup. Never export or paste private keys,
passwords or secret files into chat, logs, Git, release assets, or cloud build jobs.
The script never performs a backup or transmits signing material.

The signer checks package `io.genoryn.wallet`, workspace version/versionCode,
non-debug manifest, both `arm64-v8a` and `x86_64` native libraries, their 16 KiB ELF
alignment, and 16 KiB APK ZIP alignment. It signs and verifies APK v2/v3 signatures
against the pinned public certificate. New artifacts are placed in
`target/release-VERSION/android/out/`:

- `genoryn-krypton-VERSION-android.apk`
- `genoryn-krypton-android.apk` (byte-identical stable download alias)

`signing-report.json` and `signer-public.cer` beside `out/` contain public verification
evidence. The existing offline hybrid release signer must subsequently include both
APK names in the release's signed `SHA256SUMS`. Android APK signing and the project's
hybrid release signing serve separate purposes; neither replaces the other. Signing
does not install the APK, publish a release, or change any running application.
