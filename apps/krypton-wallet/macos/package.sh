#!/bin/bash
# Run from any directory after building both targets as in docs/macos.md.
set -euo pipefail
cd "$(dirname "$0")/../../.."
version="$(awk -F '"' '/^version = /{print $2; exit}' Cargo.toml)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
out="${1:-target/mac-packages}"
bin="${CARGO_TARGET_DIR:-target/mac}"
base="GenorynKrypton-$version-macOS-Universal"
name="Genoryn Krypton"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
for dst in "$out/$base.dmg" "$out/$base.zip" "$out/$name.app"; do
    if [[ -e "$dst" ]]; then echo "Destination already exists: $dst" >&2; exit 1; fi
done
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
stage="$tmp/stage"
app="$stage/$name.app"
contents="$app/Contents"
icons="$tmp/Genoryn.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
sed "s/@VERSION@/$version/g" apps/krypton-wallet/macos/Info.plist.in > "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
cp LICENSE-APACHE LICENSE-MIT docs/macos-release-key.pub "$contents/Resources/"
for n in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ $scale == 2 ]]; then suffix="@2x"; fi
        sips -z "$((n*scale))" "$((n*scale))" website/assets/icon-512.png --out "$icons/icon_${n}x${n}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$contents/Resources/Genoryn.icns"
for exe in kryptond krypton-wallet-cli krypton-wallet; do
    dest="$contents/MacOS/$exe"
    lipo -create "$bin/aarch64-apple-darwin/release/$exe" "$bin/x86_64-apple-darwin/release/$exe" -output "$dest"
    lipo "$dest" -verify_arch arm64 x86_64
    if LC_ALL=C grep -aFq '/Users/' "$dest"; then echo "Remap build paths before packaging" >&2; exit 1; fi
    chmod 755 "$dest"
    codesign --force --sign - --timestamp=none --options runtime "$dest"
done
codesign --force --sign - --timestamp=none --options runtime "$app"
codesign --verify --deep --strict --all-architectures --verbose=2 "$app"
ln -s /Applications "$stage/Applications"
cat > "$stage/Read Me.txt" <<EOF
Genoryn Krypton $version for macOS 14+ | Apple silicon and Intel
Preview with local ad hoc signatures. No Apple Developer ID or notarization.
Verify SHA256SUMS-macOS and its signature before use. Keep macOS protections on.
Drag the app to Applications. The wallet includes the node, Exchange and CLI.
No miner. Full node starts on eligible Macs. Switch to Light under Your node.
Keep your recovery phrase offline. Try an empty wallet first. Finish swaps before quitting.
https://github.com/genoryn/genoryn/blob/main/docs/macos.md
EOF
ditto -c -k --keepParent --norsrc "$app" "$tmp/$base.zip"
unzip -tq "$tmp/$base.zip"
hdiutil create -quiet -srcfolder "$stage" -volname "$name" -fs HFS+ -format UDZO "$tmp/$base.dmg"
hdiutil verify "$tmp/$base.dmg" >/dev/null
mv "$tmp/$base.dmg" "$tmp/$base.zip" "$app" "$out/"
(cd "$out" && shasum -a 256 "$base.dmg" "$base.zip" > SHA256SUMS-macOS)
cp docs/macos-release-key.pub "$out/"
