// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

struct RemoteList {
    let state: String
    let generation: UInt64
    let busy: Bool
    let shell: Bool
    let ended: Bool
    let canCreate: Bool
    let defaultName: String
    let landing: UInt64
    let ownToken: String
    let items: [Payload]

    init(_ value: Payload = [:]) {
        generation = value.number("generation")
        var status = value.string("state")
        let rows = value["items"] as? [Payload]
        var seen = Set<String>()
        if status == "known" && (generation == 0 || rows == nil || !rows!.allSatisfy({
            !$0.string("name").isEmpty && !$0.string("token").isEmpty &&
                seen.insert($0.string("token")).inserted && $0["landing"] is NSNumber
        })) { status = "unreadable" }
        state = status.isEmpty ? "checking" : status
        busy = value["busy"] as? Bool == true
        ended = value["ended"] as? Bool == true
        shell = value["shell"] as? Bool == true
        canCreate = status == "known" && value["canCreate"] as? Bool == true && value["landing"] is NSNumber
        defaultName = value.string("defaultName")
        landing = value.number("landing")
        ownToken = value.string("ownToken")
        items = status == "known" ? rows ?? [] : []
    }

    var subtitle: String {
        if ended { return label("remoteEnded") }
        switch state {
        case "known": return items.isEmpty ? label("noRemote") : ""
        case "offline": return label("remoteOffline")
        case "unsupported": return hostError("remoteUnsupported")
        case "notInstalled": return hostError("manage.notInstalled")
        case "checking", "connecting", "idle": return label("remoteChecking")
        default: return hostError("manage.read")
        }
    }
    func item(_ token: String) -> Payload? { items.first { $0.string("token") == token } }
}

enum RemoteAction {
    case select(String), create(String), rename(String, String), shell, refresh
}

// One native list for the initial choice and the sidebar popover. Only
// tokens survive a refresh; a repeated name is not an object identity.
@MainActor final class RemotePicker: NSVisualEffectView, NSTableViewDataSource, NSTableViewDelegate {
    let source: SessionRow
    let attempt: UInt64
    let inline: Bool
    private let table = NSTableView()
    private let header = NSTextField(labelWithString: "")
    private let message = NSTextField(wrappingLabelWithString: "")
    private let scroll = NSScrollView()
    /// The height of all lines, as far as the views around the list leave room for them.
    private lazy var lines: NSLayoutConstraint = {
        let height = scroll.heightAnchor.constraint(equalToConstant: 0)
        // They hold on to their own height with .defaultHigh.
        height.priority = .init(NSLayoutConstraint.Priority.defaultHigh.rawValue - 1)
        return height
    }()
    private let editor = NSTextField()
    private let refresh = HostButton(label("retry"))
    private let add = HostButton(label("newRemote"))
    private let shell = HostButton(label("plainShell"))
    private let open = HostButton(label("openRemote"))
    private let cancel = HostButton(label("cancel"))
    private let search = NSSearchField()
    private let buttons = NSStackView()
    private var displayed = [Payload]()
    private var list = RemoteList()
    private var selected: String?
    private var first = true
    private var editing = false
    private var renaming: Payload?
    private var updating = false
    private var pending = false
    private var error = ""
    var action: ((RemoteAction, UInt64) -> Void)?
    var close: (() -> Void)?

    init(_ source: SessionRow, inline: Bool) {
        self.source = source
        self.attempt = source.attempt
        self.inline = inline
        super.init(frame: .zero)
        material = inline ? .contentBackground : .popover
        blendingMode = .withinWindow
        header.font = .systemFont(ofSize: inline ? 18 : 14, weight: .semibold)
        header.lineBreakMode = .byTruncatingMiddle
        header.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        message.font = .systemFont(ofSize: 12)
        message.textColor = .secondaryLabelColor
        search.placeholderString = label("searchRemote")
        search.target = self
        search.action = #selector(filter)
        search.sendsSearchStringImmediately = true
        let column = NSTableColumn(identifier: .init("remote"))
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column)
        table.headerView = nil
        table.rowHeight = 46
        table.style = .inset
        table.backgroundColor = .clear
        table.usesAlternatingRowBackgroundColors = false
        table.dataSource = self
        table.delegate = self
        table.target = self
        table.action = #selector(choose)
        table.setAccessibilityLabel(label("remoteSessions"))
        scroll.documentView = table
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        editor.placeholderString = label("remoteName")
        editor.setAccessibilityLabel(label("remoteName"))
        editor.target = self
        editor.action = #selector(choose)
        editor.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        refresh.invoke = { [weak self] in self?.send(.refresh) }
        add.invoke = { [weak self] in self?.beginEditing(nil) }
        shell.invoke = { [weak self] in self?.send(.shell) }
        open.invoke = { [weak self] in self?.choose() }
        cancel.invoke = { [weak self] in self?.cancelOperation(nil) }
        open.keyEquivalent = "\r"
        cancel.keyEquivalent = "\u{1b}"
        let heading = NSStackView(views: [header, refresh])
        buttons.spacing = 6
        for item in [add,shell,cancel,open] { buttons.addArrangedSubview(item) }
        let columnView = NSStackView(views: [heading, search, message, scroll, editor, buttons])
        columnView.orientation = .vertical
        columnView.spacing = 10
        columnView.alignment = .leading
        columnView.translatesAutoresizingMaskIntoConstraints = false
        addSubview(columnView)
        let margin: CGFloat = inline ? 24 : 14
        let preferred = columnView.widthAnchor.constraint(equalToConstant: 550)
        preferred.priority = .init(400)
        NSLayoutConstraint.activate([
            columnView.topAnchor.constraint(equalTo: topAnchor, constant: margin),
            columnView.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -margin),
            columnView.centerXAnchor.constraint(equalTo: centerXAnchor),
            columnView.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -2*margin),
            preferred
        ])
        for view in [heading,search,message,scroll,editor] {
            view.widthAnchor.constraint(equalTo: columnView.widthAnchor).isActive = true
        }
        if !inline {
            // A popover takes the size that these views ask for, and a list that scrolls asks for none.
            widthAnchor.constraint(equalToConstant: 430).isActive = true
            heightAnchor.constraint(lessThanOrEqualToConstant: 380).isActive = true
            lines.isActive = true
        }
        update()
    }
    required init?(coder: NSCoder) { fatalError() }

    func showFocus() {
        if editing { window?.makeFirstResponder(editor) }
        else { window?.makeFirstResponder(table) }
    }
    func showError(_ text: String) {
        error = text
        update()
    }
    /// Goes on with a name that was not sent. False if what it was meant for has gone.
    func review(_ name: String, for token: String?, was old: String, _ text: String) -> Bool {
        let item = token.flatMap(list.item)
        guard !pending, token == nil || item?.string("name") == old else { return false }
        beginEditing(item)
        guard editing else { return false }
        editor.stringValue = name
        showError(text)
        return true
    }
    func update() {
        guard attempt == source.attempt else { return }
        list = source.remote
        header.stringValue = inline ? label("chooseRemote") + " · " + source.group :
            String(format: label("remoteOn"), source.group)
        pending = source.openID != nil || list.busy
        if first && list.state == "known" {
            first = false
            if !list.ended {
                selected = list.items.first { $0["selected"] as? Bool == true && $0["here"] as? Bool != true }?.string("token")
            }
            if inline && list.items.isEmpty && list.canCreate && !list.ended && !pending {
                editing = true
                editor.stringValue = list.defaultName
            }
        }
        if let selected, list.item(selected) == nil { self.selected = nil }
        if let renaming, list.item(renaming.string("token"))?.string("name") != renaming.string("name") {
            editing = false
            self.renaming = nil
            error = hostError("manage.stale")
        }
        filter()
    }
    @objc private func filter() {
        updating = true
        let needle = search.stringValue
        displayed = list.items.filter { needle.isEmpty || $0.string("name").localizedCaseInsensitiveContains(needle) }
        table.reloadData()
        if let index = displayed.firstIndex(where: { $0.string("token") == selected }) {
            table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            table.scrollRowToVisible(index)
        } else {
            selected = nil
            table.deselectAll(nil)
        }
        updating = false
        if !inline {
            // A search keeps the size.
            scroll.isHidden = list.items.isEmpty
            lines.constant = CGFloat(list.items.count) * (table.rowHeight + table.intercellSpacing.height) + 20
        }
        search.isHidden = editing || (list.items.count <= 8 && needle.isEmpty)
        editor.isHidden = !editing
        table.isEnabled = !editing && !pending
        refresh.isEnabled = !pending && source.phase == "ready" && !editing
        add.isHidden = editing || !list.canCreate
        add.isEnabled = !pending
        shell.isHidden = !inline || !list.shell || editing
        shell.isEnabled = !pending
        cancel.title = label(editing ? "cancel" : inline ? "close" : "back")
        open.title = label(editing ? (renaming == nil ? "createRemote" : "rename") : "openRemote")
        open.isEnabled = !pending && (editing ? (renaming == nil ? list.canCreate :
            renaming?["canManage"] as? Bool == true) : selected != nil)
        open.isHidden = !editing && list.items.isEmpty
        message.stringValue = error.isEmpty ? list.subtitle : error
        message.isHidden = message.stringValue.isEmpty
        needsLayout = true
    }
    override func layout() {
        super.layout()
        let required = buttons.arrangedSubviews.filter { !$0.isHidden }.reduce(CGFloat(0)) { $0 + $1.intrinsicContentSize.width + 8 }
        let compact = bounds.width < required + (inline ? 48 : 28)
        let orientation: NSUserInterfaceLayoutOrientation = compact ? .vertical : .horizontal
        if buttons.orientation != orientation { buttons.orientation = orientation }
    }

    override func cancelOperation(_ sender: Any?) {
        if editing { editing = false; renaming = nil; error = ""; filter(); showFocus() }
        else { close?() }
    }
    func beginEditing(_ item: Payload?) {
        guard !pending, item?["canManage"] as? Bool == true || (item == nil && list.canCreate) else { return }
        renaming = item
        editing = true
        editor.stringValue = item?.string("name") ?? list.defaultName
        error = ""
        filter()
        showFocus()
    }
    private func send(_ operation: RemoteAction) {
        guard !pending else { return }
        error = ""
        action?(operation, list.generation)
    }
    @objc private func choose() {
        guard !pending else { return }
        if editing {
            let name = editor.stringValue
            guard !name.isEmpty else { showError(hostError("manage.invalid")); return }
            if let renaming { send(.rename(renaming.string("token"),name)) }
            else { send(.create(name)) }
        } else if let selected { send(.select(selected)) }
    }

    func numberOfRows(in tableView: NSTableView) -> Int { displayed.count }
    func tableViewSelectionDidChange(_ notification: Notification) {
        if !updating && displayed.indices.contains(table.selectedRow) {
            selected = displayed[table.selectedRow].string("token")
            open.isEnabled = !pending && !editing
        }
    }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard displayed.indices.contains(row) else { return nil }
        let item = displayed[row]
        let title = NSTextField(labelWithString:item.string("name"))
        title.lineBreakMode = .byTruncatingTail
        title.font = .systemFont(ofSize: 13, weight: .medium)
        var details = [item.string("doing")].filter { !$0.isEmpty }
        if item.number("windows") > 1 { details.append(String(format:label("windowsCount"), Int(item.number("windows")))) }
        let count = item.number("elsewhere")
        if count > 0 {
            let others = item["ownClientsExcluded"] as? Bool == true
            let key = others ? (count == 1 ? "otherClient" : "otherClients") : (count == 1 ? "oneClient" : "clients")
            details.append(String(format:label(key), Int(count)))
        }
        let subtitle = NSTextField(labelWithString: details.joined(separator: " · "))
        subtitle.lineBreakMode = .byTruncatingTail
        subtitle.textColor = .secondaryLabelColor
        subtitle.font = .systemFont(ofSize: 11)
        let heading = NSStackView(views: [title])
        if item["here"] as? Bool == true {
            let mark = NSTextField(labelWithString: label(item["front"] as? Bool == true ? "remoteHere" : "remoteOpen"))
            mark.textColor = .secondaryLabelColor
            mark.font = .systemFont(ofSize: 11)
            heading.addArrangedSubview(mark)
        }
        let labels = NSStackView(views:[heading,subtitle])
        labels.orientation = .vertical
        labels.alignment = .leading
        labels.spacing = 2
        let line = NSStackView(views:[labels])
        line.edgeInsets = NSEdgeInsets(top: 2, left: 4, bottom: 2, right: 10)
        for view in [heading, title, subtitle, labels] as [NSView] { view.setContentCompressionResistancePriority(.defaultLow, for:.horizontal) }
        if item["canManage"] as? Bool == true {
            let button = HostButton(label("rename")) { [weak self] in self?.beginEditing(item) }
            button.isEnabled = !pending && !editing
            line.addView(button, in: .trailing)
        }
        return line
    }
}
