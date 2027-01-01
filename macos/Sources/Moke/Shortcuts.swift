// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor final class SessionWindow: NSWindow {
    weak var owner: Workspace?

    // Menu equivalents can be dispatched before sendEvent.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.type == .keyDown { owner?.resumeSession() }
        if event.type == .keyDown, owner?.paneShortcut(event) == true { return true }
        if event.type == .keyDown, let owner, owner.composing {
            owner.pane.handleKey(event)
            return true
        }
        return super.performKeyEquivalent(with:event)
    }

    override func sendEvent(_ event: NSEvent) {
        switch event.type {
        case .keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel:
            owner?.resumeSession()
        default: break
        }
        if event.type == .keyDown, let owner {
            if event.keyCode == 53 && owner.dividers.dragging { owner.dividers.cancel(); return }
            if owner.paneShortcut(event) { return }
            if owner.composing { owner.pane.handleKey(event); return }
            if owner.routeShortcut(event) { return }
        }
        selectForClick(event)
        super.sendEvent(event)
    }

    func selectForClick(_ event: NSEvent) {
        if Workspace.splits, let owner, owner.canOperate, owner.hostsPage == nil,
           [.leftMouseDown,.rightMouseDown,.otherMouseDown].contains(event.type),
           let view = owner.panes.first(where: { $0.bounds.contains($0.convert(event.locationInWindow, from: nil)) }),
           view !== owner.pane, let row = view.session,
           let target = contentView?.hitTest(event.locationInWindow), target === view || target.isDescendant(of:view) {
            owner.select(row)
        }
    }
}

/// Keep numbered shell shortcuts away from the system screen capture keys.
extension Workspace {
    @objc func previousSession() {
        guard let current, let index = rows.firstIndex(of: current), rows.count > 1 else { return }
        select(rows[(index + rows.count - 1) % rows.count])
    }

    @objc func focusSessions() {
        guard canOperate, hostsPage == nil, card == nil else { return }
        if side.isCollapsed { toggleSidebar() }
        sidebar.focusSessions()
    }

    var composing: Bool { pane.composing }

    private func numberIndex(_ event: NSEvent) -> Int? {
        if let digit = event.charactersIgnoringModifiers?.first?.wholeNumberValue, (1...9).contains(digit) {
            return digit - 1
        }
        let row: [UInt16] = [18,19,20,21,23,22,26,28,25]
        return row.firstIndex(of:event.keyCode)
    }

    func routeShortcut(_ event: NSEvent) -> Bool {
        guard !composing, canOperate, event.windowNumber == window.windowNumber, window.attachedSheet == nil else { return false }
        let mods = event.modifierFlags.intersection([.control, .command, .shift, .option])
        if event.keyCode == 48 && (mods == .control || mods == [.control,.shift]) {
            if mods.contains(.shift) { previousSession() } else { nextSession() }
            return true
        }
        if mods == .command && event.charactersIgnoringModifiers == "=" {
            NSApp.sendAction(#selector(App.enlarge), to:NSApp.delegate, from:self)
            return true
        }
        if mods == .command && event.keyCode == 97 {
            focusSessions()
            return true
        }
        if mods.isEmpty && hostsPage == nil && card == nil {
            if event.keyCode == 97, window.firstResponder !== pane.terminal, pane.findBar == nil {
                pane.focusTerminal()
                return true
            }
            if event.charactersIgnoringModifiers == "\u{f735}" { return pane.showMenu(event) }
        }
        guard card == nil, hostsPage == nil, mods == .command || mods == [.command,.option],
              let index = numberIndex(event) else { return false }
        if mods.contains(.option) {
            let shells = launcher.local
            guard shells.indices.contains(index) else { return false }
            if !event.isARepeat { launcher.open(shells[index]) }
        } else if rows.indices.contains(index) && !event.isARepeat { select(rows[index]) }
        return true
    }
}

extension PaneView {
    var composing: Bool { window?.firstResponder === terminal && terminal.hasMarkedText() }

    func handleKey(_ event: NSEvent) { terminal.keyDown(with: event) }

    func showMenu(_ event: NSEvent) -> Bool {
        guard window?.firstResponder === terminal, let menu = terminal.menu(for: event) else { return false }
        menu.popUp(positioning: nil, at: NSPoint(x: terminal.bounds.midX, y: terminal.bounds.midY), in: terminal)
        return true
    }
}
