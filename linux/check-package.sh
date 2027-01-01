#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C

cd "$(dirname "$0")/.."
source linux/package-common.sh
deb=$prefix.deb
rpm=$prefix.rpm
[[ -s $deb && -s $rpm ]]
[[ $("$input" --version) == "Moke Terminal ${tag#v}" ]]
[[ $(dpkg-deb -f "$deb" Homepage) == "$repository" ]]
[[ $(dpkg-deb -f "$deb" Maintainer) == "$publisher <$contact>" ]]
[[ $(rpm -qp --qf '%{URL}' "$rpm") == "$repository" ]]
[[ $(dpkg-deb -f "$deb" Package) == moke-terminal ]]
[[ $(dpkg-deb -f "$deb" Architecture) == "$deb_arch" ]]
[[ $(dpkg-deb -f "$deb" Version) == "$version-1" ]]
deps=$(dpkg-deb -f "$deb" Depends)
[[ $(dpkg-deb -f "$deb" Recommends) == glib-networking && $deps != *glib-networking* ]]
[[ $deps == *'libgtk-4-1 (>= 4.14)'* && $deps == *'libadwaita-1-0 (>= 1.5)'* && $deps == *'libc6 ('* ]]
[[ -z $(tr ',' '\n' <<<"$deps" | awk '{print $1}' | sort | uniq -d) ]]
# Neither package runs anything as root, and all files belong to root.
[[ $(dpkg-deb --ctrl-tarfile "$deb" | tar -t | sort | xargs) == './ ./control' ]]
[[ $(dpkg-deb --fsys-tarfile "$deb" | tar -tv | awk '{print $2}' | sort -u) == root/root ]]
[[ -z $(rpm -qp --scripts --triggers --filetriggers "$rpm") ]]
[[ $(rpm -qp --qf '[%{FILEUSERNAME}/%{FILEGROUPNAME}\n]' "$rpm" | sort -u) == root/root ]]
license=$(rpm -qp --qf '%{LICENSE}' "$rpm")
for term in GPL-3.0-or-later BSD-3-Clause ISC MIT Unicode-3.0 OFL-1.1 CC-BY-4.0 'Apache-2.0 WITH LLVM-exception'; do
    [[ " AND $license AND " == *" AND $term AND "* ]]
done
[[ $(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' "$rpm") == "moke-terminal $version-1 $rpm_arch" ]]
rpm -qpR "$rpm" >"$work/requires"
[[ $(rpm -qp --recommends "$rpm") == glib-networking ]]
if grep -Fq glib-networking "$work/requires"; then exit 1; fi
grep -Fx 'gtk4 >= 4.14' "$work/requires"
grep -Fx 'libadwaita >= 1.5' "$work/requires"
grep -F 'libc.so.6(' "$work/requires" >/dev/null
if [[ $version != "$stable" ]]; then
    dpkg --compare-versions "$version-1" lt "$stable-1"
    [[ $(rpm --eval "%{lua:print(rpm.vercmp('$version', '$stable'))}") == -1 ]]
fi

dpkg-deb -x "$deb" "$work/deb"
mkdir "$work/rpm"
(cd "$work/rpm" && rpm2cpio "$rpm" | cpio --quiet --no-absolute-filenames -id)
for root in "$work/deb" "$work/rpm"; do
    [[ -x $root/$bin && ! -L $root/$bin ]]
    cmp "$input" "$root/$bin"
    [[ -x $root/$helper && ! -L $root/$helper && $(stat -c %a "$root/$helper") == 755 ]]
    cmp "$bridge" "$root/$helper"
    desktop-file-validate "$root/$desktop"
    cmp "linux/$app.desktop" "$root/$desktop"
    if grep -q '^MimeType=' "$root/$desktop"; then
        echo 'The terminal launcher must not claim file associations' >&2
        exit 1
    fi
    for menu in "${menus[@]}"; do
        cmp "linux/menus/${menu%%:*}" "$root/usr/share/${menu#*:}"
    done
    desktop-file-validate "$root/usr/share/Thunar/sendto/$app.desktop"
    cmp "linux/$app-48.png" "$root/$icons/48x48/apps/$app.png"
    cmp "linux/$app.png" "$root/$icons/256x256/apps/$app.png"
    cmp "linux/$app-512.png" "$root/$icons/512x512/apps/$app.png"
    cmp "linux/$app.svg" "$root/$icons/scalable/apps/$app.svg"
    for font in "${fonts[@]}"; do
        cmp "app/src/main/res/font/$font" "$root/$fontdir/$font"
    done
    gzip -cd "$root/$man" | cmp - linux/moke-terminal.1
    [[ -z $(find "$root" ! -type l -perm /6022 -print -quit) ]]
done
copyright=usr/share/doc/moke-terminal/copyright
# The texts of the app and of the terminal engine, the crates and the standard library, the fonts, and Apache-2.0.
start=$(cat COPYRIGHT.md LICENSE "$notices" "$bridge.licenses.txt" | wc -c)
cat COPYRIGHT.md LICENSE "$notices" "$bridge.licenses.txt" | cmp -n "$start" - "$work/deb/$copyright"
tail -c "$(wc -c <LICENSE-APACHE-2.0.txt)" "$work/deb/$copyright" | cmp - LICENSE-APACHE-2.0.txt
for part in 'russh' 'aws-lc-sys' 'gtk4' 'Rust standard library' 'Terminal color schemes' \
    'Noto Sans Symbols 2: Copyright' '== Symbols Nerd Font Mono =='; do
    grep -Fq "$part" <(tail -c +"$((start + 1))" "$work/deb/$copyright")
done
cmp "$work/deb/$copyright" "$work/rpm/usr/share/licenses/moke-terminal/copyright"
