# Windows app

How to use the app is in the [Windows guide](../docs/windows.md). This page is about building it.

`app/` is the C# and WinUI 3 interface. `native/` is the Rust host that draws the terminal and connects the interface to the shared core through the [C interface](native/INTERFACE.md). `installer/` holds the Inno Setup script.

## Build on Windows x64 or Arm64

Use a clean checkout with LF line endings. Install the C++ desktop workload
for Visual Studio, Windows SDK 26100, Git, Python 3.11 or newer, rustup,
and PowerShell 7.4 or newer. On Arm64, include the ARM64 C++ tools and
Clang for Windows. Use native PowerShell on a matching host. From the
repository root, run the command for that host.

```powershell
pwsh -NoProfile -File scripts/windows/build.ps1 -Arch x64 -Test
pwsh -NoProfile -File scripts/windows/build.ps1 -Arch arm64 -Test
```

The script checks the compiler and linker signatures and logs the toolset
version and file digests. It selects the Rust toolchain from `core/rust-toolchain.toml` and
downloads and verifies .NET SDK 10.0.405 and Inno Setup 6.7.4.
It builds the terminal engine, the native host and the Native AOT app, then
stages the pinned console binaries and licenses, including the repository `LICENSE`,
component notices in `licenses/*.txt` (including `rust.txt`,
`terminal.txt` and `fonts.txt`) and `conpty/LICENSE.txt`, all beside the executable.
The symbol fonts come from `app/src/main/res/font` and go to `fonts/`.
The installer compiler runs from a private build directory.

Add `-Tag $tag` with the full release tag to set the app and installer version. Without it, both use the development version.
The output is `build/windows/moke-terminal-v<version>-windows-<arch>-setup.exe`.
To run without installing, keep the entire `build/windows/app` directory
together and start `MokeTerminal.exe` there. Move or remove `build/windows`
before building again.

## Checks

`-Test` runs the Rust and C# tests on Windows. The native integration
tests use temporary profiles. The host tests check the saved SSH, mosh and
Telnet settings and port changes. They do not require a remote server. The C# tests use the debug host and include
an intentional worker panic to check error handling. Omit `-Test` to
build only. Both modes check the binary architecture and version.
Use `-TestOnly` to build and run just the tests. CI uses this mode in
parallel with the installer build on each architecture.

Pull requests can reuse the terminal engine archive, headers and notices
from a successful build on `main` for the same architecture and
`scripts/vt` tree. If no matching artifact is available, the job builds
the engine from source. Release builds always build it from source.

The application and console run natively. Only setup and uninstall use
x86 emulation on Arm64. The x64 installer directs Arm users to the Arm64 package.
Normal and delay-load imports are checked against the package and the
[Windows 10 2004 system libraries](../scripts/windows/windows-10-2004.txt).
One delay import in the pinned windowing library targets newer
systems and produces a warning.

On a disposable Windows runner, CI also runs
`pwsh -NoProfile -File scripts/windows/test-installer.ps1 -Arch <arch>`. It installs
the app, verifies the files, checks output from a local shell and closes
the window. It then reinstalls the same version, verifies the close prompt
with a foreground process running and uninstalls the app.

Run HostTests with `--protocol` to check the 64-bit interop layouts and
protocol without loading the host library. The Windows desktop tests
exercise file permissions and directory junctions. To include real file
and directory symlinks on a system that permits their creation, run this
from the repository root with the terminal engine inputs available.

```sh
cargo test --manifest-path core/Cargo.toml --locked -p moke-desktop --lib storage_rejects -- --include-ignored
```
