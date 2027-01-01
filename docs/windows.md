# Windows guide

**English** · [简体中文](windows.zh-CN.md)

See the [desktop guide](desktop.md) for connections, remote sessions, uploads and keyboard shortcuts.

## Install and update

Requires **Windows 10 version 2004 or later**. Download the installer for your system from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).

| System | Installer |
|---|---|
| Windows x64 | `moke-terminal-<tag>-windows-x64-setup.exe` |
| Windows on Arm | `moke-terminal-<tag>-windows-arm64-setup.exe` |

The installer is unsigned. If Windows warns about an unknown publisher, [verify the download](../SECURITY.md#verifying-a-download) before selecting **More info → Run anyway**. Smart App Control blocks the installer when enabled.

The installer sets up Moke Terminal and the Windows App Runtime for the current user without administrator rights.

Open **Settings → About** to check for updates and read release notes. Automatic checks run at most once every six hours. **Include pre-releases** is on by default when running a pre-release. Checks and downloads send nothing about you.

On an unmetered network the app downloads and verifies the installer in the background. Select **Restart and update** to install it. On a metered network or with **Check for updates automatically** off, select **Download** first. The app never restarts on its own. Restarting ends programs in local shells.

If in-app installation is unavailable, including when running as administrator, select **Download from GitHub**. Close the terminal before running the installer.

## Local sessions

After installing a shell or a WSL distribution, reopen the menu beside **+** to refresh the list. Under **Settings → Terminal and input → Open by default**, **Automatic** looks for a stable PowerShell 7 release, then Windows PowerShell, then Command Prompt.

Running as administrator opens a separate window with its own saved layout.

## Transparency and contrast

**Settings → Appearance → Transparency effects** changes the window background. For the effect to appear, Windows must support transparency and have it turned on. With it on, you can also turn on **Transparent terminal background**, which is off by default, and adjust its opacity.

If text blends into the background, turn on **High contrast**. A Windows contrast theme overrides terminal colors.

## Data and removal

Quit Moke Terminal and uninstall it under **Apps** in Windows Settings. Your data stays in `%USERPROFILE%\.moke`.

The `crashes` subfolder holds up to five crash reports. View or delete them in **Settings → About**.
