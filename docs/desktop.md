# Desktop guide

**English** · [简体中文](desktop.zh-CN.md)

For installation, updates and data locations, see the [Windows](windows.md), [macOS](macos.md) or [Linux](linux.md) guide.

## Local sessions and window restoration

Click **+** to open the default session. The menu beside it lists local shells and recent hosts. On macOS and Linux, its only shells are your login shell and the default one. Open others from **Hosts**. To change the default, right-click a shell or host under **Hosts** and choose **Set as default**.

Right-click a session in the sidebar or the terminal itself to edit its title, duplicate a local session or close it. If a program in the terminal is using the mouse, hold Shift while you right-click. You have five seconds to undo closing a session, unless it was the last one.

**Restore last window** (**Restore previous window** on Windows) is on by default. The app restores the session list and titles. Local shells restart in their previous folders when available. Local programs and terminal contents aren’t restored.

Only the last selected remote session connects at startup. The others connect when selected. Restored connections skip startup and post-login commands.

### Opening a folder from the file manager

**Open in Moke Terminal** starts a local session in the selected folder. If the app is already open, it uses the existing window.

| Platform | Where to find it |
|---|---|
| Windows | Right-click a folder, or the empty space in one, in File Explorer. On Windows 11 it is under **Show more options** |
| macOS | Select a folder in Finder and open **Services** in its context menu |
| Linux | In Dolphin, Nemo, Thunar or PCManFM, use the folder’s context menu or **Send To** |

On Windows, change **Show in the context menu** under **Settings → Terminal and input**. The GNOME file manager has no such option. Run `moke-terminal <folder>` in a terminal instead.

## Connecting to a host

Choose SSH, mosh or Telnet under **Hosts → Add host**.

- **SSH** and **mosh** support passwords, private keys and the local SSH agent. If you generate a key under **Private key → Add key**, add its public key to the server.
- **mosh** starts `mosh-server` over SSH, then uses UDP. If the server lacks the program or doesn’t respond at first, **Use SSH this time** leaves the saved method unchanged.
- **Telnet** sends everything in plain text, including passwords.

On your first SSH or mosh connection, check the fingerprint with the administrator. Verify the same address separately on different networks. If you use a jump host, check its fingerprint as well as the destination’s.

A changed host key blocks the connection. Verify the change with the administrator before clearing that host’s fingerprint and reconnecting.

Saved SSH and mosh hosts can forward ports automatically. Enter comma-separated port numbers under **Forward ports**. Only this computer can access the forwarded ports.

To use a **Startup command**, turn off **Terminal multiplexer**.

If the host was changed elsewhere while you were editing, the app lists the differences. **Use saved details** discards your changes. If you choose **Keep current changes**, you still need to save.

### SSH configuration and import

The **SSH configuration** list under **Hosts** is read-only. Choose **Import** to edit hosts without changing your user or system files. To import another file, open the menu beside **Add host**.

On the next import, **Update** changes only the address, port, username and jump host. To keep the original host, choose **Save as new host**. If connection details change, you’ll need to reenter any saved password.

To store private keys on this computer, choose **Also import private keys** (on Windows, **Also import the private key** or **keys**). You can also select a saved key when prompted.

## Remote sessions

If the server has tmux, set **Terminal multiplexer** to **tmux** on the SSH or mosh host. Choose or create a remote session after login. Its programs keep running when you disconnect.

To switch sessions, choose **Other remote sessions** under the host in the sidebar, or **Remote sessions on this host** in the terminal’s context menu.

**Edit title** changes the label on this computer. **Rename remote session** changes the name on the server.

**tmux scrolling** changes mouse mode and default wheel bindings on the server. This affects other connections to the same remote session. Turning it off leaves existing changes in place.

## Network

Add a network under **Hosts → Network**, then select it under **Network** when editing a host. Built-in networks apply only to Moke Terminal.

- **Tailscale** supports the official control server or a self-hosted one. Select **Save and log in** and authorize access in your browser, or use an auth key. In the host editor, **Choose device** (**Select device** on Windows) fills in the address.
- **Proxies** can use HTTP, HTTPS, SOCKS4 or SOCKS5. For mosh, use a SOCKS5 proxy with UDP forwarding.

You can use one saved SSH host as a jump host. The first hop uses its network. With mosh, only SSH goes through the jump host. UDP must reach the destination directly.

Logging out of Tailscale or deleting a network closes sessions using it and interrupts their uploads. Deleting a network keeps the saved hosts. Choose another network before reconnecting.

## Pasting and uploading

| Content | Local shell | SSH or mosh |
|---|---|---|
| Files pasted or dropped | Insert local paths | Confirm the destination and files, then upload and insert remote paths |
| Pasted image | Save a temporary PNG and insert its path | Upload immediately and insert the remote path |

If the clipboard contains both text and an image, text takes priority. At startup the app removes local temporary images older than seven days.

Uploads use SFTP and go to `/tmp/moke-terminal-<user>` on the server. The server’s cleanup policy determines how long they remain. Uploads don’t support folders, Telnet sessions or Windows servers.

Inserting a path doesn’t send Enter. If you type, switch sessions or change pages during an upload, choose **Insert path** when ready.

When you paste a response to an SSH login prompt in the terminal, the first line break submits the answer and discards the rest.

## Configuration backup (in development)

Under **Settings → Config backup**, export an encrypted `.mokesync` file or restore one saved on another device. File backups work offline. Keep the backup password safe. Without it you cannot restore the file.

For WebDAV, enter an HTTPS address and your account details. Set a separate backup password. Uploads are manual. The server can see the filename, including the device name, platform, version and time. Removing WebDAV settings also removes the saved backup password from this device. Files on the server remain.

Choose hosts, SSH keys, networks, host fingerprints or preferences and check the preview before restoring. **Merge** keeps entries found only on this device. **Replace** removes them in the selected categories. Both modes restore preferences from the backup. When restoring from a different platform, missing preferences stay unchanged. Sign in to Tailscale separately on each device.

## Keyboard shortcuts

| Action | Windows | macOS | Linux |
|---|---|---|---|
| New session | Ctrl+Shift+T | ⇧⌘T | Ctrl+Shift+T |
| Open Hosts | Ctrl+Shift+H | ⇧⌘H | Ctrl+Shift+H |
| Open shell 1–9 in the menu beside **+** | Ctrl+Shift+1–9 | ⌥⌘1–9 | Ctrl+Shift+1–9 |
| Switch by session position | Ctrl+Alt+1–9 | ⌘1–9 | Ctrl+Alt+1–9 |
| Next session | Ctrl+Tab | Control-Tab | Ctrl+Tab |
| Previous session | Ctrl+Shift+Tab | Control-Shift-Tab | Ctrl+Shift+Tab |
| Next session needing attention | Ctrl+Shift+J | ⇧⌘J | Ctrl+Shift+J |
| Close session | Ctrl+Shift+W | ⌘W | Ctrl+Shift+W |
| Toggle sidebar | Ctrl+Shift+B | ⇧⌘B | Ctrl+Shift+B |
| Copy selection | Ctrl+Shift+C or Ctrl+C | ⌘C | Ctrl+Shift+C |
| Paste | Ctrl+V, Ctrl+Shift+V or Shift+Insert | ⌘V | Ctrl+Shift+V or Shift+Insert |
| Open link | Ctrl+click | Command-click | Ctrl+click |
| Find in terminal | Ctrl+Shift+F | ⌘F | Ctrl+Shift+F |
| Move focus out of terminal | Ctrl+F6 | ⌘F6 | Ctrl+F6 |
| Return focus to terminal | F6 | F6 | F6 |
| Settings | Ctrl+, | ⌘, | Ctrl+, |
