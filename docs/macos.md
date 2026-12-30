# macOS guide

**English** · [简体中文](macos.zh-CN.md)

Moke Terminal for macOS is a preview for Apple silicon Macs running macOS 15 or later. It opens a local shell and supports SSH, mosh and Telnet in the same window.

## Installation

1. Download `moke-terminal-<tag>-macos-arm64.dmg` from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).
2. [Verify the download](../SECURITY.md#verifying-a-download). Open the disk image, drag **Moke Terminal** to **Applications**, then eject the image.

## First launch

The preview hasn’t been notarized. If macOS can’t verify the app when you open it from **Applications**, first check that you downloaded the intended release and that its checksum matches. If you trust the app, open **System Settings → Privacy & Security** within an hour of the attempt. Scroll to **Security**, click **Open Anyway** for Moke Terminal and confirm the prompt. A managed Mac may restrict this option.

If macOS reports that the app is damaged or contains malware, discard it. See [Apple’s instructions for opening apps](https://support.apple.com/102445).

The first connection to a host or proxy on your local network may prompt you for permission. To change your choice, open **System Settings → Privacy & Security → Local Network**.

## Local sessions

Click **+** to open the default session. Use the menu beside it to choose a different shell or a recent host. Under **Settings → Terminal & Input → Open by Default**, choose a shell, a saved host or an SSH configuration entry.

Double-click a session to edit its title. Right-click a local session to duplicate it. If another session is open, use **Undo Close** within five seconds to bring the closed session back.

**Restore last window** is on by default. Reopening the app restores the session list, titles and selection. Local shells start new processes in their previous folders when available. Only the selected remote connection starts immediately. Select the others to connect. Restoring a connection skips its startup and post-login commands.

## Connecting to a host

Open **Hosts → Add Host**, choose a connection method, enter the host address and check the port. For SSH or mosh, enter the username and choose a password, a private key or the local SSH agent. Choose **Save and Connect**.

- **SSH** normally uses port 22. For key authentication, choose **Private Key → Add Key** to import or generate a key. Add the public key to the server.
- **mosh** starts over SSH, then uses UDP. The server needs `mosh-server`. If the server lacks `mosh-server` or doesn’t respond at first, **Use SSH This Time** keeps the saved method unchanged.
- **Telnet** normally uses port 23. It sends everything in plain text, including passwords. Set the character encoding and Backspace key to match the device.

Check the host fingerprint with the server administrator before trusting it. You can use one saved SSH host as a jump host. Check each hop separately, including its address, port and network. If the fingerprint changes, the connection stops. Clear the saved fingerprint for that hop only after verifying the change, then reconnect.

For a saved SSH or mosh host, enter comma-separated port numbers under **Forward Ports**. The listeners are available only on this Mac. A **Startup Command** runs on the destination when terminal multiplexing is off.

If someone edits the saved host at the same time, review the changes. Choose **Use Saved Details** to reload the host or **Keep Current Changes** to continue with your edits.

### SSH configuration

**SSH Configuration** lists read-only entries from your user and system SSH configuration files. Open an entry for details if it requires local `ssh`. To edit an entry independently, choose **Import** beside the list. To read a different file, open the menu beside **Add Host**.

Review the proposed changes. Choose **Update** or **Save as New Host** where offered. Select **Also import private keys** only for keys you want to save on this Mac. Importing leaves the original files unchanged.

## Remote sessions

Set **Terminal multiplexer** to **tmux** on a saved SSH or mosh host with tmux installed. After login, choose a remote session or create one. If the list is empty, enter a name and press Return. **Other Remote Sessions** under the host in the sidebar opens the list again.

**Edit Title** changes the label on this Mac. **Rename Remote Session** changes the name on the server. **Disconnect** leaves programs in the remote session running. If the original session has ended, choose again even if a new session has the same name.

## Network

Open **Hosts → Network**. These connections apply only to Moke Terminal.

- **Add Tailscale**. Choose the official or a self-hosted control server. Select **Save and Log In** and complete browser authorization, or use an auth key. In the host editor, choose the network and use **Choose Device** to fill in the address.
- **Add Proxy**. Choose HTTP, HTTPS, SOCKS4 or SOCKS5, enter the proxy address and port, then save. Select the proxy under **Network** in the host editor. A proxy for mosh must support SOCKS5 UDP forwarding.

When you use a jump host, the connection to it uses that host’s network. Only the SSH connection that starts mosh goes through the jump host. UDP must reach the destination directly.

Logging out of Tailscale or deleting a network closes sessions using that network and interrupts their uploads. Deleting a network keeps the saved hosts. Choose another network before reconnecting.

## Pasting and uploading

| Paste or drop | Local shell | SSH or mosh |
|---|---|---|
| Copied or dragged files | Insert their local paths | Check the destination, file names and sizes, then confirm the upload |
| Pasted image | Save a temporary PNG and insert its path | Upload immediately and insert the remote path |

If the clipboard offers text and an image, text takes priority. At startup, the app removes temporary images older than seven days.

Uploads use SFTP over the current connection. The confirmation lists up to five names and the remaining count. Files go to `/tmp/moke-terminal-<user>` on the server, accessible only to that user. The server’s temporary file policy determines how long they remain. Folders, Telnet sessions and Windows servers aren’t supported for uploads.

Paths are inserted without pressing Return. If you type or switch to another session, page or tmux pane during the upload, choose **Insert Path** when ready. The same applies if the window is in the background when the upload finishes. The app also waits for you to insert the path if it detects a full-screen program starting or exiting. It may miss these changes in mosh or tmux. After a disconnect, reconnect and choose **Retry** to send the files again.

If a program doesn’t request bracketed paste, text containing a line break opens a preview. When the terminal prompts for a login response, pasting a line break submits the first line. The remaining lines are ignored. A visible foreground terminal can write to the clipboard using OSC 52. Clipboard read requests receive no reply.

## Keyboard shortcuts

| Action | Shortcut |
|---|---|
| New session / Hosts | ⇧⌘T / ⇧⌘H |
| Open a shell in menu order | ⌥⌘1 through ⌥⌘9 |
| Switch by session position | ⌘1 through ⌘9 |
| Next / previous session | Control-Tab / Control-Shift-Tab |
| Next session needing attention | ⇧⌘J |
| Show or hide the sidebar | ⇧⌘B |
| Close session / Quit | ⌘W / ⌘Q |
| Copy / Paste | ⌘C / ⌘V |
| Find in the terminal | ⌘F |
| Increase / decrease / reset font size | ⌘+ / ⌘− / ⌘0 |
| Settings | ⌘, |

Command-click an underlined link to open it. Right-click for **Copy Link**. Some addresses can only be copied.

## Updates

Open **Settings → About** to check for updates and read release notes. To upgrade, download the new disk image, quit Moke Terminal and replace the app in **Applications**. Quitting ends programs running in local shells.

## Stored data

Moke Terminal stores settings, saved hosts, keys and crash reports in `~/Library/Application Support/com.mokelabs.terminal/`. The master key for encrypted data is in your login keychain. After an upgrade macOS may ask again for permission to access it. Deleting the key can make saved data unreadable.

## Uninstalling

Quit Moke Terminal and move it from **Applications** to the Trash. Removing the app leaves its data folder and login keychain item in place.
