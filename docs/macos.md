# macOS guide

**English** · [简体中文](macos.zh-CN.md)

See the [desktop guide](desktop.md) for connections, remote sessions, uploads and keyboard shortcuts.

## Installation

You need a Mac with Apple silicon running macOS 15 or later. Download `moke-terminal-<tag>-macos-arm64.dmg` from the latest [preview release](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue).

[Verify the download](../SECURITY.md#verifying-a-download), open the disk image and drag **Moke Terminal** to **Applications**.

## First launch

The preview hasn’t been notarized. If macOS can’t verify the app when you open it from **Applications**, proceed only if you trust the source. Within an hour of the attempt, open **System Settings → Privacy & Security** and click **Open Anyway** next to Moke Terminal. Click **Open Anyway** again in the dialog, then enter an administrator’s username and password.

If macOS reports damage or malware, discard the download. See [Apple’s instructions](https://support.apple.com/102445).

macOS may ask for permission the first time you connect to a host or proxy on your local network. Change access in **System Settings → Privacy & Security → Local Network**.

## Updates

Check for updates in **Settings → About**. Download the new disk image, quit Moke Terminal and replace the app in **Applications**. Quitting ends programs running in local shells.

When you open the new version, macOS again reports that it can’t verify the app. Repeat the steps under [First launch](#first-launch).

## Data and removal

Moke Terminal stores app data in `~/Library/Application Support/com.mokelabs.terminal/` and the master key in your login keychain. After an upgrade, macOS may ask for access again. If you delete the key, saved hosts and private keys can no longer be read.

Quit Moke Terminal and move it from **Applications** to the Trash. The data folder and keychain entry remain.
