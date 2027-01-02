// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension Workspace {
    func editLayout(_ kind: String, _ row: SessionRow, _ fields: Payload = [:], revision: UInt64? = nil, dropped: String? = nil) {
        guard Self.splits, canOperate, hostsPage == nil, let number = tabs.revision,
              revision == nil || revision == number, rows.contains(row) else { return }
        let origin = navigation
        var args = fields
        args["op"] = "layout"
        args["kind"] = kind
        args["view"] = row.id
        args["revision"] = number
        let sent = host.send(args) { [weak self] result in
            guard let self, canOperate, navigation == origin, hostsPage == nil else { return }
            guard result.ok else {
                if pane.paused { restoreAfterRejectedSelection() }
                if !["unchanged", "stale"].contains(result.string("code")) { report("layout", result.string("code")) }
                return
            }
            let data = result.data
            guard data.number("revision") >= (tabs.revision ?? 0) else { return }
            tabs.receive(data)
            if let target = rows.first(where: { $0.id == data.number("current") }), target !== current {
                select(target)
            } else { reconcilePanes() }
            if let dropped, tabs.revision == data.number("revision") {
                pane.focusTerminal()
                sidebar.showMove(dropped, revision: data.number("revision")) { [weak self] in
                    guard let self, let selected = current else { return }
                    editLayout("undo", selected, revision:data.number("revision"))
                }
            }
        }
        if sent == nil {
            if pane.paused { restoreAfterRejectedSelection() }
            feedback.show(hostError("launch.busy"))
        }
    }

    private func restoreAfterRejectedSelection() {
        // Restore the view, but don't send the next key to a different session.
        reconcilePanes()
        window.makeFirstResponder(nil)
    }

    func zoom(_ row: SessionRow) {
        guard let tab = tabs.tab(row.id), tab.views.count > 1 else { return }
        editLayout("zoom", row, ["enabled":tab.zoom != row.id])
    }

    func paneShortcut(_ event: NSEvent) -> Bool {
        guard Self.splits, canOperate, !composing, hostsPage == nil, window.attachedSheet == nil,
              let row = current, let tab = tabs.tab(row.id), event.windowNumber == window.windowNumber else { return false }
        let mods = event.modifierFlags.intersection([.control,.command,.shift,.option])
        if event.charactersIgnoringModifiers?.lowercased() == "d" &&
            (mods == .command || mods == [.command,.shift]) {
            guard pane.terminal.keyboardFocus else { return false }
            if !event.isARepeat { splitPane(row, side:mods.contains(.shift) ? "bottom" : "right") }
            return true
        }
        guard tab.views.count > 1 else { return false }
        if mods == [.command,.shift], event.charactersIgnoringModifiers?.lowercased() == "z" {
            if !event.isARepeat { zoom(row) }
            return true
        }
        guard mods == [.command,.option] || mods == [.command,.option,.shift],
              let side = [123:"left",124:"right",125:"bottom",126:"top"][Int(event.keyCode)],
              let layout = layout(for: row) else { return false }
        if mods.contains(.shift) {
            var fields = layout.measurements
            fields["side"] = side
            editLayout("adjust", row, fields)
        } else {
            let answer = layout.ask(["ask":"neighbor","view":row.id,"side":side])
            if let other = rows.first(where: { $0.id == answer.number("view") }) { select(other) }
        }
        return true
    }

    func paneMenu() -> NSMenu {
        let menu = PaneActionsMenu { [weak self] menu in
            guard let self, canOperate, hostsPage == nil, let row = current, window.attachedSheet == nil,
                  !window.isVisible || window.isKeyWindow else { return }
            addPaneActions(to:menu, row:row)
            menu.addItem(SessionAction(label("closePane")) { [weak self, weak row] in
                guard let self, let row, current === row else { return }
                closeSession(row)
            })
        }
        menu.title = label("panes")
        return menu
    }

    func addPaneActions(to menu: NSMenu, row: SessionRow) {
        guard Self.splits, hostsPage == nil, let tab = tabs.tab(row.id) else { return }
        let rev = tabs.revision
        func add(_ key: String, enabled: Bool = true, _ action: @escaping (Workspace) -> Void) {
            let item = SessionAction(label(key)) { [weak self] in
                guard let self, canOperate, tabs.revision == rev, rows.contains(row) else { return }
                action(self)
            }
            item.identifier = .init(key)
            item.isEnabled = enabled
            menu.addItem(item)
        }
        menu.autoenablesItems = false
        for (key, side) in [("splitRight","right"), ("splitDown","bottom")] {
            add(key, enabled: splitRequest(row, side: side) != nil) { $0.splitPane(row, side: side) }
        }
        if tab.views.count > 1 {
            add(tab.zoom == row.id ? "restorePane" : "zoomPane") { $0.zoom(row) }
            let first = tabs.first(row.id)
            add(sidebar.isTabFolded(first) ? "expandTab" : "collapseTab") { $0.sidebar.toggleTab(first) }
            add("equalPanes") { $0.editLayout("equalize", row) }
            add("detachPane") { $0.editLayout("detach", row, ["at":tab.index + 1]) }
        }
        if rows.count > 1 {
            addDestinationMenu(to: menu, row: row, wholeTab: false)
            if tab.views.count > 1 && rows.count > tab.views.count {
                addDestinationMenu(to: menu, row: row, wholeTab: true)
            }
        }
        if tabs.undo != nil { add("undoLayout") { $0.editLayout("undo", row) } }
        if let closed = closed.last { add("undoClose") { $0.host.send(["op":"undo","view":closed]) } }
        menu.addItem(.separator())
    }

    /// Resolve placement when the submenu opens so large windows do not
    /// measure every possible destination on every context click.
    private func addDestinationMenu(to menu: NSMenu, row: SessionRow, wholeTab: Bool) {
        let list = NSMenu()
        let parent = NSMenuItem(title: label(wholeTab ? "joinTab" : "movePane"), action: nil, keyEquivalent: "")
        parent.submenu = list
        let rev = tabs.revision
        for other in rows where row !== other && (!wholeTab || tabs.first(row.id) != tabs.first(other.id)) {
            let item = NSMenuItem(title: other.paneCaption, action: nil, keyEquivalent: "")
            item.submenu = PaneActionsMenu { [weak self] menu in
                guard let self, rev == tabs.revision, let target = tabs.tab(other.id),
                      let from = tabs.tab(row.id) else { return }
                let layout = measured(target)
                for (key, side) in [("paneLeft","left"),("paneRight","right"),("paneAbove","top"),
                                    ("paneBelow","bottom"),("swapPane","center")] {
                    let swap = side == "center"
                    if swap && (wholeTab || from.views.count == 1) { continue }
                    var question: Payload = ["ask":"place","target":other.id,"view":row.id,
                                              "drag":wholeTab ? "tab" : "pane","zone":side]
                    if from.index != target.index { question["source"] = from.tree }
                    let placement = layout.placement(question)
                    let action = SessionAction(label(key)) { [weak self] in
                        guard var args = placement else { return }
                        args["target"] = other.id
                        args["side"] = side
                        self?.editLayout(swap ? "swap" : wholeTab ? "merge" : "move", row, args, revision: rev)
                    }
                    action.isEnabled = placement != nil
                    menu.addItem(action)
                }
            }
            list.addItem(item)
        }
        menu.addItem(parent)
    }
}

@MainActor private final class PaneActionsMenu: NSMenu, NSMenuDelegate {
    private let populate: (NSMenu) -> Void
    init(_ populate: @escaping (NSMenu) -> Void) {
        self.populate = populate
        super.init(title: "")
        autoenablesItems = false
        delegate = self
    }
    required init(coder: NSCoder) { fatalError() }
    // Advertise shortcuts during tracking only. The terminal window
    // dispatches them when the terminal itself owns the keyboard.
    func menuWillOpen(_ menu: NSMenu) {
        for item in items {
            let action = item.identifier?.rawValue
            if action == "splitRight" || action == "splitDown" {
                item.keyEquivalent = "d"
                item.keyEquivalentModifierMask = action == "splitRight" ? .command : [.command,.shift]
            } else if action == "zoomPane" || action == "restorePane" {
                item.keyEquivalent = "z"
                item.keyEquivalentModifierMask = [.command,.shift]
            }
        }
    }
    func menuDidClose(_ menu: NSMenu) {
        for item in items { item.keyEquivalent = "" }
    }
    func menuNeedsUpdate(_ menu: NSMenu) {
        removeAllItems()
        populate(self)
    }
}
