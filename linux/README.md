# Moke Terminal for Linux

Requires GTK 4.14 and libadwaita 1.5 or later on x64 or arm64.

## Build

Run the following from the repository root with a C compiler, `pkg-config`, the development packages of GTK 4 and libadwaita, Python 3.11 or later, and rustup. On Ubuntu 24.04, the packages are `build-essential`, `pkg-config`, `libgtk-4-dev` and `libadwaita-1-dev`.

```bash
export RUSTUP_TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' core/rust-toolchain.toml)
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --component clippy,rust-docs
python3 scripts/vt/native.py fetch
python3 scripts/vt/native.py build-host "$PWD/build/vt-host"
export MOKE_VT_NATIVE="$PWD/build/vt-host"
(cd netbridge && go mod download && go mod verify)
bash linux/build.sh release
```

The app is `linux/target/release/moke-linux`. The packages install the network helper in `/usr/libexec/moke-terminal`. To run from the source tree, use `bash linux/build.sh debug` and `linux/target/debug/moke-linux`. Without a tag, the app uses the development version.

## Packages

Packaging also needs `dpkg-dev`, `rpm`, `rpm2cpio`, `cpio`, `binutils` and `desktop-file-utils`. Set `tag` to the version with a leading `v`, and `arch` to `x64` or `arm64` to match the machine.

```bash
set -euo pipefail
bash linux/build.sh release "$tag"
app="$PWD/linux/target/release/moke-linux"
out="$PWD/build/linux"
bash linux/package.sh "$tag" "$app" "$out" "$arch"
bash linux/check-package.sh "$tag" "$app" "$out" "$arch"
bash linux/test-install.sh "$tag" "$out" "$arch"
```

The packages are named `moke-terminal-${tag}-linux-${arch}.deb` and `.rpm`. The last script needs Docker. It installs, starts, reinstalls and removes them on Ubuntu, Debian and Fedora.

## Checks

```bash
cargo clippy --locked --manifest-path linux/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path linux/Cargo.toml
```

CI also runs the window and keyring tests that `cargo test` leaves out, in a Wayland session without a screen. `scripts/check-linux-window.sh` adds an account and starts an SSH server for them, so it runs only on a disposable GitHub runner.
