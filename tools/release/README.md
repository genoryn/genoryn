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
{"action":"upload_release_asset","release_id":123,"file":"target/release-1.0.72/android/out/genoryn-krypton-1.0.72-android.apk"}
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
