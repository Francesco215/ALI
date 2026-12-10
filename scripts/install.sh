#!/usr/bin/env bash
# Install ALI for the current user, or refresh the managed AppImage on launch.
set -euo pipefail

main() {
    local mode=${1:-install} name=ALI-x86_64.AppImage id=zmk-keymap-studio
    local base=${XDG_DATA_HOME:-"$HOME/.local/share"}
    local repo=Francesco215/ALI
    local releases=https://github.com/$repo/releases/latest/download
    local dir="$base/ali" cli="$HOME/.local/bin/ali"
    local desktop="$base/applications/$id.desktop"
    local digest filename launcher icon icon_file local_dist
    if [[ $mode == --local ]]; then
        local_dist=$(dirname -- "${BASH_SOURCE[0]}")/../target/dist
    fi

    [[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'ALI requires 64-bit Intel or AMD Linux.' >&2; return 1; }
    mkdir -p "$dir"
    exec 9>"$dir/.install.lock"
    flock -w 60 9 || { echo 'Another ALI installation is in progress.' >&2; return 1; }
    stage=$(mktemp -d "$dir/.install.XXXXXXXX")
    trap 'rm -rf -- "$stage"' EXIT

    # Older launchers still point to this AppImage. Refresh the label when writable.
    if [[ $mode == --update && -f $desktop && ! -L $desktop ]] &&
        grep -Fxq 'Name=ALI — ZMK Keymap Studio' "$desktop" &&
        sed 's/^Name=ALI — ZMK Keymap Studio$/Name=ALI/' "$desktop" > "$stage/$id.desktop" &&
        chmod --reference="$desktop" "$stage/$id.desktop"; then
        mv -fT "$stage/$id.desktop" "$desktop" || true
    fi

    download() {
        if [[ $mode == --local ]]; then
            cp -- "$local_dist/$1" "$stage/$1"
            return
        fi
        if curl --fail --silent --location --proto '=https' --proto-redir '=https' \
            --connect-timeout 10 --max-time 180 --retry 2 "$releases/$1" -o "$stage/$1"; then
            return
        fi
        if command -v gh >/dev/null && GH_PROMPT_DISABLED=1 GH_NO_UPDATE_NOTIFIER=1 \
            gh release download --repo "github.com/$repo" --pattern "$1" --output "$stage/$1" --clobber; then
            return
        fi
        echo 'Could not download ALI. For private releases, sign in with GitHub CLI or download ALI from GitHub.' >&2
        return 1
    }
    download "$name.sha256"
    read -r digest filename < "$stage/$name.sha256"
    [[ $digest =~ ^[0-9a-f]{64}$ && $filename == "$name" ]] || { echo 'Invalid release checksum.' >&2; return 1; }
    if [[ -f "$dir/$name" && $(sha256sum < "$dir/$name") == "$digest  -" ]]; then
        if [[ $mode == --update ]]; then echo 'ALI is up to date.'; return; fi
        cp "$dir/$name" "$stage/$name"
    else
        download "$name"
        (cd "$stage" && printf '%s  %s\n' "$digest" "$name" | sha256sum --check --status) || {
            echo 'The download failed verification. Try again.' >&2; return 1;
        }
    fi
    chmod 755 "$stage/$name"
    if [[ $mode != --update ]]; then
        if [[ -e "$cli" || -L "$cli" ]] && [[ $(readlink "$cli") != "$dir/$name" ]]; then
            echo "$cli already exists. Move it before installing ALI." >&2; return 1
        fi
        mkdir -p "$HOME/.local/bin" "$base/applications" "$base/icons/hicolor/512x512/apps"
        (cd "$stage" && "./$name" --appimage-extract "$id.png" >/dev/null &&
            "./$name" --appimage-extract "$id.desktop" >/dev/null)
        icon_file="$base/icons/hicolor/512x512/apps/$id.png"
        install -m644 "$stage/squashfs-root/$id.png" "$icon_file"
        # A file path lets the launcher find the icon even with a stale theme cache.
        icon=$(printf '%s' "$icon_file" | sed 's/\\/\\\\/g')
        # Escape an absolute executable path for both desktop-entry parsing stages.
        launcher=$(printf '%s' "$dir/$name" | sed 's/[%]/%%/g; s/[\\"$`]/\\&/g; s/\\/\\\\/g')
        while IFS= read -r line; do
            case "$line" in
                Exec=*) printf 'Exec="%s" %%f\n' "$launcher";;
                Icon=*) printf 'Icon=%s\n' "$icon";;
                *) printf '%s\n' "$line";;
            esac
        done < "$stage/squashfs-root/$id.desktop" > "$stage/$id.desktop"
        install -m644 "$stage/$id.desktop" "$desktop"
        ln -sfnT "$dir/$name" "$cli"
    fi
    mv -fT "$stage/$name" "$dir/$name"
    if [[ $mode == --update ]]; then echo 'Update ready'; else echo 'ALI is installed. Open it from your applications or run ~/.local/bin/ali.'; fi
}

main "$@"
