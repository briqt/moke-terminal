#!/usr/bin/env bash
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

if [[ $# != 3 ]]; then
    echo "Usage: bash windows/run.sh ssh-target windows-build-directory screenshot.png" >&2
    exit 2
fi
target=$1
remote=$2
output=$3
[[ $target != -* && $remote =~ ^[A-Za-z]:/[a-zA-Z0-9_./-]+$ && $remote != *..* ]] || exit 2
root=$(cd "$(dirname "$0")/.." && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/windows/native/target}"
: "${MOKE_VT_NATIVE:?Set MOKE_VT_NATIVE to the terminal engine build directory}"
if [[ -n ${MOKE_MSVC_ROOT:-} ]]; then
    x=$MOKE_MSVC_ROOT
    llvm=$(dirname "$(command -v clang-cl)")
    export CC_x86_64_pc_windows_msvc="$llvm/clang-cl"
    export CXX_x86_64_pc_windows_msvc="$llvm/clang-cl"
    export AR_x86_64_pc_windows_msvc="$llvm/llvm-lib"
    headers="--target=x86_64-pc-windows-msvc -imsvc$x/crt/include -imsvc$x/sdk/include/ucrt -imsvc$x/sdk/include/um -imsvc$x/sdk/include/shared"
    export CFLAGS_x86_64_pc_windows_msvc="$headers"
    export CXXFLAGS_x86_64_pc_windows_msvc="$headers"
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER="$llvm/lld-link"
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-L native=$x/crt/lib/x86_64 -L native=$x/sdk/lib/ucrt/x86_64 -L native=$x/sdk/lib/um/x86_64"
fi
(
    # Cargo reads .cargo/config.toml from the working directory, but the pinned
    # toolchain is declared below core.
    cd "$root/windows/native"
    RUSTUP_TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$root/core/rust-toolchain.toml")
    export RUSTUP_TOOLCHAIN
    cargo rustc --target x86_64-pc-windows-msvc --locked --release --lib -- -Cdebug-assertions=yes
)
bin="$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/release"
stage=("$root/scripts/windows/stage-conpty.py" "$bin")
if [[ -n ${MOKE_CONPTY_PACKAGE:-} ]]; then stage+=(--package "$MOKE_CONPTY_PACKAGE"); fi
python3 "${stage[@]}"

options=(-o BatchMode=yes)
if [[ -n ${MOKE_SSH_CONTROL:-} ]]; then
    options+=(-o ControlMaster=auto -o ControlPersist=10m -o "ControlPath=$MOKE_SSH_CONTROL")
fi
name=run-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')
path="$remote/$name"
winpath=$(printf '%s' "$path" | tr / '\\')
echo "Build directory $path"
export COPYFILE_DISABLE=1
tar -cf - --exclude=bin --exclude=obj --exclude='.*' -C "$root/windows" app tools \
    -C "$bin" moke_win.dll conpty |
    ssh "${options[@]}" "$target" "cmd /d /c \"mkdir $winpath && tar -xf - -C $winpath\""
ssh "${options[@]}" "$target" "powershell.exe -NoProfile -NonInteractive -File $winpath\\tools\\Build.ps1"
scp "${options[@]}" "$target:$path/window.png" "$output"
