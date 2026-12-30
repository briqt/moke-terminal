# Changelog

This project follows [Semantic Versioning](https://semver.org/). Versions up to 0.3.1-rc.3 are described in [Chinese](CHANGELOG.zh-CN.md) only.

## [0.3.1-rc.5] - 2026-12-30

### Android

- Color schemes now come in matching light and dark pairs, and a new switch raises the contrast of terminal text.
- A session has the same name in the list, the switcher and notifications.
- Steadier local echo over mosh, and fixes for input methods and colors.

#### Added

- **High contrast** under Settings → Appearance. It also applies while high contrast is on in the system settings.
- **Download from GitHub** in the update panel, next to the in-app update.

#### Changed

- Color schemes are chosen from one list: eight pairs with a light and a dark side, then nine dark schemes. A scheme you chose earlier stays in use. The default is now called Moke.
- The default light colors are lighter, so black text on a colored status line can be read.
- The second line of a session shows its folder, or its host and connection type. Sessions with the same name are numbered in the order they were opened.
- **Other remote sessions** unfolds in place, in the session list and in the switcher. To rename or end one of them, choose **Remote sessions on this host** in the menu of a session.
- Hosts, Sessions and Settings share the same spacing and text weight.
- The update panel starts with a summary. The full changelog opens below it.
- If the installed version is a preview, update checks include previews unless you turn that off.
- Fingerprints are kept separately for each network, so the same address on two networks no longer counts as a changed host. An address may ask for confirmation once more.

#### Fixed

- Enter no longer runs a command before the word being composed has been added to it.
- Programs in every open session are told when the colors change, not only the one on screen.
- The background color set by a program covers the whole terminal, and `reset` restores the default colors.
- Local echo over mosh no longer leaves wrong characters behind and doesn't show hidden input.
- On servers that ask for a verification code, files and forwarded ports of a mosh session no longer ask for it again after a short idle time.
- Titles and buttons on the backup and editor pages can be read in full with large fonts.

#### Known issues

- Hosts with tmux turned on can't open a terminal on servers that run Dropbear. Turn off tmux for these hosts.

### Windows

- Adds mosh, Telnet, port forwarding, Tailscale and proxies.
- Pictures and files can be pasted into local and remote sessions, and the last window comes back at the next start.
- Updates can be installed in the app from this version on. An installer for Windows on Arm is available.

#### Added

- mosh and Telnet connections, with local echo over mosh.
- **Network** on the Hosts page: Tailscale, and HTTP, HTTPS, SOCKS4 and SOCKS5 proxies for Moke Terminal only.
- **Forward ports** for saved SSH and mosh hosts.
- Import of hosts, a jump host and private keys from an SSH configuration. Entries that use one jump host also connect without being imported.
- Pasting and dropping of pictures and files. A local session gets the path. For a remote session they are uploaded first.
- **Restore previous window**: session list, titles, folders and remote sessions.
- A saved or configured host can be the default session. The menu beside **+** also lists recent hosts.
- Eight pairs of color schemes and nine dark ones, and a **High contrast** switch.
- Update checks under Settings → About. **Restart and update** installs a downloaded update and keeps the previous version if the new one doesn't start.
- Ctrl+click opens links. Programs in the session on screen can copy to the clipboard.
- After a successful login, the password can be saved.

#### Changed

- F6 now goes to the program in the terminal. Press Ctrl+F6 to move the focus out of the terminal.
- Messages appear over the terminal and no longer move its content.
- Terminal text follows the ClearType and text size settings of Windows.
- Starting the app again brings the open window to the front.

#### Fixed

- Key combinations that aren't shortcuts of the app reach the program in the terminal.
- A failed connection states the reason, such as an unknown name, a refused connection or a failed login.
- If a wrong passphrase is entered for a private key in the SSH configuration, the app asks for that passphrase again, not for the password of the server.
- System SSH configuration files that can't be read no longer hide your own entries.

#### Known issues

- The installer isn't signed. Windows may warn about an unknown publisher.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Hosts with tmux turned on can't open a terminal on servers that run Dropbear. Turn off tmux for these hosts.

### macOS

- First preview for Apple silicon, with local shells, SSH, mosh, Telnet and tmux remote sessions.
- Tailscale, proxies, port forwarding and pasting of pictures and files work as on Windows.

#### Known issues

- The app isn't notarized. The [macOS guide](https://github.com/briqt/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
- The app checks for updates but doesn't install them. Download new versions from GitHub.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Hosts with tmux turned on can't open a terminal on servers that run Dropbear. Turn off tmux for these hosts.

### Linux

- First preview for x64 and arm64, as deb and rpm packages, with local shells, SSH, mosh, Telnet and tmux remote sessions.
- Tailscale, proxies, port forwarding and pasting of pictures and files work as on Windows.

#### Known issues

- Saving hosts and keys requires a desktop keyring with Secret Service. Without one, they last until you quit.
- The app checks for updates but doesn't install them. Download new versions from GitHub.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Hosts with tmux turned on can't open a terminal on servers that run Dropbear. Turn off tmux for these hosts.

## [0.3.1-rc.4]

### Android

- Fixes other sessions being lost when you reconnect to a session that has ended, on servers with tmux 3.2 or 3.2a such as Ubuntu 22.04.
- Removes the delay after a tap in the terminal: the keyboard or the link menu appears immediately.

#### Changed

- "Alert notifications" under Settings → Terminal & input is now "Session alerts".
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
- Crash reports are stored only on the device and can be viewed in Settings → About.

#### Not supported yet

- Split panes, window restore, remote files, port forwarding, built-in Tailscale and proxies, mosh, Telnet, configuration backup and in-app updates.

#### Installing

- Windows may warn about an unknown publisher. Select "More info", then "Run anyway". Smart App Control blocks the installer when turned on.
- Installs for the current user and needs no administrator rights. Uninstalling keeps hosts and settings in the .moke folder of the user directory.

[0.3.1-rc.5]: https://github.com/briqt/moke-terminal/releases/tag/v0.3.1-rc.5
