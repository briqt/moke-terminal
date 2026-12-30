# Moke Terminal for macOS

Requires macOS 15 or later on Apple silicon.

## Install and update

1. Download the arm64 disk image from the [release page](https://github.com/briqt/moke-terminal/releases) and verify its SHA-256 checksum against the published checksum.
2. Open the disk image, drag **Moke Terminal** to **Applications**, then eject the image.
3. Open **Moke Terminal** from **Applications**. The preview has an ad hoc signature and hasn't been notarized. If macOS can't verify the developer, check the source and checksum before proceeding. Within an hour of the first attempt, open **System Settings → Privacy & Security** and choose **Open Anyway** for this app. Confirm when prompted.

If macOS reports damaged or malicious software, stop and discard the download. A managed Mac may restrict installation. See [Apple’s guide to opening apps](https://support.apple.com/102445).

To update, quit the app and replace it in **Applications**. macOS may ask for permission again. To uninstall, quit the app and move it to the Trash. Removing the app leaves any saved data and keychain items in place.

When you first connect to a host or proxy on the local network, macOS may ask for permission. You can change the decision in **System Settings → Privacy & Security → Local Network**.

## Build

Run the following from the repository root on an Apple silicon Mac with the Command Line Tools, Swift 6, Python 3, Bash 4 or later, Go as specified in `netbridge/go.mod`, and the Rust toolchain specified in `core/rust-toolchain.toml`. Include the Rust standard library documentation for license generation.

```bash
python3 scripts/vt/native.py fetch
(cd netbridge && go mod download && go mod verify)
bash macos/build.sh debug
```

The last output line is the absolute path to the app. Use `release` to build an optimized app. The version and build number come from `app/build.gradle.kts`. An explicit tag must match the version in that file.

To build and verify a release image, set `tag` to the matching release tag, including the leading `v`. Use an empty output folder.

```bash
set -euo pipefail
app=$(bash macos/build.sh release "$tag" | tail -n 1)
out="$PWD/build/macos"
bash macos/package.sh "$tag" "$app" "$out"
bash macos/check-package.sh "$tag" "$app" "$out"
```

The image is named `moke-terminal-${tag}-macos-arm64.dmg`. Verification mounts the image read-only, checks the app’s signature, architecture, deployment target, version and resources, compares it with the input app, and ejects the image.
