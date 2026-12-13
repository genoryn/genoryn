#!/usr/bin/env bash
# No system installation, service changes, signing, or publishing.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
baseline=${1:?Usage: package-linux.sh BASELINE_DIRECTORY [BASELINE_VERSION]}
previous=${2:-1.0.71}
cd "$repo"
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')
[[ ! -e "$repo/target/release-$version/linux" ]] || { echo 'Release stage already exists; refusing to overwrite' >&2; exit 1; }
[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 ]] || { echo 'Build on x86_64 Linux' >&2; exit 1; }
build_target=${CARGO_TARGET_DIR:-$repo/target}
cargo build --release --locked --target-dir "$build_target" -p krypton-wallet -p krypton-release
python3 tools/release/package_wallet.py --platform linux --baseline-dir "$baseline" \
  --verifier "$build_target/release/krypton-release" --wallet "$build_target/release/krypton-wallet" \
  --baseline-version "$previous" --version "$version"
