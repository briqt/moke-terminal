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

extension Workspace {
    /// The session to show when this one goes. Every desktop app chooses alike.
    func neighbor(of row: SessionRow) -> SessionRow? {
        let list = rows.map { ["view":$0.id, "host":$0.hostID ?? "", "folded":sidebar.folds($0)] as Payload }
        guard let data = try? JSONSerialization.data(withJSONObject: list) else { return nil }
        let view = data.withUnsafeBytes { moke_neighbor($0.bindMemory(to: UInt8.self).baseAddress, data.count, row.id) }
        return rows.first { $0.id == view }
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
