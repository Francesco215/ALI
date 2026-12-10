#!/usr/bin/env bash
# Build the native Debian/Ubuntu package and its desktop launcher.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(dpkg --print-architecture) == amd64 ]] || { echo 'Build on amd64 Debian or Ubuntu.' >&2; exit 1; }
bin=ali
# Keep the package and desktop IDs used by existing installations.
id=zmk-keymap-studio
version=${1:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' crates/studio/Cargo.toml)}
dpkg --validate-version "$version"
output=$PWD/target/dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
package=$stage/package

cargo build --locked --release -p studio
install -Dm755 "target/release/$bin" "$package/usr/bin/$bin"
install -Dm755 target/release/ali-layout-shortcut "$package/usr/bin/ali-layout-shortcut"
ln -s "$bin" "$package/usr/bin/$id"
install -Dm644 "packaging/linux/$bin.desktop" "$package/usr/share/applications/$id.desktop"
install -Dm644 "packaging/linux/$bin.png" "$package/usr/share/icons/hicolor/512x512/apps/$id.png"
install -Dm644 "packaging/linux/$bin.svg" "$package/usr/share/icons/hicolor/scalable/apps/$id.svg"

docs="$package/usr/share/doc/$id"
install -Dm644 LICENSE "$docs/copyright"
install -m644 data/LICENSE-ZMK data/fonts/LICENSE-JetBrainsMono "$docs/"
install -m644 data/keymap-drawer/LICENSE "$docs/LICENSE-keymap-drawer"

mkdir -p "$stage/debian" "$package/DEBIAN"
cat > "$stage/debian/control" <<EOF
Source: $id

Package: $id
Architecture: amd64
EOF
dependencies=$(cd "$stage" && dpkg-shlibdeps -O -e"$package/usr/bin/$bin")
cat > "$package/DEBIAN/control" <<EOF
Package: $id
Version: $version
Architecture: amd64
Section: utils
Priority: optional
Maintainer: ALI contributors <47751420+Francesco215@users.noreply.github.com>
Depends: ${dependencies#shlibs:Depends=}, hicolor-icon-theme, libegl1, libfontconfig1, libvulkan1, libwayland-client0, libwayland-egl1
Recommends: mesa-vulkan-drivers | vulkan-icd
Homepage: https://github.com/Francesco215/ALI
Description: ALI, a keyboard-first editor for ZMK keymaps
 Edit the keys and layers on a drawing of your keyboard and save the
 changes back to your keymap file.
EOF

mkdir -p "$output"
dpkg-deb --root-owner-group -Zxz --build "$package" "$stage/ALI-amd64.deb"
mv "$stage/ALI-amd64.deb" "$output/ALI-amd64.deb"
