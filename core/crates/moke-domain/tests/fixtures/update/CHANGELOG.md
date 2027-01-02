# Changelog

`release-notes.json` is what `scripts/release-metadata.py` makes of this file and the Chinese one.

## [1.2.0-rc.2] - 2027-01-10

### Android

- Sessions are named after their title or directory.
- Adds more `**terminal color**` schemes.

#### Added

- A **Contrast** setting with "Standard" & "High".
- [Color schemes](https://example.org/schemes) in Settings → Appearance.

#### Changed

- Notifications use the session's title.

#### Deprecated

- The old backup format can still be restored, but is no longer written.

#### Removed

- The separate sync page. Sync is now in Settings.

#### Fixed

- Text being composed was lost when some input methods sent `Enter`.

#### Security

- Host keys are checked again after the network changes.

#### Known issues

- Images can't be previewed over Telnet.

### Windows

- Adds an arm64 version.

#### Added

- An arm64 installer.

### macOS

- First preview.

#### Added

- Local shells and SSH.

## [1.2.0-rc.1] - 2027-01-02

### Android

- An earlier version.

[1.2.0-rc.2]: https://github.com/mokelabs/moke-terminal/releases/tag/v1.2.0-rc.2
[1.2.0-rc.1]: https://github.com/mokelabs/moke-terminal/releases/tag/v1.2.0-rc.1
