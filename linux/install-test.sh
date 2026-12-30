#!/usr/bin/env bash
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C

# Invoked only inside a disposable container by test-install.sh.
[[ -f /.dockerenv && -f /tmp/install-test.sh ]]
app=com.mokelabs.terminal
case "$1" in
    install)
        cat /etc/os-release
        uname -m
        if [[ $2 == deb ]]; then
            export DEBIAN_FRONTEND=noninteractive
            apt-get update --error-on=any
            apt-get install -y --no-install-recommends /tmp/moke-terminal.deb \
                sway wtype jq dbus-daemon procps fonts-dejavu-core librsvg2-common adwaita-icon-theme
            apt-get clean
        else
            dnf install -y --setopt=install_weak_deps=False /tmp/moke-terminal.rpm \
                sway wtype jq dbus-daemon procps-ng shadow-utils /usr/bin/su dejavu-sans-mono-fonts librsvg2 adwaita-icon-theme
            dnf clean all
            # The packaged compositor may request scheduling capabilities
            # unavailable in a container. A headless display needs none.
            install -m 0755 "$(command -v sway)" /usr/local/bin/sway
        fi
        useradd --create-home --shell /bin/bash terminal-test
        ;;
    exercise)
        icons=(/usr/share/icons/hicolor/{48x48,256x256,512x512}/apps/"$app.png"
               "/usr/share/icons/hicolor/scalable/apps/$app.svg")
        fonts=(/usr/share/moke-terminal/fonts/{noto_sans_symbols2,symbols_nerd_font}.ttf)
        for file in "${icons[@]}" "${fonts[@]}"; do test -s "$file"; done
        test -x /usr/bin/moke-terminal
        test -x /usr/libexec/moke-terminal/moke-netbridge
        ldd /usr/bin/moke-terminal
        su -s /bin/bash terminal-test -c 'cd "$HOME" && dbus-run-session -- bash /tmp/install-test.sh launch'
        path="/home/terminal-test/.local/share/$app/marker"
        test -s "$path"
        if [[ $2 == deb ]]; then
            dpkg -i /tmp/moke-terminal.deb
        else
            rpm -U --replacepkgs /tmp/moke-terminal.rpm
        fi
        test -x /usr/bin/moke-terminal
        test -x /usr/libexec/moke-terminal/moke-netbridge
        test -s "$path"
        su -s /bin/bash terminal-test -c 'cd "$HOME" && dbus-run-session -- bash /tmp/install-test.sh launch'
        if [[ $2 == deb ]]; then dpkg -r moke-terminal; else rpm -e moke-terminal; fi
        test -s "$path"
        for file in /usr/bin/moke-terminal /usr/libexec/moke-terminal/moke-netbridge "/usr/share/applications/$app.desktop" \
                    "${icons[@]}" "${fonts[@]}"; do
            [[ ! -e $file ]]
        done
        ;;
    launch)
        [[ $EUID != 0 ]]
        export XDG_RUNTIME_DIR GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_A11Y=none
        export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
        XDG_RUNTIME_DIR=$(mktemp -d)
        export WAYLAND_DISPLAY=wayland-1
        printf '%s\n' 'output * mode 1600x900' 'default_border none' >"$XDG_RUNTIME_DIR/config"
        compositor_bin=$(command -v sway)
        if [[ -x /usr/local/bin/sway ]]; then compositor_bin=/usr/local/bin/sway; fi
        "$compositor_bin" -c "$XDG_RUNTIME_DIR/config" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
        compositor=$!
        trap 'kill "$compositor" 2>/dev/null || true; wait "$compositor" || true' EXIT
        timeout 12 bash -c 'until test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"; do sleep 0.1; done' || {
            cat "$XDG_RUNTIME_DIR/sway.log"; exit 1;
        }
        export SWAYSOCK="$XDG_RUNTIME_DIR/sway-ipc.$UID.$compositor.sock"
        wtype -s 60000 -k Shift_L &
        keyboard=$!
        timeout 10 bash -c 'until swaymsg -t get_inputs -r | grep -q keyboard; do sleep 0.1; done'
        # Only this test account is used. Bash reports when it can accept a
        # command, separately from the creation of the PTY or the window.
        PROMPT_COMMAND=": > $XDG_RUNTIME_DIR/prompt" /usr/bin/moke-terminal &
        pid=$!
        export pid
        timeout 15 bash -c 'until pgrep -P "$pid" -x bash >/dev/null; do sleep 0.1; done'
        child=$(pgrep -P "$pid" -x bash)
        [[ $child =~ ^[0-9]+$ ]]
        timeout 15 bash -c 'until test -f "$XDG_RUNTIME_DIR/prompt"; do sleep 0.1; done' || {
            echo "No initial shell prompt" >&2
            exit 1
        }
        echo "Local shell reached its prompt"
        # The shell can run before the compositor maps and focuses its window.
        deadline=$((SECONDS + 15))
        until swaymsg -t get_tree -r | jq -e --argjson pid "$pid" \
            '.. | objects | select(.pid == $pid and .focused == true and .visible == true)' >/dev/null; do
            if (( SECONDS >= deadline )); then swaymsg -t get_tree; exit 1; fi
            sleep 0.1
        done
        echo "Window has keyboard focus"
        wtype -d 20 "echo ok > $XDG_RUNTIME_DIR/ready" -k Return
        timeout 10 bash -c 'until test -s "$XDG_RUNTIME_DIR/ready"; do sleep 0.1; done'
        wtype -M ctrl -M shift -k w -m shift -m ctrl
        timeout 15 bash -c 'while test -e "/proc/$pid"; do sleep 0.1; done'
        wait "$pid"
        [[ ! -e /proc/$child ]]
        echo "Local shell accepted input and was reaped"
        kill "$keyboard" 2>/dev/null || true
        wait "$keyboard" || true
        data="$HOME/.local/share/$app"
        mkdir -p -m 700 "$data"
        if [[ ! -e $data/marker ]]; then printf '%s\n' preserved >"$data/marker"; fi
        ;;
    *) exit 2 ;;
esac
