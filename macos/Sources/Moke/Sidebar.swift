// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

func label(_ key: String) -> String { NSLocalizedString(key, comment: "") }

@MainActor final class SessionRow: NSObject {
    let id: UInt64
    let hostID: String?
    var shellID: String
    var group: String
    var title: String
    var userTitle = ""
    var automaticTitle = ""
    var phase = "starting"
    var stage = "connecting"
    /// All that was last told of the session, and when.
    var state = Payload() { didSet { told = .now } }
    private(set) var told = ContinuousClock.now
    var attempt: UInt64 = 0
    var question: UInt64 = 0
    var warnings = [String]()
    var waiting = ""
    /// What a mosh session waits for.
    static func waiting(_ state: String, seconds: UInt64) -> String {
        switch state {
        case "first": label("waitingFirst")
        case "server": String(format: label("waitingServer"), seconds)
        case "ack": String(format: label("waitingAck"), seconds)
        case "offline": label("waitingOffline")
        case "unreachable": label("waitingUnreachable")
        default: ""
        }
    }
    var managementAttempt: UInt64 = 0
    func warningSource(_ value: Payload) -> String? {
        let attempt = value.number("attempt")
        guard attempt != 0 else { return nil }
        if value["command"] != nil {
            guard acceptsPrompt(value), managementAttempt == 0 || managementAttempt == attempt else { return nil }
            managementAttempt = attempt
        } else if attempt != self.attempt || restarting { return nil }
        if value["jump"] as? Bool == true {
            guard let gateway else { return nil }
            return label("jumpHost") + " " + gateway.endpointWithPort
        }
        return target?.endpointWithPort
    }
    var prompt: Payload?
    var telnet: TelnetMenu?
    var control: ControlOffer?
    var openID: UInt64?
    var reason = ""
    var failureDetail = ""
    var retained: Screen?
    var restarting = false
    let target: Payload?
    var tmux = false
    var remote = RemoteList()
    var destination = ""
    var remoteName = ""
    var paneSample: UInt64 = 0
    var previousAttempt: UInt64 = 0
    var retiredAttempt: UInt64 = 0
    var managing = false
    var disconnecting = false
    var remoteError = ""
    func acceptsPrompt(_ question: Payload) -> Bool {
        if question["command"] != nil {
            if question["ownerAttempt"] == nil {
                return control?.command == question.number("command") && attempt == question.number("attempt")
            }
            return managing && openID == question.number("command") && attempt == question.number("ownerAttempt")
        }
        return attempt == question.number("attempt")
    }
    func samePrompt(_ question: Payload) -> Bool {
        acceptsPrompt(question) && prompt?.number("ask") == question.number("ask") &&
            prompt?.number("attempt") == question.number("attempt") &&
            (prompt?.number("command") == question.number("command") ||
             (question["command"] == nil && control?.command != nil && prompt?.number("command") == control?.command))
    }
    var selecting: Bool { tmux && stage == "selecting" }
    var otherSource: Bool { tmux && (stage == "ready" || selecting) && phase == "ready" }
    var sessionTitle: String {
        if selecting { return label("chooseRemote") }
        return title
    }
    private let gateway: Payload?
    var jump = false
    var clearing = false
    var oldFingerprint = ""
    var newFingerprint = ""
    init(_ id: UInt64, host: Payload?, shell: String? = nil) {
        self.id = id
        self.hostID = host?.string("id")
        self.shellID = host == nil ? (shell ?? "") : ""
        self.target = host
        self.tmux = host?["tmux"] as? Bool == true
        self.gateway = host?["jump"] as? Payload
        self.group = host?.hostName ?? label("local")
        self.title = host?.endpoint ?? label("shell")
    }
    var fromConfig: Bool { target?.fromConfig == true }
    func represents(_ card: Payload?) -> Bool {
        guard hostID == card?.string("id"), fromConfig == (card?.fromConfig == true) else { return false }
        return !fromConfig || target?.string("route") == card?.string("route")
    }
    func representsShell(_ id: String) -> Bool {
        guard hostID == nil else { return false }
        return id.isEmpty || shellID == id
    }
    func matches(_ prompt: Payload) -> Bool {
        let via = prompt["jump"] as? Bool == true
        guard let expected = via ? gateway : target else { return !via && target == nil }
        return expected.string("address") == prompt.string("address") &&
            expected.number("port") == prompt.number("port") && expected.string("user") == prompt.string("user")
    }
    var hopName: String {
        if jump { return label("jumpHost") + " · " + (gateway?.endpointWithPort ?? hostError("jumpMissing")) }
        return target?.endpointWithPort ?? title
    }
    var detail: String {
        if prompt != nil { return label("waitingLogin") }
        if !remoteError.isEmpty { return remoteError }
        func whole(_ words: String) -> String { state.string("detailBefore") + words + state.string("detailAfter") }
        if stage == "ready" || selecting { return whole(news) }
        switch phase {
        case "ended": return whole(label(hostID == nil ? "ended" : "disconnected"))
        case "failed" where hostID == nil && reason.isEmpty: return label("ended")
        case "failed": return reason == "clearedPin" ? label("clearedPin") : hostError(reason)
        default: return label(prompt == nil ? "connecting" : "login")
        }
    }
}

@MainActor final class Sidebar: NSViewController, NSOutlineViewDelegate, NSOutlineViewDataSource {
    @MainActor private final class Group: NSObject {
        let hostID: String?
        var rows = [SessionRow]()
        var other: Other?
        var source: SessionRow? {
            let enabled = rows.filter { $0.tmux }
            return enabled.first { $0.otherSource && $0.remote.state == "known" }
                ?? enabled.first { $0.otherSource } ?? enabled.first
        }
        init(_ id: String?) { self.hostID = id }
    }
    private final class Other: NSObject {
        let source: SessionRow
        init(_ source: SessionRow) { self.source = source }
    }
    private final class Sessions: NSOutlineView {
        var context: ((SessionRow) -> NSMenu)?
        override func menu(for event: NSEvent) -> NSMenu? {
            let index = row(at: convert(event.locationInWindow, from: nil))
            guard index >= 0, let item = item(atRow: index) as? SessionRow else { return nil }
            return context?(item)
        }
    }
    private final class Cell: NSTableCellView {
        private let title = NSTextField(labelWithString: "")
        private let detail = NSTextField(labelWithString: "")
        private let mark = MarkView()
        init() {
            super.init(frame: .zero)
            title.lineBreakMode = .byTruncatingTail
            detail.lineBreakMode = .byTruncatingHead
            detail.font = .systemFont(ofSize: 11)
            detail.textColor = .secondaryLabelColor
            for item in [title, detail, mark] {
                item.translatesAutoresizingMaskIntoConstraints = false
                addSubview(item)
            }
            for text in [title, detail] {
                text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
                NSLayoutConstraint.activate([
                    text.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 6),
                    text.trailingAnchor.constraint(lessThanOrEqualTo: mark.leadingAnchor, constant: -4)
                ])
            }
            NSLayoutConstraint.activate([
                title.bottomAnchor.constraint(equalTo: centerYAnchor, constant: 1),
                detail.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2),
                mark.centerYAnchor.constraint(equalTo: centerYAnchor),
                mark.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4)
            ])
        }
        required init?(coder: NSCoder) { fatalError() }
        func show(_ row: SessionRow) {
            let kind = row.mark
            title.stringValue = row.sessionTitle
            title.font = .systemFont(ofSize: 13, weight: kind != .none && row.state["bold"] as? Bool == true ? .semibold : .regular)
            title.textColor = row.stage == "disconnected" ? .secondaryLabelColor : .labelColor
            detail.stringValue = row.detail
            mark.mark = kind
        }
    }
    private let outline = Sessions()
    private var shape = [[ObjectIdentifier]]()
    private var clock: Timer?
    var rename: ((SessionRow) -> Void)?
    var sessionMenu: ((SessionRow, NSView) -> NSMenu?)?
    @objc private func doubleClick() {
        guard outline.clickedRow >= 0, let row = outline.item(atRow: outline.clickedRow) as? SessionRow else { return }
        rename?(row)
    }
    private let hosts = NSButton()
    private var groups = [Group]()
    private var updating = false
    var choose: ((SessionRow) -> Void)?
    var showHosts: (() -> Void)?
    var otherSessions: ((SessionRow, NSView) -> Void)?
    @objc private func openHosts() { showHosts?() }

    override func loadView() {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        let column = NSTableColumn(identifier: .init("session"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.headerView = nil
        outline.style = .inset
        outline.target = self
        outline.doubleAction = #selector(doubleClick)
        outline.context = { [weak self] row in
            guard let self else { return NSMenu() }
            return sessionMenu?(row, outline) ?? NSMenu()
        }
        outline.backgroundColor = .clear
        outline.indentationPerLevel = 12
        outline.delegate = self
        outline.dataSource = self
        outline.allowsEmptySelection = true
        outline.setAccessibilityLabel(label("sessions"))
        scroll.documentView = outline
        hosts.title = label("hosts")
        hosts.image = NSImage(systemSymbolName: "server.rack", accessibilityDescription: nil)
        hosts.imagePosition = .imageLeading
        hosts.alignment = .left
        hosts.bezelStyle = .inline
        hosts.setButtonType(.toggle)
        hosts.target = self
        hosts.action = #selector(openHosts)
        let columnView = NSStackView(views: [hosts, scroll])
        columnView.orientation = .vertical
        columnView.spacing = 4
        columnView.alignment = .centerX
        hosts.widthAnchor.constraint(equalTo: columnView.widthAnchor, constant: -20).isActive = true
        hosts.heightAnchor.constraint(equalToConstant: 30).isActive = true
        scroll.widthAnchor.constraint(equalTo: columnView.widthAnchor).isActive = true
        view = columnView
    }

    func update(_ rows: [SessionRow], current: SessionRow?, showingHosts: Bool) {
        updating = true
        defer { updating = false }
        hosts.state = showingHosts ? .on : .off
        let previous = groups, before = shape
        groups = []
        for row in rows {
            if let group = groups.first(where: { $0.hostID == row.hostID }) { group.rows.append(row) }
            else {
                let group = previous.first { $0.hostID == row.hostID } ?? Group(row.hostID)
                group.rows = [row]
                groups.append(group)
            }
        }
        shape = groups.map { group in
            [ObjectIdentifier(group)] + group.rows.map(ObjectIdentifier.init) + [group.source].compactMap { $0.map(ObjectIdentifier.init) }
        }
        if shape == before { refresh() } else { outline.reloadData() }
        keepTime()
        for group in groups where !previous.contains(group) || group.rows.contains(where: { $0 === current }) {
            outline.expandItem(group)
        }
        if showingHosts { outline.deselectAll(nil) }
        else if let current {
            let index = outline.row(forItem: current)
            if index >= 0 {
                outline.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
                outline.scrollRowToVisible(index)
            }
        }
    }

    /// The words and marks of what is there already. Nothing that moves starts anew.
    private func refresh(_ fits: (SessionRow) -> Bool = { _ in true }) {
        for index in 0..<outline.numberOfRows {
            guard let view = outline.view(atColumn: 0, row: index, makeIfNecessary: false) else { continue }
            switch outline.item(atRow: index) {
            case let row as SessionRow: if fits(row) { (view as? Cell)?.show(row) }
            case let group as Group: (view as? NSTextField)?.stringValue = group.rows.first?.group ?? ""
            case let other as Other: (view as? HostButton).map { show(other, in: $0) }
            default: break
            }
        }
    }
    private func keepTime() {
        guard groups.contains(where: { $0.rows.contains(where: \.ticks) }) else {
            clock?.invalidate()
            clock = nil
            return
        }
        guard clock == nil else { return }
        clock = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh(\.ticks) }
        }
    }
    private func show(_ other: Other, in button: HostButton) {
        let source = other.source
        let count = source.otherSource ? source.remote.countLabel :
            label(source.stage == "disconnected" ? "remoteOffline" : "remoteChecking")
        button.title = label("otherSessions") + "  " + count
        button.isEnabled = source.otherSource
    }

    /// Where the list of other remote sessions of a host opens.
    func others(of row: SessionRow) -> NSView? {
        guard let group = groups.first(where: { $0.rows.contains(row) }), let other = group.other else { return nil }
        let index = outline.row(forItem: other)
        return index < 0 ? nil : outline.view(atColumn: 0, row: index, makeIfNecessary: true)
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        guard let group = item as? Group else { return groups.count }
        return group.rows.count + (group.source == nil ? 0 : 1)
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        if let group = item as? Group {
            if index == group.rows.count, let source = group.source {
                if group.other?.source !== source { group.other = Other(source) }
                return group.other!
            }
            return group.rows[index]
        }
        return groups[index]
    }
    func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool { item is SessionRow }
    func outlineView(_ outlineView: NSOutlineView, heightOfRowByItem item: Any) -> CGFloat { item is SessionRow ? 44 : 28 }
    func outlineView(_ outlineView: NSOutlineView, viewFor column: NSTableColumn?, item: Any) -> NSView? {
        if let group = item as? Group {
            let header = NSTextField(labelWithString: group.rows.first?.group ?? "")
            header.font = .systemFont(ofSize: 12, weight: .semibold)
            header.textColor = .secondaryLabelColor
            header.lineBreakMode = .byTruncatingTail
            return header
        }
        if let other = item as? Other {
            let source = other.source
            let button = HostButton("")
            show(other, in: button)
            button.isBordered = false
            button.alignment = .left
            button.lineBreakMode = .byTruncatingTail
            button.font = .systemFont(ofSize: 12)
            button.invoke = { [weak self, weak button] in
                if let button { self?.otherSessions?(source,button) }
            }
            return button
        }
        guard let row = item as? SessionRow else { return nil }
        let cell = Cell()
        cell.show(row)
        return cell
    }
    func outlineViewSelectionDidChange(_ note: Notification) {
        if !updating, let row = outline.item(atRow: outline.selectedRow) as? SessionRow { choose?(row) }
    }
}
