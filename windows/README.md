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

## Native build inputs

Set `MOKE_VT_NATIVE` to a directory containing `include/ghostty/vt.h` and the
static library for the Rust target. The build checks the COFF machine type
of each object before linking.

| Rust target | Library under `MOKE_VT_NATIVE` | Console architecture |
| --- | --- | --- |
| `x86_64-pc-windows-msvc` | `windows/ghostty-vt.lib` | `x64` (default) |
| `aarch64-pc-windows-msvc` | `windows-arm64/ghostty-vt.lib` | `arm64` |

Use a separate output directory for each architecture. The app project and
capture script currently target x64. The following commands stage the console
runtime from the pinned package and check the application directory offline.

```sh
python3 scripts/windows/stage-conpty.py "$APP_DIR" --arch x64 --package "$MOKE_CONPTY_PACKAGE"
python3 scripts/windows/stage-conpty.py "$APP_DIR" --arch x64 --check
```

Use `--arch arm64` for ARM64 inputs. Staging checks the package digest and
both console files before writing them. The read-only `--check` command
requires `MokeTerminal.exe`, `moke_win.dll`, `conpty/conpty.dll` and
`conpty/OpenConsole.exe` to match the requested architecture.

## Development capture

Run from the repository root on a cross-build machine with Bash, Python 3,
tar, SSH, the Rust toolchain pinned in core and its x86_64-pc-windows-msvc
target. Set MOKE_VT_NATIVE to a terminal engine build containing
`include/ghostty/vt.h` and `windows/ghostty-vt.lib`. Set MOKE_MSVC_ROOT to
the extracted x64 CRT and Windows SDK tree (crt/include, crt/lib/x86_64,
sdk/include and sdk/lib), with clang-cl, llvm-lib and lld-link on PATH.
Alternatively supply the target-specific compiler and linker environment
directly. MOKE_CONPTY_PACKAGE can point to an offline console runtime package.
The staging script checks its pinned digest.

On the Windows side use a dedicated build directory with no spaces. Extract
the x64 .NET SDK 10.0.405 into its dotnet directory. The expected SHA-512
from the [release metadata](https://dotnetcli.blob.core.windows.net/dotnet/release-metadata/10.0/releases.json)
is `0f6f74b00a3a610520f722ae54ef00fdd5039df797eae23f42ed705a0d7d156759ca4aedbf888f5039d60d75e9a547e330e03e3f73a567a06c519fb09237c282`.
Provide the x64 linker under linker/bin and libraries under linker/crt,
linker/um and linker/ucrt. The build checks the executable signatures and
uses the locked package graph. The Windows account must have an interactive
session and be able to create a limited scheduled task. Set TARGET to the
SSH destination and REMOTE to the build directory in drive-letter notation
with forward slashes. MOKE_SSH_CONTROL optionally selects a local SSH socket.

```sh
bash windows/run.sh "$TARGET" "$REMOTE" window.png
```

This command cross-compiles the native host with optimizations and debug
checks, stages it with the console runtime, publishes the UI with Native AOT,
launches the app in an isolated test home after ten idle minutes, captures
only its window and closes it. The capture exits immediately if the session
was recently used. Each run gets its own directory. The parent of the build
directory contains the temporary build.lock directory during compilation.
Use a normal release build without debug assertions for distribution.

## Checks

Run `python3 scripts/windows/test-stage-conpty.py "$MOKE_CONPTY_PACKAGE"`
to exercise both console architectures with the pinned archive offline.

Build the native debug library and run its tests with Cargo on Windows, or
cross-compile the tests with `cargo test --locked --no-run --lib` and run the
result on Windows. Build `app/tests/HostTests.csproj` and put the debug
moke_win.dll alongside the test executable before running it. The panic
test intentionally fails a worker and verifies that its request gets one
error result and the process stays alive.
