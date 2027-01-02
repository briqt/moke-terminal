#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail

# Shared by the app build and both disk image commands.
mac_fail() { printf 'macOS: %s\n' "$*" >&2; exit 1; }

mac_minimum() {
  swift package --package-path macos dump-package | python3 -I -c '
import json, sys
version, = [p["version"] for p in json.load(sys.stdin)["platforms"] if p["platformName"] == "macos"]
print(version)'
}

mac_version() {
  local values
  values=$(python3 -I scripts/version.py "$@") || mac_fail "Invalid application version"
  read -r version build <<<"$values"
  [[ -n $version && -n $build ]] || mac_fail "Missing application version"
}

mac_package_paths() {
  [[ $# == 3 ]] || mac_fail "Usage: $0 TAG APP OUTPUT_DIRECTORY"
  mac_version "$1"
  [[ $2 == /*/'Moke Terminal.app' && -d $2 && ! -L $2 && $3 == /* ]] ||
    mac_fail "Expected an absolute app path and output folder"
  app=$2
  image="$3/moke-terminal-$1-macos-arm64.dmg"
}

mac_check_app() {
  local app=$1 id=$2 plist="$1/Contents/Info.plist" exe="$1/Contents/MacOS/Moke"
  local minimum
  minimum=$(mac_minimum)
  local resources="$1/Contents/Resources" item load
  [[ -f $exe && -x $exe && ! -L $app && -z $(find "$app" -type l -print -quit) ]] ||
    mac_fail "Expected a standalone application with an executable and no links"
  [[ $(plutil -extract CFBundleIdentifier raw "$plist") == "$id" &&
     $(plutil -extract CFBundleIconFile raw "$plist") == Moke.icns &&
     $(plutil -extract CFBundleExecutable raw "$plist") == Moke &&
     $(plutil -extract CFBundlePackageType raw "$plist") == APPL &&
     $(plutil -extract MokeReleaseVersion raw "$plist") == "$version" &&
     $(plutil -extract CFBundleShortVersionString raw "$plist") == "${version%%-*}" &&
     $(plutil -extract CFBundleVersion raw "$plist") == "$build" &&
     $(plutil -extract LSMinimumSystemVersion raw "$plist") == "$minimum" ]] ||
    mac_fail "Bundle metadata does not match the release"
  [[ $(xcrun lipo -archs "$exe") == arm64 ]] || mac_fail "Expected arm64"
  load=$(xcrun vtool -show-build "$exe")
  [[ $(awk '$1 == "platform" {print $2}' <<<"$load") == MACOS &&
     $(awk '$1 == "minos" {print $2}' <<<"$load") == "$minimum" ]] ||
    mac_fail "Expected a macOS $minimum deployment target"
  for item in macos/Resources/*.lproj; do
    diff -qr "$item" "$resources/${item##*/}"
    plutil -extract NSLocalNetworkUsageDescription raw "$item/InfoPlist.strings" | grep -q .
  done
  for item in app/src/main/res/font/*.ttf; do
    cmp "$item" "$resources/${item##*/}"
  done
  for item in viewer.html viewer.css viewer.js; do
    cmp "app/src/main/assets/viewer/$item" "$resources/viewer/$item"
  done
  cmp app/src/main/assets/viewer/NOTICES.txt "$resources/licenses/viewer.txt"
  cmp macos/Resources/Moke.icns "$resources/Moke.icns"
  local helper="$app/Contents/Helpers/moke-netbridge" digest
  [[ -x $helper && -f $helper && $(xcrun lipo -archs "$helper") == arm64 &&
     $(stat -f '%Lp' "$helper") == 755 ]] || mac_fail "Invalid network helper"
  codesign --verify --strict -R="identifier \"$id.netbridge\"" "$helper"
  digest=$(shasum -a 256 "$helper" | cut -d ' ' -f 1)
  LC_ALL=C grep -aFq "$digest" "$exe" || mac_fail "Mismatched network helper"
  digest=$(codesign --display -vvvv "$helper" 2>&1 | sed -n 's/^CDHash=//p')
  [[ $digest =~ ^[0-9a-f]{40}$ ]] && LC_ALL=C grep -aFq "$digest" "$exe" ||
    mac_fail "Mismatched network code signature"
  grep -Fq '== Go ' "$resources/licenses/network.txt" || mac_fail "Missing network licenses"
  cmp LICENSE "$resources/licenses/LICENSE"
  for item in fonts rust terminal; do
    [[ -s "$resources/licenses/$item.txt" ]] || mac_fail "Missing $item notices"
  done
  [[ $(shasum -a 256 "$resources/licenses/terminal.txt" | cut -d ' ' -f 1) == $(plutil -extract notices_sha256 raw scripts/vt/inputs.lock.json) ]] ||
    mac_fail "Terminal notices do not match the pinned source"
  codesign --verify --deep --strict -R="identifier \"$id\"" "$app"
  [[ $(codesign -dv "$app" 2>&1 | sed -n 's/^Signature=//p') == adhoc ]] ||
    mac_fail "Expected a complete ad hoc signature"
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return; fi
cd "$(dirname "$0")/.."
mac_package_paths "$@"
mac_check_app "$app" com.mokelabs.terminal
[[ -s $image && ! -L $image ]] || mac_fail "Missing disk image"
hdiutil verify "$image"
[[ $(hdiutil imageinfo -plist "$image" | plutil -extract Format raw -) == UDZO ]] ||
  mac_fail "Expected a compressed read-only disk image"

# Use a fresh mount point. Never detach an existing volume, even on failure.
mountpoint=$(mktemp -d "${TMPDIR:-/tmp}/moke-image.XXXXXXXX")
cleanup() {
  if [[ -d $mountpoint ]]; then
    if [[ $(stat -f %d "$mountpoint") != "$(stat -f %d "$mountpoint/..")" ]]; then
      hdiutil detach "$mountpoint" || exit 1
    fi
    if [[ -d $mountpoint ]]; then rmdir "$mountpoint"; fi
  fi
}
trap cleanup EXIT
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mountpoint" "$image"
[[ $(readlink "$mountpoint/Applications") == /Applications ]] || mac_fail "Missing Applications link"
mounted="$mountpoint/Moke Terminal.app"
mac_check_app "$mounted" com.mokelabs.terminal
diff -qr "$app" "$mounted"
