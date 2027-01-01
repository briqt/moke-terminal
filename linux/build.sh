#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."
case $(uname -sm) in
    "Linux x86_64") arch=amd64 ;;
    "Linux aarch64") arch=arm64 ;;
    *) echo "Expected a native Linux build" >&2; exit 1 ;;
esac
[[ $# -le 2 ]] || { echo "Expected [debug|release] [TAG]" >&2; exit 2; }
MOKE_RELEASE_TAG=$(python3 -I scripts/version.py --field tag "${@:2}")
export MOKE_RELEASE_TAG
case ${1:-release} in
    release) flags=(--release) ;;
    debug) flags=() ;;
    *) echo "Expected debug or release" >&2; exit 1 ;;
esac
bash scripts/build-netbridge-host.sh linux "$arch"
helper="$PWD/build/netbridge/linux-$arch/moke-netbridge"
MOKE_NETBRIDGE_SHA256=$(sha256sum "$helper" | cut -d ' ' -f 1)
export MOKE_NETBRIDGE_SHA256
cargo build --locked --manifest-path linux/Cargo.toml "${flags[@]}"
if [[ ${1:-release} == debug ]]; then
    install -m 755 "$helper" "${CARGO_TARGET_DIR:-linux/target}/debug/moke-netbridge"
fi
