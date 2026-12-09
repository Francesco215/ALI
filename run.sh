#!/usr/bin/env bash
# Build (if needed) and launch ZMK Keymap Studio.
# Usage: ./run.sh [file.keymap] [extra app args]   (defaults to fixtures/corne.keymap)
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p studio --release
if [ $# -eq 0 ] || [[ "$1" == --* ]]; then set -- fixtures/corne.keymap "$@"; fi
exec ./target/release/zmk-keymap-studio "$@"
