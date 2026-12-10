#!/usr/bin/env bash
# Set up a local ZMK build environment for a zmk-config repo.
#
#   scripts/zmk-setup.sh <path/to/zmk-config>
#
# Everything goes under $ZMK_STUDIO_HOME (default ~/.cache/zmk-keymap-studio):
#   venv/       Python with west, ninja and Zephyr's Python requirements (via uv)
#   sdk/        selected Zephyr SDK, and a managed ARM SDK if needed
#   workspace/  west workspace: zmk, zephyr and modules, from the config's west.yml
#
# The config repo itself is never written to. Re-running is safe: finished
# steps are skipped, and `west update` brings the workspace in line with the
# config's west.yml again. Progress lines start with "==> " so the app can
# show them.
set -euo pipefail

CONFIG_REPO=$(CDPATH= cd -- "${1:?usage: zmk-setup.sh <zmk-config repo>}" && pwd -P)
HOME_DIR=${ZMK_STUDIO_HOME:-$HOME/.cache/zmk-keymap-studio}
mkdir -p "$HOME_DIR"
HOME_DIR=$(CDPATH= cd -- "$HOME_DIR" && pwd -P)
PYTHON_VERSION=${ZMK_STUDIO_PYTHON:-3.12}
VENV=$HOME_DIR/venv
WS=$HOME_DIR/workspace
SDK_ROOT=$HOME_DIR/sdk
case "$(uname -s) $(uname -m)" in
    'Linux x86_64') SDK_HOST=linux-x86_64 ;;
    'Linux aarch64') SDK_HOST=linux-aarch64 ;;
    'Darwin arm64') SDK_HOST=macos-aarch64 ;;
    'Darwin x86_64') SDK_HOST=macos-x86_64 ;;
    *) echo "error: the Zephyr SDK is unavailable for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac

step() { echo "==> $*"; }

[[ -f $CONFIG_REPO/config/west.yml ]] || { echo "error: $CONFIG_REPO/config/west.yml not found" >&2; exit 1; }
# Started from a desktop launcher, PATH may lack the per-user bin folders
# that uv's installer uses.
export PATH="$PATH:$HOME/.local/bin:$HOME/.cargo/bin"
# Finder doesn't inherit Homebrew's PATH from a login shell.
if [[ $SDK_HOST == macos-* ]]; then
    export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"
fi
command -v uv >/dev/null || { echo "error: the uv Python installer is needed: see https://docs.astral.sh/uv/" >&2; exit 1; }
mkdir -p "$SDK_ROOT"

# Only publish readiness after west, Python and the selected SDK are ready.
# In particular, a failed west update can leave the new manifest on disk.
rm -f -- "$SDK_ROOT/selected" "$HOME_DIR/env.sh"

step "Python environment"
if [[ ! -x $VENV/bin/python ]]; then
    uv venv --quiet --python "$PYTHON_VERSION" "$VENV"
fi
# CMake 4 dropped compatibility with the old cmake_minimum_required()
# versions some Zephyr modules still declare, so pin a 3.x of our own.
uv pip install --quiet --python "$VENV/bin/python" west ninja "cmake>=3.20,<4"
export PATH=$VENV/bin:$PATH

step "West workspace"
mkdir -p "$WS/config"
# Only the manifest is copied; builds read the keymap from the real config dir.
cp "$CONFIG_REPO/config/west.yml" "$WS/config/west.yml"
if [[ ! -d $WS/.west ]]; then
    (cd "$WS" && west init -l config)
fi
step "Fetching ZMK and Zephyr (west update)"
(cd "$WS" && west update --narrow --fetch-opt=--depth=1)

step "Zephyr Python requirements"
uv pip install --quiet --python "$VENV/bin/python" -r "$WS/zephyr/scripts/requirements-base.txt"
# ZMK Studio's RPC messages are generated with nanopb, whose generator runs
# protoc from grpcio-tools and still imports pkg_resources (gone from
# setuptools 81 on).
if [[ -f $WS/modules/lib/nanopb/extra/requirements.txt ]]; then
    uv pip install --quiet --python "$VENV/bin/python" \
        -r "$WS/modules/lib/nanopb/extra/requirements.txt" "setuptools<81"
fi

# Zephyr 3.6+ names its SDK in SDK_VERSION. Older trees (ZMK v0.3 is on 3.5)
# only state a minimum in FindHostTools.cmake: take the last release of that
# series.
if [[ -n ${ZMK_STUDIO_SDK_VERSION:-} ]]; then
    SDK_VERSION=$ZMK_STUDIO_SDK_VERSION
elif [[ -f $WS/zephyr/SDK_VERSION ]]; then
    SDK_VERSION=$(tr -d '[:space:]' < "$WS/zephyr/SDK_VERSION")
else
    min=$(sed -n 's/^find_package(Zephyr-sdk \([0-9.]*\)).*/\1/p' "$WS/zephyr/cmake/modules/FindHostTools.cmake")
    case $min in
        0.15) SDK_VERSION=0.15.2 ;;
        0.16) SDK_VERSION=0.16.8 ;;
        *.*.*) SDK_VERSION=$min ;;
        *) echo "error: cannot tell which Zephyr SDK this Zephyr needs (minimum '$min'); set ZMK_STUDIO_SDK_VERSION" >&2; exit 1 ;;
    esac
fi
if [[ ! $SDK_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][A-Za-z0-9.-]+)?$ ]]; then
    echo "error: invalid Zephyr SDK version: $SDK_VERSION" >&2
    exit 1
fi

SDK_NAME=zephyr-sdk-$SDK_VERSION
MANAGED_SDK=$SDK_ROOT/$SDK_NAME
SCRATCH=$(mktemp -d "$SDK_ROOT/.setup.XXXXXXXX")
trap 'rm -rf -- "$SCRATCH"' EXIT

# Test the ARM tools themselves, including the linker and its runtime. A
# compiler file can exist in an incomplete SDK or be built for another host.
sdk_works() {
    local dir=$1
    local bin=$dir/arm-zephyr-eabi/bin
    if [[ -f $dir/cmake/zephyr/gnu/generic.cmake ]]; then
        bin=$dir/gnu/arm-zephyr-eabi/bin
    fi
    [[ -r $dir/sdk_version && $(<"$dir/sdk_version") == "$SDK_VERSION" &&
        -r $dir/cmake/Zephyr-sdkConfig.cmake &&
        -x $bin/arm-zephyr-eabi-gcc && -x $bin/arm-zephyr-eabi-objcopy ]] || return 1
    rm -f -- "$SCRATCH/probe.elf" "$SCRATCH/probe.bin"
    "$bin/arm-zephyr-eabi-gcc" -mcpu=cortex-m4 -mthumb -ffreestanding -nostdlib \
        -Wl,-e,divide -x c - -x none -lgcc -o "$SCRATCH/probe.elf" >/dev/null 2>&1 <<'EOF' &&
unsigned long long divide(unsigned long long a, unsigned long long b) { return a / b; }
EOF
        "$bin/arm-zephyr-eabi-objcopy" -O binary "$SCRATCH/probe.elf" "$SCRATCH/probe.bin" >/dev/null 2>&1 &&
        [[ -s $SCRATCH/probe.bin ]]
}

step "Checking for build tools on this computer"
SDK_DIR=
EXISTING_SDK=${ZEPHYR_SDK_INSTALL_DIR:-}
for candidate in \
    "$EXISTING_SDK" "${EXISTING_SDK:+$EXISTING_SDK/$SDK_NAME}" "$MANAGED_SDK" \
    "$HOME/$SDK_NAME" "$HOME/.local/$SDK_NAME" "$HOME/.local/opt/$SDK_NAME" \
    "$HOME/bin/$SDK_NAME" "/opt/$SDK_NAME" "/usr/local/$SDK_NAME" "/usr/$SDK_NAME"; do
    if [[ -n $candidate ]] && sdk_works "$candidate"; then
        SDK_DIR=$(CDPATH= cd -- "$candidate" && pwd -P)
        step "Using build tools already on this computer"
        break
    fi
done

if [[ -z $SDK_DIR ]]; then
    step "Downloading ARM build tools"
    base=https://github.com/zephyrproject-rtos/sdk-ng/releases/download/v$SDK_VERSION
    case $SDK_VERSION in
        0.15.*) archive_ext=tar.gz ;;
        *) archive_ext=tar.xz ;;
    esac
    tarball=${SDK_NAME}_${SDK_HOST}_minimal.$archive_ext
    curl -fL --retry 3 -o "$SCRATCH/$tarball" "$base/$tarball"
    tar -xf "$SCRATCH/$tarball" -C "$SCRATCH"
    rm "$SCRATCH/$tarball"
    # -t: fetch one toolchain. No -h (host tools) and no -c (would register
    # the SDK in ~/.cmake); builds pass ZEPHYR_SDK_INSTALL_DIR instead.
    (cd "$SCRATCH/$SDK_NAME" && ./setup.sh -t arm-zephyr-eabi)
    if ! sdk_works "$SCRATCH/$SDK_NAME"; then
        echo "error: the downloaded ARM build tools could not compile and link a test program" >&2
        exit 1
    fi
    if [[ -e $MANAGED_SDK || -L $MANAGED_SDK ]]; then
        mv -- "$MANAGED_SDK" "$SCRATCH/previous"
    fi
    mv -- "$SCRATCH/$SDK_NAME" "$MANAGED_SDK"
    if ! sdk_works "$MANAGED_SDK"; then
        echo "error: the ARM build tools could not run from $MANAGED_SDK" >&2
        exit 1
    fi
    SDK_DIR=$MANAGED_SDK
fi

{
    echo "# Generated by zmk-setup.sh: source it in Bash to build by hand."
    printf 'export PATH=%q:"$PATH"\n' "$VENV/bin"
    printf 'export ZEPHYR_SDK_INSTALL_DIR=%q\n' "$SDK_DIR"
    echo "export ZEPHYR_TOOLCHAIN_VARIANT=zephyr"
    printf 'export ZEPHYR_BASE=%q\n' "$WS/zephyr"
} > "$SCRATCH/env.sh"
mv -- "$SCRATCH/env.sh" "$HOME_DIR/env.sh"
printf '%s\n' "$SDK_DIR" > "$SCRATCH/selected"
mv -- "$SCRATCH/selected" "$SDK_ROOT/selected"
step "Done: $HOME_DIR"
