#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."
source macos/check-package.sh
root=$PWD
config=${1:-release}
[[ $# -le 2 && $(uname -sm) == "Darwin arm64" ]] || mac_fail "Expected an arm64 Mac and [debug|release] [TAG]"
identifier=com.mokelabs.terminal
case $config in
  debug) flags=(--profile dev); identifier+=.debug ;;
  release) flags=(--release) ;;
  *) mac_fail "Usage: $0 [debug|release] [TAG]" ;;
esac
mac_version "${@:2}"
MACOSX_DEPLOYMENT_TARGET=$(mac_minimum)
export MACOSX_DEPLOYMENT_TARGET
bash scripts/build-netbridge-host.sh darwin arm64
helper="$root/build/netbridge/darwin-arm64/moke-netbridge"
# Sign nested code first. The application accepts only this signed image.
codesign --force --sign - --timestamp=none --identifier "$identifier.netbridge" "$helper"
MOKE_NETBRIDGE_SHA256=$(shasum -a 256 "$helper" | cut -d ' ' -f 1)
MOKE_NETBRIDGE_CDHASH=$(codesign --display -vvvv "$helper" 2>&1 | sed -n 's/^CDHash=//p')
[[ $MOKE_NETBRIDGE_CDHASH =~ ^[0-9a-f]{40}$ ]] || mac_fail "Missing network code signature"
export MOKE_NETBRIDGE_SHA256 MOKE_NETBRIDGE_CDHASH
if [[ -n ${MOKE_VT_NATIVE:-} ]]; then
  MOKE_VT_NATIVE=$(cd "$MOKE_VT_NATIVE" && pwd -P)
elif [[ ! -s app/libs/rust-core/native/host/libghostty-vt.a ]]; then
  export MOKE_VT_NATIVE="$root/build/vt-host"
  # It is made of these files alone, so it serves until one of them changes.
  made=$(shasum -a 256 scripts/vt/*.* | shasum -a 256 | cut -d ' ' -f 1)
  if [[ ! -f $MOKE_VT_NATIVE/made || $(<"$MOKE_VT_NATIVE/made") != "$made" ]]; then
    rm -rf "$MOKE_VT_NATIVE"
    python3 scripts/vt/native.py build-host "$MOKE_VT_NATIVE"
    printf '%s\n' "$made" > "$MOKE_VT_NATIVE/made"
  fi
fi
(
  cd core
  MOKE_RELEASE_TAG="v$version" cargo rustc --locked -p moke-desktop --lib --crate-type staticlib "${flags[@]}"
)
lib=$(cd core && cd "${CARGO_TARGET_DIR:-target}/$config" && pwd -P)
test -s "$lib/libmoke_desktop.a"
# Force a new link when only the external static library changed.
stamp=$(shasum -a 256 "$lib/libmoke_desktop.a" | cut -d ' ' -f 1)
swift build --package-path macos -c "$config" -Xlinker "-L$lib" -Xswiftc "-DMOKE_NATIVE_$stamp"
bin=$(swift build --package-path macos -c "$config" --show-bin-path)
stage=$(mktemp -d "$root/macos/.build/package.XXXXXXXX")
bundle="$stage/Moke Terminal.app"
plist="$bundle/Contents/Info.plist"
resources="$bundle/Contents/Resources"
licenses="$resources/licenses"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Helpers" "$licenses"
install -m 755 "$helper" "$bundle/Contents/Helpers/moke-netbridge"
install -m 644 "$helper.licenses.txt" "$licenses/network.txt"
install -m 755 "$bin/Moke" "$bundle/Contents/MacOS/Moke"
install -m 644 macos/Info.plist "$plist"
plutil -replace CFBundleIdentifier -string "$identifier" "$plist"
# Keep the numeric system version separate from the full prerelease label.
plutil -insert LSMinimumSystemVersion -string "$MACOSX_DEPLOYMENT_TARGET" "$plist"
plutil -insert CFBundleShortVersionString -string "${version%%-*}" "$plist"
plutil -insert CFBundleVersion -string "$build" "$plist"
plutil -insert MokeReleaseVersion -string "$version" "$plist"
cp -R macos/Resources/*.lproj "$resources/"
install -m 644 macos/Resources/Moke.icns "$resources/"
bash scripts/verify-bundled-fonts.sh check
install -m 644 app/src/main/res/font/*.ttf "$resources/"
bash scripts/verify-webviewer.sh check
viewer=app/src/main/assets/viewer
mkdir "$resources/viewer"
install -m 644 "$viewer"/viewer.{html,css,js} "$resources/viewer/"
install -m 644 "$viewer/NOTICES.txt" "$licenses/viewer.txt"
install -m 644 LICENSE "$licenses/"
shasum -a 256 -c scripts/app-notices.sha256
sed -n '/^== JetBrains Mono, Noto Sans Symbols 2 ==$/,$p' app/src/main/assets/notices/app.txt |
  sed 's/(see AndroidX)/(see Apache License below)/' > "$licenses/fonts.txt"
test -s "$licenses/fonts.txt"
printf '\n' >> "$licenses/fonts.txt"
cat LICENSE-APACHE-2.0.txt >> "$licenses/fonts.txt"
install -m 644 "${MOKE_VT_NATIVE:-app/libs/rust-core/native}/NOTICES.txt" "$licenses/terminal.txt"
(
  cd core
  target=aarch64-apple-darwin
  cargo metadata --locked --format-version 1 --filter-platform "$target" > "$stage/metadata.json"
  cargo tree --locked -p moke-desktop --target "$target" -e normal,no-proc-macro --prefix none --format '{p}' > "$stage/tree.txt"
  python3 -B -X utf8 ../scripts/rust-notices.py "$stage/metadata.json" "$stage/tree.txt" \
    "$(rustc --print target-libdir --target "$target")" "$licenses/rust.txt"
)
codesign --force --sign - --timestamp=none "$bundle"
mac_check_app "$bundle" "$identifier"
cmp "$helper.licenses.txt" "$licenses/network.txt"
printf '%s\n' "$bundle"
