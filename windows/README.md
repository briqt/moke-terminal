# Windows terminal

The unpackaged x64 release ships with Windows App Runtime 2.7.2. Keep the full
publish directory, including the language folders and XAML resources. It loads
the native host next to the executable. The host owns local console sessions,
composition surfaces and text services. Use a matching [ABI 3 host](native/INTERFACE.md).

## Local sessions

Click + for the default shell or use its dropdown to choose a shell.
Right-click a choice to set the default. Double-click a session to edit its
title. The session context menu also offers duplication and closing.
Closing a session leaves five seconds to undo while another session is open.
Closing the last session closes the window. When a program is running or its
status is unknown, the last session always asks for confirmation. Enter
confirms and Escape cancels. The setting for close prompts applies to
individual sessions that still have an undo option.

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
| Move focus between terminal and window controls | F6 |
| Settings | Ctrl+, if the keystroke reaches the window |
| Adjust or reset font size | Ctrl+Plus, Ctrl+Minus or Ctrl+0 |

Open Settings from the sidebar to change the theme, transparency, font size,
copy and paste behavior, default shell, starting folder and close prompts.
Changes apply immediately. Repeated font changes are saved together. The
host stores these settings, the sidebar state and window bounds in the
profile's `.moke` directory. Each launch starts a fresh session.
The appearance preview uses the terminal renderer without opening a shell.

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

Build the native debug library and run its tests with Cargo on Windows, or
cross-compile the tests with `cargo test --locked --no-run --lib` and run the
result on Windows. Build `app/tests/HostTests.csproj` and put the debug
moke_win.dll alongside the test executable before running it. The panic
test intentionally fails a worker and verifies that its request gets one
error result and the process stays alive.
