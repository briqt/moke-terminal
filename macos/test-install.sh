#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
#
# test-install.sh TAG OUTPUT_DIRECTORY PICTURES: install the app from the disk image, start and quit it, replace it
# and start it again, then remove it. The app opens on the screen, so only do this on a disposable runner.
set -euo pipefail
cd "$(dirname "$0")/.."
source macos/check-package.sh
[[ $# == 3 && $2 == /* && $3 == /* && ${RUNNER_ENVIRONMENT:-} == github-hosted ]] ||
  mac_fail "Expected a tag, two folders and a disposable runner"
mac_version "$1"
image="$2/moke-terminal-$1-macos-arm64.dmg" pictures=$3
app="/Applications/Moke Terminal.app"
[[ -s $image && ! -e $app ]] || mac_fail "Expected a disk image and no installed app"
mkdir -p "$pictures"
work=$(mktemp -d) pid= installed= stage=installed
mkdir "$work/image"

# Capture the failed launch before cleanup changes the process tree or disk.
diagnostics() (
  set +e
  local prefix="$pictures/$stage" record="$HOME/Library/Application Support/com.mokelabs.terminal/settings/window.json"
  # Keep executable names only. Command arguments can contain credentials.
  ps -axo pid,ppid,etime,stat,comm | awk -v app="$pid" \
    'NR == 1 || $2 == app || tolower($0) ~ /moke|zsh|bash|launchservicesd|syspolicyd|xprotectservice/' \
    >"$prefix-processes.txt"
  screencapture -x "$prefix-failed.png"
  if [[ -f $record && ! -L $record ]]; then
    cp "$record" "$prefix-window.json"
  else
    echo "No saved window record" >"$prefix-window.txt"
  fi
  if [[ -n $pid ]]; then sample "$pid" 2 -file "$prefix-sample.txt"; fi
  /usr/bin/log show --last 1m --style compact --predicate \
    'process == "Moke" OR ((process == "launchservicesd" OR process == "syspolicyd") AND eventMessage CONTAINS[c] "moke")' \
    | tail -150 >"$prefix-log.txt"
)

# Take back only what this run has started, mounted and installed.
detach() {
  if [[ $(stat -f %d "$work/image") != "$(stat -f %d "$work")" ]]; then hdiutil detach "$work/image" >/dev/null; fi
}
cleanup() {
  status=$?
  trap - EXIT
  if (( status != 0 )); then diagnostics || true; fi
  if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; fi
  if [[ -n $installed ]]; then rm -rf -- "$app"; fi
  # Without this, the folder still is the image.
  if detach; then rm -rf -- "$work"; fi
  exit "$status"
}
trap cleanup EXIT

# Wait until a process has a window on the screen, or ask it to quit as the Dock does.
cat >"$work/app.swift" <<'SWIFT'
import AppKit
let pid = pid_t(CommandLine.arguments[2])!
func wait(_ what: String, _ ready: () -> Bool) {
    for _ in 0..<150 { if ready() { return }; usleep(100_000) }
    FileHandle.standardError.write(Data("Timed out waiting for \(what)\n".utf8))
    exit(1)
}
if CommandLine.arguments[1] == "window" {
    wait("a window") {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        return (list as? [[String: Any]] ?? []).contains {
            $0[kCGWindowOwnerPID as String] as? pid_t == pid && $0[kCGWindowLayer as String] as? Int == 0
        }
    }
} else {
    guard NSRunningApplication(processIdentifier: pid)?.terminate() == true else { exit(1) }
    wait("the end of the app") { kill(pid, 0) != 0 }
}
SWIFT
swiftc -o "$work/app" "$work/app.swift"

install_app() {
  hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$work/image" "$image" >/dev/null
  installed=1
  ditto "$work/image/Moke Terminal.app" "$app"
  detach
}
start() {
  open "$app" || mac_fail "$stage: failed to start the app"
  shell=
  for _ in {1..150}; do
    pid=$(pgrep -xn Moke || true)
    if [[ -n $pid ]]; then shell=$(pgrep -P "$pid" || true); fi
    if [[ -n $shell ]]; then break; fi
    sleep 0.1
  done
  [[ -n $pid ]] || mac_fail "$stage: The app has no process"
  if ! "$work/app" window "$pid"; then
    kill -0 "$pid" 2>/dev/null || mac_fail "$stage: The app has no process"
    mac_fail "$stage: The app has no window"
  fi
  [[ -n $shell ]] || mac_fail "$stage: The app has no shell"
  sleep 2
  # Inspect just the expected variable without logging the process environment.
  ps eww -p "$shell" -o command= | tr ' ' '\n' | grep -Fx "TERM_PROGRAM_VERSION=$version"
  screencapture -x "$pictures/$stage.png"
  "$work/app" quit "$pid"
  pid=
  ! kill -0 $shell 2>/dev/null || mac_fail "The shell outlives the app"
}

install_app
start
rm -rf "$app"
stage=replaced
install_app
start
[[ -z $(find "$HOME/Library/Logs/DiagnosticReports" -name 'Moke*' 2>/dev/null) ]] || mac_fail "The app crashed"
