# Changelog

This project follows [Semantic Versioning](https://semver.org/). Versions up to 0.3.1-rc.3 are described in [Chinese](CHANGELOG.zh-CN.md) only.

## [0.3.1-rc.4]

### Android

- Fixes other sessions being lost when you reconnect to a session that has ended, on servers with tmux 3.2 or 3.2a such as Ubuntu 22.04.
- Tapping in the command line brings up the keyboard or the link menu at once.

#### Changed

- In the remote session list, the status is on the same line as the session name, with activity and connections below it.
- "New remote session" and "Use a plain shell" stay at the bottom of the page, side by side when there is room.
- When a remote session can't be opened, the reason appears on the selected row.
- The in-app update panel shows the full release notes for your platform, in Chinese or English to match the app language.

#### Fixed

- Unsaved input is no longer lost when you change the app language on a wide screen.
- Unsaved input is no longer lost when you change the system font size.
- A startup command made up of several commands now runs over mosh on servers without tmux.
- Text can now be deleted in the terminal with input methods that could not do so before.
- The app no longer exits and ends its sessions in some cases when it moves to the background.
- Renaming a remote session to a name that is already in use now says so.
- Other remote sessions now appear after you turn on tmux for a host that already has sessions open.

### Windows

- The first preview, with local shells, SSH hosts and remote sessions in one window. x64 only and not signed yet.

#### Included

- PowerShell, Command Prompt, WSL and Git Bash, with sessions grouped by host in the sidebar.
- SSH with a password, a private key or an SSH agent, directly or through one jump host. Hosts in your SSH config are listed, and the file is never changed.
- Enable tmux on a saved SSH host to keep remote sessions running after you disconnect. Create, rename and reconnect to sessions, scroll through history with the wheel and drag to select text. Hold Shift while dragging when there are multiple panes or the program uses the mouse.
- Find in the terminal with Ctrl+Shift+F.
- Crash records that stay on your PC, in Settings > About.

#### Not available yet

- Split panes, restoring the last window, files, port forwarding, built-in network, mosh, Telnet, backup and in-app updates.

#### Installing

- Windows may warn about an unknown publisher. Select "More info", then "Run anyway". PCs with Smart App Control turned on block the installer.
- Installs for the current user, without administrator rights. Uninstalling keeps your hosts and settings in the .moke folder of your user directory.
