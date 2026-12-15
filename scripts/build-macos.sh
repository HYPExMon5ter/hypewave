#!/usr/bin/env bash
# Make a local GPUI app bundle with permission descriptions for Core Audio.
set -euo pipefail
[[ "$(uname -s)" == Darwin ]] || { echo "Run on macOS with Xcode installed." >&2; exit 1; }
cd "$(dirname "$0")/.."
cargo build --locked --release --manifest-path src-tauri/Cargo.toml --bin hypewave
target="$(cargo metadata --no-deps --format-version=1 --manifest-path src-tauri/Cargo.toml | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')"
version="$(cargo metadata --no-deps --format-version=1 --manifest-path src-tauri/Cargo.toml | python3 -c 'import json,sys;print(json.load(sys.stdin)["packages"][0]["version"])')"
bundle="$target/release/HYPEWave.app"
contents="$bundle/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m 755 "$target/release/hypewave" "$contents/MacOS/HYPEWave"
cp src-tauri/icons/icon.icns "$contents/Resources/HYPEWave.icns"
cp src-tauri/Info.plist "$contents/Info.plist"
set_key() { plutil -replace "$1" -string "$2" "$contents/Info.plist"; }
set_key CFBundleName HYPEWave
set_key CFBundleIdentifier app.hypewave.mixer
set_key CFBundleExecutable HYPEWave
set_key CFBundleIconFile HYPEWave.icns
set_key CFBundlePackageType APPL
set_key CFBundleShortVersionString "$version"
set_key CFBundleVersion "$version"
set_key LSMinimumSystemVersion 14.2
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle"
echo "$bundle"
