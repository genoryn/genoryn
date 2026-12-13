# Android build and local signing

Build both real native wallet ABIs and check the release build:

```powershell
./tools/android/build.ps1 -Configuration Release -Distribution Direct -Checks
./tools/android/build.ps1 -Configuration Release -Distribution Play -Bundle -Checks -SkipNative
```

The Linux/macOS equivalents use `bash tools/android/build.sh --configuration Release
--distribution Direct --checks` and `--distribution Play --bundle --skip-native
--checks`. The fixed toolchain uses Gradle 8.13, Android build-tools 36.0.0, NDK
27.0.12077973, minimum API 28 and 16 KiB native load-segment alignment. Debug builds
use the isolated devnet application ID; they cannot be signed as a release by the
following script.

On the authorized Windows PC, under the original Windows user account:

```powershell
./tools/android/sign.ps1
```

This reuses the permanent Android signing identity in the gitignored
`.local/android-signing/` directory. The RSA-3072 keystore uses a cryptographically
random password protected with Windows DPAPI for this account and PC. Passwords
reach keytool/apksigner through a temporary environment variable, never command
arguments or output. The directory is restricted to the current user and SYSTEM.
No administrator rights are required when the checkout belongs to this user.
Signing refuses junctions, links, partial key state, a changed public fingerprint,
or an existing release stage. The release script has no key-generation path: missing
or incomplete signing state must be recovered locally and must never trigger a
replacement identity. Its public certificate fingerprint is pinned in
`docs/android-signing-certificate.sha256`.

Keep this identity for every future update. Losing it prevents installation of
updates over the existing Android application. Arrange a protected offline backup
of this Windows system/user profile, including this signing directory and DPAPI
recovery context, with a tested restoration procedure. The DPAPI password file by
itself is not a portable recovery backup. Never export or paste private keys,
passwords or secret files into chat, logs, Git, release assets, or cloud build jobs.
The script never performs a backup or transmits signing material.

The signer checks package `io.genoryn.wallet`, workspace version/versionCode,
non-debug manifest, both `arm64-v8a` and `x86_64` native libraries, their 16 KiB ELF
alignment, and 16 KiB APK ZIP alignment. It signs with APK v2/v3 and verifies the
v3 scheme used on the supported Android API 28+ range against the pinned public
certificate (apksigner may report v2 as unused for that range). Artifacts go in
`target/release-VERSION/android/out/`:

- `genoryn-krypton-VERSION-android.apk`
- `genoryn-krypton-android.apk` (byte-identical stable download alias)

`signing-report.json` and `signer-public.cer` beside `out/` contain public verification
evidence. The existing offline hybrid release signer must subsequently include both
APK names in the release's signed `SHA256SUMS`. Android APK signing and the project's
hybrid release signing serve separate purposes; neither replaces the other. Signing
does not install the APK, publish a release, or change any running application.

## Google Play distribution

Both `directRelease` and `playRelease` use `io.genoryn.wallet`, the same wallet/data
format, and mainnet. Debug variants remain isolated at `io.genoryn.wallet.debug`
and devnet. Distribution is compiled in; it cannot be switched by a runtime setting.
Keep version codes increasing across both channels. Android does not silently
replace an installed app with an older version from the other channel.

`src/direct` alone contains the GitHub APK updater, installer permission, APK
FileProvider and file paths. `src/play` contains no APK downloader or installer.
Play Settings opens the official Play listing, where Google Play handles updates
and its own automatic-update preferences. Google Play prohibits app self-updates
outside its update mechanism; the wallet is not an eligible use of the restricted
installer permission. These are distribution boundaries, not a claim of Play
approval. See the official [permission policy](https://support.google.com/googleplay/android-developer/answer/12085295)
and [Device and Network Abuse policy](https://support.google.com/googleplay/android-developer/answer/9888379).

Validate the actual Play AAB (also done by CI):

```powershell
python tools/android/verify_play_bundle.py apps/krypton-android/app/build/outputs/bundle/playRelease/app-play-release.aab
./tools/android/sign.ps1 -Artifact PlayBundle
```

This signs a fresh `target/release-VERSION/android-play/out/genoryn-krypton-VERSION-play.aab`
with the **same existing identity**, verifies its JAR signature and certificate,
and checks the compiled manifest/native libraries/bytecode. It never exports a
private key, creates another key, enrolls Play App Signing, or uploads anything.

Before the first Play publication, configure Play App Signing with the existing
Android app-signing identity and verify the Play Console **app signing certificate**
matches `docs/android-signing-certificate.sha256`. Do not let Google generate a
different app-signing key: that would prevent ordinary updates over direct APK
installations with this package name. Google documents providing your own signing
key for distribution across stores in [Sign your app](https://developer.android.com/studio/publish/app-signing).
Enrollment involves Google's designated secure key-transfer process; no private
key is exported by these scripts. That account/enrollment step must be handled
explicitly through the authorized Play Console process, separately from this local
build/signing preparation.

Google distinguishes an upload key from the installed app-signing key. The existing
identity can initially sign uploads when registered appropriately. After enrollment,
a separate upload key can be generated and registered through a deliberate plan;
it must never replace the installed app-signing identity. Neither a successful local
AAB build nor signature verification means the app is enrolled, published, or approved
by Google Play. Store listing, privacy/data-safety declarations, financial-feature
declarations, testing requirements and country eligibility must be completed in the
Play Console before rollout.
