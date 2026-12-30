// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension Dictionary where Key == String, Value == Any {
    var hostName: String { string("name").isEmpty ? string("address") : string("name") }
    var isTelnet: Bool { string("protocol") == "telnet" }
    private func formattedEndpoint(alwaysPort: Bool) -> String {
        let address = string("address")
        let host = address.contains(":") && !address.hasPrefix("[") ? "[\(address)]" : address
        let port = number("port")
        let defaultPort: UInt64 = isTelnet ? 23 : 22
        let base = isTelnet ? host : "\(string("user"))@\(host)"
        return alwaysPort || (port != 0 && port != defaultPort) ? "\(base):\(port)" : base
    }
    var endpoint: String { formattedEndpoint(alwaysPort: false) }
    var endpointWithPort: String { formattedEndpoint(alwaysPort: true) }
    var reference: Payload { filter { ["source", "id", "revision"].contains($0.key) } }
    var fromConfig: Bool { string("source") == "config" }
    var aliases: [String] { self["aliases"] as? [String] ?? [] }
    var isConfigHost: Bool {
        fromConfig && !string("id").isEmpty && !string("revision").isEmpty && !string("route").isEmpty
    }
    var isSavedHost: Bool {
        string("source") == "saved" && !string("id").isEmpty && !string("revision").isEmpty
    }
}

/// The shared sentence for a code, or nil for one without.
func sharedText(_ code: String) -> String? {
    let chinese = Bundle.main.preferredLocalizations.first?.hasPrefix("zh") == true
    let bytes = Array(code.utf8)
    return bytes.withUnsafeBufferPointer { input in
        var result = [UInt16](repeating: 0, count: 256)
        let count = result.withUnsafeMutableBufferPointer { buffer in
            Int(moke_message(input.baseAddress, input.count, chinese ? 1 : 0, buffer.baseAddress, buffer.count))
        }
        guard count > 0 else { return nil }
        if count > result.count {
            result = [UInt16](repeating: 0, count: count)
            guard moke_message(input.baseAddress, input.count, chinese ? 1 : 0, &result, count) == count else { return nil }
        }
        return String(decoding: result.prefix(count), as: UTF16.self)
    }
}

func hostError(_ code: String, defaultKey: String = "connect") -> String {
    sharedText(code.isEmpty ? defaultKey : code) ?? sharedText(defaultKey) ?? ""
}

extension Dictionary where Key == String, Value == Any {
    var configReason: String {
        // A setting has no words but its own name.
        let text = sharedText("config." + string("reason")) ?? string("reason")
        let hop = string("reasonJump")
        return [hop.isEmpty ? "" : label("jumpHost") + " " + hop + " ·", text, string("reasonFile")]
            .filter { !$0.isEmpty }.joined(separator: " ")
    }
}

@MainActor final class HostButton: NSButton {
    var invoke: () -> Void
    init(_ title: String, action: @escaping () -> Void = {}) {
        invoke = action
        super.init(frame: .zero)
        self.title = title
        bezelStyle = .rounded
        target = self
        self.action = #selector(run)
        sizeToFit()
    }
    required init?(coder: NSCoder) { fatalError() }
    @objc private func run() { invoke() }
}

struct LocalShell {
    let id: String
    let name: String
    let command: String
    let isDefault: Bool
}

private enum CardTarget {
    case shell(LocalShell)
    case host(Payload)
}

private func formatLastConnection(_ millis: UInt64) -> String {
    guard millis > 0, millis <= 253_402_300_799_999 else { return "" }
    let date = Date(timeIntervalSince1970: Double(millis) / 1000)
    let calendar = Calendar.current
    if date > Date() || calendar.isDateInToday(date) {
        let formatter = DateFormatter()
        formatter.dateFormat = "HH:mm"
        return formatter.string(from: date)
    }
    if calendar.isDateInYesterday(date) {
        let formatter = DateFormatter()
        formatter.doesRelativeDateFormatting = true
        formatter.dateStyle = .medium
        formatter.timeStyle = .none
        return formatter.string(from: date)
    }
    let formatter = DateFormatter()
    formatter.setLocalizedDateFormatFromTemplate("MMMd")
    return formatter.string(from: date)
}

@MainActor private final class HostCard: NSBox {
    private let nameLabel = NSTextField(labelWithString: "")
    private let detail = NSTextField(labelWithString: "")
    private let activity = NSTextField(labelWithString: "")
    private let hint = NSTextField(labelWithString: "")
    private let target: CardTarget
    private weak var page: HostsView?

    init(_ target: CardTarget, page: HostsView) {
        self.target = target
        self.page = page
        super.init(frame: .zero)
        boxType = .custom
        titlePosition = .noTitle
        contentViewMargins = .zero
        fillColor = .controlBackgroundColor
        borderColor = .separatorColor
        borderWidth = 1
        cornerRadius = 8
        let entry: Payload?
        switch target {
        case .shell(let shell):
            entry = nil
            nameLabel.stringValue = shell.name
            detail.stringValue = shell.command
            hint.stringValue = shell.isDefault ? label("defaultShell") : ""
        case .host(let card):
            entry = card
            nameLabel.stringValue = card.hostName
            detail.stringValue = card.endpoint
            var tags = [String]()
            let proto = card.string("protocol")
            if proto == "telnet" { tags.append("Telnet") }
            else if proto == "mosh" { tags.append("mosh") }
            if card.fromConfig, card.string("mode") != "native" {
                detail.stringValue = label(card.string("mode") == "local" ? "localOnly" : "blocked")
                if !card.configReason.isEmpty { detail.stringValue += " · " + card.configReason }
            } else if let jump = card["jump"] as? Payload {
                tags.append(String(format: label("via"), jump.hostName))
            } else if !card.string("jumpHostId").isEmpty {
                tags.append(hostError("jumpMissing"))
            }
            hint.stringValue = tags.joined(separator: " · ")
        }
        nameLabel.font = .systemFont(ofSize: 13, weight: .medium)
        detail.font = .systemFont(ofSize: 12)
        detail.textColor = .secondaryLabelColor
        detail.isHidden = detail.stringValue.isEmpty
        activity.font = .systemFont(ofSize: 11)
        activity.textColor = .secondaryLabelColor
        activity.alignment = .right
        hint.font = .systemFont(ofSize: 11)
        hint.textColor = .secondaryLabelColor
        hint.alignment = .right
        hint.isHidden = hint.stringValue.isEmpty
        for item in [nameLabel, detail, activity, hint] {
            item.lineBreakMode = .byTruncatingTail
            item.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: entry == nil ? "terminal" : "server.rack", accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: 19, weight: .regular)
        let texts = NSStackView(views: [nameLabel, detail])
        texts.orientation = .vertical
        texts.alignment = .leading
        texts.spacing = 3
        let meta = NSStackView(views: [activity, hint])
        meta.orientation = .vertical
        meta.alignment = .trailing
        meta.spacing = 3
        let spacer = NSView()
        spacer.setContentHuggingPriority(.init(1), for: .horizontal)
        let line = NSStackView(views: [icon, texts, spacer, meta])
        line.spacing = 10
        line.translatesAutoresizingMaskIntoConstraints = false
        let open = HostButton("") { [weak page] in
            switch target {
            case .shell(let shell): page?.connectShell(shell)
            case .host(let card): page?.connect(card)
            }
        }
        open.isBordered = false
        open.setAccessibilityLabel([nameLabel.stringValue, detail.stringValue, hint.stringValue].filter { !$0.isEmpty }.joined(separator: ", "))
        var descriptions = [detail.stringValue, hint.stringValue].filter { !$0.isEmpty }
        if let entry, !entry.aliases.isEmpty { descriptions.append(entry.aliases.joined(separator: ", ")) }
        open.toolTip = descriptions.joined(separator: "\n")
        open.translatesAutoresizingMaskIntoConstraints = false
        guard let box = contentView else { return }
        box.addSubview(line)
        box.addSubview(open)
        let margin: CGFloat = entry == nil ? 12 : 36
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: 24),
            line.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 12),
            line.centerYAnchor.constraint(equalTo: box.centerYAnchor),
            line.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -margin),
            nameLabel.widthAnchor.constraint(lessThanOrEqualTo: texts.widthAnchor),
            detail.widthAnchor.constraint(lessThanOrEqualTo: texts.widthAnchor),
            meta.widthAnchor.constraint(lessThanOrEqualTo: box.widthAnchor, multiplier: 0.36),
            open.leadingAnchor.constraint(equalTo: box.leadingAnchor), open.trailingAnchor.constraint(equalTo: box.trailingAnchor),
            open.topAnchor.constraint(equalTo: box.topAnchor), open.bottomAnchor.constraint(equalTo: box.bottomAnchor)
        ])
        if let entry, entry.fromConfig {
            let info = NSButton(title: "", target: self, action: #selector(showDetails))
            info.image = NSImage(systemSymbolName: "info.circle", accessibilityDescription: label("configDetails"))
            info.isBordered = false
            info.toolTip = label("configDetails")
            info.translatesAutoresizingMaskIntoConstraints = false
            box.addSubview(info)
            NSLayoutConstraint.activate([
                info.widthAnchor.constraint(equalToConstant: 24), info.heightAnchor.constraint(equalToConstant: 24),
                info.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -6),
                info.centerYAnchor.constraint(equalTo: box.centerYAnchor)
            ])
        } else if entry != nil {
            let menu = NSMenu()
            for (key, action) in [("editHost", #selector(edit)), ("deleteHost", #selector(remove))] {
                menu.addItem(withTitle: label(key), action: action, keyEquivalent: "").target = self
            }
            open.menu = menu
            let more = NSButton(title: "", target: self, action: #selector(showMenu(_:)))
            more.image = NSImage(systemSymbolName: "ellipsis", accessibilityDescription: label("more"))
            more.bezelStyle = .inline
            more.isBordered = false
            more.menu = menu
            more.toolTip = label("more")
            more.translatesAutoresizingMaskIntoConstraints = false
            box.addSubview(more)
            NSLayoutConstraint.activate([
                more.widthAnchor.constraint(equalToConstant: 24), more.heightAnchor.constraint(equalToConstant: 24),
                more.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -6),
                more.centerYAnchor.constraint(equalTo: box.centerYAnchor)
            ])
        }
    }
    required init?(coder: NSCoder) { fatalError() }
    private var entry: Payload? {
        if case .host(let card) = target { return card }
        return nil
    }
    @objc private func showMenu(_ sender: NSButton) {
        sender.menu?.popUp(positioning: nil, at: NSPoint(x: 0, y: 0), in: sender)
    }
    @objc private func showDetails() { if let entry { page?.describe(entry) } }
    @objc private func edit() { if let entry { page?.edit(entry) } }
    @objc private func remove() { if let entry { page?.confirmDelete(entry) } }

    func status(_ rows: [SessionRow]) {
        switch target {
        case .shell(let shell):
            let active = rows.filter { $0.representsShell(shell.id) && $0.stage != "disconnected" }
            activity.stringValue = active.isEmpty ? "" :
                String(format: label(active.count == 1 ? "oneSession" : "manySessions"), active.count)
        case .host(let entry):
            let active = rows.filter { $0.represents(entry) && $0.stage != "disconnected" }
            if active.contains(where: { $0.prompt != nil }) { activity.stringValue = label("waitingLogin") }
            else if !active.isEmpty { activity.stringValue = String(format: label(active.count == 1 ? "oneSession" : "manySessions"), active.count) }
            else { activity.stringValue = formatLastConnection(entry.number("last")) }
        }
        activity.isHidden = activity.stringValue.isEmpty
    }
}

@MainActor private final class HostsDocument: NSView {
    override var isFlipped: Bool { true }
}

@MainActor final class HostsView: NSVisualEffectView, NSSearchFieldDelegate {
    private let host: Host
    private let scroll = NSScrollView()
    private let document = HostsDocument()
    private let search = NSSearchField()
    private let heading = NSTextField(labelWithString: "")
    private let status = NSTextField(wrappingLabelWithString: "")
    private var groups = [(heading: NSTextField, items: [HostCard])]()
    private var sessions = [SessionRow]()
    private var pending: UInt64?
    private var ticket: UUID?
    private var shellsPending: UInt64?
    private var shellsTicket: UUID?
    private var interrupted = false
    private var credentials: Credentials?
    private var form: NSStackView?
    private var formWidth: NSLayoutConstraint?
    private var tools = [NSButton]()
    private(set) var shells = [LocalShell]()
    private var shellsLoaded = false
    private(set) var cards: [Payload]?
    private(set) var configured = [Payload]()
    private(set) var configError = ""
    private var configStart: Int?
    private let configTitle = NSTextField(labelWithString: label("configuration"))
    private let configHelp = NSTextField(wrappingLabelWithString: "")
    private let configAction = HostButton("")
    private var showHidden = false
    private var readingDetails = false
    var open: ((Payload?) -> Void)?
    var openShell: ((String) -> Void)?
    var back: (() -> Void)?

    init(host: Host) {
        self.host = host
        super.init(frame: .zero)
        material = .contentBackground
        blendingMode = .withinWindow
        scroll.documentView = document
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        scroll.autoresizingMask = [.width, .height]
        addSubview(scroll)
        search.placeholderString = label("searchHosts")
        search.setAccessibilityLabel(label("searchHosts"))
        search.delegate = self
        heading.font = .systemFont(ofSize: 21, weight: .semibold)
        configTitle.font = .systemFont(ofSize: 16, weight: .semibold)
        configHelp.textColor = .secondaryLabelColor
        configHelp.font = .systemFont(ofSize: 12)
        status.textColor = .secondaryLabelColor
        status.lineBreakMode = .byWordWrapping
    }
    required init?(coder: NSCoder) { fatalError() }

    func retire() {
        credentials?.retire()
        credentials = nil
        abandonRequest()
        open = nil
        openShell = nil
        back = nil
        removeFromSuperview()
    }
    func suspendRequests() {
        credentials?.retire()
        interrupted = pending != nil || shellsPending != nil
        abandonRequest()
    }
    func resumeRequests() {
        if interrupted { reload() }
        else { credentials?.updateAuth() }
        interrupted = false
    }
    private func abandonRequest() {
        ticket = nil
        if let pending { host.cancel(pending) }
        pending = nil
        shellsTicket = nil
        if let shellsPending { host.cancel(shellsPending) }
        shellsPending = nil
    }
    private func send(_ body: Payload, result: @escaping (Payload) -> Void) {
        abandonRequest()
        let token = UUID()
        ticket = token
        pending = host.send(body) { [weak self] reply in
            guard let self, self.superview != nil, self.ticket == token else { return }
            self.ticket = nil
            self.pending = nil
            result(reply)
        }
        if pending == nil { ticket = nil; result(["code":"busy"]) }
    }

    func update(_ rows: [SessionRow]) {
        sessions = rows
        for group in groups { group.items.forEach { $0.status(rows) } }
    }
    private func reset(_ key: String) {
        credentials?.retire()
        credentials = nil
        abandonRequest()
        form = nil
        readingDetails = false
        configStart = nil
        formWidth = nil
        groups.removeAll()
        tools.removeAll()
        document.subviews.forEach { $0.removeFromSuperview() }
        document.scroll(.zero)
        heading.stringValue = label(key)
        status.stringValue = ""
        document.addSubview(heading)
        document.addSubview(status)
    }
    func refreshSource() {
        // Save and cancel both reload the list. A source notification must
        // never replace an open host draft or advance its pinned revision.
        guard form == nil || readingDetails else { return }
        reload()
    }

    func reload() {
        reset("hosts")
        cards = nil
        configured = []
        configError = ""
        shellsLoaded = false
        document.addSubview(search)
        let back = HostButton(label("back")) { [weak self] in self?.back?() }
        back.keyEquivalent = "\u{1b}"
        let add = HostButton(label("addHost")) { [weak self] in self?.edit(nil) }
        add.isEnabled = false
        tools = [back,add]
        tools.forEach { document.addSubview($0) }
        status.stringValue = label("loading")
        needsLayout = true
        window?.makeFirstResponder(search)
        let shellToken = UUID()
        shellsTicket = shellToken
        shellsPending = host.send(["op": "shells"]) { [weak self] reply in
            guard let self, self.superview != nil, self.shellsTicket == shellToken else { return }
            self.shellsTicket = nil
            self.shellsPending = nil
            self.shellsLoaded = true
            if reply.ok, let items = reply.data["items"] as? [Payload] {
                let defaultID = reply.data.string("default")
                self.shells = items.compactMap { item in
                    let id = item.string("id")
                    let name = item.string("name")
                    guard !id.isEmpty, !name.isEmpty else { return nil }
                    return LocalShell(id: id, name: name, command: item.string("command"), isDefault: id == defaultID)
                }
            }
            if self.form == nil && self.cards != nil { self.populate() }
        }
        send(["op":"hosts"]) { [weak self] reply in
            guard let self else { return }
            guard reply.ok, let saved = reply.data["hosts"] as? [Payload], saved.allSatisfy(\.isSavedHost) else {
                status.stringValue = hostError(reply.string("code"), defaultKey: "read")
                let retry = HostButton(label("retry")) { [weak self] in self?.reload() }
                tools = [back,retry]
                add.removeFromSuperview()
                document.addSubview(retry)
                needsLayout = true
                return
            }
            add.isEnabled = true
            cards = saved
            configError = reply.data.string("configError")
            if configError.isEmpty, let raw = reply.data["config"] {
                if let list = raw as? [Payload], list.allSatisfy(\.isConfigHost) {
                    configured = list
                } else { configError = "read" }
            }
            populate()
        }
    }
    func controlTextDidChange(_ obj: Notification) {
        if form == nil && cards != nil { populate() }
    }
    private func populate() {
        guard let cards else { return }
        groups.forEach { group in
            group.heading.removeFromSuperview()
            group.items.forEach { $0.removeFromSuperview() }
        }
        groups.removeAll()
        let needle = search.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        func append(_ name: String, _ entries: [CardTarget]) {
            let title = NSTextField(labelWithString: name)
            title.font = .systemFont(ofSize: 13, weight: .semibold)
            title.textColor = .secondaryLabelColor
            title.lineBreakMode = .byTruncatingTail
            document.addSubview(title)
            let items = entries.map { HostCard($0, page: self) }
            items.forEach { document.addSubview($0); $0.status(sessions) }
            groups.append((title,items))
        }
        let localItems: [LocalShell] = !shells.isEmpty ? shells :
            (shellsLoaded ? [LocalShell(id: "", name: label("shell"), command: "", isDefault: true)] : [])
        let matchedShells = localItems.filter {
            needle.isEmpty || $0.name.localizedCaseInsensitiveContains(needle) ||
                $0.command.localizedCaseInsensitiveContains(needle)
        }
        if !matchedShells.isEmpty {
            append(label("local"), matchedShells.map { .shell($0) })
        }
        func matches(_ card: Payload) -> Bool {
            let fields = [card.hostName, card.endpoint, card.string("group"), card.string("file")] + card.aliases
            return needle.isEmpty || fields.contains { $0.localizedCaseInsensitiveContains(needle) }
        }
        let saved = cards.filter { matches($0) }
        let grouped = Dictionary(grouping: saved) { $0.string("group") }
        var seen = Set<String>()
        for card in saved {
            let group = card.string("group")
            if seen.insert(group).inserted {
                append(group.isEmpty ? label("myHosts") : group, (grouped[group] ?? []).map { .host($0) })
            }
        }
        configStart = nil
        [configTitle, configHelp, configAction].forEach { $0.removeFromSuperview() }
        let hidden = configured.filter { $0["hidden"] as? Bool == true }.count
        let visible = configured.filter {
            (showHidden || !needle.isEmpty || $0["hidden"] as? Bool != true) && matches($0)
        }
        if !configError.isEmpty || !visible.isEmpty || (hidden > 0 && needle.isEmpty) {
            configStart = groups.count
            document.addSubview(configTitle)
            document.addSubview(configHelp)
            if !configError.isEmpty {
                configHelp.stringValue = hostError("config." + configError, defaultKey: "config.read")
                configAction.title = label("retry")
                configAction.invoke = { [weak self] in self?.reload() }
                document.addSubview(configAction)
            } else {
                configHelp.stringValue = label("configReadOnly")
                if hidden > 0 && needle.isEmpty {
                    configAction.title = String(format: label(showHidden ? "hideConfig" : "showConfig"), hidden)
                    configAction.invoke = { [weak self] in
                        self?.showHidden.toggle()
                        self?.populate()
                    }
                    document.addSubview(configAction)
                }
            }
            configAction.sizeToFit()
            // Preserve the source order, including noncontiguous file groups.
            var start = visible.startIndex
            while start < visible.endIndex {
                let source = visible[start]
                var end = start + 1
                while end < visible.endIndex && visible[end].string("file") == source.string("file") &&
                      visible[end].string("group") == source.string("group") { end += 1 }
                let name = source.string("group")
                let fallback = source["system"] as? Bool == true ? label("systemConfig") : label("mainConfig")
                let file = source.string("file")
                append(name.isEmpty ? (file.isEmpty ? fallback : file) : name, visible[start..<end].map { .host($0) })
                start = end
            }
        }
        if configStart != nil { status.stringValue = "" }
        else if cards.isEmpty && needle.isEmpty { status.stringValue = label("noHosts") }
        else { status.stringValue = groups.isEmpty ? label("noMatch") : "" }
        needsLayout = true
    }

    fileprivate func connectShell(_ shell: LocalShell) {
        guard ticket == nil else { return }
        openShell?(shell.id)
    }

    fileprivate func connect(_ entry: Payload?) {
        guard ticket == nil else { return }
        if let entry, entry.fromConfig, entry.string("mode") != "native" {
            describe(entry)
            return
        }
        open?(entry)
    }

    fileprivate func describe(_ entry: Payload) {
        guard ticket == nil, entry.isConfigHost else { return }
        reset("configDetails")
        readingDetails = true
        var lines = [entry.hostName, entry.endpoint, entry.string("file") + " · " + String(entry.number("line"))]
        if !entry.aliases.isEmpty { lines.append(label("aliases") + " · " + entry.aliases.joined(separator:", ")) }
        if let unused = entry["unused"] as? [String], !unused.isEmpty {
            lines.append(label("unusedOptions") + " · " + unused.joined(separator:", "))
        }
        let mode = entry.string("mode")
        if mode != "native" {
            lines.append(label(mode == "local" ? "localExplanation" : "blockedExplanation"))
            if !entry.configReason.isEmpty { lines.append(entry.configReason) }
        }
        let text = NSTextField(wrappingLabelWithString: lines.joined(separator:"\n"))
        text.lineBreakMode = .byCharWrapping
        text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        text.isSelectable = true
        let back = HostButton(label("back")) { [weak self] in self?.reload() }
        back.keyEquivalent = "\u{1b}"
        let actions = NSStackView(views:[back])
        if mode == "native" {
            actions.addArrangedSubview(HostButton(label("connect")) { [weak self] in self?.connect(entry) })
        }
        let stack = NSStackView(views:[text,actions])
        stack.orientation = .vertical
        stack.spacing = 20
        text.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        installForm(stack)
        window?.makeFirstResponder(back)
    }

    override func cancelOperation(_ sender: Any?) {
        if let credentials, credentials.editingKey { credentials.cancelEditor() }
        else if form != nil { reload() }
        else if search.stringValue.isEmpty { back?() }
        else { search.stringValue = ""; populate() }
    }

    fileprivate func edit(_ entry: Payload?) {
        guard entry == nil || ["password", "key", "agent"].contains(entry?.string("auth") ?? "")
        else { status.stringValue = hostError("unsupported"); needsLayout = true; return }
        reset(entry == nil ? "addHost" : "editHost")
        func field(_ key: String, _ value: String) -> NSTextField {
            let field = NSTextField(string: value)
            field.placeholderString = label(key)
            field.setAccessibilityLabel(label(key))
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.cell?.isScrollable = true
            return field
        }
        let name = field("hostName", entry?.string("name") ?? "")
        let group = field("group", entry?.string("group") ?? "")
        let user = field("user", entry?.string("user") ?? "")
        let address = field("address", entry?.string("address") ?? "")
        let port = field("port", entry.map { String($0.number("port")) } ?? "22")
        let command = field("startupCommand", entry?.string("startupCommand") ?? "")
        let tmux = NSButton(checkboxWithTitle: label("tmuxOption"), target: self, action: #selector(toggleMultiplexer(_:)))
        tmux.state = entry?["tmux"] as? Bool == true ? .on : .off
        tmux.cell?.representedObject = command
        toggleMultiplexer(tmux)
        let fields = [name,group,user,address,port,command]
        let controls = NSGridView(views: zip(["hostName","group","user","address","port","startupCommand"],fields).map {
            [NSTextField(labelWithString: label($0.0)), $0.1]
        })
        controls.addRow(with: [NSTextField(labelWithString: label("multiplexer")),tmux])
        controls.column(at: 0).width = Credentials.labelWidth
        controls.column(at: 0).xPlacement = .trailing
        controls.column(at: 1).xPlacement = .fill
        controls.rowSpacing = 10
        let save = HostButton(label("save"))
        let dial = HostButton(label("saveConnect"))
        dial.keyEquivalent = "\r"
        let cancel = HostButton(label("cancel")) { [weak self] in self?.reload() }
        cancel.keyEquivalent = "\u{1b}"
        let buttons = NSStackView(views: [cancel,save,dial])
        let note = NSTextField(wrappingLabelWithString: label("storage"))
        note.textColor = .secondaryLabelColor
        note.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let credentials = Credentials(host: host, draft: entry, candidates: cards ?? [])
        self.credentials = credentials
        let stack = NSStackView(views: [controls,credentials,note,buttons])
        stack.orientation = .vertical
        stack.spacing = 16
        controls.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        credentials.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        note.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        installForm(stack)
        credentials.changed = { [weak self, weak credentials, weak save, weak dial, weak buttons, weak note] in
            guard let self, let credentials, self.credentials === credentials else { return }
            buttons?.isHidden = credentials.editingKey
            note?.isHidden = credentials.editingKey
            save?.isEnabled = credentials.canSubmit && self.ticket == nil
            dial?.isEnabled = credentials.canSubmit && self.ticket == nil
            self.status.stringValue = ""
            self.needsLayout = true
        }
        credentials.updateAuth()
        let submit: (Bool) -> Void = { [weak self, weak credentials, weak save, weak dial] connect in
            guard let self, let credentials, self.credentials === credentials, self.ticket == nil else { return }
            var request = entry?.reference ?? [:]
            request["op"] = "saveHost"
            request["name"] = name.stringValue
            request["group"] = group.stringValue
            request["user"] = user.stringValue
            request["address"] = address.stringValue
            request["port"] = Int(port.stringValue) ?? 0
            request["startupCommand"] = command.stringValue
            request["tmux"] = tmux.state == .on
            guard credentials.apply(to: &request) else { return }
            credentials.setSaving(true)
            tmux.isEnabled = false
            fields.forEach { $0.isEnabled = false }
            save?.isEnabled = false
            dial?.isEnabled = false
            self.send(request) { [weak self, weak credentials] reply in
                guard let self, let credentials, self.credentials === credentials else { return }
                if reply.ok && reply.data.isSavedHost {
                    if connect { self.open?(reply.data) }
                    else { self.reload() }
                } else {
                    credentials.setSaving(false)
                    fields.forEach { $0.isEnabled = true }
                    tmux.isEnabled = true
                    self.toggleMultiplexer(tmux)
                    save?.isEnabled = true
                    dial?.isEnabled = true
                    self.status.stringValue = hostError(reply.string("code"), defaultKey: "write")
                    self.needsLayout = true
                }
            }
        }
        save.invoke = { submit(false) }
        dial.invoke = { submit(true) }
        window?.makeFirstResponder(name)
    }

    @objc private func toggleMultiplexer(_ button: NSButton) {
        (button.cell?.representedObject as? NSTextField)?.isEnabled = button.state != .on
    }

    fileprivate func confirmDelete(_ entry: Payload) {
        reset("deleteHost")
        let info = NSTextField(wrappingLabelWithString: entry.hostName + "\n" + entry.endpoint + "\n\n" + label("deleteNote"))
        info.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        info.lineBreakMode = .byCharWrapping
        let cancel = HostButton(label("cancel")) { [weak self] in self?.reload() }
        cancel.keyEquivalent = "\u{1b}"
        let delete = HostButton(label("delete"))
        delete.hasDestructiveAction = true
        let stack = NSStackView(views: [info,NSStackView(views: [cancel,delete])])
        stack.orientation = .vertical
        stack.spacing = 20
        info.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        installForm(stack)
        window?.makeFirstResponder(cancel)
        delete.invoke = { [weak self, weak delete] in
            guard let self, self.ticket == nil else { return }
            delete?.isEnabled = false
            var request = entry.reference
            request["op"] = "deleteHost"
            self.send(request) { [weak self] reply in
                guard let self else { return }
                if reply.ok { self.reload() }
                else {
                    delete?.isEnabled = true
                    self.status.stringValue = hostError(reply.string("code"), defaultKey: "write")
                    self.needsLayout = true
                }
            }
        }
        window?.makeFirstResponder(cancel)
    }
    private func installForm(_ view: NSStackView) {
        form = view
        view.translatesAutoresizingMaskIntoConstraints = false
        document.addSubview(view)
        formWidth = view.widthAnchor.constraint(equalToConstant: min(480, max(0, scroll.contentSize.width - 32)))
        formWidth?.isActive = true
        view.centerXAnchor.constraint(equalTo: document.centerXAnchor).isActive = true
        view.topAnchor.constraint(equalTo: document.topAnchor, constant: 78).isActive = true
        needsLayout = true
    }

    override func layout() {
        super.layout()
        scroll.frame = bounds
        let width = scroll.contentSize.width
        let inset: CGFloat = width < 632 ? 16 : 32
        let available = max(0, width - 2 * inset)
        let columns = max(1, min(3, Int((available + 8) / 288)))
        let cardWidth = floor((available + 8) / CGFloat(columns) - 8)
        var y: CGFloat = 24
        heading.frame = NSRect(x: inset, y: y, width: available, height: 30)
        if let form {
            let w = min(480, available)
            formWidth?.constant = w
            heading.frame = NSRect(x: (width - w) / 2, y: y, width: w, height: 30)
            y = 78 + form.fittingSize.height + 14
        } else {
            var right = width - inset
            for item in tools.reversed() {
                right -= item.frame.width
                item.frame.origin = NSPoint(x: right, y: y+2)
                right -= 8
            }
            heading.frame.size.width = max(0, right-inset)
            y += 44
            search.frame = NSRect(x: inset, y: y, width: available, height: 26)
            y += 44
        }
        if !status.stringValue.isEmpty {
            status.frame = NSRect(x: inset, y: y, width: available, height: 40)
            y += 48
        } else { status.frame = .zero }
        var col = 0
        var bottom = y
        for index in 0...groups.count {
            if index == configStart {
                y = bottom
                col = 0
                let actionWidth = configAction.superview == nil ? 0 : configAction.frame.width
                configTitle.frame = NSRect(x: inset, y: y, width: max(0, available - actionWidth - 8), height: 26)
                configAction.frame.origin = NSPoint(x: width - inset - actionWidth, y: y)
                configHelp.frame = NSRect(x: inset, y: y + 30, width: available, height: 36)
                y += 72
                bottom = y
            }
            guard index < groups.count else { break }
            let group = groups[index]
            let span = min(columns, group.items.count)
            if col + span > columns { y = bottom; col = 0 }
            group.heading.frame = NSRect(x: inset + CGFloat(col) * (cardWidth + 8), y: y,
                                         width: CGFloat(span) * (cardWidth + 8) - 8, height: 20)
            for (offset, card) in group.items.enumerated() {
                card.frame = NSRect(x: inset + CGFloat(col + offset % span) * (cardWidth + 8),
                                    y: y + 26 + CGFloat(offset / span) * 72, width: cardWidth, height: 64)
                bottom = max(bottom, card.frame.maxY + 22)
            }
            col += span
        }
        document.frame = NSRect(x: 0, y: 0, width: width, height: max(bottom,scroll.contentSize.height))
    }
}
