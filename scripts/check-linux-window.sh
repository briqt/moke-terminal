#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
#
# check-linux-window.sh TESTS PICTURES: run the window tests of the Linux app, which `cargo test` leaves out.
# Each gets a Wayland session without a screen and an empty home. The SSH server is on loopback.
set -euo pipefail
[[ ${RUNNER_ENVIRONMENT:-} == github-hosted && $EUID != 0 && $# == 2 && -x $1 && -d $2 ]] || {
  echo "Expected the test program and a folder for pictures on a disposable runner" >&2; exit 1;
}
tests=$1 pictures=$2
umask 077
work=$(mktemp -d)
account=mokecheck port=22228 created=

cleanup() {
  status=$?
  trap - EXIT
  find "$work" -name '*.png' -exec cp {} "$pictures" \;
  if [[ -f $work/sshd.pid ]]; then sudo kill "$(cat "$work/sshd.pid")" || true; fi
  if [[ -n $created ]]; then
    # The sessions that tmux keeps are meant to stay after a test.
    sudo pkill -KILL -u "$account" || true
    timeout 10 bash -c "while pgrep -u $account >/dev/null; do sleep 0.1; done" || true
    sudo userdel -r "$account" || true
  fi
  rm -rf -- "$work"
  exit "$status"
}
trap cleanup EXIT

# A name that matches nothing would pass.
scenarios=(desktop_session backup_session file_inspector file_actions multiplex_session upload_clipboard session_rows hosts_parity terminal_keys terminal_symbols)
"$tests" --list --ignored --format terse >"$work/tests"
pointer=(a_menu_opens_where_the_click_ends nothing_covers_an_open_menu a_mouse_that_is_pulled_out_opens_no_menu a_gliding_list_stops_for_the_session_on_show split_terminals drag_panes)
cases=("${scenarios[@]/#/window::tests::}" "${pointer[@]/#/window::tests::pointer::}" window::tests::sidebar::current_session_in_view window::tests::sidebar::session_sections window::network::tests::deleting_the_network_of_the_last_session_keeps_the_result_visible)
# This one only looks into the program.
icons=window::tests::icons_need_no_loader
for name in "${cases[@]}" "$icons" storage::tests::isolated_keyring; do
  [[ $(grep -cxF "$name: test" "$work/tests") == 1 ]] || { echo "Expected one test named $name" >&2; exit 1; }
done

sudo useradd --create-home --shell /bin/bash "$account"
created=1
openssl rand -hex 24 | tr -d '\n' >"$work/password"
printf '%s:%s\n' "$account" "$(<"$work/password")" | sudo chpasswd
ssh-keygen -q -t ed25519 -N '' -f "$work/host"
ssh-keygen -lf "$work/host.pub" | awk '{printf "%s", $2}' >"$work/fingerprint"
sudo install -d /run/sshd
sudo /usr/sbin/sshd -f /dev/null -h "$work/host" -p "$port" -o ListenAddress=127.0.0.1 -o AllowUsers="$account" \
  -o PidFile="$work/sshd.pid" -o PasswordAuthentication=yes -o DisableForwarding=yes -o PrintMotd=no \
  -o "Subsystem=sftp internal-sftp"

# Run inside a session bus of its own.
session() {
  export XDG_RUNTIME_DIR="$MOKE_TEST_HOME/run" GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_A11Y=none
  # The paste preview checks the dialog role, modal state and descriptions.
  if [[ $2 == window::tests::desktop_session ]]; then export GTK_A11Y=test; fi
  export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman LANG=C.UTF-8 LANGUAGE=zh_CN
  unset WAYLAND_DISPLAY SWAYSOCK DISPLAY
  mkdir "$XDG_RUNTIME_DIR"
  printf '%s\n' 'output * mode 1600x900' 'default_border none' 'for_window [app_id=".*"] floating enable' \
    >"$XDG_RUNTIME_DIR/config"
  sway -c "$XDG_RUNTIME_DIR/config" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
  compositor=$!
  trap 'kill ${keyboard:-} "$compositor" 2>/dev/null || true; wait' EXIT
  export SWAYSOCK="$XDG_RUNTIME_DIR/sway-ipc.$UID.$compositor.sock"
  timeout 15 bash -c 'until [[ -S $SWAYSOCK && -S $(ls "$XDG_RUNTIME_DIR"/wayland-? 2>/dev/null) ]]; do sleep 0.1; done' || {
    cat "$XDG_RUNTIME_DIR/sway.log" >&2; exit 1;
  }
  WAYLAND_DISPLAY=$(basename "$XDG_RUNTIME_DIR"/wayland-?)
  export WAYLAND_DISPLAY
  # GTK takes key events only while there is a keyboard. This one presses nothing that matters.
  wtype -s 240000 -k Shift_L &
  keyboard=$!
  timeout 15 bash -c 'until swaymsg -t get_inputs -r | grep -q keyboard; do sleep 0.1; done'
  if [[ $2 == window::tests::file_inspector || $2 == window::tests::file_actions ]]; then
    export MOKE_FILES=1 HOME="$MOKE_TEST_HOME" XDG_DATA_HOME="$MOKE_TEST_HOME/data"
  fi
  if [[ $2 == window::tests::pointer::split_terminals || $2 == window::tests::pointer::drag_panes ]]; then export MOKE_SPLITS=1; fi
  local command=("$1" "$2" --ignored --exact --test-threads=1)
  if [[ $2 == window::network::* ]]; then
    command=(python3 -I scripts/check-linux-network.py "${command[@]}")
  fi
  timeout 200 "${command[@]}"
}
export -f session

for name in "${cases[@]}" "$icons"; do
  scenario=${name##*::}
  echo "::group::$scenario"
  # sway creates a Unix socket inside this path. A test name can exceed sun_path.
  home=$(mktemp -d "$work/w.XXXXXX")
  cp "$work/password" "$work/fingerprint" "$home"
  MOKE_TEST_HOME=$home MOKE_TEST_USER=$account MOKE_TEST_PORT=$port \
    dbus-run-session -- bash -euo pipefail -c 'session "$@"' session "$tests" "$name"
  [[ $name == "$icons" || -n $(find "$home" -maxdepth 1 -name '*.png') ]] || { echo "$scenario left no pictures" >&2; exit 1; }
  if [[ $scenario == desktop_session ]]; then
    timeout 15 bash -c "while pgrep -u $account >/dev/null; do sleep 0.1; done" || {
      echo "A closed session still runs" >&2; exit 1;
    }
  fi
  echo "::endgroup::"
done

# The saved hosts need the keyring of the desktop. Without one, nothing is written.
keyring() {
  if [[ -z ${MOKE_TEST_NO_SERVICE:-} ]]; then
    openssl rand -hex 20 | tr -d '\n' | gnome-keyring-daemon --unlock --components=secrets >/dev/null
    # It returns before the service has its name.
    gdbus wait --session --timeout 15 org.freedesktop.secrets
  fi
  timeout 60 "$1" storage::tests::isolated_keyring --ignored --exact --test-threads=1
}
export -f keyring
# No service is started on demand on this bus.
cat >"$work/bus.conf" <<'CONFIG'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>
CONFIG
for service in '' none; do
  echo "::group::isolated_keyring ${service:-with a service}"
  home="$work/keyring$service"
  mkdir -p "$home/run"
  HOME=$home MOKE_TEST_HOME=$home XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" XDG_RUNTIME_DIR="$home/run" \
    ${service:+env MOKE_TEST_NO_SERVICE=1} dbus-run-session --config-file="$work/bus.conf" -- \
    bash -euo pipefail -c 'keyring "$@"' keyring "$tests"
  echo "::endgroup::"
done
