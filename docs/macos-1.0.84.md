# Genoryn Krypton 1.0.84 · macOS release handoff

Build the Universal Mac preview from the **same reviewed commit** as the other platforms. The Mac build uses its own binaries and a separate signature. All platforms share one GitHub release, `v1.0.84`.

| Stage | Required evidence |
| --- | --- |
| Build and test | Green CI on the approved 40-character commit from `codex/gnr-desktop-84`. No release or tag is needed. |
| Sign | Successful Mac checks on those exact binaries and the established Mac signing identity. |
| Attach assets | The release owner's existing draft or writable release targeting the full approved SHA. A draft may precede its tag. |
| Promote downloads | The published tag resolves to that same SHA and the complete release passes verification. |

## Scope

As in the previous Mac release, [package.sh](../apps/krypton-wallet/macos/package.sh) combines arm64 and x86_64 builds of `krypton-wallet`, `krypton-wallet-cli` and `kryptond`. Build all three from this checkout. The packager reads the target directory directly and cannot detect stale or mismatched source revisions. This desktop change does not introduce peer-to-peer protocol changes. The bundled node can start automatically on eligible fresh installations. Keep testing separate from real wallets and running nodes.

**Stop-limit selling is Devnet only.** Keep the Mainnet and Testnet restrictions in place. The Mac preview includes no miner. See the [Mac guide](macos.md) for the existing preview's installation and verification model.

## 1. Pin the source before building

Use a dedicated, clean checkout with `origin` pointing to the official repository. In one Bash session, set `APPROVED_SHA` to the full lowercase Git commit from the release owner's green CI result. Never substitute the moving branch tip. Fetch on the preparation machine before isolating the test environment. A tag is unnecessary at this stage.

Use macOS 14 or newer with Xcode, its command-line tools, Swift, Python 3.11+, the approved Rust toolchain, cached dependencies and both Apple targets. The project guide lists Rust 1.98. Confirm the actual tested toolchain with the release owner. Run the Devnet stage in an isolated environment with loopback available, external egress disabled and no wallet data. Keep the existing release Mac’s signing identity and Keychain on that machine.

```bash
set -euo pipefail
set +x
umask 077
VERSION=1.0.84
TAG="v$VERSION"
# Supply APPROVED_SHA through the environment before starting.
: "${APPROVED_SHA:?Set APPROVED_SHA to the full green CI commit}"
[[ "$APPROVED_SHA" =~ ^[0-9a-f]{40}$ ]]
BRANCH=codex/gnr-desktop-84
changes="$(git status --porcelain=v1 --untracked-files=all)"
test -z "$changes"
git fetch --no-tags origin "refs/heads/$BRANCH:refs/remotes/origin/$BRANCH"
git merge-base --is-ancestor "$APPROVED_SHA" "refs/remotes/origin/$BRANCH"
git switch --detach "$APPROVED_SHA"
check_source() {
  test "$(git rev-parse --verify HEAD)" = "$APPROVED_SHA"
  local changes
  changes="$(git status --porcelain=v1 --untracked-files=all)"
  test -z "$changes"
  test "$(awk -F '"' '/^version = /{print $2; exit}' Cargo.toml)" = "$VERSION"
}
check_source
xcode-select -p
rustc -Vv
cargo -V
swiftc --version
for arch in aarch64 x86_64; do
  rustup target list --installed | grep -Fx "$arch-apple-darwin"
done
```

If either target is missing, provision it through the normal trusted toolchain setup before returning to the offline build. Reconfirm CI and SHA after any source change. Do not patch a checkout locally to make a gate pass.

## 2. Build both slices and exercise Devnet

Use a new staging directory for every attempt. The target layout and path remapping follow `docs/macos.md`. The isolated build prevents stale binaries from a different version entering the app.

```bash
mkdir -p target
STAGE="$(mktemp -d "$PWD/target/mac-1.0.84.XXXXXXXX")"
export CARGO_TARGET_DIR="$STAGE/build"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
OUT="$STAGE/packages"
BASE="GenorynKrypton-$VERSION-macOS-Universal"
for arch in aarch64 x86_64; do
  cargo build --locked --offline --release --target "$arch-apple-darwin" \
    -p krypton-wallet -p kryptond -p krypton-wallet-cli
done
check_source
NATIVE="$(uname -m | sed 's/^arm64$/aarch64/')"
[[ "$NATIVE" == aarch64 || "$NATIVE" == x86_64 ]]
cargo test --locked --offline --release --target "$NATIVE-apple-darwin" \
  -p krypton-wallet --bin krypton-wallet 'board::quick::stop::tests::'
env -i PATH="$PATH" HOME="$STAGE" TMPDIR="$STAGE" \
  python3 -I -B apps/krypton-wallet/macos/test_devnet.py \
  "$CARGO_TARGET_DIR/$NATIVE-apple-darwin/release"
```

Confirm that the stop-limit tests actually ran. Require `unattended_sales_are_devnet_only` to pass along with the checks for evidence, exact limits, fresh observations, cancellation, replacement and expiry. A zero-test result is a failure.

The integration test reserves default Devnet RPC port 32334, uses temporary data and exercises local verification, fallback to light mode after a child-node shutdown, return to the restarted node, and preservation of the temporary wallet identity and empty history. If the port is occupied, leave the existing process alone. The check runs on the native architecture only. Obtain independent runtime evidence for the other architecture before claiming it was tested. A successful build for both targets establishes compilation only.

Mac UI generation in `apps/krypton-wallet/macos/build.rs` rewrites sections of the shared wallet page. Review the generated `mac.html` for each target. Test the actual WebKit UI on a disposable Devnet profile. Check order-book rendering, studies, balance sharing, exact fee confirmation, cancellation, updated drafts, and recovery after a node restart. Verify no mining controls or automatic installer are offered. Do not use a funded wallet.

## 3. Stage and inspect the universal packages

```bash
check_source
bash apps/krypton-wallet/macos/package.sh "$OUT"
APP="$OUT/Genoryn Krypton.app"
test "$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")" = "$VERSION"
test "$(plutil -extract CFBundleVersion raw "$APP/Contents/Info.plist")" = "$VERSION"
for exe in kryptond krypton-wallet-cli krypton-wallet; do
  lipo "$APP/Contents/MacOS/$exe" -verify_arch arm64 x86_64
  codesign --verify --strict --all-architectures "$APP/Contents/MacOS/$exe"
done
codesign --verify --deep --strict --all-architectures "$APP"
unzip -tq "$OUT/$BASE.zip"
hdiutil verify "$OUT/$BASE.dmg"
cmp docs/macos-release-key.pub "$OUT/macos-release-key.pub"
cmp docs/macos-release-key.pub "$APP/Contents/Resources/macos-release-key.pub"
verify_files() {
  (
    cd "$OUT"
    shasum -a 256 "$BASE.dmg" "$BASE.zip" | cmp - SHA256SUMS-macOS
    shasum -a 256 -c SHA256SUMS-macOS
  )
}
verify_files
```

The script uses ad hoc code signatures. Describe the result as a preview without Apple Developer ID or notarization. Keep Gatekeeper enabled. Reject failures. Record versions, the reviewed commit, test results and hashes outside the upload directory.

## 4. Sign on the established release Mac

Confirm that the project’s existing Mac public key matches its independently trusted fingerprint. The following check uses the fingerprint pinned in the reviewed verifier. The release Mac must already hold the matching signing identity. Stop if the Keychain entry is missing or the public key changed unexpectedly. Never create a replacement identity for an existing release channel.

```bash
check_source
verify_files
python3 -I -B - <<'PY'
import hashlib, pathlib, re
pin = re.search(r'^MAC_KEY_FINGERPRINT = "([0-9a-f]{64})"$',
                pathlib.Path("tools/release/verify_published.py").read_text("utf-8"), re.M)
key = bytes.fromhex(pathlib.Path("docs/macos-release-key.pub").read_text("ascii"))
if not pin or hashlib.sha256(key).hexdigest() != pin[1]:
    raise SystemExit("Mac public key pin mismatch")
PY
unset RUSTFLAGS
export CARGO_TARGET_DIR="$STAGE/sign-tools"
cargo build --locked --offline --release -p krypton-release
cargo rustc --locked --offline --release -p krypton-release --lib --crate-type staticlib
swiftc apps/krypton-wallet/macos/Sign.swift \
  "$CARGO_TARGET_DIR/release/libkrypton_release.a" -o "$STAGE/genoryn-sign"
codesign -f -s - --options runtime --timestamp=none "$STAGE/genoryn-sign"
test ! -e "$OUT/SHA256SUMS-macOS.sig"
"$STAGE/genoryn-sign" sign "$OUT/SHA256SUMS-macOS"
"$CARGO_TARGET_DIR/release/krypton-release" verify docs/macos-release-key.pub \
  "$OUT/SHA256SUMS-macOS" "$OUT/SHA256SUMS-macOS.sig"
verify_files
```

Require `OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature` and two successful file checks. The Mac signature covers the two-line manifest in DMG-then-ZIP order. It does not bind a Git commit directly. Keep the source and build checks as a separate release record. The primary release manifest and its signature must remain unchanged.

## 5. Attach exactly five assets to the existing release

This stage is for the authorized publisher after all gates pass. Keep the signing station offline if required. Transfer just the five verified files to an approved publishing machine. Re-establish the same variables and functions there. Set `OUT` to the transferred directory and `CARGO_TARGET_DIR` to the trusted host build containing the project verifier. Use GitHub CLI with its normal secure sign-in. Never place credentials in commands, logs or this document.

Wait for the primary release owner to prepare the release. Prefer an existing draft, especially when releases become immutable at publication. Check its tag name and explicit target commit. If a remote tag already exists, verify its resolved commit too. A missing tag is acceptable only for a draft. Stop on conflicting files, a locked release or an unexpected target. Never create a second release, move a tag or overwrite an asset.

```bash
check_source
REPO=genoryn/genoryn
view() { gh release view "$TAG" --repo "$REPO" --json "$1" --jq ".$1"; }
test "$(view tagName)" = "$TAG"
test "$(view targetCommitish)" = "$APPROVED_SHA"
refs="$(git ls-remote --tags "https://github.com/$REPO.git" "refs/tags/$TAG" "refs/tags/$TAG^{}")"
if [[ -n "$refs" ]]; then
  test "$(gh api "repos/$REPO/commits/$TAG" --jq .sha)" = "$APPROVED_SHA"
else
  test "$(view isDraft)" = true
fi
FILES=("$BASE.dmg" "$BASE.zip" SHA256SUMS-macOS SHA256SUMS-macOS.sig macos-release-key.pub)
existing="$(gh release view "$TAG" --repo "$REPO" --json assets --jq '.assets[].name')"
for name in "${FILES[@]}"; do
  test -f "$OUT/$name"
  if grep -Fxiq -- "$name" <<<"$existing"; then
    echo "Existing asset. Stop and reconcile with the release owner." >&2
    exit 1
  fi
done
verify_files
cmp docs/macos-release-key.pub "$OUT/macos-release-key.pub"
"$CARGO_TARGET_DIR/release/krypton-release" verify docs/macos-release-key.pub \
  "$OUT/SHA256SUMS-macOS" "$OUT/SHA256SUMS-macOS.sig"
(cd "$OUT" && gh release upload "$TAG" --repo "$REPO" "${FILES[@]}")
```

The Mac release key is public metadata. Do not upload the loose app, local signer, tools, source changes or logs. The primary release owner controls publication.

## 6. Verify publication before updating downloads

On the established Windows release workstation, use the reviewed checkout with the original verification helper and the trusted project verifier installed. Run this only when the release is public, stable and latest. Set `APPROVED_SHA` to the same independently reviewed SHA. The published tag must now exist and resolve to that commit.

```powershell
$approvedSha = $env:APPROVED_SHA
if ($approvedSha -cnotmatch '^[0-9a-f]{40}$') { throw 'Expected the full reviewed commit' }
python tools/release/verify_published.py --version 1.0.84 --commit $approvedSha --require-macos
if ($LASTEXITCODE -ne 0) { throw 'Release verification failed' }
```

Require the five-file Mac verification line and final `RELEASE VERIFIED`. If verification fails, stop promotion and leave the previous verified Mac downloads available.

Only after validation, the website owner can stage the public manifest and signature under `release/macos/1.0.84/`, update `MAC_VERSION` in `website/build.py`, refresh `docs/macos.md` and the Mac download copy, and rebuild through the normal reviewed site process. Ensure `target/release/krypton-release` or the Windows equivalent is present, since the website’s Mac hash check skips verification without that executable. Check the rendered DMG, ZIP and checksum links in all supported languages. Keep all post-release documentation changes separate from the immutable release commit.

The Mac updater checks the separate signed manifest and the versioned DMG on the latest release. Installation remains manual. A Windows update alone does not establish a Mac release.
