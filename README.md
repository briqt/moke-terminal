<div align="center">

# Moke Terminal

**An open-source, cross-platform native terminal and SSH client, with local shells, mosh, Telnet and built-in Tailscale.**

Native interfaces developed separately for Android, Windows, macOS and Linux, on a shared high-performance Rust core.

[![CI](https://github.com/mokelabs/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/mokelabs/moke-terminal/actions/workflows/ci.yml)
[![Stable release](https://img.shields.io/github/v/release/mokelabs/moke-terminal?sort=semver&label=stable)](https://github.com/mokelabs/moke-terminal/releases/latest)
[![Preview](https://img.shields.io/github/v/release/mokelabs/moke-terminal?include_prereleases&filter=*-rc.*&sort=semver&label=preview)](https://github.com/mokelabs/moke-terminal/releases?q=prerelease%3Atrue)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[Features](#features) · [Download](#download) · [Architecture](#architecture) · [Privacy and security](#privacy-and-security) · [Documentation](#documentation)

**English** · [简体中文](README.zh-CN.md)

<img src="docs/screenshot-terminal.png" alt="Android: Terminal" width="21.6%"> <img src="docs/screenshot-windows.en.png" alt="Windows: sessions on local and remote hosts" width="75%">

</div>

## Features

- **Native interfaces**: each app is developed with the native framework of its platform and follows its conventions for windows, menus and input. Android is designed for touch and tablets, the desktop apps for the keyboard and many sessions.
- **SSH**: password and key authentication, jump hosts, port forwarding and import of SSH configurations.
- **mosh**: an independent client written in Rust, with predictive local echo and roaming between networks.
- **Remote sessions**: with tmux on the server, programs keep running after you disconnect and can be reattached from another device.
- **Networking**: built-in Tailscale without a separate client, and HTTP and SOCKS proxies per host.
- **Terminal**: scrollback search, link detection, multiple color schemes and <a id="know-when-a-program-is-waiting"></a>[session alerts](docs/android.md#session-alerts).
- **Files**: upload images and files from a session. On Android, also browse, download, preview and edit remote files.

### Platform support

<img src="docs/screenshot-macos.en.png" alt="macOS: sessions on local and remote hosts" width="49%"> <img src="docs/screenshot-linux.en.png" alt="Linux: sessions on local and remote hosts" width="49%">

| | Android | iOS | HarmonyOS | Windows | macOS | Linux |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Native framework | Jetpack Compose | Planned | Planned | WinUI 3 | AppKit | GTK 4 |
| Local shells | — | — | — | ✓ | ✓ | ✓ |
| SSH, mosh, Telnet | ✓ | — | — | ✓ | ✓ | ✓ |
| tmux remote sessions | ✓ | — | — | ✓ | ✓ | ✓ |
| Tailscale, proxies, port forwarding | ✓ | — | — | ✓ | ✓ | ✓ |
| Remote file management | ✓ | — | — | In development | In development | In development |
| Encrypted configuration backup | ✓ | — | — | In development | In development | In development |

## Download

| Platform | Stable | Preview | Architecture | Requirements |
|---|:---:|:---:|---|---|
| Android | [Download][stable] | [Download][pre] | arm64 | Android 11 or later |
| Windows | [Download][stable] | [Download][pre] | x64, arm64 | Windows 10 version 2004 or later |
| macOS | [Download][stable] | [Download][pre] | arm64 | macOS 15 or later on Apple silicon |
| Linux | [Download][stable] | [Download][pre] | x64, arm64 | GTK 4.14 and libadwaita 1.5 or later |

Installation: [Android](docs/android.md) · [Windows](docs/windows.md#install-and-update) (unsigned installer) · [macOS](docs/macos.md#first-launch) (not notarized) · [Linux](docs/linux.md#installation) (deb, rpm) · [Verify a download](SECURITY.md#verifying-a-download)

To upgrade the Android app from 0.3.0 or earlier, read [Moving from the old app](docs/android.md#moving-from-the-old-app) first.

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture.en-dark.svg">
  <img src="docs/architecture.en-light.svg" alt="Architecture: Android uses the shared core directly; Windows, macOS and Linux use it through the desktop layer; the core calls the built-in network" width="100%">
</picture>

The Rust core handles connections, session management, terminal emulation and file transfer. Each platform adds its interface and system integration. Terminal emulation is based on libghostty-vt, SSH and SFTP on russh, and the built-in network on Tailscale tsnet.

On an Apple M5, the core parses terminal output on a single thread at about 280 MB/s (colored) and 530 MB/s (plain text), excluding rendering. See [how it is measured](CONTRIBUTING.md#tests-and-checks).

For the repository layout and build instructions, see [CONTRIBUTING](CONTRIBUTING.md#repository-layout).

## Privacy and security

- Saved credentials and private keys are encrypted on your device. The encryption keys are protected by Android Keystore, Windows DPAPI, the macOS login keychain or the Linux desktop keyring.
- By default, you are asked to confirm the fingerprint of an unknown SSH or mosh host. If it differs from the saved one, the connection is refused.
- No account is required and no usage data is collected. Crash reports stay on your device.
- Installers come with build provenance and checksums. The [security policy](SECURITY.md#verifying-a-download) lists the versions covered and explains how to verify them.

## Documentation

- [Android guide](docs/android.md)
- [Desktop guide](docs/desktop.md)
- [Windows guide](docs/windows.md)
- [macOS guide](docs/macos.md)
- [Linux guide](docs/linux.md)
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md)

## Feedback

Report bugs and request features in an [issue](https://github.com/mokelabs/moke-terminal/issues). Report security vulnerabilities privately, as described in the [security policy](SECURITY.md). Outside pull requests are not accepted; [CONTRIBUTING](CONTRIBUTING.md#feedback) explains why.

## Community

[学 AI，上 Linux DO](https://linux.do/), a Chinese-language community

## License

Moke Terminal is released under **GPL-3.0-or-later**; see [LICENSE](LICENSE). The `terminal-view/` module is under Apache-2.0. [COPYRIGHT](COPYRIGHT.md) lists the license of each directory, and [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md) lists third-party components.

[stable]: https://github.com/mokelabs/moke-terminal/releases/latest
[pre]: https://github.com/mokelabs/moke-terminal/releases?q=prerelease%3Atrue
