#!/usr/bin/env bash
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C

cd "$(dirname "$0")/.."
source linux/package-common.sh
deb=$prefix.deb
rpm=$prefix.rpm
[[ -s $deb && -s $rpm ]]
[[ $(dpkg-deb -f "$deb" Package) == moke-terminal ]]
[[ $(dpkg-deb -f "$deb" Architecture) == "$deb_arch" ]]
[[ $(dpkg-deb -f "$deb" Version) == "$version-1" ]]
deps=$(dpkg-deb -f "$deb" Depends)
[[ $deps == *'libgtk-4-1 (>= 4.14)'* && $deps == *'libadwaita-1-0 (>= 1.5)'* ]]
[[ $(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' "$rpm") == "moke-terminal $version-1 $rpm_arch" ]]
rpm -qpR "$rpm" >"$work/requires"
grep -Fx 'gtk4 >= 4.14' "$work/requires"
grep -Fx 'libadwaita >= 1.5' "$work/requires"
grep -F 'libc.so.6(' "$work/requires" >/dev/null
if [[ -n $rc ]]; then
    dpkg --compare-versions "$version-1" lt "$stable-1"
    [[ $(rpm --eval "%{lua:print(rpm.vercmp('$version', '$stable'))}") == -1 ]]
fi

dpkg-deb -x "$deb" "$work/deb"
mkdir "$work/rpm"
(cd "$work/rpm" && rpm2cpio "$rpm" | cpio --quiet --no-absolute-filenames -id)
for root in "$work/deb" "$work/rpm"; do
    [[ -x $root/$bin && ! -L $root/$bin ]]
    cmp "$input" "$root/$bin"
    desktop-file-validate "$root/$desktop"
    cmp "linux/$app.desktop" "$root/$desktop"
    cmp "linux/$app-48.png" "$root/$icons/48x48/apps/$app.png"
    cmp "linux/$app.png" "$root/$icons/256x256/apps/$app.png"
    cmp "linux/$app-512.png" "$root/$icons/512x512/apps/$app.png"
    cmp "linux/$app.svg" "$root/$icons/scalable/apps/$app.svg"
    for font in "${fonts[@]}"; do
        cmp "app/src/main/res/font/$font" "$root/$fontdir/$font"
    done
    gzip -cd "$root/$man" | cmp - linux/moke-terminal.1
    [[ -z $(find "$root" -type f -perm /6000 -print -quit) ]]
done
copyright=usr/share/doc/moke-terminal/copyright
test -s "$work/deb/$copyright"
grep -Fq 'Noto Sans Symbols 2: Copyright' "$work/deb/$copyright"
grep -Fq '== Symbols Nerd Font Mono ==' "$work/deb/$copyright"
cmp "$work/deb/$copyright" "$work/rpm/usr/share/licenses/moke-terminal/copyright"
