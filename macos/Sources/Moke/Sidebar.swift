// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

func label(_ key: String) -> String { NSLocalizedString(key, comment: "") }

@MainActor final class SessionRow: NSObject {
    let id: UInt64
    let group: String
    var title: String
    var phase = "starting"
    var stage = "connecting"
    var question: UInt64 = 0
    var trustNotSaved = false
    var prompt: Payload?
    var openID: UInt64?
    var reason = ""
    init(_ id: UInt64, host: Payload?) {
        self.id = id
        self.group = host?.string("address") ?? label("local")
        self.title = host.map { $0.string("user") + "@" + $0.string("address") } ?? label("shell")
    }
    var detail: String {
        switch phase {
        case "ended": return label("ended")
        case "failed": return label(reason == "changed" ? "changed" : "failed")
        case "ready": return group == label("local") ? "~" : "SSH"
        default: return label(prompt == nil ? "connecting" : "login")
        }
    }
}

@MainActor final class Sidebar: NSViewController, NSOutlineViewDelegate, NSOutlineViewDataSource {
    private final class Group: NSObject {
        let name: String
        var rows = [SessionRow]()
        init(_ name: String) { self.name = name }
    }
    private let outline = NSOutlineView()
    private var groups = [Group]()
    private var updating = false
    var choose: ((SessionRow) -> Void)?

    override func loadView() {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        let column = NSTableColumn(identifier: .init("session"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.headerView = nil
        outline.style = .sourceList
        outline.backgroundColor = .clear
        outline.indentationPerLevel = 12
        outline.delegate = self
        outline.dataSource = self
        outline.allowsEmptySelection = true
        outline.setAccessibilityLabel(label("sessions"))
        scroll.documentView = outline
        view = scroll
    }

    func update(_ rows: [SessionRow], current: SessionRow?) {
        updating = true
        defer { updating = false }
        let previous = groups
        groups = []
        for row in rows {
            if let group = groups.first(where: { $0.name == row.group }) { group.rows.append(row) }
            else {
                let group = previous.first { $0.name == row.group } ?? Group(row.group)
                group.rows = [row]
                groups.append(group)
            }
        }
        outline.reloadData()
        for group in groups where !previous.contains(group) || group.rows.contains(where: { $0 === current }) {
            outline.expandItem(group)
        }
        if let current {
            let index = outline.row(forItem: current)
            if index >= 0 {
                outline.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
                outline.scrollRowToVisible(index)
            }
        }
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        (item as? Group)?.rows.count ?? groups.count
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        if let group = item as? Group { return group.rows[index] }
        return groups[index]
    }
    func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool { item is SessionRow }
    func outlineView(_ outlineView: NSOutlineView, heightOfRowByItem item: Any) -> CGFloat { item is Group ? 28 : 44 }
    func outlineView(_ outlineView: NSOutlineView, viewFor column: NSTableColumn?, item: Any) -> NSView? {
        if let group = item as? Group {
            let header = NSTextField(labelWithString: group.name)
            header.font = .systemFont(ofSize: 12, weight: .semibold)
            header.textColor = .secondaryLabelColor
            header.lineBreakMode = .byTruncatingTail
            return header
        }
        guard let row = item as? SessionRow else { return nil }
        let title = NSTextField(labelWithString: row.title)
        let detail = NSTextField(labelWithString: row.detail)
        title.lineBreakMode = .byTruncatingTail
        detail.lineBreakMode = .byTruncatingTail
        detail.font = .systemFont(ofSize: 11)
        detail.textColor = .secondaryLabelColor
        let stack = NSStackView(views: [title, detail])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 2
        stack.edgeInsets = NSEdgeInsets(top: 4, left: 6, bottom: 4, right: 4)
        return stack
    }
    func outlineViewSelectionDidChange(_ note: Notification) {
        if !updating, let row = outline.item(atRow: outline.selectedRow) as? SessionRow { choose?(row) }
    }
}
