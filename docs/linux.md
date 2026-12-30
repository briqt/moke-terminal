# Linux guide

**English** · [简体中文](linux.zh-CN.md)

Moke Terminal for Linux is a preview for x64 and arm64 desktops. It opens a local shell and connects to remote hosts over SSH, mosh or Telnet.

## Installation

You need GTK 4.14 or later and libadwaita 1.5 or later. The package manager checks the remaining dependencies.

| System | Package | Architectures |
|---|---|---|
| Ubuntu 24.04 or Debian 13 | `.deb` | x64, arm64 |
| Fedora 44 | `.rpm` | x64, arm64 |

Run `uname -m`. For `x86_64`, choose `x64`. For `aarch64`, choose `arm64`. Download `moke-terminal-<tag>-linux-<arch>.deb` or `moke-terminal-<tag>-linux-<arch>.rpm` from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue) and [verify it](../SECURITY.md#verifying-a-download).

Run the command for your system from the download folder. Replace the example file name with the name of the package you downloaded.

| Package | Install |
|---|---|
| deb | `sudo apt install ./moke-terminal.deb` |
| rpm | `sudo dnf install ./moke-terminal.rpm` |

## First launch

Open **Moke Terminal** from the desktop application menu or run `moke-terminal` as your regular user.

To save hosts, fingerprints and keys, you need a desktop keyring that provides Secret Service. If the service is unavailable and you have no saved data, **Hosts** shows a temporary storage notice. Choose **Connect** for a temporary connection. Hosts and fingerprints last only until you quit. If your existing keyring is locked, unlock it and try again to access saved data.

## Local sessions

Click **+** to open the default session. The adjacent menu lists local shells and recent hosts. Choose **Settings → Sessions → Open by default** to change the default.

Double-click a session to edit its title. Right-click a local session to duplicate it. When another session remains open, the close notification offers **Undo** for five seconds.

**Restore last window** is on by default. Reopening the app restores the list, titles and selection. Local shells start new processes in their previous folders when available. Only the selected remote connection starts immediately. Select another to connect. Restoring skips startup and post-login commands.

## Connecting to a host

In **Hosts → Add host**, choose a connection method, enter the address and check the port. For SSH or mosh, enter the username and choose a password, a private key or the local SSH agent. Choose **Save and connect**, or **Connect** in temporary mode.

- **SSH** uses port 22 by default. To use a private key, choose **Add key** to import or generate one. Add the public key to the server.
- **mosh** starts over SSH, then uses UDP. The server needs `mosh-server`. If it’s missing or the server doesn’t respond at first, **Use SSH this time** keeps the saved connection method unchanged.
- **Telnet** uses port 23 by default and sends everything in plain text, including passwords. Set the encoding and Backspace key to match the device.

You can select one saved SSH host as a jump host. Verify each hop’s address, port, network and fingerprint before trusting it. A changed host key blocks the connection. Verify the change with the administrator before clearing that hop’s saved fingerprint and reconnecting.

For saved SSH and mosh hosts, **Forward ports** accepts comma-separated port numbers. Forwarded ports listen only on the local loopback interface.

If the saved host changes during an edit, review the differences. Choose **Use saved details** to reload it or **Keep current changes** to continue editing.

### SSH configuration

**SSH configuration** lists read-only entries from the user and system files. Select an unavailable entry to see why. Use **Import** beside the list to create editable hosts, or choose **Import SSH configuration from a file** beside **Add host** to read another file.

Review the list before importing. Where available, choose **Update** or **Save as new host**. Select **Also import private keys** if you want to store them locally. The original files stay unchanged.

### Cryptographic policy

The built-in SSH client uses its own algorithm list. System-wide cryptographic policies and the SSH settings `Ciphers`, `KexAlgorithms`, `MACs` and `HostKeyAlgorithms` do not restrict it. If a connection must enforce the system policy, use a client configured for that policy in a local shell.

| SSH negotiation | Algorithms offered |
|---|---|
| Key exchange | `mlkem768x25519-sha256` first, then Curve25519 with SHA-256, DH group exchange with SHA-256, groups 15–18 with SHA-512 and group 14 with SHA-256 |
| Host keys | Ed25519, ECDSA P-521/P-384/P-256, RSA with SHA-512, SHA-256 or SHA-1, ML-DSA-44 with Ed25519 and ML-DSA-87 with P-384 |
| Encryption | ChaCha20-Poly1305, AES-256-GCM, AES-256/192/128-CTR |
| Message authentication | HMAC-SHA-512 and HMAC-SHA-256, including encrypt-then-MAC variants |

For compatibility the client also offers DH groups 1 and 14 with SHA-1, AES-128/192/256-CBC, AES-128-GCM, 3DES-CBC and HMAC-SHA-1 with or without encrypt-then-MAC. The negotiated algorithms depend on the server. The mosh UDP connection uses AES-128-OCB.

## Remote sessions

On a saved SSH or mosh host with tmux installed, set **Terminal multiplexer** to **tmux**. After login, choose a remote session or create one. If the list is empty, enter a name and press Enter. Use **Other remote sessions** under the host in the sidebar to switch.

**Edit title** changes the label on this computer. **Rename remote session** changes the name on the server. **Disconnect** leaves programs in that remote session running. If the original session has ended, choose again even if another session has the same name.

## Network

In **Hosts → Network**, add a network for use by Moke Terminal. Other applications keep their own network settings.

- **Add Tailscale**. Choose the official or a self-hosted control server. Select **Save and log in** and authorize in a browser, or use an auth key. In the host editor, select the network and use **Choose device** to fill in the address.
- **Add proxy**. Select HTTP, HTTPS, SOCKS4 or SOCKS5, enter the address and port, and save. Select the proxy under **Network** in the host editor. A proxy for mosh must support SOCKS5 UDP forwarding.

With a jump host, the first hop uses the jump host’s network. Only the SSH connection that starts mosh goes through the jump host. UDP must reach the destination directly.

Logging out of Tailscale or deleting a network closes sessions using that network and interrupts their uploads. Deleting a network keeps the saved hosts. Choose another network before reconnecting.

## Pasting and uploading

| Content | Local shell | SSH or mosh |
|---|---|---|
| Files pasted or dragged into the terminal | Insert local paths | Review the destination, names and sizes, then confirm the upload |
| Pasted image | Save a temporary PNG and insert its path | Upload immediately and insert the remote path |

If the clipboard offers text and an image, text takes priority. At startup, the app removes temporary images older than seven days.

Uploads use SFTP over the current connection. The confirmation lists up to five names and the remaining count. The server stores the files in `/tmp/moke-terminal-<user>` with access limited to that user. Its temporary file policy controls retention. Uploads don’t support folders, Telnet sessions or Windows servers.

Inserting a path never submits the command. If you type or switch to another session, page or tmux pane during the upload, choose **Insert Path** when ready. The same applies if the window is in the background when the upload finishes. The app also waits for you to insert the path if it detects a full-screen program starting or exiting. It may miss these changes in mosh or tmux. If the connection drops, reconnect and choose **Retry** to send the files again.

Text containing a line break opens a preview unless the program requests bracketed paste. When the terminal prompts for a login response, pasting a line break submits the first line. The remaining lines are ignored. A program in the visible foreground terminal can write to the clipboard using OSC 52. Clipboard read requests receive no reply.

## Keyboard shortcuts

| Action | Shortcut |
|---|---|
| New session / Hosts | Ctrl+Shift+T / Ctrl+Shift+H |
| Open a shell in menu order | Ctrl+Shift+1 through 9 |
| Switch by session position | Ctrl+Alt+1 through 9 |
| Next / previous session | Ctrl+Tab / Ctrl+Shift+Tab |
| Next session needing attention | Ctrl+Shift+J |
| Toggle sidebar / Close session | Ctrl+Shift+B / Ctrl+Shift+W |
| Copy | Ctrl+Shift+C |
| Paste | Ctrl+Shift+V or Shift+Insert |
| Find in the terminal | Ctrl+Shift+F |
| Leave / return to the terminal | Ctrl+F6 / F6 |
| Scroll local history | Shift+Page Up / Shift+Page Down |
| Settings | Ctrl+, |

Ctrl-click an underlined link to open it. Right-click for **Copy link**. Some addresses can only be copied.

## Updates

Open **Settings → About** to check for updates and read release notes. Checks require `glib-networking`, a recommended dependency of both packages. If it’s missing, run `sudo apt install glib-networking` or `sudo dnf install glib-networking`.

Download the newer package for the same architecture and format. Quit Moke Terminal, then run the matching command with the new file name. Quitting ends programs in local shells.

| Package | Upgrade |
|---|---|
| deb | `sudo apt install ./moke-terminal.deb` |
| rpm | `sudo dnf upgrade ./moke-terminal.rpm` |

## Stored data

The master key for encrypted data is in the desktop keyring. Deleting it can make saved data unreadable.

| Contents | Default folder |
|---|---|
| Hosts, fingerprints, private keys and networks | `~/.local/share/com.mokelabs.terminal/` |
| Settings and window layout | `~/.config/com.mokelabs.terminal/` |
| Crash reports | `~/.local/state/com.mokelabs.terminal/` |

If set to absolute paths, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` and `XDG_STATE_HOME` replace the respective parent folders.

## Uninstalling

Quit Moke Terminal. Removing the package leaves your data and keyring entry in place.

| Package | Remove |
|---|---|
| deb | `sudo apt remove moke-terminal` |
| rpm | `sudo dnf remove moke-terminal` |
