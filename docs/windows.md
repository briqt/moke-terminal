# Windows guide

**English** · [简体中文](windows.zh-CN.md)

The Windows app is a preview. See the [README](../README.md#features) and the [changelog](../CHANGELOG.md) for supported features.

## Install and update

Requires **Windows 10 version 2004 or newer** on **x64**. Download `moke-terminal-<tag>-windows-x64-setup.exe` from the newest [pre-release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).

The installer is not signed yet. Windows may warn about an unknown publisher: select **More info**, then **Run anyway**. PCs with Smart App Control turned on block the installer.

It installs the terminal and the Windows App Runtime for the current user, without administrator rights. Uninstalling leaves your settings and hosts in the `.moke` folder of your user directory.

Open **Settings → About** to check for updates and read release notes. Automatic checks run at most once every six hours. **Include pre-releases** is on by default when running a pre-release. A check only asks GitHub for version information and sends nothing about you. Downloads also send no personal information.

On an unmetered network the app downloads and verifies the installer in the background. Select **Restart and update** to install it. On a metered network or with **Check for updates automatically** off, select **Download** first. The app never restarts on its own. Restarting ends programs in local shells.

If in-app installation is unavailable, including when running as administrator, select **Download from GitHub**. Close the terminal before running the installer.

## Local sessions

Click + to open the default, or use its dropdown to choose a shell or one of
the last three hosts. The default can be a shell, a saved host or an entry of
the SSH configuration. Set it by right-clicking a choice or a host card, or with
**Settings → Terminal and input → Open by default**. If the default host
is deleted or leaves the SSH configuration, the automatic shell opens instead.
Double-click a session to edit its
title. The session context menu also offers duplication and closing.
Closing a session leaves five seconds to undo while another session is open.
Closing the last session closes the window. When a program is running or its
status is unknown, the last session always asks for confirmation. Enter
confirms and Escape cancels. The setting for close prompts applies to
individual sessions that still have an undo option.

## Restoring a window

While a window is open, starting the app again brings that window to the
front. An administrator window opens separately.

By default, reopening the app restores the window position, session order,
custom titles and selected session. Local shells start new processes in
their previous folders when available. Open custom command profiles manually.
Only the selected SSH session connects on launch. Select another session to
connect it. If the original remote session ended, select a session again,
even if a new one has the same name.

Restoring or retrying a restored connection skips startup commands.
The layout contains no passwords, terminal output or input history.
Administrator windows use a separate layout. Closing a session removes it
from the layout. Undo puts it back. Closing the whole window keeps the list.

To clear the saved list and start with the default each time, turn off
**Settings → Terminal and input → Restore previous window**. The app still
remembers the window position.

## Connecting to a host

In **Hosts → Add host**, choose SSH, mosh or Telnet. SSH and mosh use
port 22 by default. Telnet uses port 23. You can enter a different port.

**mosh** starts over SSH, then connects directly to the host over UDP,
even if you use a jump host. Keep the pane open during a network outage.
The session resumes automatically when the host is reachable again.
If mosh-server is missing or the first response never arrives, **Use SSH
this time** leaves the saved connection method unchanged.

**Telnet** sends everything, including passwords, in plain text. Choose
the character encoding and Backspace key for your device. The defaults
are UTF-8 and DEL. Right-click the terminal to change either for the current
connection. After a disconnect, **Reconnect** uses the saved settings.

## SSH and remote sessions

For SSH or mosh, choose a password, a private key or the local
SSH agent. **Private key → Add key** imports a file or pasted key, or
generates an Ed25519 or RSA 4096 key. Copy the public key to authorize it
on a server. Select the same saved key on other hosts. Encrypted keys
prompt for their passphrase at login unless you choose **Save passphrase**.

**Save password** in the login prompt keeps the password with the host once
the server has accepted it and the login succeeds. Replace or clear it when
editing the host. After a change of address, port, username, jump host or
network, the login asks for the password.

Choose another saved SSH host as a single jump host. **Save and connect**
checks each host key separately. Check the address, the port and any network
on each prompt. A key is trusted for one address in one network.
On a new connection, a startup command runs on the destination when multiplexing is off.
If a host key changes, the connection is rejected. **Compare fingerprints** shows
the saved and the new one. After verifying the server, you can clear the
saved fingerprint for that hop and reconnect manually.
**Delete key** lists affected hosts, including those that use the key through
a jump host. Deleting the key keeps the hosts. Before reconnecting, select
another key for the host or its jump host.

**SSH configuration** lists read-only entries from your user and system SSH
files. A connection uses the configured keys and can go over one jump host,
which uses the keys configured for it. For entries marked **Local ssh
required**, such as those with more than one jump host, run `ssh` in a local
shell. Select an entry marked **Local ssh required** or **Can't connect** to
see why.

To edit an entry, back it up or sync it, choose **Import** beside **SSH
configuration**, or right-click one entry. **Add host → Import SSH
configuration from a file** reads other files. The list shows which hosts are
new, already imported or changed since the last import, and why some can't be
imported. An update changes only the address, port, username and jump host.
A changed host asks for its password again. Private keys are imported only
when you choose to. The configuration files are never modified.

On a saved SSH or mosh host, set **Terminal multiplexer** to **tmux**.
After login, select a remote session or **Use a plain shell** when offered. Open
**Other remote sessions** under the host in the sidebar to switch sessions.

When available, choose **New remote session** in either list. An empty list
opens the name field with a suggested name. Press Enter or choose **Create**
to confirm. Creation and terminal login can each ask for a password. If you
cancel the second login, use **Reconnect** in the same pane.

Choose **Rename remote session** from the session menu when available.
**Edit title** changes only the title shown in the app. If a change has an
uncertain result, refresh the list before trying again.

**Disconnect** closes this connection and leaves the remote session running.
**Reconnect** retries the original destination in the same pane. If the
remote session has been replaced by a new one with the same name, choose a
session again. If the SSH config entry now points to a different destination,
review it in **Hosts**.

## Navigation and input

In narrow windows, Ctrl+Shift+B opens the sidebar over the terminal.
Press Escape to dismiss it.

While the terminal has focus, every key outside this table goes to the running
program, including Tab and the function keys. Press Ctrl+F6 to leave the
terminal, then Tab through the window controls, including undo and retry
actions. Press F6 or Ctrl+F6 there to return. Escape cancels a title edit
before leaving Settings.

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

Find starts at the newest match. Press Enter to go to an earlier match,
Shift+Enter to go to a later one and Escape to return to the terminal.
Find includes local scrollback unless the bar says **Current screen only**.

In **Settings → Terminal and input**, **Open menu** is the default right-click
action with or without **Copy on selection**. **Copy or paste** copies selected
text or pastes if nothing is selected, and becomes **Paste** when selections
are copied automatically. Programs in mouse mode receive regular
right-clicks. Shift+right-click opens the terminal menu.

In remote sessions opened from the app, the wheel scrolls the tmux history and
dragging selects text on the visible screen. A click still reaches tmux. With
several tmux panes in a window, or a program that uses the mouse, hold Shift to
select. **tmux scrolling** enables mouse mode for the remote session and
adjusts the server's default tmux wheel bindings. These changes also affect
other connections. Turning it off leaves existing changes in place. In new
sessions, the wheel sends arrow keys instead.

Hold Ctrl to underline the link under the pointer. Ctrl+click opens it in
the default browser. Double-click a link or path to select it. The terminal
menu of a link starts with **Open link** and **Copy link**. An address that
the app can't open directly, such as `localhost` on a server, offers only
**Copy link**.

In a local shell, paste copied files or drag them into the terminal to
insert their paths. Pasting an image inserts the path of a private temporary
file. The app removes images older than seven days at startup. Text takes
priority when the clipboard offers both text and images.

In an SSH or mosh session, pasting an image uploads it to the server and
inserts its remote path. Pasting or dropping files first shows their names,
sizes and the destination, and uploads them after you confirm. Uploads use the
connection of the session, without another login. The files are stored in
`/tmp/moke-terminal-<user>` on the server, readable by that user only, until
the server cleans its temporary files. If you type, switch to another
session, page or tmux pane, or a full-screen program starts or exits during an
upload, or another window is in front when it finishes, the path isn't
inserted automatically. Choose **Insert path** instead. Full-screen programs
aren't recognized in a mosh session without tmux, or in tmux on a host that
isn't set to use it. On a host that is, the app checks every five seconds, so
a program that started just before the upload finishes can be missed. Folders
can't be uploaded, and neither can anything in a Telnet session or to a Windows
server.

Programs in the visible foreground terminal can write to the clipboard
using OSC 52. Clipboard queries receive no reply.

At a server login prompt, pasting supplies only the first line without a
preview. Programs that request bracketed paste receive text directly.
Otherwise, pasted text with any line break, even a final return, opens a
preview in the current pane. Press Enter to paste or Escape to cancel.
Ctrl+C stops the rest of a long paste.

Open Settings from the sidebar to change the theme, transparency, color scheme,
high contrast, font size, copy and paste behavior and close prompts. Under **Terminal and input**,
choose a shell with **Open by default**. Set its starting folder with
**Starting folder for new sessions**.
Changes apply immediately. These settings, the sidebar state and the window
position are saved in the `.moke` folder of your user directory.

A color scheme has a dark and a light side and follows the theme. Those under
**More** only change the dark one. With **High contrast** on, text
that is hard to tell from its background is made lighter or darker. While a
Windows contrast theme is on, terminals use its colors instead. Some programs
that are already running keep their earlier colors until they are restarted.
Mosh doesn't tell programs the colors of the terminal, so in a mosh session
they may choose ones that are meant for a dark background.

## About and crash reports

Open **Settings → About** for the app version, process architecture, project
links, updates, the **Changelog** and **Third-party licenses**.

The app keeps up to five local crash reports in `.moke/crashes`. After an
unexpected exit, open the notice or go to **Settings → About** to inspect
a report. You can copy its JSON, save a file or delete the record. The app
does not upload crash reports. A forced termination may leave no record.
