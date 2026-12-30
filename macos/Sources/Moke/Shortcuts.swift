// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor final class SessionWindow: NSWindow {
    weak var owner: Workspace?

    override func sendEvent(_ event: NSEvent) {
        switch event.type {
        case .keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel:
            owner?.resumeSession()
        default: break
        }
        if event.type == .keyDown && owner?.routeShortcut(event) == true { return }
        super.sendEvent(event)
    }
}

/// Keep numbered shell shortcuts away from the system screen capture keys.
extension Workspace {
    @objc func previousSession() {
        guard let current, let index = rows.firstIndex(of: current), rows.count > 1 else { return }
        select(rows[(index + rows.count - 1) % rows.count])
    }

    @objc func focusSessions() {
        guard canOperate, hostsPage == nil, !asking else { return }
        if side.isCollapsed { toggleSidebar() }
        sidebar.focusSessions()
    }

    func routeShortcut(_ event: NSEvent) -> Bool {
        guard canOperate, event.windowNumber == window.windowNumber, window.attachedSheet == nil else { return false }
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
        if mods.isEmpty && event.keyCode == 97 && window.firstResponder !== terminal &&
            hostsPage == nil && !asking && findBar == nil {
            window.makeFirstResponder(terminal)
            return true
        }
        if mods.isEmpty && event.charactersIgnoringModifiers == "\u{f735}" &&
            window.firstResponder === terminal, let menu = terminal.menu(for:event) {
            menu.popUp(positioning:nil,at:NSPoint(x:terminal.bounds.midX,y:terminal.bounds.midY),in:terminal)
            return true
        }
        guard !asking, hostsPage == nil, mods == .command || mods == [.command,.option],
              let digit = event.charactersIgnoringModifiers?.first?.wholeNumberValue, (1...9).contains(digit) else {
            return false
        }
        guard !event.isARepeat else { return true }
        let index = digit-1
        if mods.contains(.option) {
            let shells = launcher.local
            if shells.indices.contains(index) { launcher.open(shells[index]) }
        } else if rows.indices.contains(index) { select(rows[index]) }
        return true
    }
}
