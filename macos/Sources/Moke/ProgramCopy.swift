// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

nonisolated func pasteboardVersion() -> UInt64 {
    UInt64(bitPattern:Int64(NSPasteboard.general.changeCount))
}

@MainActor final class ProgramCopy {
    private var era: UInt64 = 0
    private var sequence: UInt64 = 0
    private var visible = false
    private var covered = false

    func visibility(_ window: NSWindow, _ host: Host, active: Bool, covered: Bool) {
        self.covered = covered
        visible = active && !covered && window.occlusionState.contains(.visible)
        era &+= 1
        changed(host)
    }

    func changed(_ host: Host) {
        sequence &+= 1
        host.activity(visible ? era : 0, sequence, covered: covered)
    }

    func received(_ data: Payload, host: Host, window: NSWindow, terminal: TerminalView) {
        let board = NSPasteboard.general
        guard visible, window.isKeyWindow, window.occlusionState.contains(.visible),
              terminal.acceptsInput, !terminal.hiddenInput,
              data.number("window") == era, data.number("sequence") == sequence,
              let frame = terminal.shown?.frame,
              frame.binding == data.number("binding"), frame.attempt == data.number("attempt"),
              let text = data["text"] as? String, !text.isEmpty else { return }
        defer { changed(host) }
        guard pasteboardVersion() == data.number("change") else { return }
        board.clearContents()
        board.setString(text, forType: .string)
    }
}
