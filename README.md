<div align="center">

# Moke Terminal

**A cross-platform native terminal for local shells, SSH, mosh and Telnet, with built-in Tailscale.**<br/>
Shared Rust core, platform-native UI.

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![Stable release](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=stable)](https://github.com/briqt/moke-terminal/releases/latest)
[![Pre-release](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=pre-release)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[Platforms](#platforms) · [Install](#install) · [Features](#features) · [Architecture](#architecture) · [Documentation](#documentation)

**English** · [简体中文](README.zh-CN.md)

<img src="docs/screenshot-connections.png" alt="Hosts" width="19%"/> <img src="docs/screenshot-terminal.png" alt="Terminal" width="19%"/> <img src="docs/screenshot-tmux.png" alt="Remote sessions" width="19%"/> <img src="docs/screenshot-files.png" alt="Remote files" width="19%"/> <img src="docs/screenshot-appearance.png" alt="Appearance, light theme" width="19%"/>
<br/><sub>Android: hosts, terminal, remote sessions, remote files and appearance</sub>

</div>

## Platforms

| Platform | Status | Download |
|---|---|---|
| Android<br/><sub>Android 11+, arm64-v8a</sub> | Stable | [Latest release][stable] |
| Windows<br/><sub>Windows 10 2004+, x64</sub> | Preview | [Latest pre-release][pre] |
| macOS | In development | — |
| Linux | In development | — |
| iOS, iPadOS | Planned | — |
| HarmonyOS | Planned | — |

## Install

- **Android**: download and install `moke-terminal-<tag>.apk`. When upgrading from 0.3.0 or earlier, read [moving from the old app](docs/android.md#moving-from-the-old-app) first.
- **Windows**: download and run `moke-terminal-<tag>-windows-x64-setup.exe`. It installs for the current user and needs no administrator rights. The installer is not signed yet, so Windows may warn about an unknown publisher, and Smart App Control blocks it when turned on.

<details>
<summary>Verify a download</summary>

Release files carry a build provenance attestation (SLSA), which the GitHub CLI can verify:

```bash
gh attestation verify moke-terminal-<tag>.apk --repo briqt/moke-terminal
```

From 0.3.1-rc.4 on, each release also includes `SHA256SUMS.txt`. Releases up to v0.3.0-rc.1 were built under the earlier repository name: the file is `moke-<tag>.apk` and the repository `briqt/moke`.

</details>

## Features

| | Android | Windows |
|---|---|---|
| Local shells | — | PowerShell, Command Prompt, WSL, Git Bash |
| SSH authentication | Password, SSH key, Tailscale SSH | Password, SSH key, SSH agent |
| SSH jump host | ✓ | ✓ |
| SSH key management | Generate, import | Generate, import |
| SSH config file | Import | Read automatically, never modified |
| mosh | ✓ | — |
| Telnet | ✓ | — |
| Built-in Tailscale | ✓ | — |
| Proxies | HTTP, HTTPS, SOCKS4, SOCKS5 | — |
| Remote sessions with tmux | Open, create, rename, end | Open, create, rename |
| Session alerts | List marker, system notification | List marker |
| Remote files over SFTP | Browse, resumable transfers, preview, edit | — |
| Port forwarding | ✓ | — |
| Scrollback search | ✓ | ✓ |
| Link and path detection | ✓ | — |
| Paste images and files to upload | ✓ | — |
| Encrypted configuration backup | WebDAV, local file | — |
| In-app updates | ✓ | — |
| Appearance | Light and dark, tones, fonts, color schemes | Light and dark, transparency, font size |
| Interface languages | 14 | English, Simplified Chinese |

This table follows the current source. Some features may only be in a pre-release; see the [changelog](CHANGELOG.md).

## Privacy and security

- Passwords, private keys and network credentials are stored encrypted. The Android Keystore or Windows DPAPI protects the encryption key.
- No account is required, and no usage data is collected.
- Crash reports stay on the device. On Android you can choose to send one.

<a id="know-when-a-program-is-waiting"></a>

## Session alerts

When a program in a background session rings the bell or sends a notification, the session is marked in the list. On Android you also get a system notification.

Most programs do not ring the bell by default. Set their notification method to the terminal bell, then test it by running `sleep 5; printf '\a'` and switching to another session. See the [Android guide](docs/android.md#session-alerts) for details.

## Architecture

```mermaid
flowchart TB
    android["<b>Android</b><br/>Kotlin · Jetpack Compose"]
    windows["<b>Windows</b><br/>C# · WinUI 3"]
    later["<b>macOS · Linux</b><br/>in development"]:::pending

    desktop["<b>Desktop layer</b> · Rust<br/>local shells · SSH config"]
    core["<b>Shared core</b> · Rust<br/>sessions · tmux<br/>file transfer · storage<br/>terminal engine<br/>SSH · SFTP · mosh · Telnet"]
    net["<b>Built-in network</b> · Go<br/>Tailscale · proxies"]

    android --->|UniFFI| core
    windows -->|C ABI| desktop
    later -.-> desktop
    desktop --> core
    core --> net

    classDef pending stroke-dasharray: 5 5
```

<sub>Dashed lines are in development. The Windows app does not include the built-in network yet.</sub>

- **Shared core**: protocols, terminal emulation, file transfer and session management are written in Rust and shared by every platform.
- **Platform-native UI**: each platform uses its native UI framework, not a web wrapper or a cross-platform toolkit. Only the file preview and editor on Android use the system WebView.
- **Incremental rendering**: the core reuses rows that did not change. On Windows a dedicated thread renders, and only when visible content changes.

### Tech stack

| Component | Built with |
|---|---|
| Android | Kotlin, Jetpack Compose; terminal view drawn on Canvas |
| Windows | C#, WinUI 3, Native AOT; terminal view drawn with Direct2D and DirectWrite |
| macOS (in development) | Swift, AppKit |
| Linux (in development) | Rust, GTK 4, libadwaita |
| Shared core | Rust; SSH and SFTP on russh, terminal emulation on libghostty-vt, an independent mosh client |
| Built-in network | Go, on Tailscale tsnet |
| Language bindings | UniFFI (Kotlin), C ABI (Windows) |
| Local pseudoterminal | ConPTY (Windows) |

See [CONTRIBUTING](CONTRIBUTING.md#repository-layout) for the repository layout and build instructions.

## Documentation

- [Android guide](docs/android.md)
- [Windows guide](docs/windows.md)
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
