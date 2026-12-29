# Changelog

This project follows [Semantic Versioning](https://semver.org/). Versions up to 0.3.1-rc.3 are described in [Chinese](CHANGELOG.zh-CN.md) only.

## [0.3.1-rc.4]

### Android

- Fixes other sessions being lost when you reconnect to a session that has ended, on servers with tmux 3.2 or 3.2a such as Ubuntu 22.04.
- Removes the delay after a tap in the terminal: the keyboard or the link menu appears immediately.

#### Changed

- Renamed "Alert notifications" to "Session alerts" under Settings → Terminal & input.
- The remote session list shows the status on the same line as the session name, with activity and connections below it.
- "New remote session" and "Use a plain shell" stay at the bottom of the page, side by side when there is room.
- When a remote session fails to open, the error appears on that entry.
- The in-app update panel shows the full release notes for the current platform, in Chinese or English depending on the app language.

#### Fixed

- Unsaved input is no longer lost when you change the app language on a wide screen.
- Unsaved input is no longer lost when you change the system font size.
- A startup command made up of several commands now runs over mosh on servers without tmux.
- Text can now be deleted in the terminal with input methods that could not do so before.
- The app no longer exits and ends its sessions in some cases when it moves to the background.
- Renaming a remote session to a name that is already in use now says so.
- Other remote sessions now appear after you turn on tmux for a host that already has sessions open.

### Windows

- First preview, with local shells, SSH and tmux remote sessions. x64 only; the installer is not signed yet.

#### Supported

- Local shells: PowerShell, Command Prompt, WSL and Git Bash. The sidebar groups sessions by host.
- SSH: password, private key and SSH agent authentication, with a single jump host. Hosts in your SSH config file are listed automatically, and the file is never modified.
- Remote sessions with tmux: once enabled on a saved SSH host, create, rename and reconnect to sessions that keep running after you disconnect. Scroll back with the wheel and drag to select text; hold Shift while dragging when there are multiple panes or the program uses the mouse.
- Find in the terminal: Ctrl+Shift+F.
- Crash reports are stored only on the device and can be viewed in Settings > About.

#### Not supported yet

- Split panes, window restore, remote files, port forwarding, built-in Tailscale and proxies, mosh, Telnet, configuration backup and in-app updates.

#### Installing

- Windows may warn about an unknown publisher. Select "More info", then "Run anyway". Smart App Control blocks the installer when turned on.
- Installs for the current user and needs no administrator rights. Uninstalling keeps hosts and settings in the .moke folder of the user directory.
