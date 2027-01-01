#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C

cd "$(dirname "$0")/.."
source linux/package-common.sh
mkdir -p "$out"
desktop-file-validate "linux/$app.desktop"
root="$work/root"
install -Dm755 "$input" "$root/$bin"
install -Dm755 "$bridge" "$root/$helper"
install -Dm644 "linux/$app.desktop" "$root/$desktop"
for menu in "${menus[@]}"; do
    install -Dm644 "linux/menus/${menu%%:*}" "$root/usr/share/${menu#*:}"
done
install -Dm644 "linux/$app-48.png" "$root/$icons/48x48/apps/$app.png"
install -Dm644 "linux/$app.png" "$root/$icons/256x256/apps/$app.png"
install -Dm644 "linux/$app-512.png" "$root/$icons/512x512/apps/$app.png"
install -Dm644 "linux/$app.svg" "$root/$icons/scalable/apps/$app.svg"
bash scripts/verify-bundled-fonts.sh check
sha256sum -c scripts/app-notices.sha256
for font in "${fonts[@]}"; do
    install -Dm644 "app/src/main/res/font/$font" "$root/$fontdir/$font"
done
install -d "$root/$(dirname "$man")"
gzip -9n <linux/moke-terminal.1 >"$root/$man"

target=$(rustc -vV | sed -n 's/^host: //p')
[[ $target == "$rpm_arch-unknown-linux-gnu" ]]
cargo metadata --locked --manifest-path linux/Cargo.toml --format-version 1 \
    --filter-platform "$target" >"$work/meta.json"
cargo tree --locked --manifest-path linux/Cargo.toml --target "$target" \
    -e normal,no-proc-macro --prefix none --format '{p}' >"$work/tree"
python3 -B scripts/rust-notices.py "$work/meta.json" "$work/tree" \
    "$(rustc --print target-libdir)" "$work/rust.txt"
sed -n '/^Noto Sans Symbols 2: Copyright/,$p' app/src/main/assets/notices/app.txt |
    sed -e 's/(see AndroidX)/(see Apache License below)/' \
        -e 's/(see JetBrains Mono)/(see SIL Open Font License above)/g' >"$work/fonts.txt"
test -s "$work/fonts.txt"
cat COPYRIGHT.md LICENSE "$notices" "$bridge.licenses.txt" "$work/rust.txt" \
    "$work/fonts.txt" LICENSE-APACHE-2.0.txt >"$work/copyright"

# Build both distribution packages from the same executable and license texts.
top="$work/rpm"
mkdir -p "$top"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
cp -R "$root" "$top/SOURCES/payload"
cp "$work/copyright" "$top/SOURCES/"
awk '$1!="moke-linux" && $2 ~ /^v[0-9]/ && $0 !~ / \(\/.*\)/ {
    sub(/^v/,"",$2); sub(/\+.*/,"",$2); print "Provides: bundled(crate(" $1 ")) = " $2
}' "$work/tree" | sort -u >"$top/SOURCES/crates.inc"
test -s "$top/SOURCES/crates.inc"
license=$(python3 -B linux/license-tag.py "$work/meta.json" "$work/tree")
rpmbuild -bb --define "_topdir $top" --define "app_version $version" --define "app_license $license" \
    --define "app_repository $repository" linux/moke-terminal.spec
cp "$top/RPMS/$rpm_arch/moke-terminal-$version-1.$rpm_arch.rpm" "$prefix.rpm"

doc="$root/usr/share/doc/moke-terminal"
install -Dm644 "$work/copyright" "$doc/copyright"
mkdir -p "$root/DEBIAN" "$work/debian"
maintainer="$publisher <$contact>"
cat >"$work/debian/control" <<CONTROL
Source: moke-terminal
Section: x11
Priority: optional
Maintainer: $maintainer

Package: moke-terminal
Architecture: amd64 arm64
Description: Terminal for local shells and SSH sessions
CONTROL
epoch=${SOURCE_DATE_EPOCH:-$(date +%s)}
printf 'moke-terminal (%s-1) unstable; urgency=medium\n\n  * Upstream release %s.\n\n -- %s  %s\n' \
    "$version" "$tag" "$maintainer" "$(date --utc --date="@$epoch" -R)" >"$work/debian/changelog"
gzip -9n <"$work/debian/changelog" >"$doc/changelog.Debian.gz"
deps=$(cd "$work" && dpkg-shlibdeps -O -e"$root/$bin")
[[ $deps == shlibs:Depends=?* ]]
# The app needs these versions, whatever the symbols it uses ask for.
deps=$(sed -E 's/^shlibs:Depends=//; s/(^|, )lib(gtk-4|adwaita-1)-[01] \([^)]*\)//g; s/^, //' <<<"$deps")
cat >"$root/DEBIAN/control" <<CONTROL
Package: moke-terminal
Version: $version-1
Architecture: $deb_arch
Maintainer: $maintainer
Section: x11
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libgtk-4-1 (>= 4.14), libadwaita-1-0 (>= 1.5), $deps
Recommends: glib-networking
Homepage: $repository
Description: Terminal for local shells and SSH sessions
 Open a local shell and connect to remote hosts in the same window.
CONTROL
dpkg-deb --root-owner-group --build "$root" "$prefix.deb"
