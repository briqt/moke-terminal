# Windows guide

**English** · [简体中文](windows.zh-CN.md)

The Windows app is a preview. See the [README](../README.md#features) and the [changelog](../CHANGELOG.md) for supported features.

## Install and update

Requires **Windows 10 version 2004 or later**. Download the installer for your system from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).

| System | Installer |
|---|---|
| Windows x64 | `moke-terminal-<tag>-windows-x64-setup.exe` |
| Windows on Arm | `moke-terminal-<tag>-windows-arm64-setup.exe` |

The installer is unsigned. If Windows warns about an unknown publisher, select **More info**, then **Run anyway**. PCs with Smart App Control turned on block the installer.

It installs the terminal and the Windows App Runtime for the current user, without administrator rights. Uninstalling leaves your settings and hosts in the `.moke` folder of your user directory.

Open **Settings → About** to check for updates and read release notes. Automatic checks run at most once every six hours. **Include pre-releases** is on by default when running a pre-release. A check only asks GitHub for version information and sends nothing about you. Downloads also send no personal information.

On an unmetered network the app downloads and verifies the installer in the background. Select **Restart and update** to install it. On a metered network or with **Check for updates automatically** off, select **Download** first. The app never restarts on its own. Restarting ends programs in local shells.

If in-app installation is unavailable, including when running as administrator, select **Download from GitHub**. Close the terminal before running the installer.

## Local sessions

Click **+** to open the default session. The menu beside it lists shells and the last three hosts. Right-click a menu item or host card to set the default, or go to **Settings → Terminal and input → Open by default**. Choose a shell, a saved host or an SSH configuration entry. If the default host is missing, the app opens the automatically selected shell.

Double-click a session to edit its title. Right-click a session to close it or duplicate a local shell. With another session still open, you have five seconds to undo a close. **Ask before closing** applies to sessions you can bring back this way.

Closing the last session closes the window. The app asks for confirmation if a program is running or its status is unknown. Press Enter to confirm or Esc to cancel.

## Restoring a window

Starting the app again brings its window to the front. Running as administrator opens a separate window with its own saved layout.

By default, the app restores the window position, session order, custom titles and selection. Local shells start new processes in their previous folders, or in the home folder if unavailable. Open custom command profiles manually.

Only the selected remote session connects on launch. Select another to connect. Restoring a connection or retrying it skips startup and post-login commands. If the original remote session ended, choose again even if a new one has the same name.

Closing a session removes it from the layout. Undo restores it. Closing the whole window keeps the list. The layout contains no passwords, terminal output or input history.

Turn off **Settings → Terminal and input → Restore previous window** to clear the saved list and open the default each time. The app still remembers the window position.

## Connecting to a host

Open **Hosts → Add host**, choose the connection method and enter the address. Check the port and enter the username for SSH or mosh. Choose **Save** to keep the host or **Save and connect** to open a session immediately.

- **SSH** uses port 22 by default. To run a command on the destination when a new connection opens, turn off multiplexing and enter a **Startup command**.
- **mosh** starts over SSH, normally on port 22, then uses UDP. Keep the pane open during an outage. The session resumes when the host becomes reachable. If `mosh-server` is missing or the first response never arrives, **Use SSH this time** keeps your saved connection method.
- **Telnet** uses port 23 by default and sends everything in plain text, including passwords. The defaults are UTF-8 and DEL. Right-click the terminal to change the encoding or Backspace key for this connection. **Reconnect** uses the saved settings.

For saved SSH and mosh hosts, enter comma-separated port numbers in **Forward ports**. The app listens only on the local loopback interface.

If the saved host changes while you edit it, review the conflicting fields. Choose **Use saved details** to reload the host or **Keep current changes** to continue editing. Check the result before saving. When leaving an unsaved form, **Keep editing** returns to the form.

### Authentication and fingerprints

For SSH or mosh, choose a password, a private key or the local SSH agent. **Save password** keeps the password with the host after successful login. You can replace or clear it in the host editor. Changing the address, port, username, jump host or network requires you to enter the password again.

Choose **Private key → Add key** to import a file, paste a private key or generate an Ed25519 or RSA 4096 key. Copy the public key to authorize it on the server. You can reuse a saved key on other hosts. When adding an encrypted key, select **Save passphrase** to avoid entering it at each login.

**Delete key** lists affected hosts, including those using the key through a jump host. The hosts remain saved. Select another key for the host or jump host before reconnecting.

You can use one saved SSH host as a jump host. Verify each hop’s fingerprint, address, port and network separately. The same address on different networks requires separate approval. If a key changes, the app rejects the connection. Choose **Compare fingerprints**. Once you’ve verified the change with the server administrator, clear the saved fingerprint for that hop and reconnect.

### SSH configuration and import

**SSH configuration** lists read-only entries from your user and system files. The destination and its jump host each use their configured keys. Select an entry marked **Local ssh required** or **Can’t connect** to see why. For a chain of jump hosts, run `ssh` in a local shell.

1. Choose **Import** beside **SSH configuration** or right-click an entry. For other files, use **Add host → Import SSH configuration from a file**.
2. Review new and changed hosts, previous imports and entries that can’t be imported. Where offered, choose **Update** or **Save as new host**. Updating changes only the address, port, username and jump host. A changed connection asks for its password again.
3. To save private keys, select **Also import private keys**. Import the requested keys or choose saved keys for the listed hosts. If the configuration or host list changes, review the refreshed list before proceeding.

Imported hosts can be edited independently. Moke Terminal leaves the original files unchanged.

## SSH and remote sessions

For a saved SSH or mosh host with tmux installed, set **Terminal multiplexer** to **tmux**. After login, select a remote session or **Use a plain shell** when offered. To switch, open **Other remote sessions** under the host in the sidebar.

Choose **New remote session** in either list when available. An empty list suggests a name. Press Enter or select **Create** to confirm. Creation and terminal login may each prompt for a password. If you cancel the second login, choose **Reconnect** in the same pane.

**Edit title** changes the label in the app. **Rename remote session** changes its name on the server. If the outcome is uncertain, refresh the list before retrying.

**Disconnect** leaves the remote session running. **Reconnect** retries the original destination in the same pane. If the SSH configuration entry now points elsewhere, review it in **Hosts**.

## Network

Open **Hosts → Network**. The built-in network applies only to Moke Terminal.

- **Add Tailscale**. Choose the official or a self-hosted control server. Select **Save and log in** and authorize in a browser, or use an auth key. In the host editor, choose the network and use **Select device** to fill in the address.
- **Add proxy**. Select HTTP, HTTPS, SOCKS4 or SOCKS5, enter the address and port, and save. Choose the proxy under **Network** in the host editor. A proxy for mosh must support SOCKS5 UDP forwarding.

When using a jump host, the first hop uses its network. Only the SSH connection that starts mosh goes through the jump host. UDP must reach the destination directly.

Logging out of Tailscale or deleting a network closes sessions using that network and interrupts their uploads. Deleting a network keeps the saved hosts. Choose another network before reconnecting.

## Pasting and uploading

| Content | Local shell | SSH or mosh |
|---|---|---|
| Copied or dragged files | Insert local paths | Check the destination, names and sizes, then confirm the upload |
| Pasted image | Save a private temporary PNG and insert its path | Upload immediately and insert the remote path |

Text takes priority over images on the clipboard. At startup, the app removes temporary images older than seven days.

Uploads use SFTP over the current connection. The confirmation shows up to five names and the remaining count. Files go to `/tmp/moke-terminal-<user>` on the server, accessible only to that user, until the server cleans its temporary files. Uploads don’t support folders, Telnet sessions or Windows servers.

Inserting a path never submits the command. If you type or switch to another session, page or tmux pane during the upload, choose **Insert path** when ready. The same applies if the window is in the background when the upload finishes. If disconnected, reconnect and choose **Retry** to send the files again.

Starting or leaving a full-screen program during an upload also prevents automatic insertion when detected. Detection is unavailable in mosh without tmux or when you start tmux manually on a host with multiplexing off. In managed tmux sessions, a change can go undetected until the next check.

At a login prompt in the terminal, the first line break submits the response and the remaining lines are ignored. Programs requesting bracketed paste receive text directly. Otherwise any line break, including a final return, opens a preview. Press Enter to paste or Esc to cancel. Ctrl+C stops the rest of a long paste.

A visible foreground terminal can write to the clipboard using OSC 52. Clipboard read requests receive no reply.

## Navigation and input

In a narrow window, Ctrl+Shift+B opens the sidebar over the terminal. Press Esc to dismiss it.

With terminal focus, Tab and function keys go to the running program unless assigned below. Press Ctrl+F6 to leave the terminal, then Tab through controls such as Undo and Retry. Press F6 or Ctrl+F6 to return. In Settings, Esc cancels a title edit before leaving the page.

| Action | Shortcut |
| --- | --- |
| New session | Ctrl+Shift+T |
| Hosts | Ctrl+Shift+H |
| Open a shell in menu order | Ctrl+Shift+1 through 9 |
| Cycle forward or backward | Ctrl+Tab or Ctrl+Shift+Tab |
| Switch by position | Ctrl+Alt+1 through 9 |
| Next session needing attention | Ctrl+Shift+J |
| Close session | Ctrl+Shift+W |
| Toggle sidebar | Ctrl+Shift+B |
| Find in the terminal | Ctrl+Shift+F |
| Move focus between terminal and window controls | Ctrl+F6 |
| Copy the selection | Ctrl+Shift+C, or Ctrl+C with text selected |
| Paste | Ctrl+V, Ctrl+Shift+V or Shift+Insert |
| Open the terminal menu | Menu key |
| Scroll local scrollback | Shift+Page Up or Shift+Page Down |
| Settings | Ctrl+, |
| Adjust or reset font size | Ctrl+Plus, Ctrl+Minus or Ctrl+0 |

Find starts at the newest match. Press Enter for an earlier match, Shift+Enter for a later one and Esc to return to the terminal. Find includes scrollback unless the bar says **Current screen only**.

In **Settings → Terminal and input**, right-click defaults to **Open menu**. **Copy or paste** copies a selection or pastes when nothing is selected. With **Copy on selection** enabled, this option becomes **Paste**. In mouse mode the program receives right-clicks. Shift+right-click opens the terminal menu.

In a remote session opened through the app, the wheel scrolls tmux history. Drag to select visible text. Hold Shift to select across multiple panes or in a program using the mouse. Clicks still go to tmux. **tmux scrolling** enables mouse mode and changes the server’s default wheel bindings for other connections too. Turning it off leaves existing changes in place. Newly opened sessions then send arrow keys for wheel movement.

Ctrl-click an underlined link to open it. Double-click a link or path to select it. Right-click a link for **Open link** and **Copy link**. Addresses that can’t be opened directly, such as `localhost` on a server, offer only **Copy link**.

## Settings and stored data

Open **Settings** to change the theme, transparency, colors, contrast, font size, clipboard behavior and close prompts. Under **Terminal and input**, choose **Starting folder for new sessions**. Changes apply immediately. Settings, sidebar state, window position and saved hosts are in `%USERPROFILE%\.moke`.

Color schemes follow the theme. Schemes under **More** change only the dark colors. **High contrast** adjusts text brightness against the background. A Windows contrast theme overrides terminal colors. Some programs need a restart to pick up new colors. Programs in mosh sessions may assume a dark background because mosh doesn’t report terminal colors.

## About and crash reports

**Settings → About** shows the app version, architecture, project links, updates, **Changelog** and **Third-party licenses**.

The app keeps up to five reports in `.moke/crashes`. After an unexpected exit, open the notice or go to **Settings → About** to copy the JSON, save a file or delete the report. Reports stay on this computer. Forced termination may leave no record.
