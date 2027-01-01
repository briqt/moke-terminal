# Contributing to Moke Terminal

**English** · [简体中文](CONTRIBUTING.zh-CN.md)

## Feedback

Bug reports and suggestions are welcome, and every one is read.

Moke Terminal does not accept outside pull requests. Merged code has to be maintained for years, so we merge only code we write ourselves. If you have a fix in mind, describe it in an issue. You are also free to fork and modify the project under its license.

- **Bug reports**: Include steps to reproduce, expected and actual behavior, the platform and its system version, and relevant server or proxy capabilities.
- **Labels**: Issues are classified as `bug`, `enhancement` or `question`. When a change ships in a pre-release, its issue is labeled `released-in-rc` and stays open until the stable release or until the reporter confirms the fix. Requests that will not be pursued are closed as *not planned*.

Do not include passwords, private keys, tokens or other sensitive information in issues, logs or screenshots.

## Repository layout

| Path | Contents |
|---|---|
| `app/` | Android app: Jetpack Compose interface, session hosting, and system services such as files, notifications and the Keystore (Kotlin) |
| `terminal-view/` | Terminal view: drawing, gestures and text input; adapted from Termux (Java) |
| `core/` | Shared Rust core: built into `libmoke_core.so` for Android and linked into the desktop apps |
| `netbridge/` | Built-in network: Tailscale nodes, proxies and the UDP relay for mosh (Go) |
| `webviewer/` | File preview and text editor page (JavaScript); the built bundle is checked in under `app/src/main/assets/viewer/` |
| `windows/app/` | Windows app: WinUI 3 interface (C#) |
| `windows/native/` | Windows host, built into `moke_win.dll`: terminal drawing, text input, the clipboard and the [C interface](windows/native/INTERFACE.md) to the app (Rust) |
| `windows/installer/` | Installer script for Windows |
| `macos/` | macOS app: AppKit interface (Swift), with its packaging scripts |
| `linux/` | Linux app: GTK 4 and libadwaita interface (Rust), with its packaging scripts |
| `scripts/` | Build, verification and audit scripts; those for Windows are in `scripts/windows/` |

Crates in `core/crates/`:

| Crate | Contents |
|---|---|
| `moke-vt` | Terminal state, input encoding, scrollback and search, on libghostty-vt |
| `moke-glyph`, `moke-text` | Shapes of box-drawing and similar characters; link and path recognition |
| `moke-ssh`, `moke-mosh`, `moke-telnet` | Protocols; SFTP is in `moke-ssh` |
| `moke-sync` | Backup encryption and restore planning |
| `moke-domain` | Rules for hosts, routes, tmux, file transfers, networks, stored records and update checks |
| `moke-kernel` | Runtime for sessions, port forwarding, file transfers, storage and networks |
| `moke-pty` | Local pseudoterminals for desktop platforms |
| `moke-app` | Saved hosts, login, remote sessions, uploads and terminal search |
| `moke-desktop` | Desktop commands, local shells, system SSH configuration, settings and crash records |
| `moke-ffi`, `moke-bindgen` | Kotlin bindings and their generator (UniFFI) |

`scripts/verify-core-layering.py` checks the dependency direction between these crates.

## Building each platform

| Platform | Build host | Documentation |
|---|---|---|
| Android | macOS or Linux | [Build requirements](#build-requirements) below, through [Release build](#release-build) |
| Windows | Windows x64 or arm64 | [windows/README.md](windows/README.md) |
| macOS | macOS on Apple silicon | [macos/README.md](macos/README.md#build) |
| Linux | Linux x64 or arm64 | [linux/README.md](linux/README.md) |

## Build requirements

This section and the next three build the Android app. Run the commands below from the repository root with Bash 4 or newer, GNU coreutils, Python 3.11+, Git, curl, tar with xz support and unzip. macOS ships Bash 3.2, so install a newer one and put it before `/bin` in `PATH`.

- Use the **JDK** in `.java-version` and the checked-in Gradle wrapper. Gradle, Android Gradle Plugin and Kotlin versions are locked in `gradle/wrapper/gradle-wrapper.properties` and `gradle/libs.versions.toml`.
- **Android SDK platform 37.2**, with the Build-Tools required by the locked Android Gradle Plugin, and the **NDK** revision in `scripts/ndk-version`. The app requires Android 11 or newer and packages only `arm64-v8a`.
- **Rust**: install the exact version specified in `core/rust-toolchain.toml` with the `aarch64-linux-android` target. Rust dependencies are locked in `core/Cargo.toml` and `core/Cargo.lock`.
- **Go**: install the exact version selected from `netbridge/go.mod` (`toolchain`, or `go` when omitted). The network builder rejects a different local version rather than downloading a toolchain. Go dependencies and gomobile/gobind are locked in `netbridge/go.mod` and `netbridge/go.sum`.
- **Node.js and npm**: needed only when changing `webviewer/`.

Set the SDK and NDK paths, and create `local.properties` if it does not exist:

```bash
export ANDROID_HOME=/path/to/Android/sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$(cat scripts/ndk-version)"
# local.properties: sdk.dir=/path/to/Android/sdk
```

Both native build scripts accept `ANDROID_NDK_HOME` or `ANDROID_NDK`; `ANDROID_NDK_HOME` takes precedence.

## Terminal engine inputs

Use Apple silicon macOS with Xcode command line tools or x86_64 GNU/Linux with a C compiler. The Android target is arm64 on API 30. The default Rust feature `vt` links libghostty-vt statically into the core. Host tests also need its headers and host archive.

```bash
python3 scripts/vt/native.py fetch
(cd core && cargo fetch --locked)
```

The fetch step downloads missing files to `build/vt-inputs`. Set `MOKE_VT_ROOT` to an absolute path to share that cache across checkouts. [The input lock](scripts/vt/inputs.lock.json) pins Minisign 2.0.1, Zig 0.17.1, libghostty-vt 1.1.0, the dependency bundle, notice sources and patches. Both fetch and build check SHA-256 before running the pinned verifier and verify the Zig and libghostty-vt archives and the upstream checksum list with Minisign. The builder extracts fresh copies, checks Zig package hashes and license metadata, applies the patches and checks the resulting files and notices. For a failed check, remove the affected cached file and its signature and repeat fetch. Review upstream provenance before updating any pin.

The build replaces the bundled simdutf sources with the [official 9.2.1 release](https://github.com/simdutf/simdutf/releases/tag/v9.2.1) for GHSA-pw55-7mm7-cvhh and GHSA-2hcf-vh97-g9vq. The tag and commit are unsigned. The lock pins the SHA-256 digests published by GitHub for `singleheader.zip`, `simdutf.cpp` and `simdutf.h`. Remove the override once libghostty-vt includes both fixes.

For an offline rebuild, keep the downloads and Cargo cache, then run the following. The second command uses a fresh project and compiler output directory and compares the Android library, Kotlin binding and notices byte for byte.

```bash
CARGO_NET_OFFLINE=true bash scripts/build-rust-core.sh
bash scripts/verify-core-distribution.sh rebuild
```

Zig uses a local package directory with `--system`. macOS blocks network access with `sandbox-exec`. Linux uses a separate network namespace when unprivileged user namespaces are available. Otherwise the script warns and only package resolution is offline. Use a container with networking disabled for enforced isolation in that case.

## Core engine, network bridge and debug build

Every app build requires the Rust core engine and the Go network bridge. Fetch the [terminal engine inputs](#terminal-engine-inputs) first, then run:

```bash
bash scripts/build-rust-core.sh
bash scripts/verify-rust-core.sh check
(cd netbridge && go mod download)
bash scripts/build-netbridge.sh
bash scripts/verify-netbridge.sh check
./gradlew assembleDebug
```

The builders create `app/libs/rust-core` and `app/libs/netbridge.aar` together with their content fingerprints. Each reuses a verified current artifact; otherwise it rebuilds with the locked inputs. Gradle checks production sources, dependency locks, build settings and artifact digests before building. Missing, stale or damaged artifacts must be rebuilt with the corresponding builder; Gradle does not rebuild them automatically. Do not copy build outputs without their generated fingerprints or edit fingerprints manually.

After changing `webviewer/`, rebuild the checked-in bundle and commit it together with the source. Gradle rejects a bundle that does not match the source.

```bash
bash scripts/build-webviewer.sh
```

The debug APK is written to `app/build/outputs/apk/debug/`. The primary font and symbol fallbacks are checked in. CJK uses system fonts by default; other fonts can be downloaded or imported through font management.

## Release build

The default build uses `com.mokelabs.terminal`. Add `-Pmoke.edition=legacy` to build the old app for migration tests. Both builds share the output directory. Run them one at a time and copy any APK you need before switching.

```bash
./gradlew assembleRelease
bash scripts/verify-bundled-fonts.sh apk app/build/outputs/apk/release/app-release.apk
bash scripts/verify-core-distribution.sh apk app/build/outputs/apk/release/app-release.apk
bash scripts/verify-elf-alignment.sh apk app/build/outputs/apk/release/app-release.apk
```

The font verifier checks packaged font contents and rejects missing, extra or mismatched resources. The other two check the core library and license texts, and the 16 KB alignment of all native libraries. The release APK is written to `app/build/outputs/apk/release/`. Configure `MOKE_KEYSTORE`, `MOKE_KEYSTORE_PASSWORD`, `MOKE_KEY_ALIAS` and `MOKE_KEY_PASSWORD` for release signing. Without signing configuration, a local release build uses the debug key and is not a replacement for the published stable-signature APK.

Redistribution must meet the license and corresponding-source obligations in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md#distribution), including those of the native components and linked dependencies.

## Tests and checks

```bash
./gradlew testDebugUnitTest lintDebug
./gradlew -Pmoke.edition=legacy lintDebug
(cd core && cargo test --workspace --locked)
(cd core && cargo clippy --workspace --all-targets --locked -- -D warnings)
python3 -I scripts/verify-core-layering.py
(cd netbridge && go test -race -count=1 ./...)
bash scripts/test-verify-rust-core.sh
bash scripts/test-verify-netbridge.sh
python3 -I scripts/test-ci-plan.py
python3 -I scripts/test-release-metadata.py
python3 -I scripts/test-release-assets.py
```

These are the checks for Android and the shared core; those for the desktop apps are in [windows/README.md](windows/README.md#checks), [macos/README.md](macos/README.md#build) and [linux/README.md](linux/README.md#checks). The unqualified Gradle tasks cover all modules. Rust tests link the host library built by `scripts/build-rust-core.sh`, so run that first. Clippy needs `rustup component add clippy`, run in `core/`. Go race tests require a host C compiler.

CI selects platforms from the changes in each pull request. Changes confined to a desktop app run its builds and the shared checks. Android-only changes omit desktop builds. Changes limited to documentation and release notes run only the release metadata checks. Changes to the Android app build script or the Windows app project run all checks. CI ignores documentation when selecting platforms for mixed changes. This covers `README*.md`, `CONTRIBUTING*.md`, `SECURITY.md` and files in `docs/` directories. License files, copyright notices, changelogs and build inputs keep their own checks. Changes to workflows, dependency locks or unrecognized paths run the full set of checks.

In a full run, CI builds the Rust core and Go network bridge in parallel with Rust tests, Clippy and the crate layering check. The bridge job runs Go race tests. Once both builds finish, CI assembles the debug APK and runs JVM tests and Android Lint, then checks the APK's fonts, 16 KB alignment, packaged core and notices. CI also builds the release APK, with a debug signature, and checks it in the same way, and runs Android Lint on the legacy build. For Windows x64 and arm64, the Rust and C# tests run in parallel with the app and installer build. Each installer job installs, starts, reinstalls and uninstalls the app. The macOS and Linux jobs run `scripts/build-unix.sh`: it tests the desktop layer and the app, checks the window without a screen, then builds, installs and starts the packages. Those for Linux, for x64 and arm64, are installed on Ubuntu, Debian and Fedora. Pushes to `main` also install the macOS package on macOS 15, the oldest supported version.

For a fast-forward to `main`, CI compares the previous and new tips. It can reuse successful pull request checks with the same head, base, tree and workflow. Unaffected checks can carry over from the previous tip of `main`. Each reused check links to its source run. If the evidence is incomplete, CI runs all checks. Only builds on `main` populate shared caches. The independent rebuild on `main` covers the Android core library, Kotlin bindings and notices.

The Android Instrumented Tests workflow runs weekly on an emulator and can be started manually.

The Security Audit workflow checks Rust, Go and web viewer dependencies weekly and whenever a push to `main` changes the monitored dependency files or the workflow itself.

Run `python3 scripts/audit-vt.py` online to check upstream advisories for the native lock, including Zig packages and vendored C/C++. The security workflow runs the same check. Review new or changed advisories against the locked revisions and targets before updating `scripts/vt-advisories.json`. The feeds can be incomplete.

`python3 -I scripts/bench-parser.py` measures how fast the core parses terminal output on a single thread, without drawing it. It generates 1 MiB each of plain text, colored text, Chinese text and full-screen redraws, and prints the median of three rounds.

Publication requires a complete, successful `main` CI run for the exact tagged commit, its distribution digest and an unpublished version newer than all stable releases. Candidate numbers must increase within each X.Y.Z. A candidate for a later version does not block an earlier stable release or its candidates. It requires successful Rust checks, compares the packaged core digest with the independent build and checks the package name, release signing certificate, native libraries and fonts. It also downloads and verifies the v0.3.0 APK needed for migration. The desktop jobs build and check their installers from the same tag, without access to any secret. The macOS app has an ad hoc signature, and the other desktop installers are unsigned. All files are first uploaded to a draft. It is published only if it has every one of them and the tag still names the commit that was built. A version that is already published is never changed:

| Platform | Files, each beginning with `moke-terminal-<tag>` |
|---|---|
| Android | `.apk` |
| Windows | `-windows-x64-setup.exe`, `-windows-arm64-setup.exe` |
| macOS | `-macos-arm64.dmg` |
| Linux | `-linux-x64.deb`, `-linux-arm64.deb`, `-linux-x64.rpm`, `-linux-arm64.rpm` |

`release-notes.json` and `SHA256SUMS.txt` complete the release, and every file has a build provenance attestation.

## Code conventions

- Protocols, connection rules, transfers and stored data belong in `core/`, so that every platform follows the same rules. `app/` holds the interface and Android system services, and implements the `TerminalSession`, `TerminalEngine` and `DrawSource` interfaces of `terminal-view/`. `windows/` holds the Windows interface, drawing and system services.
- Minimize changes to the vendored Apache-2.0 module `terminal-view/` and document necessary modifications in its README.
- Builds reject GPL, AGPL and LGPL dependencies in `core/` and `netbridge/`, unless a permissive license can be chosen for a Rust crate. When a change affects a component listed in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md), update both language versions.
- The build scripts collect the license texts that ship in the APK from the locked sources of Rust, Go and web viewer dependencies. For Android libraries, fonts and `terminal-view/`, edit `app/src/main/assets/notices/app.txt`, check the text against the upstream licenses, and update `scripts/app-notices.sha256`. The build fails when it finds no license for a component itself, when a component names no copyright holder and `scripts/notices.py` does not say so, when a file or copyright line listed there is gone, or when an Android library group is not listed. These checks do not find every missing file or upstream attribution, nor other terms in a new component of a listed group, so review the sources of new and updated dependencies by hand.
- Write the commit title as a short English sentence in the imperative that says what changes, and give the reason in the body. Releases and documentation may use the `chore:` and `docs:` prefixes.
- Follow the official Kotlin code style (`kotlin.code.style=official`).
- On Android, put all interface text in `res/values` and every other `res/values-*`, all in the same change. A machine translation will do for languages you do not know. Say in short, plain sentences what happened and what to do next. Leave out internal mechanics and implementation limits.

## Translations

The texts of the Android interface are in `app/src/main/res/values/` in English and in one `values-*` directory per language, with the same files and names. To correct a translation, open an issue with the language, the current text and your suggestion.

The Windows app has English and Simplified Chinese, side by side in `Strings.cs`, `HostStrings.cs` and `AboutStrings.cs` under `windows/app/`.

A new Android language also has to be added to `Language` in `LocaleManager.kt`, to `languages.xml` and to `ResourceConsistencyTest`, which checks that nothing is missing and that parameters and plural forms fit.

- Placeholders such as `%1$s` stay as they are, in whatever order the sentence needs.
- Names of protocols and products are not translated.
- One word for one thing: `host`, `session` and the like have a single translation each.

## Release convention

- A stable tag is `vX.Y.Z` and a release candidate is `vX.Y.Z-rc.N`. Use decimal numbers without leading zeros. X ranges from 0 to 2099, Y and Z from 0 to 99, and N from 1 to 98.
- The same commit on `main` can carry both tags. Each tag builds all four platforms. A commit between two push tips needs its own successful `main` CI run. A check on a later commit cannot qualify it.
- `scripts/version.py` removes the leading `v` for the app version. Android `versionCode` and macOS `CFBundleVersion` are `X × 1000000 + Y × 10000 + Z × 100 + T`, where T is N for a candidate and 99 for a stable release. New codes must exceed 101. Existing packages retain their original codes.
- Pre-release tags are published as GitHub Pre-releases and never become Latest. In-app update checks look for pre-releases when a pre-release is installed, and only for stable releases otherwise. Users can change this in Settings.
- Before tagging, merge both changelogs into `main` with the same items in the same order. At the start of the release, the workflow records the tip of `main` and reads only `CHANGELOG.md` and `CHANGELOG.zh-CN.md` from that revision. The tagged commit may be older. A missing section for the tag in either language stops the release. Both follow [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Write each version as `## [X.Y.Z] - YYYY-MM-DD` and link it to its release page at the end of the file. Below it, give every platform that changed a `### Android`, `### Windows`, `### macOS` or `### Linux` heading, one to three items that sum up the version, then the complete list of changes under `#### Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, `Security` and `Known issues`, in this order and without empty groups. Write a change that all four platforms have only once, under `### All platforms` at the top, and one that Windows, macOS and Linux have under `### Desktop`; a platform then lists only its own. With what it shares, each platform still has one to three items that sum it up. Every item is a single line beginning with `- `, in which only `code`, `**bold**` and `[links](https://…)` are markup. The same section supplies both the release page and `release-notes.json`.

### Rebuild a tagged version

Check out the tag and use the toolchain and native build instructions above and in the platform guides. Pass the same tag to the build. Without it, the app reports `0.0.0-dev` and does not check for updates.

| Platform | Command from the repository root |
|---|---|
| Android | `./gradlew --no-build-cache "-Pmoke.tag=$tag" assembleRelease` |
| Windows | `pwsh -File scripts/windows/build.ps1 -Arch x64 -Tag $tag` (or `arm64`) |
| macOS | `bash macos/build.sh release "$tag"` |
| Linux | `bash linux/build.sh release "$tag"` |

Use the same tag in the macOS and Linux packaging commands. To regenerate the notes, use `python3 -I scripts/release-metadata.py --source "$sha" "$tag"` with the full changelog commit recorded in the release log. Add `--json` for the app data. The independent byte comparison covers the Android core, bindings and notices. Signatures, timestamps and packaging can change the final file digests.

## License

Moke Terminal is licensed under **GPL-3.0-or-later**; see [LICENSE](LICENSE). The module `terminal-view/` is licensed under **Apache-2.0**; see [LICENSE-APACHE-2.0.txt](LICENSE-APACHE-2.0.txt). Third-party components retain their own licenses.
