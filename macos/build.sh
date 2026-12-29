#!/usr/bin/env bash
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
config=${1:-release}
case $config in
  debug) flags=() ;;
  release) flags=(--release) ;;
  *) echo "Usage: $0 [debug|release]" >&2; exit 2 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=13.0
if [[ -z ${MOKE_VT_NATIVE:-} && ! -s app/libs/rust-core/native/host/libghostty-vt.a ]]; then
  export MOKE_VT_NATIVE="$root/build/vt-host"
  python3 scripts/vt/native.py build-host "$MOKE_VT_NATIVE"
fi
(
  cd core
  cargo rustc --locked -p moke-desktop --lib --crate-type staticlib "${flags[@]}"
)
lib="${CARGO_TARGET_DIR:-$root/core/target}/$config"
test -s "$lib/libmoke_desktop.a"
# Force a new link when only the external static library changed.
stamp=$(shasum -a 256 "$lib/libmoke_desktop.a" | cut -d ' ' -f 1)
swift build --package-path macos -c "$config" -Xlinker "-L$lib" -Xswiftc "-DMOKE_NATIVE_$stamp"
bin=$(swift build --package-path macos -c "$config" --show-bin-path)
stage=$(mktemp -d "$root/macos/.build/package.XXXXXXXX")
bundle="$stage/Moke Terminal.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 755 "$bin/Moke" "$bundle/Contents/MacOS/Moke"
install -m 644 macos/Info.plist "$bundle/Contents/Info.plist"
if [[ $config == debug ]]; then
  plutil -replace CFBundleIdentifier -string com.mokelabs.terminal.debug "$bundle/Contents/Info.plist"
fi
cp -R macos/Resources/*.lproj "$bundle/Contents/Resources/"
for font in jetbrains_mono noto_sans_symbols2 symbols_nerd_font; do
  install -m 644 "app/src/main/res/font/$font.ttf" "$bundle/Contents/Resources/"
done
plutil -lint "$bundle/Contents/Info.plist"
printf '%s\n' "$bundle"
