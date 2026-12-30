<div align="center">

# Moke Terminal

**A cross-platform native terminal for local shells, SSH, mosh and Telnet, with built-in Tailscale.**

Shared Rust core, platform-native UI.

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![Stable release](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=stable)](https://github.com/briqt/moke-terminal/releases/latest)
[![Preview](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=preview)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[Download](#download) · [Features](#features) · [Architecture](#architecture) · [Documentation](#documentation)

**English** · [简体中文](README.zh-CN.md)

<img src="docs/screenshot-connections.png" alt="Android: Hosts" width="18%"> <img src="docs/screenshot-terminal.png" alt="Android: Terminal" width="18%"> <img src="docs/screenshot-tmux.png" alt="Android: Remote sessions" width="18%"> <img src="docs/screenshot-files.png" alt="Android: Remote files" width="18%"> <img src="docs/screenshot-appearance.png" alt="Android: Appearance" width="18%">

</div>

## Download

| Platform | Stable | Preview | Architecture | Requirements |
|---|:---:|:---:|---|---|
| Android | [Download][stable] | [Download][pre] | arm64 | Android 11 or later |
| Windows | — | [Download][pre] | x64, arm64 | Windows 10 version 2004 or later |
| macOS | — | [Download][pre] | arm64 | macOS 15 or later on Apple silicon |
| Linux | — | [Download][pre] | x64, arm64 | GTK 4.14 and libadwaita 1.5 or later |

iOS, iPadOS and HarmonyOS are planned.

- To upgrade the Android app from 0.3.0 or earlier, read [Moving from the old app](docs/android.md#moving-from-the-old-app) first.
- The Windows installer is unsigned. Choose the [Windows installer for your architecture](docs/windows.md#install-and-update).
- The macOS preview hasn’t been notarized. See [First launch](docs/macos.md#first-launch) if macOS can’t verify the app.
- Linux packages are available in deb and rpm formats. See [Linux installation](docs/linux.md#installation).
- To verify a download, see the [security policy](SECURITY.md#verifying-a-download).

## Features

- **Connections**: local shells, SSH, mosh and Telnet, with password and SSH key authentication and a single jump host.
- **Remote sessions**: with tmux, programs keep running after you disconnect, and you can reconnect at any time.
- **Network**: built-in Tailscale without a separate client, HTTP and SOCKS proxies, and port forwarding.
- **Files**: browse, transfer with resume, preview and edit remote files over SFTP. Upload images or files and paste their remote paths.
- **Terminal**: find in scrollback, open links and paths, and get alerts when a background session needs attention.
- **Data**: credentials are encrypted, and configuration can be backed up in encrypted form to WebDAV or a local file.

<a id="know-when-a-program-is-waiting"></a>

| | Android | Windows | macOS | Linux |
|---|:---:|:---:|:---:|:---:|
| Local shells | — | ✓ | ✓ | ✓ |
| SSH and tmux remote sessions | ✓ | ✓ | ✓ | ✓ |
| mosh, Telnet | ✓ | ✓ | ✓ | ✓ |
| Tailscale, proxies, port forwarding | ✓ | ✓ | ✓ | ✓ |
| Remote files | ✓ | Upload by pasting or dropping into a terminal | Upload by pasting or dropping into a terminal | Upload by pasting or dropping into a terminal |
| Find in scrollback | ✓ | ✓ | ✓ | ✓ |
| [Session alerts](docs/android.md#session-alerts) | ✓ | ✓ | ✓ | ✓ |
| Encrypted backup | ✓ | — | — | — |
| In-app updates | ✓ | ✓ | Only checks for new versions | Only checks for new versions |

This section describes the preview. For what each stable release includes, see the [changelog](CHANGELOG.md).

## Privacy and security

- Saved credentials and private keys are encrypted. Key protection uses Android Keystore, Windows DPAPI, the macOS login keychain or the Linux desktop keyring.
- No account is required, and no usage data is collected.
- Crash reports stay on the device. On Android you can choose to send one.

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture.en-dark.svg">
  <img src="docs/architecture.en-light.svg" alt="Architecture: Android uses the shared core directly; Windows, macOS and Linux use it through the desktop layer; the core calls the built-in network" width="100%">
</picture>

The shared core implements the protocols, terminal emulation, file transfer and session management. Each interface is built with the platform's own framework, not a web wrapper or a cross-platform toolkit.

SSH and SFTP use russh, terminal emulation uses libghostty-vt, the built-in network uses Tailscale tsnet, and the mosh client is an independent implementation. See [CONTRIBUTING](CONTRIBUTING.md#repository-layout) for the source layout and build instructions.

## Documentation

- [Android guide](docs/android.md)
- [Desktop guide](docs/desktop.md)
- [Windows guide](docs/windows.md)
- [macOS guide](docs/macos.md)
- [Linux guide](docs/linux.md)
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md)

## Feedback

Report bugs and request features in an [issue](https://github.com/briqt/moke-terminal/issues). Report security vulnerabilities privately, as described in the [security policy](SECURITY.md). Outside pull requests are not accepted; [CONTRIBUTING](CONTRIBUTING.md#feedback) explains why.

## Community

[学 AI，上 Linux DO](https://linux.do/), a Chinese-language community

## License

Moke Terminal is released under **GPL-3.0-or-later**; see [LICENSE](LICENSE). The `terminal-view/` module is under Apache-2.0. [COPYRIGHT](COPYRIGHT.md) lists the license of each directory, and [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md) lists third-party components.

[stable]: https://github.com/briqt/moke-terminal/releases/latest
[pre]: https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue
