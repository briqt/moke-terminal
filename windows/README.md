# Windows terminal

The unpackaged x64 release ships with Windows App Runtime 2.7.2. Keep the full
publish directory, including the language folders and XAML resources. It loads
the native host next to the executable. The host owns local console sessions,
composition surfaces and text services. Use a matching [ABI 3 host](native/INTERFACE.md).
Extract each update into a new folder so the app and native host match.
Mixing versions can leave SSH unavailable.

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
links and licenses. Package the repository `LICENSE`, component notices in
`licenses/*.txt` (including `rust.txt` and `terminal.txt`) and the staged
`conpty/LICENSE.txt` beside the executable.

The app keeps up to five local crash reports in `.moke/crashes`. After an
unexpected exit, open the notice or go to **Settings → About** to inspect
a report. You can copy its JSON, save a file or delete the record. The app
does not upload crash reports. A forced termination may leave no record.

## Checks

Run `python3 scripts/windows/test-stage-conpty.py "$MOKE_CONPTY_PACKAGE"`
to exercise both console architectures with the pinned archive offline.

Build the native debug library and run its tests with Cargo on Windows, or
cross-compile the tests with `cargo test --locked --no-run --lib` and run the
result on Windows. Build `app/tests/HostTests.csproj` and put the debug
moke_win.dll alongside the test executable before running it. The panic
test intentionally fails a worker and verifies that its request gets one
error result and the process stays alive.

Run HostTests with `--protocol` to check the x64 interop layouts and
protocol without loading the host library. The Windows desktop tests
exercise file permissions and directory junctions. To include real file
and directory symlinks on a system that permits their creation, run this
from the repository root with the terminal engine inputs available.

```sh
cargo test --manifest-path core/Cargo.toml --locked -p moke-desktop --lib storage_rejects -- --include-ignored
```
