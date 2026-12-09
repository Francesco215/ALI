#!/usr/bin/env bash
# Build (if needed) and launch ZMK Keymap Studio.
# Usage: ./run.sh [file.keymap] [extra app args]
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p studio --release
exec ./target/release/zmk-keymap-studio "$@"
