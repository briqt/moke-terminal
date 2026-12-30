// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor final class ProgramCopy {
    private var era: UInt64 = 0
    private var sequence: UInt64 = 0
    private var change = 0
    private var visible = false

    func visibility(_ window: NSWindow, _ host: Host, active: Bool) {
        visible = active && window.occlusionState.contains(.visible)
        era &+= 1
        changed(host)
    }

    func changed(_ host: Host) {
        sequence &+= 1
        change = NSPasteboard.general.changeCount
        host.activity(visible ? era : 0, sequence)
    }

    func received(_ data: Payload, host: Host, window: NSWindow, terminal: TerminalView) {
        let board = NSPasteboard.general
        guard visible, window.isKeyWindow, window.occlusionState.contains(.visible),
              terminal.acceptsInput, !terminal.hiddenInput, terminal.reading == nil,
              data.number("window") == era, data.number("sequence") == sequence,
              let frame = terminal.shown?.frame,
              frame.binding == data.number("binding"), frame.attempt == data.number("attempt"),
              let text = data["text"] as? String, !text.isEmpty else { return }
        defer { changed(host) }
        guard board.changeCount == change else { return }
        board.clearContents()
        board.setString(text, forType: .string)
    }
}
