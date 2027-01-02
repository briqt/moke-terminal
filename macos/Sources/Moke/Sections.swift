// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// The sessions of one host, or of this computer, as the list shows them.
struct Section {
    let host: String
    let name: String
    let views: [UInt64]
    /// The session that answers for the other remote sessions there, and what is known of them.
    let source: UInt64
    let state: String
    let count: Int?

    init(_ value: Payload) {
        host = value.string("host")
        name = host.isEmpty ? label("local") : value.string("name")
        views = (value["views"] as? [NSNumber] ?? []).map(\.uint64Value)
        let remote = value["remote"] as? Payload ?? [:]
        source = remote.number("view")
        state = remote.string("state")
        count = (remote["count"] as? NSNumber)?.intValue
    }

    /// In a word or a number.
    var others: String {
        switch state {
        case "known": String(count ?? 0)
        case "idle": ""
        case "offline": label("remoteOffline")
        case "unsupported": label("remoteUnsupported")
        case "notInstalled": label("remoteMissing")
        case "connecting", "checking": label("remoteChecking")
        default: label("remoteUnread")
        }
    }
    var opensOthers: Bool { !["offline", "connecting", ""].contains(state) }
}

/// Presentation of the last complete snapshot. The host owns the trees.
struct TabList {
    struct Tab {
        let tree: Payload
        let views: [UInt64]
        let zoom: UInt64?
        let index: Int
    }
    private(set) var revision: UInt64?
    private(set) var undo: Payload?
    private var members = [UInt64: Tab]()

    @discardableResult
    mutating func receive(_ snapshot: Payload) -> Bool {
        guard let number = snapshot["revision"] as? NSNumber else { return false }
        if revision == number.uint64Value {
            if snapshot["undo"] != nil { undo = snapshot["undo"] as? Payload }
            return false
        }
        guard revision.map({ $0 < number.uint64Value }) ?? true,
              let trees = snapshot["tabs"] as? [Payload],
              let tabs = nativeAnswer(["ask":"members", "tabs":trees], moke_layout)["tabs"] as? [Payload],
              tabs.count == trees.count else { return false }
        var next = [UInt64: Tab]()
        for (index, tab) in tabs.enumerated() {
            guard let views = tab["views"] as? [NSNumber], !views.isEmpty else { return false }
            let entry = Tab(tree: trees[index], views: views.map(\.uint64Value),
                            zoom: (tab["zoom"] as? NSNumber)?.uint64Value, index: index)
            for view in entry.views { next[view] = entry }
        }
        members = next
        self.trees = trees
        revision = number.uint64Value
        undo = snapshot["undo"] as? Payload
        return true
    }

    private(set) var trees = [Payload]()
    func tab(_ id: UInt64) -> Tab? { members[id] }
    func first(_ id: UInt64) -> UInt64 { members[id]?.views.first ?? id }
    func visible(_ id: UInt64) -> UInt64 { members[id]?.zoom ?? id }
}

extension Workspace {
    /// A surviving sibling takes the space. Only a whole tab leaving the
    /// list needs a neighbor, chosen with the folds visible in this window.
    func neighbor(of row: SessionRow, change: Payload = [:]) -> SessionRow? {
        if change["tabClosed"] as? Bool == false,
           let sibling = (change["recipients"] as? [NSNumber])?.first,
           let next = rows.first(where: { $0.id == sibling.uint64Value }) { return next }
        let list = rows.filter { $0 === row || tabs.first($0.id) == $0.id }.map {
            ["view":$0.id, "host":$0.hostID ?? "", "folded":sidebar.folds($0)] as Payload
        }
        guard let data = try? JSONSerialization.data(withJSONObject: list) else { return nil }
        let view = data.withUnsafeBytes { moke_neighbor($0.bindMemory(to: UInt8.self).baseAddress, data.count, row.id) }
        let next = tabs.visible(view)
        return rows.first { $0.id == next } ?? rows.first { $0.id == change.number("current") && $0 !== row }
    }

    /// Where every session stands. One that the host has not placed yet stays behind the one it
    /// was opened from.
    func arrange(_ value: Any?) {
        sections = (value as? [Payload] ?? []).map(Section.init)
        for section in sections where !section.name.isEmpty {
            for row in rows where row.hostID ?? "" == section.host { row.group = section.name }
        }
        order(sections.flatMap(\.views))
        updateSidebar()
        (remotePopup?.contentViewController?.view as? RemotePicker)?.update()
    }
}

/// The name of a host above its sessions. Folded, it tells how many there are and whether one of
/// them needs the user.
@MainActor final class SectionHeader: NSTableCellView {
    private let name = NSTextField(labelWithString: "")
    private let count = NSTextField(labelWithString: "")
    private let mark = MarkView()
    init() {
        super.init(frame: .zero)
        name.lineBreakMode = .byTruncatingTail
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for text in [name, count] {
            text.font = .systemFont(ofSize: 12, weight: text === name ? .semibold : .regular)
            text.textColor = .secondaryLabelColor
        }
        for item in [name, count, mark] {
            item.translatesAutoresizingMaskIntoConstraints = false
            addSubview(item)
            item.centerYAnchor.constraint(equalTo: centerYAnchor).isActive = true
        }
        NSLayoutConstraint.activate([
            name.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 2),
            name.trailingAnchor.constraint(lessThanOrEqualTo: mark.leadingAnchor, constant: -4),
            mark.trailingAnchor.constraint(equalTo: count.leadingAnchor, constant: -2),
            count.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4)
        ])
    }
    required init?(coder: NSCoder) { fatalError() }
    func show(_ title: String, _ rows: [SessionRow], folded: Bool) {
        name.stringValue = title
        count.stringValue = folded ? String(rows.count) : ""
        mark.mark = folded && rows.contains(where: \.wantsUser) ? .attention : .none
    }
}
