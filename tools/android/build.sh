#!/usr/bin/env bash
# Builds the real native wallet for both supported Android ABIs. Never signs an APK.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
configuration=Debug
distribution=Direct
bundle=false
abis=(arm64-v8a x86_64)
checks=false
offline=false
skip_native=false
qa_screenshots=false
while (($#)); do
  case "$1" in
    --configuration) configuration=${2:?}; shift 2 ;;
    --distribution) distribution=${2:?}; shift 2 ;;
    --bundle) bundle=true; shift ;;
    --abis) IFS=, read -r -a abis <<< "${2:?}"; shift 2 ;;
    --checks) checks=true; shift ;;
    --offline) offline=true; shift ;;
    --skip-native) skip_native=true; shift ;;
    --qa-screenshots) qa_screenshots=true; shift ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done
[[ "$configuration" == Debug || "$configuration" == Release ]] || { echo 'Configuration must be Debug or Release' >&2; exit 2; }
[[ "$distribution" == Direct || "$distribution" == Play ]] || { echo 'Distribution must be Direct or Play' >&2; exit 2; }
if "$bundle" && [[ "$distribution" != Play || "$configuration" != Release ]]; then echo 'Bundles require Play Release' >&2; exit 2; fi
export ANDROID_HOME=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
[[ -d "$ANDROID_HOME" ]] || { echo 'Set ANDROID_HOME to the Android SDK directory' >&2; exit 1; }
ndk="$ANDROID_HOME/ndk/27.0.12077973"
case "$(uname -s)" in Linux) host=linux-x86_64 ;; Darwin) host=darwin-x86_64 ;; *) echo 'Use build.ps1 on Windows' >&2; exit 1 ;; esac
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"
[[ -x "$bin/llvm-ar" ]] || { echo "Missing NDK 27.0.12077973: $ndk" >&2; exit 1; }
cd "$repo"
if ! "$skip_native"; then
  for abi in "${abis[@]}"; do
    case "$abi" in
      arm64-v8a) triple=aarch64-linux-android; compiler=aarch64-linux-android28-clang ;;
      x86_64) triple=x86_64-linux-android; compiler=x86_64-linux-android28-clang ;;
      *) echo "Unsupported ABI: $abi" >&2; exit 2 ;;
    esac
    cargo_target=$(printf '%s' "$triple" | tr '[:lower:]-' '[:upper:]_')
    cc_target=${triple//-/_}
    cargo_args=(build --release --locked -p krypton-android --target "$triple")
    "$offline" && cargo_args+=(--offline)
    env "CARGO_TARGET_${cargo_target}_LINKER=$bin/$compiler" "CC_${cc_target}=$bin/$compiler" \
      "AR_${cc_target}=$bin/llvm-ar" \
      "CARGO_TARGET_${cargo_target}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384" \
      cargo "${cargo_args[@]}"
    destination="$repo/apps/krypton-android/app/src/main/jniLibs/$abi"
    mkdir -p "$destination"
    cp "$repo/target/$triple/release/libkrypton_android.so" "$destination/"
  done
fi
for abi in "${abis[@]}"; do
  [[ -s "$repo/apps/krypton-android/app/src/main/jniLibs/$abi/libkrypton_android.so" ]] || { echo "Missing real native wallet: $abi" >&2; exit 1; }
done
task="assemble$distribution$configuration"
"$bundle" && task=bundlePlayRelease
gradle_args=(-p "$repo/apps/krypton-android" --console=plain "$task")
"$offline" && gradle_args+=(--offline)
"$checks" && gradle_args+=("test${distribution}DebugUnitTest" "lint$distribution$configuration")
"$qa_screenshots" && gradle_args+=(-PqaScreenshots=true)
bash "$repo/apps/krypton-android/gradlew" "${gradle_args[@]}"
