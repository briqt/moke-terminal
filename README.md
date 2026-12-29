<div align="center">

# Moke Terminal

**A native terminal for local shells, SSH, mosh and Telnet, with Tailscale built in.**<br/>
One Rust core, and an interface written for each platform in its own toolkit.

Android is released. Windows is in preview. macOS and Linux are in development.

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![Stable release](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=stable)](https://github.com/briqt/moke-terminal/releases/latest)
[![Pre-release](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=pre-release)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[Install](#install) · [Platforms](#platforms) · [Features](#features) · [Architecture](#architecture) · [Guides](#guides)

**English** · [简体中文](README.zh-CN.md)

<img src="docs/screenshot-connections.png" alt="Hosts" width="19%"/> <img src="docs/screenshot-terminal.png" alt="Terminal" width="19%"/> <img src="docs/screenshot-tmux.png" alt="Remote sessions" width="19%"/> <img src="docs/screenshot-files.png" alt="Remote files" width="19%"/> <img src="docs/screenshot-appearance.png" alt="Appearance, light theme" width="19%"/>
<br/><sub>On Android: hosts, terminal, remote sessions, remote files and appearance</sub>

</div>

## Platforms

| Platform | Status | Get it |
|---|---|---|
| Android phones and tablets<br/><sub>Android 11+, arm64-v8a</sub> | Released | [Latest release][stable] |
| Windows<br/><sub>Windows 10 2004+, x64</sub> | Preview | [Pre-releases][pre] |
| macOS | In development | |
| Linux | In development | |
| iPhone and iPad | Planned | |
| HarmonyOS | Planned | |

In development means work has started and there is nothing to install yet. Planned platforms have no code. None of this comes with a date.

## Install

- **Android**: download `moke-terminal-<tag>.apk` from the [latest release][stable] and follow the installation prompts. If you have 0.3.0 or older installed, keep it and read [moving from the old app](docs/android.md#moving-from-the-old-app).
- **Windows preview**: download `moke-terminal-<tag>-windows-x64-setup.exe` from the newest [pre-release][pre]. It installs for the current user, without administrator rights. The app is not signed yet, so Windows may warn about an unknown publisher, and PCs with Smart App Control turned on block the installer.

Pre-releases carry files for both platforms. Android offers stable updates in the app, and pre-releases if you turn them on.

<details>
<summary>Check where a download was built</summary>

Release files are published with a build provenance attestation, which you can check with the GitHub CLI:

```bash
gh attestation verify moke-terminal-<tag>.apk --repo briqt/moke-terminal
```

From 0.3.1-rc.4 on, each release also lists SHA-256 checksums in `SHA256SUMS.txt`. Releases up to v0.3.0-rc.1 were built under the earlier repository name: the file is `moke-<tag>.apk` and the repository `briqt/moke`.

</details>

## Features

| | Android | Windows preview |
|---|---|---|
| Local shells | – | PowerShell, Command Prompt, WSL, Git Bash |
| SSH | Password, key or Tailscale SSH; jump host | Password, key or SSH agent; one jump host |
| SSH config | Import from a file or pasted text | Lists your hosts and never changes the file |
| SSH keys | Generate or import; shared between hosts | Generate or import; shared between hosts |
| mosh | Built-in client | – |
| Telnet | ✓ | – |
| Tailscale and proxies | Built in, without the system VPN slot | – |
| Remote sessions with tmux | Open, create, rename, end | Open, create, rename |
| Session list | By host; marks and notifies when a program needs you | By host; marks sessions that need you |
| Remote files over SFTP | Browse, transfer with resume, preview, edit | – |
| Port forwarding | ✓ | – |
| Find in scrollback | ✓ | ✓ |
| Links and uploads | Open links, preview remote paths, paste or share files to upload | – |
| Encrypted config backup | To a WebDAV server or a file | – |
| In-app updates | ✓ | – |
| Appearance | Light and dark in five tones, wallpaper colors, fonts, color schemes | Light and dark, transparency, font size |
| Languages | 14, most of them machine-translated | English, Simplified Chinese |

This page describes the current source, so some of it may only be in a pre-release. The [changelog](CHANGELOG.md) says what each version has.

Saved passwords and private keys are encrypted with a key that the system holds: the Android Keystore, or Windows data protection for the current user. No account is needed, and the apps collect no usage data. Crash reports stay on the device; on Android you can choose to send one.

## Know when a program is waiting

When a program rings the terminal bell or sends a notification in a session you are not viewing, the session is marked in the list. On Android you also get a system notification.

Many programs do not ring the bell by default. Choose the terminal bell in the program's own notification settings, then test it: run `sleep 5; printf '\a'` and switch to another session before it finishes. If no alert arrives on Android, see [what to check](docs/android.md#know-when-a-program-is-waiting).

## Architecture

```mermaid
flowchart TB
    android["<b>Android</b><br/>Kotlin · Compose"]
    windows["<b>Windows</b><br/>C# · WinUI 3"]
    later["<b>macOS · Linux</b><br/>in development"]:::pending

    desktop["<b>Desktop layer</b> · Rust<br/>local shells · SSH config"]
    core["<b>Shared core</b> · Rust<br/>sessions and tmux<br/>files · storage rules<br/>terminal engine<br/>SSH · SFTP · mosh · Telnet"]
    net["<b>Network module</b> · Go<br/>Tailscale · proxies"]

    android --->|UniFFI| core
    windows -->|C interface| desktop
    later -.-> desktop
    desktop --> core
    core --> net

    classDef pending stroke-dasharray: 5 5
```

Solid lines are in the code today. The Windows preview does not include the network module yet.

| Part | Built with |
|---|---|
| Android interface | Kotlin and Jetpack Compose. The terminal view draws on a Canvas |
| Windows interface | C# and WinUI 3, compiled ahead of time. The terminal is drawn with Direct2D and DirectWrite |
| macOS interface, in development | Swift and AppKit |
| Linux interface, in development | Rust with GTK 4 and libadwaita |
| Bindings | UniFFI for Kotlin, and a small C interface for Windows |
| Core | Rust, with russh for SSH and SFTP, libghostty-vt for terminal emulation, and an independent mosh client |
| Network module | Go, on Tailscale's tsnet |
| Local shells on Windows | ConPTY |

What this means for speed and feel:

- Protocols, terminal emulation and file transfers run as compiled Rust, the same code on every platform.
- The terminal and the interface around it are native. No web view or cross-platform UI kit draws them, so text input, scrolling and windows behave like the rest of the system. The file preview and editor on Android are the exception and use the system WebView.
- The core hands over the screen a whole frame at a time and reuses the rows that did not change. On Windows a separate thread draws only when the visible screen changes, and sessions that are not shown are not drawn.

[CONTRIBUTING](CONTRIBUTING.md#repository-layout) describes the repository layout and how to build each platform.

## Guides

- [Android](docs/android.md): moving from the old app, built-in Tailscale, mosh, alerts, staying connected in the background
- [Windows](docs/windows.md): local shells, SSH hosts, remote sessions, shortcuts, copy and paste
- [Changelog](CHANGELOG.md)

## Feedback

Report bugs and suggest changes in an [issue](https://github.com/briqt/moke-terminal/issues). Report security problems privately, as [SECURITY](SECURITY.md) describes. Outside pull requests are not accepted; [CONTRIBUTING](CONTRIBUTING.md) explains why.

## Community

[学 AI，上 Linux DO](https://linux.do/), a Chinese-language community

## License

Moke Terminal is released under **GPL-3.0-or-later**; see [LICENSE](LICENSE). The vendored `terminal-view/` module is under Apache-2.0. [COPYRIGHT.md](COPYRIGHT.md) lists what applies to each directory, and [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md) lists third-party components, fonts and their licenses. Anyone distributing Moke Terminal must meet the applicable license and corresponding-source requirements.

[stable]: https://github.com/briqt/moke-terminal/releases/latest
[pre]: https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue
