#!/usr/bin/env bash
# Build the portable Linux release and its update metadata.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Build on x86_64 Linux.' >&2; exit 1; }
bin=ali
# Keep the desktop and icon names used by existing AppImage installers.
id=zmk-keymap-studio
output=$PWD/target/dist
mkdir -p "$output"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app=$stage/AppDir

cargo build --locked --release -p studio
install -Dm755 "target/release/$bin" "$app/usr/bin/$bin"
install -Dm755 target/release/ali-layout-shortcut "$app/usr/bin/ali-layout-shortcut"
ln -s "usr/bin/$bin" "$app/AppRun"
install -Dm644 "packaging/linux/$bin.desktop" "$app/$id.desktop"
install -Dm644 "packaging/linux/$bin.png" "$app/$id.png"
ln -s "$id.png" "$app/.DirIcon"
licenses="$app/usr/share/licenses/$bin"
mkdir -p "$licenses"
cp LICENSE data/LICENSE-ZMK data/fonts/LICENSE-JetBrainsMono "$licenses/"
cp data/keymap-drawer/LICENSE "$licenses/LICENSE-keymap-drawer"

fetch() {
    curl -fsSL --retry 3 "https://github.com/AppImage/$1" -o "$stage/$2"
    echo "$3  $stage/$2" | sha256sum --check
}
fetch appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage tool ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
fetch type2-runtime/releases/download/20251108/runtime-x86_64 runtime 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
chmod +x "$stage/tool"
repo=${GITHUB_REPOSITORY:-Francesco215/ALI}
name=ALI-x86_64.AppImage
cd "$stage"
ARCH=x86_64 ./tool --appimage-extract-and-run --runtime-file "$stage/runtime" \
    -u "gh-releases-zsync|${repo%/*}|${repo#*/}|latest|$name.zsync" "$app" "$name"
test -s "$name.zsync"
sha256sum "$name" > "$output/$name.sha256"
mv "$name" "$name.zsync" "$output/"
