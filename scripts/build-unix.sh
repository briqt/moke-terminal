#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build, test and package the macOS or Linux app on a GitHub-hosted runner of that system:
#   build-unix.sh <macos|linux> <x64|arm64> setup
#   build-unix.sh <macos|linux> <x64|arm64> check
#   build-unix.sh <macos|linux> <x64|arm64> package [TAG]
# Without a tag, the installers are named after the version of the app.
set -euo pipefail
cd "$(dirname "$0")/.."
fail() { echo "$*" >&2; exit 1; }
[[ $# -ge 3 ]] || fail "Expected a platform, an architecture and what to do"
platform=$1 arch=$2 task=$3
case "$platform-$arch:$(uname -sm)" in
  "macos-arm64:Darwin arm64" | "linux-x64:Linux x86_64" | "linux-arm64:Linux aarch64") ;;
  *) fail "Expected a runner for $platform on $arch" ;;
esac
# It installs packages and adds an account.
[[ ${RUNNER_ENVIRONMENT:-} == github-hosted ]] || fail "Expected a disposable runner"

RUSTUP_TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' core/rust-toolchain.toml)
[[ -n $RUSTUP_TOOLCHAIN ]] || fail "Missing Rust version"
export RUSTUP_TOOLCHAIN MOKE_VT_NATIVE="$PWD/build/vt-host"

# APT verifies the signature of the index and the hash of each package in it.
# The runner image adds other repositories. Nothing here comes from them, and
# an outage of one would fail the build.
install_packages() {
  local ubuntu=(-o Dir::Etc::sourcelist=sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
  sudo apt-get "${ubuntu[@]}" --error-on=any update
  sudo apt-get "${ubuntu[@]}" install -y --no-install-recommends "$@"
  dpkg-query -W "$@"
}

setup() {
  (cd netbridge && GOTOOLCHAIN=local go mod download && GOTOOLCHAIN=local go mod verify)
  git diff --exit-code HEAD -- netbridge/go.mod netbridge/go.sum
  echo "Runner image: ${ImageOS:-} ${ImageVersion:-}"
  if [[ $platform == linux ]]; then
    install_packages build-essential binutils pkg-config libgtk-4-dev libadwaita-1-dev
    if [[ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]]; then
      sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
    fi
    # The terminal engine is built without network access.
    unshare --user --map-root-user --net true
    cc --version | head -n 1
    ld --version | head -n 1
  else
    for tool in swift swiftc clang ld; do
      codesign --verify --strict -R='anchor apple' "$(xcrun --find "$tool")"
    done
    sw_vers
    xcrun --show-sdk-version
    xcrun swiftc --version
  fi
  # The license texts of the standard library come with its documentation.
  rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --component clippy,rust-docs --no-self-update
  python3 -I scripts/check-rust-toolchain.py "$(rustc -vV | sed -n 's/^host: //p')"
  # Only the checks set a key and keep the engine. A release builds it again.
  if [[ -z ${VT_KEY:-} || ! -d build/ci-vt ]]; then python3 -I scripts/vt/native.py fetch; fi
  python3 -I scripts/vt/native.py build-host "$MOKE_VT_NATIVE" ${VT_KEY:+--ci-cache "$VT_KEY"}
}

# Prints the application that was built last.
build_macos() {
  bash macos/build.sh "$@" | tee build/macos.log >&2 && tail -n 1 build/macos.log
}

check() {
  pictures="$PWD/build/pictures"
  mkdir -p "$pictures"
  (cd core && cargo test --locked -p moke-pty -p moke-app -p moke-desktop --lib)
  if [[ $platform == macos ]]; then
    # The other checks never see what is only for this system.
    (cd core && cargo clippy --locked -p moke-pty -p moke-app -p moke-desktop --all-targets -- -D warnings)
    app=$(build_macos debug)
    home=$(mktemp -d)
    trap 'rm -rf -- "$home"' EXIT
    (cd "$home" && HOME=$home ZDOTDIR=$home "$app/Contents/MacOS/Moke" --check "$pictures")
    [[ -n $(ls "$pictures") ]] || fail "The window left no pictures"
  else
    install_packages fonts-noto-cjk gsettings-desktop-schemas librsvg2-common sway wtype dbus-daemon libglib2.0-bin openssh-server tmux jq gnome-keyring
    local target=arm64
    if [[ $arch == x64 ]]; then target=amd64; fi
    bash scripts/build-netbridge-host.sh linux "$target"
    local helper="$PWD/build/netbridge/linux-$target/moke-netbridge"
    MOKE_NETBRIDGE_SHA256=$(sha256sum "$helper" | cut -d ' ' -f 1)
    export MOKE_NETBRIDGE_SHA256
    cargo clippy --locked --manifest-path linux/Cargo.toml --all-targets -- -D warnings
    cargo test --locked --manifest-path linux/Cargo.toml
    tests=$(cargo test --locked --manifest-path linux/Cargo.toml --bin moke-linux --no-run --message-format=json |
      jq -r 'select(.reason == "compiler-artifact" and .profile.test and .target.name == "moke-linux").executable')
    [[ -x $tests ]] || fail "Missing Linux window tests"
    install -m 755 "$helper" "$(dirname "$tests")/moke-netbridge"
    # Cargo can put the test executable and the application in different directories.
    local decoder
    decoder=$(cargo build --locked --manifest-path linux/Cargo.toml --bin moke-linux --message-format=json-render-diagnostics |
      jq -r 'select(.reason == "compiler-artifact" and .target.name == "moke-linux" and .executable != null).executable')
    [[ -x $decoder ]] || fail "Missing Linux application for image previews"
    MOKE_TEST_IMAGE_BIN="$decoder" bash scripts/check-linux-window.sh "$tests" "$pictures"
  fi
}

package() {
  tag=$(python3 -I scripts/version.py --field tag "$@")
  out="$PWD/build/$platform"
  if [[ $platform == macos ]]; then
    app=$(build_macos release "$tag")
    bash macos/package.sh "$tag" "$app" "$out"
    bash macos/check-package.sh "$tag" "$app" "$out"
    bash macos/test-install.sh "$tag" "$out" "$PWD/build/pictures"
  else
    install_packages dpkg-dev rpm rpm2cpio cpio desktop-file-utils
    bash linux/build.sh release "$tag"
    app="$PWD/linux/target/release/moke-linux"
    bash linux/package.sh "$tag" "$app" "$out" "$arch"
    bash linux/check-package.sh "$tag" "$app" "$out" "$arch"
    bash linux/test-install.sh "$tag" "$out" "$arch"
  fi
}

case "$task:$#" in
  setup:3 | check:3 | package:3) "$task" ;;
  package:4) package "$4" ;;
  *) fail "Expected setup, check or package" ;;
esac
