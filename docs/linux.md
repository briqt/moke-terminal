# Linux guide

**English** · [简体中文](linux.zh-CN.md)

See the [desktop guide](desktop.md) for connections, remote sessions, uploads and keyboard shortcuts.

## Installation

You need GTK 4.14 or later and libadwaita 1.5 or later. Run `uname -m` to check your architecture. For `x86_64`, choose `x64`. For `aarch64`, choose `arm64`. Packages are named `moke-terminal-<tag>-linux-<arch>.deb` or `.rpm`.

Download the package for your system from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue) and [verify it](../SECURITY.md#verifying-a-download). Run the command in your download folder, substituting the actual file name.

| Action | Ubuntu 24.04 or Debian 13 (deb) | Fedora 44 (rpm) |
|---|---|---|
| Install | `sudo apt install ./moke-terminal.deb` | `sudo dnf install ./moke-terminal.rpm` |
| Upgrade | `sudo apt install ./moke-terminal.deb` | `sudo dnf upgrade ./moke-terminal.rpm` |
| Uninstall | `sudo apt remove moke-terminal` | `sudo dnf remove moke-terminal` |

Quit Moke Terminal before upgrading or uninstalling. Quitting ends programs running in local shells. Uninstalling leaves your data and keyring entry in place.

## First launch

Open **Moke Terminal** from the application menu or run `moke-terminal` as your regular user.

Saving hosts, fingerprints and private keys requires a desktop keyring with Secret Service. If the service is unavailable and you have no saved data, you can only connect temporarily. In this mode, hosts and fingerprints are lost when you quit. If the keyring is locked, unlock it and try again.

## SSH encryption policy

The built-in SSH client ignores system cryptographic policies and algorithm restrictions in SSH configuration files, so it can still connect to devices that support only older algorithms. If you must follow system policy, use the system’s `ssh` in a local shell.

## Updates

Check for updates in **Settings → About**. Checks require `glib-networking`, a recommended dependency of both packages. If it’s missing, run `sudo apt install glib-networking` or `sudo dnf install glib-networking`.

Download the new package and run the upgrade command under [Installation](#installation).

## Stored data

The desktop keyring holds the master key used for encryption. If you delete it, saved hosts and private keys can no longer be read.

| Contents | Default folder |
|---|---|
| Hosts, fingerprints, private keys and networks | `~/.local/share/com.mokelabs.terminal/` |
| Settings and window layout | `~/.config/com.mokelabs.terminal/` |
| Crash reports | `~/.local/state/com.mokelabs.terminal/` |

Absolute paths in `XDG_DATA_HOME`, `XDG_CONFIG_HOME` and `XDG_STATE_HOME` replace the respective parent folders.
