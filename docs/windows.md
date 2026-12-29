# Moke Terminal on Windows

**English** · [简体中文](windows.zh-CN.md)

The Windows app is a preview. The [feature table](../README.md#features) and the [changelog](../CHANGELOG.md) say what it has and what is still missing.

## Install and update

Requires **Windows 10 version 2004 or newer** on **x64**. Download `moke-terminal-<tag>-windows-x64-setup.exe` from the newest [pre-release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).

The installer is not signed yet. Windows may warn about an unknown publisher: select **More info**, then **Run anyway**. PCs with Smart App Control turned on block the installer.

It installs the terminal and the Windows App Runtime for the current user, without administrator rights. There are no in-app updates yet. To update, close the terminal and run the newer installer. Uninstalling leaves your settings and hosts in the `.moke` folder of your user directory.

## Local sessions

Click + for the default shell or use its dropdown to choose a shell.
Right-click a choice to set the default. Double-click a session to edit its
title. The session context menu also offers duplication and closing.
Closing a session leaves five seconds to undo while another session is open.
Closing the last session closes the window. When a program is running or its
status is unknown, the last session always asks for confirmation. Enter
confirms and Escape cancels. The setting for close prompts applies to
individual sessions that still have an undo option.

## SSH and remote sessions

In **Hosts → Add host**, choose a password, a private key or the local
SSH agent. **Private key → Add key** imports a file or pasted key, or
generates an Ed25519 or RSA 4096 key. Copy the public key to authorize it
on a server. Select the same saved key on other hosts. Encrypted keys
prompt for their passphrase at login unless you choose **Save passphrase**.

Choose another saved SSH host as a single jump host. **Save and connect**
checks each host key separately. Check the address and port on each prompt.
A startup command runs on the destination when multiplexing is off.
If a host key changes, the connection stops. After verifying the server,
you can clear the saved fingerprint for that hop and reconnect manually.
**Delete key** lists hosts that still need the selected key. Change their
authentication settings before removing it.

**SSH configuration** lists read-only entries from your user and system SSH
files. Supported direct connections can use configured keys. For entries
marked **Local ssh required**, such as those using a jump host, run `ssh`
in a local shell. Select an **Unavailable** entry to see why it cannot connect.

On a saved SSH host, set **Terminal multiplexer** to **tmux**.
After login, choose a remote session or **Use a regular shell** when offered. Open
**Other remote sessions** under the host in the sidebar to switch sessions.

When available, choose **New remote session** in either list. An empty list
opens the name field with a suggested name. Press Enter or choose **Create**
to confirm. Creation and terminal login can each ask for a password. If you
cancel the second login, use **Reconnect** in the same pane.

Choose **Rename remote session** from the session menu when available.
**Edit title** changes only the title shown in the app. If a change has an
uncertain result, refresh the list before trying again.

**Disconnect** closes this connection and leaves the remote session running.
**Reconnect** retries the original destination in the same pane. A different
session with the same name requires a new choice. If an SSH entry points
elsewhere, review it in **Hosts**.

## Navigation and input

In narrow windows, Ctrl+Shift+B opens the sidebar over the terminal.
Press Escape to dismiss it.

Press F6 to leave the terminal and Tab through the window controls, including
undo and retry actions. Once focus enters the terminal, Tab goes to the
running program. Escape cancels a title edit before leaving Settings.

| Action | Shortcut |
| --- | --- |
| New session | Ctrl+Shift+T |
| Open a shell in menu order | Ctrl+Shift+1 through 9 |
| Cycle forward or backward | Ctrl+Tab or Ctrl+Shift+Tab |
| Switch by position | Ctrl+Alt+1 through 9 |
| Next session needing attention | Ctrl+Shift+J |
| Close session | Ctrl+Shift+W |
| Toggle sidebar | Ctrl+Shift+B |
| Find in the terminal | Ctrl+Shift+F |
| Move focus between terminal and window controls | F6 |
| Settings | Ctrl+, if the keystroke reaches the window |
| Adjust or reset font size | Ctrl+Plus, Ctrl+Minus or Ctrl+0 |

Find starts at the newest match. Press Enter to go to an earlier match,
Shift+Enter to go to a later one and Escape to return to the terminal.
Find includes local scrollback unless the bar says **Current screen only**.

In **Settings → Terminal and input**, **Open menu** is the default right-click
action with or without **Copy on selection**. **Copy or paste** copies selected
text or pastes if nothing is selected, and becomes **Paste** when selections
are copied automatically. Programs that capture the mouse receive regular
right-clicks. Shift+right-click opens the terminal menu.

In remote sessions opened from the app, the wheel scrolls the tmux history and
dragging selects text on the visible screen. A click still reaches tmux. With
several tmux panes in a window, or a program that uses the mouse, hold Shift to
select. **tmux scrolling** turns on mouse mode for these sessions and adjusts
the wheel bindings that still have their defaults. Turn it off to leave
sessions opened later unchanged. The wheel then sends arrow keys there.

At a server login prompt, pasting supplies only the first line without a
preview. Programs that request bracketed paste receive text directly.
Otherwise, pasted text with any line break, even a final return, opens a
preview in the current pane. Press Enter to paste or Escape to cancel.
Ctrl+C stops the rest of a long paste.

Open Settings from the sidebar to change the theme, transparency, font size,
copy and paste behavior, default shell, starting folder and close prompts.
Changes apply immediately. Repeated font changes are saved together. The
host stores these settings, the sidebar state and window bounds in the
profile's `.moke` directory. Each launch starts a fresh session.
The appearance preview uses the terminal renderer without opening a shell.

## About and crash reports

Open **Settings → About** for the app version, process architecture, project
links and licenses.

The app keeps up to five local crash reports in `.moke/crashes`. After an
unexpected exit, open the notice or go to **Settings → About** to inspect
a report. You can copy its JSON, save a file or delete the record. The app
does not upload crash reports. A forced termination may leave no record.
