// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit

extension Check {
    // Deliver to the current responder without clicking or requesting focus.
    static func firstInput(_ workspace: Workspace, after transition: String) throws {
        let terminal = workspace.pane.terminal
        guard let responder = workspace.window.firstResponder as? TerminalView,
              responder === terminal, responder.acceptsInput else {
            throw Failure.failed("keyboard after " + transition)
        }
        let original = terminal.sendText
        defer { terminal.sendText = original }
        var sent = [String]()
        terminal.sendText = { text, _ in sent.append(text) }
        responder.insertText("x", replacementRange: NSRange(location: NSNotFound, length: 0))
        try require(sent == ["x"], "first input after " + transition)
    }

    static func checkPaneKeys(_ workspace: Workspace) throws {
        let terminal = workspace.pane.terminal
        try firstInput(workspace, after: "launch")
        try require(terminal.accessibilityLabel() == workspace.current?.sessionTitle, "terminal name")
        func key(_ code: UInt16, _ chars: String) throws -> NSEvent {
            guard let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                               windowNumber: workspace.window.windowNumber, context: nil,
                                               characters: chars, charactersIgnoringModifiers: chars,
                                               isARepeat: false, keyCode: code) else { throw Failure.failed("key event") }
            return event
        }
        let original = terminal.sendKey
        defer { terminal.sendKey = original }
        var sent = [UInt16]()
        terminal.sendKey = { code, _, _ in sent.append(code) }
        workspace.window.firstResponder?.keyDown(with: try key(48, "\t"))
        try require(sent == [48] && workspace.window.firstResponder === terminal, "Tab reaches the program")
        guard let menu = terminal.menu(for: try key(0, "m")) else { throw Failure.failed("terminal menu") }
        menu.perform(#selector(NSMenu.cancelTrackingWithoutAnimation), with: nil, afterDelay: 0, inModes: [.eventTracking])
        menu.popUp(positioning: nil, at: .zero, in: terminal)
        try firstInput(workspace, after: "menu cancellation")
    }

    static func checkFindFocus(_ bar: FindBar, _ window: NSWindow) throws {
        guard let editor = bar.field.currentEditor() else { throw Failure.failed("search editor") }
        try require(window.firstResponder === editor && bar.field.accessibilityLabel() == label("find"), "search focus and name")
        guard let strip = bar.field.superview as? NSStackView else { throw Failure.failed("search controls") }
        window.recalculateKeyViewLoop()
        let buttons = strip.arrangedSubviews.compactMap { $0 as? NSButton }
        let controls: [NSView] = [bar.field] + buttons
        let names = ["find","older","newer","close"].map(label)
        try require(controls.compactMap { $0.accessibilityLabel() } == names, "search actions in order")
        var seen = Set<ObjectIdentifier>()
        var next: NSView? = bar.field
        var order = [String]()
        while let view = next, seen.insert(ObjectIdentifier(view)).inserted {
            if controls.contains(view), let name = view.accessibilityLabel() { order.append(name) }
            next = view.nextKeyView
        }
        try require(order == names, "search key order: \(order)")
    }

    static func checkIndependentPanes(_ home: URL) throws {
        guard let host = Host(isolatedHome: home.path) else { throw Failure.failed("two panes") }
        var stopped = false
        host.stopped = { stopped = true }
        let frame = NSRect(x: 0, y: 0, width: 960, height: 480)
        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let left = PaneView(host: host), right = PaneView(host: host)
        defer {
            left.stop()
            right.stop()
            host.shutdown()
            try? wait("pane host stopped") { stopped }
            left.finish()
            right.finish()
            window.close()
        }
        let one = SessionRow(1, host: nil), two = SessionRow(2, host: nil)
        for (i, pair) in [(left,one),(right,two)].enumerated() {
            let (pane,row) = pair
            pane.frame = NSRect(x: 480 * i, y: 0, width: 480, height: 480)
            window.contentView?.addSubview(pane)
            row.stage = "ready"
            row.phase = "ready"
            row.attempt = row.id
            pane.bind(row)
            pane.openFind()
            pane.findBar?.field.stringValue = String(i)
        }
        try require(left.binding != right.binding && left.terminal !== right.terminal, "independent bindings")
        try require(left.findBar?.field.stringValue == "0" && right.findBar?.field.stringValue == "1", "independent search")
        left.closeFind()
        left.feedback.show("Left")
        let upload: Payload = ["state":"failed", "token":1, "title":"File", "dismiss":label("close")]
        one.upload = upload
        left.enableInput()
        try require(left.uploadPanel?.superview === left && right.uploadPanel == nil &&
                    left.feedback.superview === left && right.feedback.superview == nil, "independent overlays")
        let old = left.terminal
        let other = right.terminal
        left.openFind()
        var restoredFocus = false
        left.restorePageFocus = { restoredFocus = true }
        left.detach()
        try require(!restoredFocus && left.findBar == nil && left.feedback.superview == nil,
                    "withdrawal cannot take the keyboard")
        try require(old.retired && left.uploadPanel == nil && !other.retired && right.findBar != nil, "withdraw only one")
        right.closeFind()
        right.focusTerminal()
        left.bind(one)
        try require(left.terminal !== old && left.binding > right.binding, "fresh binding")
        right.focusTerminal()
        left.stop()
        try require(right.terminal === other && window.firstResponder === other && other.acceptsInput, "other input survives")
    }
}
#endif
