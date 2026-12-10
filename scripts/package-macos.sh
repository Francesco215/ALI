#!/usr/bin/env bash
# Build ALI.app and its GitHub Release archive on an Apple Silicon Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == 'Darwin arm64' ]] || { echo 'Build on an Apple Silicon Mac.' >&2; exit 1; }

bin=ali
name=ALI-macos-arm64.zip
version=${1:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' crates/studio/Cargo.toml)}
[[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || {
    echo "Expected a release version such as 0.1.0, got '$version'." >&2
    exit 1
}

target_dir=${CARGO_TARGET_DIR:-"$PWD/target"}
output=$target_dir/dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app=$stage/ALI.app
contents=$app/Contents
resources=$contents/Resources
archive=$stage/$name

min_macos=$(plutil -extract LSMinimumSystemVersion raw -o - packaging/macos/Info.plist)
MACOSX_DEPLOYMENT_TARGET=$min_macos cargo build --locked --release --target-dir "$target_dir" -p studio
mkdir -p "$contents/MacOS" "$resources/Licenses"
install -m 755 "$target_dir/release/$bin" "$contents/MacOS/$bin"
install -m 644 packaging/macos/Info.plist "$contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$contents/Info.plist"

helper="$contents/Library/LoginItems/ALI Layout Shortcut.app"
mkdir -p "$helper/Contents/MacOS"
install -m 644 packaging/macos/layout-shortcut.plist "$helper/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$helper/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$helper/Contents/Info.plist"
sdk=$(xcrun --sdk macosx --show-sdk-path)
xcrun --sdk macosx swiftc -O -sdk "$sdk" -target "arm64-apple-macos$min_macos" \
    packaging/macos/layout-shortcut.swift -o "$helper/Contents/MacOS/ali-layout-shortcut"

sips -s format icns "packaging/linux/$bin.png" --out "$resources/ALI.icns" >/dev/null
licenses=$resources/Licenses
install -m 644 LICENSE data/LICENSE-ZMK data/fonts/LICENSE-JetBrainsMono "$licenses/"
install -m 644 data/keymap-drawer/LICENSE "$licenses/LICENSE-keymap-drawer"

if [[ -n ${MACOS_SIGNING_IDENTITY:-} ]]; then
    signing=(--options runtime --timestamp --sign "$MACOS_SIGNING_IDENTITY")
    if [[ -n ${MACOS_SIGNING_KEYCHAIN:-} ]]; then
        signing+=(--keychain "$MACOS_SIGNING_KEYCHAIN")
    fi
    notary=(
        --key "${MACOS_NOTARY_KEY:?Path to the App Store Connect API key is required}"
        --key-id "${MACOS_NOTARY_KEY_ID:?App Store Connect API key ID is required}"
        --issuer "${MACOS_NOTARY_ISSUER:?App Store Connect issuer ID is required}"
    )
    codesign --force "${signing[@]}" "$helper"
    codesign --force "${signing[@]}" "$app"
    ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/notary.zip"
    xcrun notarytool submit "$stage/notary.zip" "${notary[@]}" --wait --output-format json > "$stage/notary.json"
    if [[ $(plutil -extract status raw -o - "$stage/notary.json") != Accepted ]]; then
        cat "$stage/notary.json" >&2
        id=$(plutil -extract id raw -o - "$stage/notary.json")
        xcrun notarytool log "$id" "${notary[@]}" >&2
        exit 1
    fi
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
else
    codesign --force --sign - "$helper"
    codesign --force --sign - "$app"
fi

codesign --verify --strict --deep "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
(cd "$stage" && shasum -a 256 "$name" > "$name.sha256")
mkdir -p "$output"
mv "$archive" "$archive.sha256" "$output/"
