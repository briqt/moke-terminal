#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C
# Nothing in a package may depend on who builds it.
umask 022

# The caller passes the tag followed by an executable, an output directory
# and the release architecture. Require an actual native ELF on this runner.
[[ $# == 4 ]] || { echo "Expected tag, executable, output directory and architecture" >&2; exit 2; }
version=$(python3 -I scripts/version.py --field linux "$1")
stable=${version%%~*}
repository=$(<core/crates/moke-domain/src/update/repository.txt)
publisher=$(<scripts/package/publisher.txt)
contact=$(<scripts/package/contact.txt)
[[ -n $publisher && -n $contact && -n $repository ]]
tag=$1
input=$2
out=$3
arch=$4
[[ $input == /* && -f $input && -x $input && $out == /* ]]
case "$arch:$(uname -m)" in
    x64:x86_64) deb_arch=amd64; rpm_arch=x86_64; machine='Advanced Micro Devices X86-64' ;;
    arm64:aarch64) deb_arch=arm64; rpm_arch=aarch64; machine=AArch64 ;;
    *) echo "Expected the native Linux architecture" >&2; exit 2 ;;
esac
elf=$(readelf -h "$input")
[[ $elf == *ELF64* && $(awk -F': +' '/Machine:/{print $2}' <<<"$elf") == "$machine" ]]
prefix="$out/moke-terminal-$tag-linux-$arch"
app=com.mokelabs.terminal
bin=usr/bin/moke-terminal
helper=usr/libexec/moke-terminal/moke-netbridge
bridge="$PWD/build/netbridge/linux-$deb_arch/moke-netbridge"
[[ -x $bridge && ! -L $bridge && -s $bridge.licenses.txt ]]
[[ $(readelf -h "$bridge" | awk -F': +' '/Machine:/{print $2}') == "$machine" ]]
digest=$(sha256sum "$bridge" | cut -d ' ' -f 1)
grep -aFq "$digest" "$input" || { echo "Mismatched network helper" >&2; exit 1; }
icons=usr/share/icons/hicolor
fontdir=usr/share/moke-terminal/fonts
fonts=(noto_sans_symbols2.ttf symbols_nerd_font.ttf)
desktop=usr/share/applications/$app.desktop
# Only the launcher goes into the desktop application database.
menus=(
    "dolphin.desktop:kio/servicemenus/$app.desktop"
    "directory.nemo_action:nemo/actions/$app.nemo_action"
    "background.nemo_action:nemo/actions/$app-background.nemo_action"
    "pcmanfm.desktop:file-manager/actions/$app.desktop"
    "thunar.desktop:Thunar/sendto/$app.desktop"
)
man=usr/share/man/man1/moke-terminal.1.gz
: "${MOKE_VT_NATIVE:?Expected the folder of the terminal engine}"
notices=$MOKE_VT_NATIVE/NOTICES.txt
expected=$(python3 -c 'import json; print(json.load(open("scripts/vt/inputs.lock.json"))["notices_sha256"])')
sha256sum -c - <<<"$expected  $notices"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
