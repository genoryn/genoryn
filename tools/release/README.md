# Application-only release packaging

These scripts build new desktop wallet and extension artifacts without rebuilding,
installing or restarting a node, miner or CLI. They authenticate a previous release
using `docs/release-key.pub` and its hybrid-signed `SHA256SUMS`, then check the archive
hash before extraction. Every baseline payload file except the desktop wallet and
its README is copied byte for byte. Debian packaging only replaces the wallet and
the package version. Tor and deployment helpers remain unchanged.

The workspace version must be newer than the baseline version. Output is created
under `target/release-VERSION/windows` or `target/release-VERSION/linux`. An existing
stage is an error; no old release is deleted or overwritten. `out/` contains public
assets; `preserved-binaries.json` records the authenticated baseline and all retained
file hashes. Neither script signs, publishes, installs, or reads private keys.

The desktop health check uses the first line of
`apps/krypton-wallet/bundled-node.txt` as the expected node version. The other
lines pin the Windows and Linux node hashes. The packager checks the applicable
hash against the authenticated archive, including when the baseline is overridden.
A wallet-only release can keep the same node version. When the node changes,
update its version and both hashes from the verified node release before building
the wallet. The packaging report records both the archive and the node version.

Windows (PowerShell, Python 3.11+, Cargo, Node and the existing extension build tools):

```powershell
./tools/release/package-windows.ps1 -BaselineDirectory C:/path/to/signed-1.0.71-assets
```

`-SkipBuild` reuses an already-tested current wallet/verifier. `-ExtensionZip` can
supply the already-built `genoryn-extension-VERSION.zip`; the default builds it.
The installer embeds the authenticated portable payload plus the new wallet.

Linux (x86_64 Linux, Python 3.11+, Cargo, dpkg-deb):

```sh
bash tools/release/package-linux.sh /path/to/signed-1.0.71-assets 1.0.71
```

The `wallet-package` manual GitHub workflow performs the Linux build on Ubuntu
24.04, also runs on pull requests, and retains unsigned artifacts for offline
review/signing. Pull requests always use the signed v1.0.71 baseline. It has only read
permissions and never connects to a production server. Android release APK signing
and the combined release's existing offline signing process are separate steps.

Linux packaging honors `CARGO_TARGET_DIR`. CI uses `target/cargo-wallet-package`
for Cargo and caches only that directory, with a separate cache prefix. Immutable
`target/release-VERSION/linux` stages are never restored from or saved to the build
cache. Repeated CI runs therefore start a fresh release stage without deleting or
overwriting previously produced releases.

```sh
python -m unittest discover -s tools/release -p 'test_*.py'
```

## Local GitHub session helper

Run `python -u tools/release/github_session.py` with **piped stdin, not an echoing
terminal**. Supply the token as the first stdin line, or set
`GENORYN_GITHUB_TOKEN` in the parent process environment. No token belongs in a
command argument, source file, transcript, or JSON command. The helper removes the
environment token after reading it and holds authentication only in memory. It
does not load credential files. Each subsequent line is a JSON command; EOF or
`{"action":"exit"}` closes the session.

Examples (replace SHA/IDs with observed values):

```json
{"action":"api","path":"pulls?state=open&per_page=20"}
{"action":"api","method":"POST","path":"pulls","body_file":"target/release-session/pr.json"}
{"action":"push_feature","branch":"codex/android-wallet-design","sha":"FULL_40_CHARACTER_SHA"}
{"action":"check_green","sha":"FULL_40_CHARACTER_SHA"}
{"action":"download_artifact","artifact_id":123,"expected_sha":"FULL_40_CHARACTER_SHA","destination":"target/release-session/linux-artifact.zip"}
{"action":"push_main","sha":"FULL_40_CHARACTER_SHA","expected_old_sha":"OBSERVED_OLD_MAIN_40_CHARACTER_SHA"}
{"action":"upload_release_asset","release_id":123,"file":"target/release-1.0.82/android/out/genoryn-krypton-1.0.82-android.apk"}
```

API routes are relative to `genoryn/genoryn`; mutations are limited to PRs,
releases and workflow dispatch/rerun. JSON body files are read only from workspace
`target/`; use them to preserve PR/release prose and newlines. Artifact downloads
also stay under `target/`, refuse existing files and never forward GitHub
authentication to the signed storage redirect. Release uploads accept target files
only and require a draft release; existing assets are never deleted or replaced.

Feature pushes accept only `codex/` branches. Main pushes require an observed old
SHA, local ancestry, every exact-SHA check/status successful, and successful exact-SHA
`ci`, `android` and `wallet-package` workflows. The old remote SHA is rechecked
immediately before an ordinary fast-forward-only Git push; no force flag is ever
used. Concurrent divergent updates are rejected by Git. As with ordinary Git push,
a concurrent remote advancement that is already an ancestor of the requested
commit can still fast-forward safely. API ref mutations cannot bypass this gate.
The helper does not create commits, run arbitrary shell commands, sign releases,
or read private signing material. Returned API data is deliberately condensed.

## Final 1.0.84 assembly and offline signature

Only after every check is green on the exact source SHA and main is fast-forwarded,
use the reviewed `finalize.ps1`. It requires that SHA explicitly, matching HEAD and
local main, a clean checkout, and protected sources matching the 6e7598c baseline or the exact
reviewed blobs recorded in the script. The 1.0.84 additions cover deployment
changes from 3521610 and the incremental proof reader from cc22bf8.
The Windows and Linux packages retain the authenticated 1.0.71 engine
binaries. The [Mac workflow](../../docs/macos-1.0.84.md) builds and signs its
own universal binaries. Verify the five additional Mac assets separately.
Linux input must be the artifact downloaded from
the successful exact-commit Actions run; keep the authenticated artifact's download
hash and workflow provenance. The final input check re-verifies the signed baseline
and actual portable binaries. Debian engine preservation is checked against the CI
packaging report; the Debian file itself is bound by the authenticated CI artifact
and final signed checksum, not re-extracted on Windows.

```powershell
./tools/release/finalize.ps1 -SourceCommit <full40hex> -LinuxOutDirectory C:/path/inside/checkout/target/linux-ci/out -AssembleOnly
# Review final/out, assembly.json and notes-1.0.84.md before the existing local signer:
./tools/release/finalize.ps1 -SourceCommit <samefull40hex> -SignOnly
```

Without `AssembleOnly`, a fresh assembly is signed immediately. `SignOnly` resumes
an unchanged unsigned assembly; it never regenerates the manifest or overwrites a
signature. Ten payload assets are collected: Windows Setup/portable/extension,
Linux TAR/DEB, Android versioned/stable APK, Play AAB, explicit `git archive` source,
and the public release key. The manifest and its signature bring the published set
to twelve files. All writes stay in new `target/release-1.0.84/final/` paths; the
original staged artifacts and old releases are retained.

The signing step uses only the previously authorized DPAPI file, decrypted for this
Windows account and passed directly through ASCII stdin to `krypton-release sign`.
It does not open a raw secret-key or recovery-phrase file, write the seed to disk,
show it, or transmit it. BSTR memory is zeroed in `finally`. A successful run records
`OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature` and public hashes only. Upload,
published-asset verification, website deployment and announcements remain separate
root-controlled steps; this script never stops or changes a running application.

## Verify the published public release

After upload/publication, run:

```powershell
python tools/release/verify_published.py --version 1.0.84 --commit <full40hex>
```

This uses public HTTPS only. It does not read a token from environment, prompt for
credentials, use the authenticated GitHub session, or place credentials in OS
arguments. It runs the user's fixed original
`%USERPROFILE%/Downloads/genoryn-ref/work-1058/verify_release.py` in the same Python
process after checking that original script's reviewed SHA-256. Only a harmless
placeholder is supplied to its in-memory `sys.argv`; the trusted HTTPS adapter
discards its Authorization header and permits only the repository's API/download
locations and GitHub release storage redirects. Downloads have size bounds.

Before the original verifier can create any file, the wrapper validates the exact
twelve safe asset names and the complete ten-entry manifest. It freezes that
validated metadata/manifest during the original run, so a remote name change cannot
turn into a filesystem path. The original checks every asset's size/hash, the public
key and the hybrid release signature. The wrapper additionally requires the latest
stable tag, the exact target commit and actual tag commit, no missing/extra assets,
release notes naming every payload, and byte-identical Android aliases. If the local
final assembly report is present, its commit, asset hashes and manifest hash must
also match. It checks the live release again after downloading. Only complete
success ends with `RELEASE VERIFIED`.

The original verifier retains its public downloads in its normal temporary folder.
No installed program, server, account, signing secret or source file is changed.
Public GitHub API rate limiting is reported without request headers or signed
storage URLs; retry after the rate limit resets rather than putting a token on the
command line.

### Separately signed Mac packages

Build from the same tag on the Mac. Add the DMG, ZIP, `macos-release-key.pub`,
`SHA256SUMS-macOS` and `SHA256SUMS-macOS.sig` to the existing release. Keep
the original tag and primary manifest intact. After all five uploads finish,
run the command above with `--require-macos`. Verification checks the pinned
Mac key, separate hybrid signature and both package hashes. A partial set fails.
Keep the website on the last verified Mac version until the new set passes.

## Android CI setup reference

The configured `android-actions/setup-android@v4` was checked directly against the
upstream [v4 action definition](https://raw.githubusercontent.com/android-actions/setup-android/v4/action.yml)
and [v4 implementation](https://raw.githubusercontent.com/android-actions/setup-android/v4/src/main.ts).
The tag exists, runs on Node 24, accepts `cmdline-tools-version` and
`log-accepted-android-sdk-licenses`, maps `12266719` to command-line tools 16.0,
exports both Android SDK environment variables, and adds the actual sdkmanager
directory to PATH. This addresses the prior missing-sdkmanager PATH failure; a green
workflow run remains the runtime verification. The upstream
[v4 README](https://raw.githubusercontent.com/android-actions/setup-android/v4/README.md)
documents the same action and version mapping.
