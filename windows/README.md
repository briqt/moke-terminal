# Windows terminal

The unsigned x64 installer installs the terminal and Windows App Runtime
2.7.2 for the current user. Close the terminal before installing an update.
Uninstalling leaves your settings and hosts in `.moke`.

## Local sessions

Click + for the default shell or use its dropdown to choose a shell.
Right-click a choice to set the default. Double-click a session to edit its
title. The session context menu also offers duplication and closing.
Closing a session leaves five seconds to undo while another session is open.
Closing the last session closes the window. When a program is running or its
status is unknown, the last session always asks for confirmation. Enter
confirms and Escape cancels. The setting for close prompts applies to
individual sessions that still have an undo option.

## Restoring a window

By default, reopening the app restores the window position, session order,
custom titles and selected session. A local shell starts a new process in its
previous folder when available. Open custom command profiles manually.
Only the selected SSH session connects on launch. Select another session to
connect it. If the original remote session ended, choose a session again,
even if a new one has the same name.

Restoring or retrying a restored connection skips startup commands.
The layout contains no passwords, terminal output or input history.
Administrator windows use a separate layout. Closing a session removes it
from the layout. Undo puts it back. Closing the whole window keeps the list.

To clear the saved list and start with the default shell each time, turn off
**Settings → Terminal and input → Restore previous window**. The app still
remembers the window position.

## SSH and remote sessions

In **Hosts → Add host**, choose a password, a private key or the local
SSH agent. **Private key → Add key** imports a file or pasted key, or
generates an Ed25519 or RSA 4096 key. Copy the public key to authorize it
on a server. Select the same saved key on other hosts. Encrypted keys
prompt for their passphrase at login unless you choose **Save passphrase**.

Choose another saved SSH host as a single jump host. **Save and connect**
checks each host key separately. Check the address and port on each prompt.
On a new connection, a startup command runs on the destination when multiplexing is off.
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
profile's `.moke` directory.
The appearance preview uses the terminal renderer without opening a shell.

## About and crash reports

Open **Settings → About** for the app version, process architecture, project
links and licenses. Package the repository `LICENSE`, component notices in
`licenses/*.txt` (including `rust.txt` and `terminal.txt`) and the staged
`conpty/LICENSE.txt` beside the executable.

The app keeps up to five local crash reports in `.moke/crashes`. After an
unexpected exit, open the notice or go to **Settings → About** to inspect
a report. You can copy its JSON, save a file or delete the record. The app
does not upload crash reports. A forced termination may leave no record.

## Build on Windows x64

Use a clean checkout with LF line endings. Install the C++ desktop workload
for Visual Studio 2026 (18.13.12503.80), Windows SDK 26100, Git, Python 3.11 or newer, rustup,
and PowerShell 7.4 or newer. From the repository root, run

```powershell
pwsh -NoProfile -File scripts/windows/build.ps1 -Test
```

The script selects the Rust toolchain from `core/rust-toolchain.toml` and
downloads and verifies .NET SDK 10.0.405 and Inno Setup 6.7.4.
It builds the terminal engine, the [native host](native/INTERFACE.md) and
the Native AOT app, then stages the pinned console binaries and licenses.
The installer compiler runs from a private build directory.

The output is `build/windows/moke-terminal-v<version>-windows-x64-setup.exe`.
To run without installing, keep the entire `build/windows/app` directory
together and start `MokeTerminal.exe` there. Move or remove `build/windows`
before building again.

## Checks

`-Test` runs the Rust and C# tests on Windows. The native integration
tests use temporary profiles. The C# tests use the debug host and include
an intentional worker panic to check error handling. Omit `-Test` to
build only. Both modes check the x64 binaries and versions. Normal and delay-load
imports are checked against the package and the
[Windows 10 2004 system libraries](../scripts/windows/windows-10-2004.txt).
One delay import in the pinned windowing library targets newer
systems and produces a warning.

On a disposable Windows runner, CI also runs
`pwsh -NoProfile -File scripts/windows/test-installer.ps1`. It installs
the app, verifies the files, opens and closes the window, repeats these
checks after installing over the same version, then uninstalls the app.

Run HostTests with `--protocol` to check the x64 interop layouts and
protocol without loading the host library. The Windows desktop tests
exercise file permissions and directory junctions. To include real file
and directory symlinks on a system that permits their creation, run this
from the repository root with the terminal engine inputs available.

```sh
cargo test --manifest-path core/Cargo.toml --locked -p moke-desktop --lib storage_rejects -- --include-ignored
```
