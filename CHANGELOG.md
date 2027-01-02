# Changelog

This project follows [Semantic Versioning](https://semver.org/). Versions up to 0.3.1-rc.3 are described in [Chinese](CHANGELOG.zh-CN.md) only.

## [0.3.1] - 2027-01-02

### All platforms

#### Added

- Remote sessions now work on Linux servers with tmux and only the BusyBox utilities.
- Remote sessions support SSH servers running Dropbear.
- On macOS servers, the app can find tmux and mosh installed with Homebrew or MacPorts.

#### Known issues

- Remote sessions require tools such as `stat` and `tty` on Linux servers. Remote sessions over Dropbear also require `base64`. Use a plain shell on a default OpenWrt installation.

### Desktop

- The first stable release for Windows, macOS and Linux supports local shells, SSH, mosh, Telnet and tmux remote sessions.
- Import hosts from your SSH configuration, connect through built-in Tailscale or a proxy, and switch remote sessions in the sidebar.

#### Added

- A local shell, a saved host or a host from your SSH configuration can be the default session. The menu beside **+** lists recent hosts.
- Open a local shell in a folder from the file manager or the command line. If the app is already open, the new session opens in the same window.
- The sidebar groups sessions by host and shows running programs, sessions that need attention and completed commands.
- Right-click the terminal to edit the title, duplicate a local session or close the session. You have five seconds to undo a close unless it was the last session.
- Window restoration is on by default. The app restores the session list and titles at startup and restarts local shells in their previous folders when available. Local programs and terminal contents aren't restored.
- Only the previously selected remote session reconnects automatically. Other remote sessions connect when selected. Restoring a connection skips startup and post-login commands.
- SSH supports passwords, private keys and SSH agent authentication, with one jump host.
- **Hosts** lists entries from your SSH configuration automatically. Connect directly or import hosts, a jump host and private keys. The original files stay unchanged.
- You can duplicate a saved host or copy its connection command. The command never includes a password or private key.
- **Hosts → Network** supports Tailscale and HTTP, HTTPS, SOCKS4 and SOCKS5 proxies. These settings apply only to Moke Terminal.
- Saved SSH and mosh hosts support port forwarding. Forwarded ports are accessible only from this computer.
- On an SSH or mosh host with tmux installed, set **Terminal multiplexer** to **tmux** to create, switch between and rename remote sessions. Programs in those sessions keep running after you disconnect.
- Paste pictures and files or drag files into the terminal. Local sessions insert local paths. SSH and mosh sessions upload files over SFTP and insert the remote paths. If you switch sessions or type during the upload, you can insert the paths manually.
- Press Ctrl+Shift+F to find text in the terminal and Ctrl+click to open a link. On macOS, use Command+F and Command+click.
- Choose from eight light and dark color scheme pairs and nine dark schemes. **High contrast** is available separately.
- **Settings → About** lets you check for updates and read the release notes.
- Crash reports stay on this computer. You can view them in **Settings → About**.

#### Known issues

- Split panes, browsing remote files and configuration backup aren't available yet.
- Uploads don't support folders, Telnet sessions or Windows servers.

### Android

- The app has a new package name and installs alongside the old app. Keep the old app installed. In the new app, tap **Start moving** or **Update old app and move**.
- View, open and create remote sessions from the session list. Selecting a remote session can reuse the current SSH connection.
- Save your configuration to an encrypted file. The terminal adds matching light and dark color schemes and a high contrast option.

#### Added

- Move hosts, keys, networks, host fingerprints, settings, fonts and built-in Tailscale sign-ins from the old app.
- For versions earlier than 0.3.0, tap **Update old app and move**. Updating the old app interrupts its sessions and transfers.
- If the new app can't reach the old one, tap **Open old app**. The new app retries once when you return.
- **Replace and move** overwrites the hosts, keys, networks and settings already in the new app. This can't be undone.
- **Settings → Config backup → Export to file** saves an encrypted backup you can share. It includes hosts, keys, networks, host fingerprints and preferences. Tailscale sign-ins and downloaded fonts are excluded.
- **Restore from file** lets you preview changes and choose what to restore without a WebDAV connection.
- Tap the terminal title to open a session under **Other remote sessions** on the current host or create a new one. The session sidebar on tablets offers the same actions.
- **High contrast** is available in **Settings → Appearance**. It also takes effect when high contrast is on in the system settings.
- HTML previews can display images in the same folder and its subfolders. A list shows which files couldn't be displayed and why.

#### Changed

- The old app will receive no further updates. Once the move is complete, the old app is disabled and its data stays in place. After checking your data, tap **Uninstall old app** in the new app.
- When sessions are grouped by **Host**, hosts with identical names have separate headings. Even a host with a single session gets a heading. Disconnecting, reconnecting or closing a session preserves the order of the other hosts.
- **Other remote sessions** expands in place in the session list and switcher. With **Project (current folder)** or no grouping, it appears at the end of the list.
- To rename or end a remote session, choose **Remote sessions on this host…** from the session menu.
- **Select remote session** moves from a bottom sheet to a full page. If you leave before choosing, tap the entry in the session list to resume.
- Remote sessions show their status beside the name, with activity and connection counts below. If a session fails to open, the error appears on its entry.
- **New remote session** and **Use a plain shell** appear at the bottom of the selection page, side by side when space permits. On short screens, they move above the list.
- Selecting a remote session over SSH reuses the current connection when possible, saving a second sign-in.
- The terminal stops polling for remote sessions while a plain shell is idle.
- Sessions have the same names in the list, switcher and notifications. Sessions with the same name are numbered in the order opened. For idle sessions, the second line shows the folder or the host and connection type.
- One list offers eight light and dark pairs and nine dark-only schemes. Selecting a pair makes it follow the theme. Existing choices are preserved.
- The default scheme is now called Moke and has a lighter background in light mode.
- **Alert notifications** in **Settings → Terminal & input** and the **Terminal alerts** notification category are now both called **Session alerts**.
- In host settings, **Run on login** is now **Post-login command**. The Simplified Chinese label for **None** under **Terminal multiplexer** has also changed.
- **Detach all clients** is now **Close all connections** in the remote session menu. The remote session keeps running.
- In **Config backup**, **Backups** is now **Backups on WebDAV**, and **Remove WebDAV setup** is now **Remove WebDAV settings**.
- The Simplified Chinese labels for **Send path to terminal**, **Find in file** and **Wrap lines** have changed.
- **Open source & licenses** is now **Open source licenses** in **Settings → About**.
- The update panel starts with a summary for Android. Expand **Changelog** for the full list. The notes appear in Chinese when the app language is Chinese and in English otherwise.
- The update panel offers **Download from GitHub** alongside **Download and install**.
- **Include pre-releases** defaults to on for preview builds. Your existing choice takes precedence.
- The host menu hides **Copy connect command** if the username or address needs escaping.
- Uploads and downloads use straight progress bars.
- The selection highlight moves smoothly between options and panel tabs. It switches immediately when system animations are off.
- The keyboard or link menu opens as soon as you lift your finger after a tap in the terminal.

#### Removed

- **Send crash report** has been removed. Crash reports stay on the device. You can copy them or attach them to a GitHub issue.

#### Fixed

- Reconnecting to a remote session that has ended no longer risks terminating other sessions on tmux 3.2 or 3.2a.
- Remote sessions are listed correctly when tmux 2.7 through 3.1c uses its default folder.
- **Use a plain shell** is available when the server doesn't have tmux installed.
- If the server disconnects during the remote session check, you can reconnect with **Use a plain shell**.
- Choosing **Use a plain shell** on the selection page runs the host's **Post-login command**.
- If a reconnect fails because host settings are temporarily unreadable, retrying targets the original remote session.
- Creating a remote session leaves the original session name intact.
- Tapping a session that has already ended displays **Remote session ended**.
- Renaming a remote session to a name already in use now reports the conflict.
- Over mosh, a **Startup command** containing several commands now runs in full on servers without tmux.
- Local echo over mosh is less likely to leave stray characters after a redraw.
- If a paste doesn't arrive in full, keystrokes already queued behind it are discarded to avoid running an incomplete command.
- Enter commits the word being composed by the input method before running the command.
- Input methods that couldn't delete text in the terminal can now do so.
- Fixed a case where a fast swipe scrolled one line too few in the running program.
- Programs that request color change notifications now receive them in every open session.
- A background color set by a program fills the terminal.
- Resetting the terminal restores the default text, background and cursor colors.
- Fixed a case where moving the app to the background could cause it to quit and interrupt sessions.
- Changing the app language on wide screens preserves unsaved form input.
- Changing the system font size or weight preserves unsaved form input.
- When the keyboard closes, menus no longer cover the top bar or cut off the last item.
- Titles and buttons on backup and editor pages fit at large font sizes.
- Fixed a crash when an accessibility service filled in the **Group** field for a host.
- If GitHub rate-limits API requests, the app checks the release page or feed for updates.

#### Security

- HTML previews restrict unencrypted WebSocket connections from scripts in the page.

### Windows

- Available for x64 and arm64 on Windows 10 version 2004 or later, with in-app updates.

#### Added

- The app installs for the current user only. Administrator rights aren't required.
- Local shells include PowerShell, Command Prompt, WSL and Git Bash.
- Right-click a folder or empty space inside it in File Explorer and choose **Open in Moke Terminal**. On Windows 11, look under **Show more options**.
- With **Transparency effects** enabled in **Settings → Appearance**, turn on **Transparent terminal background** to adjust its opacity. It is off by default.
- Choose **Restart and update** to install a downloaded update. Restarting ends programs running in local shells.

#### Known issues

- The installer isn't signed. Windows may warn about an unknown publisher. Smart App Control blocks the installer when enabled.

### macOS

- Available for Macs with Apple silicon running macOS 15 or later.

#### Added

- Select one or more folders in Finder and choose **Services → Open in Moke Terminal** to start a local session in each folder.

#### Known issues

- The app isn't notarized. The [macOS guide](https://github.com/mokelabs/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

### Linux

- Available as deb and rpm packages for x64 and arm64. Requires GTK 4.14 or later and libadwaita 1.5 or later.

#### Added

- In Dolphin, Nemo, Thunar and PCManFM, open a local terminal from a folder's context menu or **Send To**.
- Run `moke-terminal --version` to print the version.

#### Known issues

- Saving hosts, fingerprints and private keys requires a desktop keyring with Secret Service. Without it, new hosts last only until you quit.
- The GNOME file manager doesn't offer **Open in Moke Terminal**. Run `moke-terminal` followed by the folder path in a terminal.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

[0.3.1]: https://github.com/mokelabs/moke-terminal/releases/tag/v0.3.1

## [0.3.1-rc.8] - 2027-01-01

### Desktop

- Fixes for sessions missing from restored windows and for undoing a close, and fewer failed uploads when you paste files.

#### Fixed

- Restoring the previous window now includes sessions that were waiting for a password or host key confirmation.
- You can undo closing a session within five seconds even if the only other session is still connecting.
- When you paste or drop files into a remote terminal, the app retries if the server has temporarily reached its limit on SFTP channels.
- Cancelling the upload of pasted files no longer sends the data still in the queue.
- Local shells now report the app version in `TERM_PROGRAM_VERSION`.

#### Known issues

- Split panes, browsing remote files and configuration backup aren't available yet.
- Remote sessions aren't supported on Linux servers that lack tools such as `stat`, `tty` or `base64`, including a default OpenWrt installation. Use a plain shell on these servers.

### Windows

#### Known issues

- If you upgrade from a version that didn't offer **Open in Moke Terminal**, the command stays off in File Explorer. Turn on **Show in the context menu** in **Settings → Terminal and input**.
- The installer isn't signed. Windows may warn about an unknown publisher.

### macOS

- Fixes lost keystrokes when you start typing as soon as the paste prompt closes.

#### Changed

- Screen readers can identify the terminal by its session title and distinguish password fields from key passphrase fields.

#### Fixed

- Text typed in the terminal immediately after the paste prompt closes automatically is no longer lost.

#### Known issues

- The app isn't notarized. The [macOS guide](https://github.com/mokelabs/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

### Linux

- Paste confirmation moves into the terminal. In dark mode, terminal text no longer shows through the Find bar.

#### Changed

- The paste preview and confirmation buttons appear inside the current terminal.
- Screen readers can identify the terminal by its session title, the Find controls, and the password and key passphrase fields.

#### Fixed

- The Find bar and paste prompt have opaque backgrounds in dark mode.
- Arrow keys keep focus within the active panel when signing in, selecting a remote session or confirming a paste.
- Text typed in the terminal immediately after the paste prompt closes automatically is no longer lost.

#### Known issues

- The GNOME file manager doesn't offer **Open in Moke Terminal**. Run `moke-terminal` followed by the folder path in a terminal.
- Saving hosts and keys requires a desktop keyring with Secret Service. Without it, new hosts last only until you quit.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

[0.3.1-rc.8]: https://github.com/mokelabs/moke-terminal/releases/tag/v0.3.1-rc.8

## [0.3.1-rc.7] - 2027-01-01

### All platforms

- Remote sessions open faster. Fixes a case where an interrupted paste could run an incomplete command.

#### Added

- Remote sessions now work on servers with tmux and only the BusyBox tools, such as a default Alpine Linux.

#### Changed

- On hosts that use SSH, selecting a remote session reuses the connection that is already signed in, which saves one sign-in.
- While a plain shell is idle, the list of remote sessions is no longer read at intervals, which reduces traffic.
- Update checks keep working after the code repository is renamed or moved.

#### Fixed

- If a paste doesn't arrive in full, keys already typed after it are no longer sent, so an incomplete command isn't run.

#### Known issues

- Remote sessions aren't supported on servers that lack tools such as `stat`, `tty` or `base64`, for example a default OpenWrt. Use a plain shell there.

### Desktop

- Folders open from the file manager, and sessions can be managed from the context menu of the terminal.

#### Added

- A folder can be given when the app is started from the command line. If the app is already open, a new session opens in its window.
- Saved hosts have **Duplicate** and **Copy connection command**. The command never contains passwords or private keys. It isn't offered if the user name or address would need escaping.
- Right-click the terminal to edit its title, duplicate a local session or close the session.
- While a remote session is connected, the context menu of the terminal also lists the remote sessions on this host and can rename the current one.

#### Changed

- On hosts without a saved password, selecting a remote session asks for the password or code one time less.
- When a session ends or disconnects, the notice appears below the output and no longer covers the text above. It stays at the top if there isn't enough space.
- After a host is changed or removed, its open sessions show the address they are connected to.
- If a server doesn't support remote sessions, **Reconnect** is offered beside **Use a plain shell**.

#### Fixed

- After a host key is trusted again in one session, other sessions on that host no longer show an outdated notice about a changed key.
- Sessions with the same name are numbered when the window is restored. A session keeps its number when closing it is undone.

#### Known issues

- Split panes, browsing remote files and configuration backup aren't available yet.

### Android

- **Send crash report** has been removed. Crash reports stay on the device.

#### Changed

- **Copy connect command** is no longer shown if the user name or address would need escaping.

#### Removed

- **Send crash report**. Crash reports stay on the device. They can be copied or attached to a GitHub issue.

#### Fixed

- If a remote session can't be opened, the message is also shown when its host group is collapsed.
- Closing the original connection while a remote session opens no longer reports a failure.

### Windows

- The terminal background can be transparent.

#### Added

- Right-click a folder, or the empty space in one, in File Explorer and choose **Open in Moke Terminal**. On Windows 11 it is under **Show more options**.
- Turn on **Transparent terminal background** in **Settings → Appearance** to adjust its opacity. It is off by default.

#### Known issues

- After an update from an earlier version, **Open in Moke Terminal** isn't shown in File Explorer by default. Turn on **Show in the context menu** in **Settings → Terminal and input**.
- The installer isn't signed. Windows may warn about an unknown publisher.

### macOS

#### Added

- Folders selected in Finder open from **Services** → **Open in Moke Terminal**. Several can be opened at once.

#### Known issues

- The app isn't notarized. The [macOS guide](https://github.com/mokelabs/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

### Linux

- Fixes the width and line height of the terminal font in Chinese locales.

#### Added

- In Dolphin, Nemo, Thunar and PCManFM, folders open in a local terminal from their context menu or **Send To**.
- `moke-terminal --version` prints the version.

#### Removed

- **Copy address** in the host menu. **Copy connection command** includes the address.

#### Fixed

- In Chinese locales the terminal uses a monospace font, without extra space between characters and lines.
- Long paths in the session list show the name of the last folder.
- The host form starts at the top when it is opened again.
- The terminal follows changes to the display scale and the system monospace font.

#### Known issues

- The context menu of the GNOME file manager can't open folders in Moke Terminal. Run `moke-terminal` followed by the folder in a terminal.
- Saving hosts and keys requires a desktop keyring with Secret Service. Without one, they last until you quit.
- The app checks for updates but doesn't install them. Download new versions from GitHub.

[0.3.1-rc.7]: https://github.com/mokelabs/moke-terminal/releases/tag/v0.3.1-rc.7

## [0.3.1-rc.6] - 2026-12-31

### Android

- Remote sessions now work on servers that run Dropbear, and on macOS with tmux from Homebrew or MacPorts.
- Fixes for wrong names and cut-off titles of remote sessions. Tapping one that has ended now says so.

#### Changed

- **Other remote sessions** shows its host in a second line, and its title is no longer cut off.

#### Fixed

- Hosts with tmux turned on open a terminal on servers that run Dropbear.
- tmux and mosh installed by Homebrew or MacPorts on a macOS server are no longer reported as missing.
- If a server drops the connection while it is checked for remote sessions, **Use a plain shell** now opens a terminal.
- After a remote session is created, the session it was created from keeps its name instead of showing that of the host.
- Tapping a remote session that has already ended now says so.

#### Known issues

- Remote sessions aren't supported on servers with only the BusyBox tools, such as a default Alpine Linux. Use a plain shell there.

### Windows

- Remote sessions now work on servers that run Dropbear, and on macOS with tmux from Homebrew or MacPorts.
- The installer no longer asks for a language and can start the app when it is done.
- Improvements to the host form and the session list, and a fix for pastes that were sometimes lost.

#### Changed

- The installer uses the display language of Windows instead of asking for one, and can start the app when it is done.
- After a session is closed, another one on the same host comes first.
- Restored remote sessions show their name before they are connected again.
- A session whose host was removed leads to **Hosts** instead of offering a **Reconnect** that can't work.
- On the Hosts page, entries of an SSH configuration are listed under the path of its file.
- Errors in the host form are shown below the field they are about and go away once it is changed.

#### Fixed

- Hosts with tmux turned on open a terminal on servers that run Dropbear.
- tmux and mosh installed by Homebrew or MacPorts on a macOS server are no longer reported as missing.
- If a server drops the connection while it is checked for remote sessions, **Use a plain shell** now opens a terminal.
- A paste is no longer lost when the clipboard was empty or couldn't be read just before.
- Text in the session list stays readable after switching between light and dark.
- A new session is scrolled into view in the session list.
- Local sessions restored with the window are no longer marked as having new output.
- Open sessions keep their name and address after their host is changed or removed.
- The menu key opens the menu at the cursor.
- **Add host** stays visible after returning from the host form.

#### Known issues

- The installer isn't signed. Windows may warn about an unknown publisher.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Remote sessions aren't supported on servers with only the BusyBox tools, such as a default Alpine Linux. Use a plain shell there.

### macOS

- The terminal no longer stops for up to half a minute before it shows new output.
- Remote sessions now work on servers that run Dropbear, and on macOS with tmux from Homebrew or MacPorts.
- The question before closing names the programs and hosts affected. Fixes for the session list, the host form and pasting.

#### Changed

- Before a session or the window closes, the question names the programs that end and the hosts that disconnect. If nothing is lost, there is no question.
- Command-Q asks about quitting the app, not about closing the window.
- After a session is closed, another one on the same host comes first.
- Restored remote sessions show their name before they are connected again.
- A session whose host was removed leads to **Hosts** instead of offering a **Reconnect** that can't work.
- On the Hosts page, entries of an SSH configuration are listed under the path of its file.

#### Fixed

- New output appears in the terminal at once. It could stay hidden for up to half a minute.
- Hosts with tmux turned on open a terminal on servers that run Dropbear.
- tmux and mosh installed by Homebrew or MacPorts on a macOS server are no longer reported as missing.
- If a server drops the connection while it is checked for remote sessions, **Use a Plain Shell** now opens a terminal.
- A paste is no longer lost when the clipboard was empty or couldn't be read just before.
- The popover for **Other Remote Sessions** lists the sessions, and their status is shown in full in the sidebar.
- The session list stays where it was scrolled to while sessions update.
- Local sessions restored with the window are no longer marked as having new output.
- An error in the host form goes away once its field is changed.
- Buttons in the strip above the terminal are easier to read.
- With a light theme, a session that isn't connected no longer has a black background.

#### Known issues

- The app isn't notarized. The [macOS guide](https://github.com/mokelabs/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
- The app checks for updates but doesn't install them. Download new versions from GitHub.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Remote sessions aren't supported on servers with only the BusyBox tools, such as a default Alpine Linux. Use a plain shell there.

### Linux

- Remote sessions now work on servers that run Dropbear, and on macOS with tmux from Homebrew or MacPorts.
- The question before closing names the programs and hosts affected.
- Improvements to the host form and the session list, and fixes for menus, icons and pasting.

#### Changed

- Before a session or the window closes, the question names the programs that end and the hosts that disconnect. If nothing is lost, there is no question.
- After a session is closed, another one on the same host comes first.
- Restored remote sessions show their name before they are connected again.
- A session whose host was removed leads to **Hosts** instead of offering a **Reconnect** that can't work.
- On the Hosts page, entries of an SSH configuration are listed under the path of its file.
- Errors in the host form are shown below the field they are about and go away once it is changed.

#### Fixed

- Hosts with tmux turned on open a terminal on servers that run Dropbear.
- tmux and mosh installed by Homebrew or MacPorts on a macOS server are no longer reported as missing.
- If a server drops the connection while it is checked for remote sessions, **Use a plain shell** now opens a terminal.
- A paste is no longer lost when the clipboard was empty or couldn't be read just before.
- The session list keeps the current session in view and stays where it was scrolled to.
- Local sessions restored with the window are no longer marked as having new output.
- Context menus open where the button is released, also on the shells in the menu beside **+**.
- Icons are shown without the SVG loader installed.
- Long addresses, paths and fingerprints are no longer broken with a hyphen.
- The strips above the terminal have an opaque background.
- An invalid port is reported instead of being saved as another number.
- The first private key can be added while there is none yet.
- Removing the package on Fedora no longer leaves an empty license folder.

#### Known issues

- Saving hosts and keys requires a desktop keyring with Secret Service. Without one, they last until you quit.
- The app checks for updates but doesn't install them. Download new versions from GitHub.
- Split panes, browsing remote files and configuration backup aren't available yet.
- Remote sessions aren't supported on servers with only the BusyBox tools, such as a default Alpine Linux. Use a plain shell there.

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

- The app isn't notarized. The [macOS guide](https://github.com/mokelabs/moke-terminal/blob/main/docs/macos.md#first-launch) explains how to open it the first time.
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

[0.3.1-rc.6]: https://github.com/mokelabs/moke-terminal/releases/tag/v0.3.1-rc.6
[0.3.1-rc.5]: https://github.com/mokelabs/moke-terminal/releases/tag/v0.3.1-rc.5
