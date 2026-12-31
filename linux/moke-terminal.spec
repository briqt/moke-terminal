# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later

Name:           moke-terminal
Version:        %{app_version}
Release:        1
Summary:        Terminal for local shells and SSH sessions
License:        %{app_license}
URL:            https://github.com/briqt/moke-terminal
ExclusiveArch:  x86_64 aarch64
Requires:       gtk4 >= 4.14
Requires:       libadwaita >= 1.5
Recommends:     glib-networking
%include %{_sourcedir}/crates.inc

# Preserve the executable shared by both release packages.
%global debug_package %{nil}
%undefine __brp_strip
%undefine __brp_strip_comment_note
%global _build_id_links none

%description
Open a local shell and connect to remote hosts in the same window.

%install
mkdir -p %{buildroot}
cp -a %{_sourcedir}/payload/usr %{buildroot}/
install -Dm644 %{_sourcedir}/copyright %{buildroot}%{_datadir}/licenses/%{name}/copyright
desktop-file-validate %{buildroot}%{_datadir}/applications/com.mokelabs.terminal.desktop

%files
%{_bindir}/moke-terminal
%{_libexecdir}/moke-terminal/
%{_datadir}/applications/com.mokelabs.terminal.desktop
%{_datadir}/kio/servicemenus/com.mokelabs.terminal.desktop
%{_datadir}/nemo/actions/com.mokelabs.terminal.nemo_action
%{_datadir}/nemo/actions/com.mokelabs.terminal-background.nemo_action
%{_datadir}/file-manager/actions/com.mokelabs.terminal.desktop
%{_datadir}/Thunar/sendto/com.mokelabs.terminal.desktop
%{_datadir}/icons/hicolor/48x48/apps/com.mokelabs.terminal.png
%{_datadir}/icons/hicolor/256x256/apps/com.mokelabs.terminal.png
%{_datadir}/icons/hicolor/512x512/apps/com.mokelabs.terminal.png
%{_datadir}/icons/hicolor/scalable/apps/com.mokelabs.terminal.svg
%{_datadir}/moke-terminal/
%{_mandir}/man1/moke-terminal.1*
%dir %{_datadir}/licenses/%{name}
%license %{_datadir}/licenses/%{name}/copyright
