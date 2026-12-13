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
cargo build --release --locked -p krypton-wallet -p krypton-release
python3 tools/release/package_wallet.py --platform linux --baseline-dir "$baseline" \
  --verifier "$repo/target/release/krypton-release" --baseline-version "$previous" --version "$version"
