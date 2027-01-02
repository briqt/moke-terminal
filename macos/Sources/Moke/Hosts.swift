// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke
import QuartzCore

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
    var configOrigin: String? {
        guard !fromConfig, !aliases.isEmpty else { return nil }
        return String(format: label("configOrigin"), aliases.joined(separator: ", "))
    }
    var isConfigHost: Bool {
        fromConfig && !string("id").isEmpty && !string("revision").isEmpty && !string("route").isEmpty
    }
    var canOpenConfig: Bool {
        isConfigHost && (string("mode") == "native" || (string("mode") == "local" && self["localSsh"] as? Bool == true))
    }
    var isSavedHost: Bool {
        string("source") == "saved" && !string("id").isEmpty && !string("revision").isEmpty
    }
}

/// The shared sentence for a code, or nil for one without.
func sharedText(_ code: String) -> String? {
    let chinese = Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true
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

func switchedPort(_ text: String, fromTelnet: Bool, toTelnet: Bool) -> Int? {
    let bytes = Array(text.utf8)
    let next = bytes.withUnsafeBufferPointer { buffer in
        moke_switched_port(buffer.baseAddress, buffer.count, fromTelnet ? 1 : 0, toTelnet ? 1 : 0)
    }
    return next > 0 ? Int(next) : nil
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

@MainActor class HostButton: NSButton {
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

struct LocalShell: Equatable {
    let id: String
    let name: String
    let command: String
    let isDefault: Bool
    let clean: Bool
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
    private let open = HostButton("")
    private let nameLabel = NSTextField(labelWithString: "")
    private let detail = NSTextField(labelWithString: "")
    private let activity = NSTextField(labelWithString: "")
    private let hint = NSTextField(labelWithString: "")
    private let addressLine = NSStackView()
    private let gap: CGFloat = 10
    private let target: CardTarget
    fileprivate var focusID: String {
        switch target {
        case .shell(let shell): return "shell/" + shell.id
        case .host(let card): return card.string("source") + "/" + card.string("id")
        }
    }
    fileprivate func reveal() {
        window?.makeFirstResponder(open)
        scrollToVisible(bounds.insetBy(dx: 0, dy: -6))
    }

    fileprivate func correspondingButton(_ button:NSButton) -> NSButton? {
        if button is HostButton { return open }
        return contentView?.subviews.compactMap { $0 as? NSButton }.first { $0 !== open }
    }
    private weak var page: HostsView?

    init(_ target: CardTarget, page: HostsView) {
        self.target = target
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
            if page.defaultHost?.isEqual(to: card.defaultTarget) == true {
                tags.append(label("defaultShell"))
            }
            let proto = card.string("protocol")
            if proto == "telnet" { tags.append("Telnet") }
            else if proto == "mosh" { tags.append("mosh") }
            if card.fromConfig, card.string("mode") != "native" {
                detail.stringValue = label(card.string("mode") == "local" ? "localOnly" : "blocked")
                if !card.configReason.isEmpty { detail.stringValue += " · " + card.configReason }
            } else if let jump = card["jump"] as? Payload {
                let jumpID = card.string("jumpHostId")
                let jumpName = page.cards?.first(where: { $0.string("id") == jumpID })?.hostName ?? jump.hostName
                tags.append(String(format: label("via"), jumpName))
            } else if !card.string("jumpHostId").isEmpty {
                tags.append(label("jumpDeleted"))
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
            item.setAccessibilityElement(false)
            item.lineBreakMode = .byTruncatingTail
            item.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        detail.lineBreakMode = .byTruncatingMiddle
        hint.lineBreakMode = .byTruncatingMiddle
        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: entry == nil ? "terminal" : "server.rack", accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: 19, weight: .regular)
        let titleLine = NSStackView(views: [nameLabel, activity])
        titleLine.distribution = .fill
        titleLine.spacing = gap
        nameLabel.setContentHuggingPriority(.init(1), for: .horizontal)
        activity.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
        detail.setContentHuggingPriority(.init(1), for: .horizontal)
        addressLine.addArrangedSubview(detail)
        addressLine.addArrangedSubview(hint)
        addressLine.distribution = .fill
        addressLine.spacing = gap
        let lines = NSStackView()
        lines.setContentHuggingPriority(.init(1), for: .horizontal)
        lines.orientation = .vertical
        lines.alignment = .leading
        lines.spacing = 2
        lines.addArrangedSubview(titleLine)
        lines.addArrangedSubview(addressLine)
        let line = NSStackView(views: [icon, lines])
        line.distribution = .fill
        line.spacing = gap
        line.translatesAutoresizingMaskIntoConstraints = false
        guard let box = contentView else { return }
        box.addSubview(line)
        let margin: CGFloat = entry == nil ? 12 : 36
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: 24),
            line.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 12),
            line.centerYAnchor.constraint(equalTo: box.centerYAnchor),
            line.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -margin),
            titleLine.widthAnchor.constraint(equalTo: lines.widthAnchor),
            addressLine.widthAnchor.constraint(equalTo: lines.widthAnchor),
            detail.widthAnchor.constraint(lessThanOrEqualTo: lines.widthAnchor),
            hint.widthAnchor.constraint(lessThanOrEqualTo: lines.widthAnchor)
        ])
    }

    func installActions(on page: HostsView) {
        guard let box = contentView else { return }
        self.page = page
        open.invoke = { [weak page, target] in
            switch target {
            case .shell(let shell): page?.connectShell(shell)
            case .host(let card): page?.connect(card)
            }
        }
        open.isBordered = false
        var descriptions = [detail.stringValue, hint.stringValue].filter { !$0.isEmpty }
        if let entry, !entry.aliases.isEmpty {
            descriptions.append(entry.configOrigin ?? entry.aliases.joined(separator: ", "))
        }
        open.toolTip = descriptions.joined(separator: "\n")
        open.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(open)
        if let entry, !entry.fromConfig || entry.canOpenConfig {
            let choices = NSMenu()
            choices.addItem(SessionAction(label("makeDefault")) { [weak page] in
                page?.launcher?.setDefault?(entry.defaultTarget,entry.hostName)
            })
            open.menu = choices
        } else if case .shell(let shell) = target, !shell.id.isEmpty {
            open.menu = page.launcher?.shellMenu(["id":shell.id,"name":shell.name,"clean":shell.clean])
        }
        NSLayoutConstraint.activate([
            open.leadingAnchor.constraint(equalTo: box.leadingAnchor), open.trailingAnchor.constraint(equalTo: box.trailingAnchor),
            open.topAnchor.constraint(equalTo: box.topAnchor), open.bottomAnchor.constraint(equalTo: box.bottomAnchor)
        ])
        if let entry, entry.fromConfig {
            let menu = open.menu ?? NSMenu()
            menu.addItem(withTitle: label("configDetails"), action: #selector(showDetails), keyEquivalent: "").target = self
            menu.addItem(withTitle: label("importHosts"), action: #selector(importHost), keyEquivalent: "").target = self
            open.menu = menu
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
            let menu = open.menu ?? NSMenu()
            for (key, action) in [("editHost", #selector(edit)), ("duplicateHost", #selector(duplicateEntry))] {
                menu.addItem(withTitle: label(key), action: action, keyEquivalent: "").target = self
            }
            if let entry, !entry.string("connectCommand").isEmpty {
                menu.addItem(withTitle: label("copyCommand"), action: #selector(copyCommand), keyEquivalent: "").target = self
            }
            menu.addItem(.separator())
            menu.addItem(withTitle: label("deleteHost"), action: #selector(remove), keyEquivalent: "").target = self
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
    func fit(width: CGFloat) {
        // The border, leading margin, icon and trailing action sit outside the text column.
        let available = width - 2 * borderWidth - 12 - 24 - gap - (entry == nil ? 12 : 36)
        let below = moke_route_below(available, detail.isHidden ? 0 : detail.intrinsicContentSize.width,
                                     hint.isHidden ? 0 : hint.intrinsicContentSize.width, gap) != 0
        guard below != (addressLine.orientation == .vertical) else { return }
        addressLine.orientation = below ? .vertical : .horizontal
        addressLine.alignment = below ? .leading : .centerY
        addressLine.spacing = below ? 1 : gap
        hint.alignment = below ? .left : .right
    }

    @objc private func showMenu(_ sender: NSButton) {
        sender.menu?.popUp(positioning: nil, at: NSPoint(x: 0, y: 0), in: sender)
    }
    @objc private func importHost() { if let entry { page?.importHosts(only: entry.string("name")) } }
    @objc private func showDetails() { if let entry { page?.describe(entry) } }
    @objc private func edit() { if let entry { page?.edit(entry) } }
    @objc private func duplicateEntry() { if let entry { page?.duplicateEntry(entry) } }
    @objc private func copyCommand() {
        guard let command = entry?["connectCommand"] as? String, !command.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(command, forType: .string)
    }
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
        open.setAccessibilityLabel([nameLabel, detail, hint, activity].map(\.stringValue)
            .filter { !$0.isEmpty }.joined(separator: ", "))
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
    private var pending: (id: UInt64, saving: Bool)?
    private var ticket: UUID?
    private var shellsPending: UInt64?
    private var shellsTicket: UUID?
    private var interrupted = false
    private weak var networkPicker: NetworkPicker?
    private var discardAlert: NSAlert?
    private var review: ((Payload?, Bool) -> Payload?)?
    private var credentials: Credentials?
    private var form: NSStackView?
    #if DEBUG
    var editorView: NSStackView? { form }
    var statusText: String { status.stringValue }
    var readingList: Bool { ticket != nil || shellsPending != nil }
    #endif
    private var formWidth: NSLayoutConstraint?
    private var footer: NSStackView?
    private let footerLine = NSBox()
    enum Destination {
        case edit(String)
        case reveal(String)
    }
    private var destination: Destination?
    private var formActions = [AnyObject]()
    private var routeCheck: (() -> Void)?
    private var edited: (() -> Void)?
    private var tools = [NSButton]()
    private let add = HostButton(label("addHost"))
    private let files = HostButton("")
    private var savedOrigin = NSPoint.zero
    private var showingPrevious = false
    private var initialLoad: UUID?
    private var showLoading = false
    private var readFailed = false
    private(set) var shells = [LocalShell]()
    private var shellsLoaded = false
    fileprivate private(set) var defaultHost: NSDictionary?
    private(set) var cards: [Payload]?
    private(set) var configured = [Payload]()
    private(set) var configError = ""
    private var savedStart: Int?
    private let savedTitle = NSTextField(labelWithString: label("myHosts"))
    private let returnButton = HostButton("")
    private var configStart: Int?
    private let configTitle = NSTextField(labelWithString: label("configuration"))
    private let configHelp = NSTextField(wrappingLabelWithString: "")
    private var represented: UInt64 = 0
    private let matchesButton = HostButton("")
    private let matchesList = NSTextField(wrappingLabelWithString: "")
    private let importButton = HostButton(label("importHosts"))
    private var importPanel: ConfigImport?
    private var filePicker: NSOpenPanel?
    private let configAction = HostButton("")
    private var showHidden = false
    private var readingDetails = false
    weak var launcher: Launcher?
    var open: ((Payload?) -> Void)?
    var openShell: ((String) -> Void)?
    var back: (() -> Void)?
    var returnToSession: ((Payload?) -> Void)?

    init(host: Host) {
        self.host = host
        super.init(frame: .zero)
        footerLine.boxType = .separator
        material = .contentBackground
        blendingMode = .withinWindow
        wantsLayer = true
        scroll.documentView = document
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        scroll.autoresizingMask = [.width, .height]
        addSubview(scroll)
        search.placeholderString = label("searchHosts")
        search.setAccessibilityLabel(label("searchHosts"))
        search.delegate = self
        heading.font = .systemFont(ofSize: 21, weight: .semibold)
        configTitle.font = .systemFont(ofSize: 16, weight: .semibold)
        savedTitle.font = configTitle.font
        returnButton.image = NSImage(systemSymbolName:"chevron.backward",accessibilityDescription:label("back"))
        returnButton.imagePosition = .imageOnly
        returnButton.isBordered = false
        returnButton.toolTip = label("back")
        returnButton.setAccessibilityLabel(label("back"))
        returnButton.keyEquivalent = "\u{1b}"
        returnButton.invoke = { [weak self] in self?.back?() }
        configHelp.textColor = .secondaryLabelColor
        configHelp.font = .systemFont(ofSize: 12)
        matchesList.font = configHelp.font
        matchesList.lineBreakMode = .byCharWrapping
        matchesList.isSelectable = true
        matchesList.isHidden = true
        matchesButton.invoke = { [weak self] in
            guard let self else { return }
            matchesList.isHidden.toggle()
            needsLayout = true
        }
        status.textColor = .secondaryLabelColor
        status.lineBreakMode = .byWordWrapping
    }
    required init?(coder: NSCoder) { fatalError() }

    fileprivate func importHosts(only: String? = nil, paths: [String] = []) {
        guard let window, filePicker == nil, importPanel == nil, form == nil, window.attachedSheet == nil else { return }
        let panel = ConfigImport(host: host, only: only, paths: paths)
        importPanel = panel
        window.beginSheet(panel)
        panel.start { [weak self] id in
            self?.importPanel = nil
            self?.reload(id.map(Destination.reveal))
        }
    }

    @objc private func importFile() {
        guard let window, filePicker == nil, importPanel == nil, form == nil, window.attachedSheet == nil else { return }
        let picker = NSOpenPanel()
        picker.allowsMultipleSelection = true
        picker.canChooseDirectories = false
        filePicker = picker
        picker.beginSheetModal(for: window) { [weak self, weak picker] response in
            guard let self, let picker, filePicker === picker else { return }
            let paths = response == .OK ? picker.urls.filter(\.isFileURL).map(\.path) : []
            // The completion can run while the file picker is still the attached sheet.
            picker.orderOut(nil)
            filePicker = nil
            guard !paths.isEmpty else { return }
            importHosts(paths: paths)
        }
    }

    func retire(finishing: Bool = false) {
        filePicker?.cancel(nil)
        filePicker = nil
        importPanel?.retire()
        importPanel = nil
        credentials?.retire()
        credentials = nil
        review = nil
        abandonRequest(keepSave: finishing)
        abandonShells()
        open = nil
        openShell = nil
        back = nil
        returnToSession = nil
        removeFromSuperview()
    }
    func suspendRequests() {
        guard review == nil else { return }
        credentials?.retire()
        interrupted = pending != nil || shellsPending != nil
        abandonRequest(keepSave: true)
        abandonShells()
    }
    func resumeRequests() {
        guard review == nil else { return }
        if interrupted { reload() }
        else { credentials?.updateAuth() }
        interrupted = false
    }
    private func abandonRequest(keepSave: Bool = false) {
        ticket = nil
        if let pending, !(keepSave && pending.saving) { host.cancel(pending.id) }
        pending = nil
    }
    private func abandonShells() {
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
        }.map { ($0, body.string("op") == "saveHost") }
        if pending == nil { ticket = nil; result(["code":"busy"]) }
    }

    func update(_ rows: [SessionRow]) {
        sessions = rows
        for group in groups { group.items.forEach { $0.status(rows) } }
    }
    // Only the presentation moves. Replace the controls and the key view
    // synchronously, even if another navigation interrupts the transition.
    private func slide(_ edge: CATransitionSubtype) {
        guard let layer else { return }
        layer.removeAnimation(forKey: kCATransition)
        guard window?.isVisible == true, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let transition = CATransition()
        transition.type = .push
        transition.subtype = edge
        transition.timingFunction = CAMediaTimingFunction(name: .easeOut)
        layer.add(transition, forKey: kCATransition)
    }

    private func reset(_ key: String) {
        if search.superview === document { savedOrigin = scroll.contentView.bounds.origin }
        initialLoad = nil
        showLoading = false
        credentials?.retire()
        credentials = nil
        review = nil
        abandonRequest()
        abandonShells()
        form = nil
        footer?.removeFromSuperview()
        footer = nil
        footerLine.removeFromSuperview()
        destination = nil
        formActions.removeAll()
        routeCheck = nil
        edited = nil
        readingDetails = false
        savedStart = nil
        configStart = nil
        formWidth = nil
        groups.removeAll()
        tools.removeAll()
        document.subviews.forEach { $0.removeFromSuperview() }
        document.scroll(.zero)
        heading.stringValue = label(key)
        status.stringValue = ""
        if key != "hosts" { document.addSubview(heading) }
        document.addSubview(status)
    }
    func refreshSource() {
        // Save and cancel both reload the list. A source notification must
        // never replace an open host draft or advance its pinned revision.
        guard importPanel == nil, form == nil || readingDetails else { return }
        reload()
    }

    func showList(add:Bool) {
        guard canRequestQuit, !deferLeaving(then:{ [weak self] in self?.showList(add:add) }) else { return }
        if form != nil { reload() }
        if add { edit(nil) }
        else {
            window?.makeFirstResponder(search)
            if !search.stringValue.isEmpty {
                search.stringValue = ""
                search.currentEditor()?.string = ""
                populate(preview:showingPrevious)
            }
            destination = nil
            savedOrigin = .zero
            restoreOrigin(.zero)
        }
    }

    private func installList() {
        if credentials != nil && cards != nil { slide(.fromLeft) }
        reset("hosts")
        showingPrevious = cards != nil
        if showingPrevious { populate(preview:true) }
        document.addSubview(search)
        document.addSubview(returnButton)
        add.invoke = { [weak self] in self?.edit(nil) }
        add.bezelColor = .controlAccentColor
        add.isEnabled = false
        let networks = HostButton(label("networks")) { [weak self] in
            guard let self, let window else { return }
            NetworkSheet(host).present(on: window, finished: { [weak self] in self?.refreshSource() })
        }
        files.isEnabled = false
        files.image = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: label("importFile"))
        files.toolTip = label("importFile")
        files.sizeToFit()
        files.invoke = { [weak self] in
            guard let self else { return }
            let menu = NSMenu()
            menu.addItem(withTitle: label("importFile"), action: #selector(self.importFile), keyEquivalent: "").target = self
            menu.popUp(positioning: nil, at: .zero, in: files)
        }
        tools = [networks,add,files]
        tools.forEach { document.addSubview($0) }
        needsLayout = true
        window?.makeFirstResponder(search)
        if showingPrevious { restoreOrigin(savedOrigin) }
    }

    private func restoreOrigin(_ origin:NSPoint) {
        layoutSubtreeIfNeeded()
        let clip = scroll.contentView
        let rect = NSRect(origin:origin,size:clip.bounds.size)
        clip.scroll(to:clip.constrainBoundsRect(rect).origin)
        scroll.reflectScrolledClipView(clip)
    }

    func reload(_ target: Destination? = nil) {
        if search.superview !== document { installList() }
        // A source change can supersede a pending read. Keep the destination
        // until a fresh list arrives or the user navigates elsewhere.
        if let target { destination = target }
        abandonShells()
        if cards == nil && initialLoad == nil {
            let token = UUID()
            initialLoad = token
            DispatchQueue.main.asyncAfter(deadline:.now()+1) { [weak self] in
                guard let self, initialLoad == token, superview != nil, form == nil,
                      groups.isEmpty, status.stringValue.isEmpty else { return }
                showLoading = true
                status.stringValue = label("loading")
                needsLayout = true
            }
        }
        let shellToken = UUID()
        shellsTicket = shellToken
        shellsPending = host.send(["op": "shells"]) { [weak self] reply in
            guard let self, self.superview != nil, self.shellsTicket == shellToken else { return }
            self.shellsTicket = nil
            self.shellsPending = nil
            let previous = self.shells
            self.shellsLoaded = true
            if reply.ok, let items = reply.data["items"] as? [Payload] {
                let defaultID = reply.data.string("default")
                self.shells = items.compactMap { item in
                    let id = item.string("id")
                    let name = item.string("name")
                    guard !id.isEmpty, !name.isEmpty else { return nil }
                    return LocalShell(id: id, name: name, command: item.string("command"), isDefault: id == defaultID, clean: item["clean"] as? Bool == true)
                }
            }
            if self.form == nil && self.cards != nil && self.ticket == nil && !self.readFailed &&
                (previous != self.shells || self.groups.isEmpty) { self.populate(preview:self.showingPrevious) }
        }
        send(["op":"hosts"]) { [weak self] reply in
            guard let self else { return }
            files.isEnabled = true
            guard reply.ok, let saved = reply.data["hosts"] as? [Payload], saved.allSatisfy(\.isSavedHost) else {
                initialLoad = nil
                readFailed = true
                status.stringValue = hostError(reply.string("code"), defaultKey: "read")
                add.title = label("retry")
                add.invoke = { [weak self] in self?.reload() }
                add.isEnabled = true
                add.sizeToFit()
                needsLayout = true
                return
            }
            add.title = label("addHost")
            add.invoke = { [weak self] in self?.edit(nil) }
            add.sizeToFit()
            add.isEnabled = true
            showingPrevious = false
            readFailed = false
            if shellsLoaded { initialLoad = nil }
            launcher?.receiveHosts(reply.data)
            defaultHost = reply.data["default"] as? NSDictionary
            cards = saved
            configured = []
            represented = reply.data.number("represented")
            configError = reply.data.string("configError")
            if configError.isEmpty, let raw = reply.data["config"] {
                if let list = raw as? [Payload], list.allSatisfy(\.isConfigHost) {
                    configured = list
                } else { configError = "read" }
            }
            let target = destination
            destination = nil
            if case .edit(let id) = target, let card = saved.first(where: { $0.string("id") == id }) {
                edit(card)
                return
            }
            returnToSession = nil
            switch target {
            case .edit:
                populate()
                status.stringValue = label("deletedHost")
                needsLayout = true
            case .reveal(let id): populate(revealing: id)
            case nil: populate()
            }
        }
    }
    func controlTextDidChange(_ obj: Notification) {
        if form == nil && cards != nil { populate(preview:showingPrevious) }
        else if form != nil {
            routeCheck?()
            edited?()
        }
    }
    private func clearList() {
        savedStart = nil
        configStart = nil
        [savedTitle, configTitle, configHelp, configAction, importButton, matchesButton, matchesList]
            .forEach { $0.removeFromSuperview() }
        groups.forEach { group in
            group.heading.removeFromSuperview()
            group.items.forEach { $0.removeFromSuperview() }
        }
        groups.removeAll()
    }
    private func populate(preview: Bool = false, revealing id: String? = nil) {
        guard let cards else { return }
        let origin = scroll.contentView.bounds.origin
        let button = window?.firstResponder as? NSButton
        let focused = button.flatMap { button in
            groups.lazy.flatMap(\.items).first { button.isDescendant(of:$0) }?.focusID
        }
        defer {
            if let id, let card = groups.lazy.flatMap(\.items).first(where: { $0.focusID == "saved/" + id }) {
                layoutSubtreeIfNeeded()
                card.reveal()
            } else {
                if let button, let focused, !preview,
                   let card = groups.lazy.flatMap(\.items).first(where:{ $0.focusID == focused }),
                   let replacement = card.correspondingButton(button) {
                    window?.makeFirstResponder(replacement)
                }
                restoreOrigin(origin)
            }
        }
        clearList()
        var needle = search.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        func matches(_ card: Payload) -> Bool {
            let fields = [card.hostName, card.endpoint, card.string("group"), card.string("file")] + card.aliases
            return needle.isEmpty || fields.contains { $0.localizedCaseInsensitiveContains(needle) }
        }
        if let id, let card = cards.first(where: { $0.string("id") == id }), !matches(card) {
            needle = ""
            search.stringValue = ""
            search.currentEditor()?.string = ""
        }
        func append(_ name: String, _ entries: [CardTarget], section:Bool = false) {
            let title = NSTextField(labelWithString: name)
            title.font = section ? configTitle.font : .systemFont(ofSize:13,weight:.medium)
            title.textColor = section ? .labelColor : .secondaryLabelColor
            title.isHidden = name.isEmpty
            title.lineBreakMode = .byTruncatingTail
            document.addSubview(title)
            let items = entries.map { HostCard($0, page: self) }
            items.forEach { document.addSubview($0); $0.status(sessions) }
            groups.append((title,items))
        }
        let localItems: [LocalShell] = !shells.isEmpty ? shells :
            (shellsLoaded ? [LocalShell(id: "", name: label("shell"), command: "", isDefault: true, clean: false)] : [])
        let matchedShells = localItems.filter {
            needle.isEmpty || $0.name.localizedCaseInsensitiveContains(needle) ||
                $0.command.localizedCaseInsensitiveContains(needle)
        }
        if !matchedShells.isEmpty {
            append(label("local"), matchedShells.map { .shell($0) },section:true)
        }
        let saved = cards.filter { matches($0) }
        if !saved.isEmpty {
            savedStart = groups.count
            document.addSubview(savedTitle)
        }
        let grouped = Dictionary(grouping: saved) { $0.string("group") }
        var seen = Set<String>()
        for card in saved {
            let group = card.string("group")
            if seen.insert(group).inserted {
                let title = group.isEmpty && grouped.count > 1 ? label("ungrouped") : group
                append(title, (grouped[group] ?? []).map { .host($0) })
            }
        }
        let hidden = configured.filter { $0["hidden"] as? Bool == true }.count
        let visible = configured.filter {
            (showHidden || !needle.isEmpty || $0["hidden"] as? Bool != true) && matches($0)
        }
        if !configError.isEmpty || !visible.isEmpty || (needle.isEmpty && (hidden > 0 || represented > 0)) {
            configStart = groups.count
            document.addSubview(configTitle)
            document.addSubview(configHelp)
            configHelp.stringValue = configError.isEmpty ? label("configReadOnly") :
                hostError("config." + configError, defaultKey: "config.read")
            // Preserve the source order, including noncontiguous file groups.
            var start = visible.startIndex
            while start < visible.endIndex {
                let source = visible[start]
                var end = start + 1
                while end < visible.endIndex && visible[end].string("file") == source.string("file") &&
                      visible[end].string("group") == source.string("group") { end += 1 }
                let title = source["system"] as? Bool == true ? label("systemConfig") : source.string("group")
                append(title, visible[start..<end].map { .host($0) })
                start = end
            }
        }
        if readFailed { status.stringValue = hostError("read") }
        else if configStart != nil || !groups.isEmpty { status.stringValue = "" }
        else if !shellsLoaded { status.stringValue = showLoading ? label("loading") : "" }
        else { status.stringValue = label(needle.isEmpty ? "noHosts" : "noMatch") }
        needsLayout = true
        // A returning editor may render the old rows, but only a live
        // catalog gets buttons, menus and import actions.
        guard !preview else { return }
        for group in groups { group.items.forEach { $0.installActions(on: self) } }
        if configStart != nil {
            if !configError.isEmpty {
                configAction.title = label("retry")
                configAction.invoke = { [weak self] in self?.reload() }
                document.addSubview(configAction)
            } else {
                importButton.invoke = { [weak self] in self?.importHosts() }
                document.addSubview(importButton)
                if represented > 0 && needle.isEmpty {
                    matchesButton.title = String(format: label(represented == 1 ? "configMatch" : "configMatches"), represented)
                    matchesButton.sizeToFit()
                    matchesList.stringValue = saved.filter { !$0.aliases.isEmpty }.map {
                        $0.aliases.joined(separator: ", ") + "  →  " + $0.hostName
                    }.joined(separator: "\n")
                    document.addSubview(matchesButton)
                    document.addSubview(matchesList)
                }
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
        }
    }

    fileprivate func connectShell(_ shell: LocalShell) {
        guard ticket == nil else { return }
        openShell?(shell.id)
    }

    fileprivate func connect(_ entry: Payload?) {
        guard ticket == nil else { return }
        if let entry, entry.fromConfig, !entry.canOpenConfig {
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
        let notice = entry.string("localSshNotice")
        if !notice.isEmpty { lines.append(notice) }
        else if entry.string("mode") != "native" {
            lines.append(label(entry.canOpenConfig ? "localExplanation" : "blockedExplanation"))
            if !entry.configReason.isEmpty { lines.append(entry.configReason) }
        }
        let text = NSTextField(wrappingLabelWithString: lines.joined(separator:"\n"))
        text.lineBreakMode = .byCharWrapping
        text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        text.isSelectable = true
        let back = HostButton(label("back")) { [weak self] in self?.reload() }
        back.keyEquivalent = "\u{1b}"
        let actions = NSStackView(views:[back])
        if entry.canOpenConfig {
            actions.addArrangedSubview(HostButton(label("connect")) { [weak self] in self?.connect(entry) })
        }
        let stack = NSStackView(views:[text,actions])
        stack.orientation = .vertical
        stack.spacing = 20
        text.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        installForm(stack)
        window?.makeFirstResponder(back)
    }

    var canRequestQuit: Bool {
        (form == nil || ticket == nil) && discardAlert == nil &&
            importPanel == nil && filePicker == nil && networkPicker?.presenting != true && window?.attachedSheet == nil
    }

    func deferLeaving(cancelled: (() -> Void)? = nil, then action: @escaping () -> Void) -> Bool {
        guard let review else { return false }
        guard canRequestQuit, let window else {
            cancelled?()
            return true
        }
        guard review(nil, false)?["ask"] as? Bool != false else { return false }
        let alert = NSAlert()
        alert.messageText = label("discardHost")
        let keep = alert.addButton(withTitle: label("keepEditing"))
        keep.keyEquivalent = "\u{1b}"
        alert.window.initialFirstResponder = keep
        alert.addButton(withTitle: label("discard")).hasDestructiveAction = true
        discardAlert = alert
        alert.beginSheetModal(for: window) { [weak self, weak credentials] response in
            self?.discardAlert = nil
            guard let self, let credentials, self.credentials === credentials,
                  response == .alertSecondButtonReturn else { cancelled?(); return }
            self.reload()
            action()
        }
        return true
    }

    private func cancelHost() {
        guard canRequestQuit, review?(nil, true)?["ask"] as? Bool != true else { return }
        if let returnToSession {
            review = nil
            returnToSession(nil)
        } else { reload() }
    }

    override func cancelOperation(_ sender: Any?) {
        if let credentials, credentials.editingKey { credentials.cancelEditor() }
        else if form != nil { cancelHost() }
        else if search.stringValue.isEmpty { back?() }
        else { search.stringValue = ""; populate() }
    }

    func edit(_ entry: Payload?) {
        let editable: Bool = {
            guard let entry else { return true }
            if entry.isTelnet { return entry.string("auth") == "none" }
            return ["password", "key", "agent"].contains(entry.string("auth"))
        }()
        guard editable else { status.stringValue = hostError("unsupported"); needsLayout = true; return }
        if form == nil { slide(.fromRight) }
        reset(entry == nil ? "addHost" : "editHost")

        @MainActor final class ActionBox: NSObject {
            let run: () -> Void
            init(_ run: @escaping () -> Void) { self.run = run }
            @objc func fire() { run() }
        }
        func bindAction(_ control: NSControl, _ run: @escaping () -> Void) {
            let box = ActionBox(run)
            formActions.append(box)
            control.target = box
            control.action = #selector(ActionBox.fire)
        }
        func field(_ key: String, _ value: String, placeholder: String? = nil) -> NSTextField {
            let field = NSTextField(string: value)
            field.placeholderString = placeholder
            field.setAccessibilityLabel(label(key))
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.cell?.isScrollable = true
            return field
        }
        func makeGrid(_ rows: [(String, NSView)]) -> NSGridView {
            let grid = NSGridView(views: rows.map { [NSTextField(labelWithString: label($0.0)), $0.1] })
            HostFormLayout.align(grid)
            return grid
        }

        let draft = HostDraft(entry)
        let name = field("hostName", entry?.string("name") ?? "")
        let group = field("group", entry?.string("group") ?? "")
        let proto = NSSegmentedControl(labels: ["SSH", "mosh", "Telnet"], trackingMode: .selectOne, target: nil, action: nil)
        proto.setAccessibilityLabel(label("protocol"))
        proto.selectedSegment = switch entry?.string("protocol") {
        case "telnet": 2
        case "mosh": 1
        default: 0
        }
        let user = field("user", entry?.string("user") ?? "")
        let address = field("address", entry?.string("address") ?? "")
        let port = field("port", entry.map { String($0.number("port")) } ?? "22")

        let telnetWarning = NSTextField(wrappingLabelWithString: label("telnetWarning"))
        telnetWarning.textColor = .secondaryLabelColor
        telnetWarning.font = .systemFont(ofSize: 12)
        telnetWarning.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let moshJumpNote = NSTextField(wrappingLabelWithString: label("moshJump"))
        moshJumpNote.textColor = .secondaryLabelColor
        moshJumpNote.font = .systemFont(ofSize: 12)
        moshJumpNote.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let command = field("startupCommand", entry?.string("startupCommand") ?? "")
        let tmux = NSButton(checkboxWithTitle: label("tmuxOption"), target: self, action: #selector(toggleMultiplexer(_:)))
        tmux.state = entry?["tmux"] as? Bool == true ? .on : .off
        tmux.cell?.representedObject = command
        toggleMultiplexer(tmux)

        let charset = NSPopUpButton()
        charset.setAccessibilityLabel(label("telnetCharset"))
        for (title, code) in [("UTF-8", "UTF_8"), ("GB18030 / GBK", "GB18030")] {
            charset.addItem(withTitle: title)
            charset.lastItem?.representedObject = code
        }
        charset.selectItem(at: entry?.string("telnetCharset") == "GB18030" ? 1 : 0)

        let backspace = NSPopUpButton()
        backspace.setAccessibilityLabel(label("telnetBackspace"))
        for (title, code) in [(label("telnetDel"), "DEL"), (label("telnetCtrlH"), "CTRL_H")] {
            backspace.addItem(withTitle: title)
            backspace.lastItem?.representedObject = code
        }
        backspace.selectItem(at: entry?.string("telnetBackspace") == "CTRL_H" ? 1 : 0)

        let loginScroll = NSScrollView()
        loginScroll.borderType = .bezelBorder
        loginScroll.hasVerticalScroller = true
        loginScroll.autohidesScrollers = true
        loginScroll.drawsBackground = true
        loginScroll.translatesAutoresizingMaskIntoConstraints = false
        loginScroll.heightAnchor.constraint(equalToConstant: 72).isActive = true
        let loginText = NSTextView()
        loginText.isRichText = false
        loginText.importsGraphics = false
        loginText.usesFontPanel = false
        loginText.usesFindPanel = false
        loginText.isAutomaticQuoteSubstitutionEnabled = false
        loginText.isAutomaticDashSubstitutionEnabled = false
        loginText.isAutomaticTextReplacementEnabled = false
        loginText.isAutomaticSpellingCorrectionEnabled = false
        loginText.isContinuousSpellCheckingEnabled = false
        loginText.font = .systemFont(ofSize: 13)
        loginText.isVerticallyResizable = true
        loginText.isHorizontallyResizable = false
        loginText.autoresizingMask = [.width]
        loginText.textContainer?.widthTracksTextView = true
        loginText.setAccessibilityLabel(label("loginCommand"))
        loginText.string = entry?.string("loginCommand") ?? ""
        loginScroll.documentView = loginText

        let forwards = field("forwardPorts", entry?.string("forwardPorts") ?? "", placeholder: "5173, 8080")
        for watched in [user, address, port, forwards] { watched.delegate = self }

        let basicGrid = makeGrid([("hostName", name), ("group", group), ("protocol", proto),
                                  ("user", user), ("address", address), ("port", port)])
        let sshOptionsGrid = makeGrid([("multiplexer", tmux), ("startupCommand", command), ("forwardPorts", forwards)])
        let telnetOptionsGrid = makeGrid([("telnetCharset", charset), ("telnetBackspace", backspace)])
        let loginGrid = makeGrid([("loginCommand", loginScroll)])
        // A scroll view has no text baseline. Align its label with the first line.
        loginGrid.rowAlignment = .none
        loginGrid.yPlacement = .top

        let conflictBox = NSStackView()
        conflictBox.orientation = .vertical
        conflictBox.alignment = .leading
        conflictBox.spacing = 8
        let warning = HostFormLayout.accessory(conflictBox)
        warning.isHidden = true

        let save = HostButton(label("save"))
        let dial = HostButton(label("saveConnect"))
        dial.keyEquivalent = "\r"
        let cancel = HostButton(label("cancel")) { [weak self] in self?.cancelHost() }
        cancel.keyEquivalent = "\u{1b}"
        let actions = NSStackView(views: [cancel, save, dial])
        let note = NSTextField(wrappingLabelWithString: label("storage"))
        note.textColor = .secondaryLabelColor
        note.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let credentials = Credentials(host: host, draft: entry, candidates: cards ?? [])
        self.credentials = credentials
        let networks = NetworkPicker(host: host, draft: entry, address: address)
        networkPicker = networks
        networks.changed = { [weak self] in
            self?.edited?()
            self?.routeCheck?()
            self?.needsLayout = true
        }
        var fields: [NSView] = [basicGrid, telnetWarning]
        if let origin = entry?.configOrigin {
            let source = NSTextField(wrappingLabelWithString: origin)
            source.font = .systemFont(ofSize: 12)
            source.textColor = .secondaryLabelColor
            source.isSelectable = true
            source.lineBreakMode = .byCharWrapping
            fields.append(source)
        }
        let basic = HostFormLayout.section("hostSection", fields)
        let accessTitle = NSTextField(labelWithString: label("hostAccess"))
        let access = HostFormLayout.section(accessTitle, [credentials, networks, moshJumpNote])
        let session = HostFormLayout.section("hostSession", [sshOptionsGrid, telnetOptionsGrid, loginGrid])
        note.font = .systemFont(ofSize: 12)
        let storage = HostFormLayout.accessory(note)
        footer = actions
        addSubview(footerLine)
        addSubview(actions)
        let stack = NSStackView(views: [warning, basic, access, session, storage])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        for row in stack.arrangedSubviews {
            row.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        installForm(stack)

        let textFields = [name, group, user, address, port, command, forwards]
        let isTelnet = { proto.selectedSegment == 2 }
        let isMosh = { proto.selectedSegment == 1 }
        draft.wasTelnet = isTelnet()

        let updateSubmitButtons: () -> Void = { [weak self, weak credentials, weak save, weak dial, weak actions, weak storage] in
            guard let self, let credentials, self.credentials === credentials else { return }
            networks.viaJump = credentials.hasJumpHost
            let editingKey = credentials.editingKey
            actions?.isHidden = editingKey
            storage?.isHidden = editingKey
            moshJumpNote.isHidden = !(isMosh() && credentials.hasJumpHost)
            let allowed = !draft.blocked && credentials.canSubmit && self.ticket == nil
            save?.isEnabled = allowed
            dial?.isEnabled = allowed
            self.needsLayout = true
        }

        let invalid = NSTextField(wrappingLabelWithString: "")
        invalid.font = .systemFont(ofSize: 12)
        invalid.textColor = .systemRed
        invalid.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        // What the field that is told about holds now, nil out of sight, and what was wrong in it.
        var refused: (value: () -> String?, wrong: String?)?
        func clearValidation() {
            refused = nil
            for grid in [basicGrid, sshOptionsGrid] {
                if let row = grid.cell(for: invalid)?.row {
                    grid.removeRow(at: grid.index(of: row))
                }
            }
            // A grid keeps the view of a row that it removes.
            invalid.removeFromSuperview()
        }
        func reveal(_ code: String, _ field: NSTextField, in grid: NSGridView) {
            guard let row = grid.cell(for: field)?.row else { return }
            invalid.stringValue = hostError(code)
            let value = { [weak field] in
                (field === user || field === forwards) && isTelnet() ? nil : field?.stringValue
            }
            refused = (value, value())
            grid.insertRow(at: grid.index(of: row) + 1, with: [NSGridCell.emptyContentView, invalid])
            field.window?.makeFirstResponder(field)
            grid.window?.contentView?.layoutSubtreeIfNeeded()
            grid.scrollToVisible(field.frame.union(invalid.frame).insetBy(dx: 0, dy: -6))
        }
        func about(_ code: String) -> (() -> String?)? {
            switch code {
            case "selectKey", "keyMissing": { [weak credentials] in credentials?.refusedKey }
            case "selectJump", "jumpMissing", "jumpCycle", "jumpChain", "jumpUnsupported", "jumpKeyMissing":
                { [weak credentials] in credentials?.selectedJumpID }
            case "networkMissing", "CONTROL_CHANGED":
                credentials.hasJumpHost ? { [weak credentials] in credentials?.selectedJumpID } :
                    { [weak credentials, weak networks] in credentials?.hasJumpHost == true ? nil : networks?.id }
            default: nil
            }
        }
        // An error goes once its field has another value or is out of sight. Another field says
        // nothing about it, and neither does a list that was read again.
        edited = { [weak self] in
            guard let now = refused, now.value() != now.wrong else { return }
            clearValidation()
            self?.status.stringValue = ""
            self?.needsLayout = true
        }

        let showProtocolFields: (Bool) -> Void = { [weak self] telnet in
            accessTitle.stringValue = label(telnet ? "hostRoute" : "hostAccess")
            // An error can stand above it.
            basicGrid.cell(for: user)?.row?.isHidden = telnet
            telnetWarning.isHidden = !telnet
            sshOptionsGrid.isHidden = telnet
            telnetOptionsGrid.isHidden = !telnet
            self?.edited?()
        }

        let updateProtocolLayout: (Bool) -> Void = { [weak self, weak credentials] switched in
            guard let self, let credentials, self.credentials === credentials else { return }
            let telnet = isTelnet()
            if switched {
                let raw = port.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                if let next = switchedPort(raw, fromTelnet: draft.wasTelnet, toTelnet: telnet) {
                    port.stringValue = String(next)
                }
                draft.wasTelnet = telnet
            }
            showProtocolFields(telnet)
            credentials.setTelnet(telnet)
            updateSubmitButtons()
            self.needsLayout = true
        }

        routeCheck = { [weak credentials] in
            guard let credentials, let base = draft.base else { return }
            let same = (credentials.hasJumpHost || networks.id == base.string("networkId")) &&
                user.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == base.string("user") &&
                address.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == base.string("address") &&
                port.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == String(base.number("port"))
            credentials.setRouteMatches(same)
        }

        bindAction(proto) { updateProtocolLayout(true) }
        credentials.changed = { [weak self] in
            guard let self else { return }
            self.edited?()
            self.routeCheck?()
            updateSubmitButtons()
        }
        updateProtocolLayout(false)

        let setFormEnabled: (Bool) -> Void = { [weak self, weak credentials, weak save, weak dial] enabled in
            guard let self, let credentials, let save, let dial else { return }
            credentials.setSaving(!enabled)
            networks.setSaving(!enabled)
            proto.isEnabled = enabled
            textFields.forEach { $0.isEnabled = enabled }
            tmux.isEnabled = enabled
            charset.isEnabled = enabled
            backspace.isEnabled = enabled
            loginText.isEditable = enabled
            if enabled { self.toggleMultiplexer(tmux) }
            save.isEnabled = enabled && !draft.blocked && credentials.canSubmit
            dial.isEnabled = enabled && !draft.blocked && credentials.canSubmit
        }

        review = { [weak self, weak credentials] latest, cancel in
            guard let self, let credentials else { return nil }
            var raw: Payload = [
                "name": name.stringValue, "group": group.stringValue, "user": user.stringValue,
                "protocol": isTelnet() ? "telnet" : isMosh() ? "mosh" : "ssh",
                "address": address.stringValue, "port": port.stringValue, "networkId": networks.id,
                "tmux": tmux.state == .on, "startupCommand": command.stringValue,
                "loginCommand": loginText.string, "forwardPorts": forwards.stringValue,
                "telnetCharset": charset.indexOfSelectedItem == 1 ? "GB18030" : "UTF_8",
                "telnetBackspace": backspace.indexOfSelectedItem == 1 ? "CTRL_H" : "DEL"
            ]
            credentials.snapshot(into: &raw, candidates: self.cards ?? [])
            var saved = latest
            if let latest { saved?["keyName"] = credentials.keyName(latest.string("keyId")) }
            return draft.review(raw, saved, cancel)
        }

        let keep: (Payload?) -> Void = { [weak self, weak credentials] latest in
            guard let self, let credentials, self.credentials === credentials,
                  let result = self.review?(latest, false), let values = result["merged"] as? Payload else { return }
            draft.base = latest
            networks.rebase(values.string("networkId"))
            draft.blocked = false
            self.heading.stringValue = label(latest == nil ? "addHost" : "editHost")
            name.stringValue = values.string("name")
            group.stringValue = values.string("group")
            user.stringValue = values.string("user")
            address.stringValue = values.string("address")
            port.stringValue = values.string("port")
            proto.selectedSegment = values.isTelnet ? 2 : values.string("protocol") == "mosh" ? 1 : 0
            draft.wasTelnet = values.isTelnet
            tmux.state = values["tmux"] as? Bool == true ? .on : .off
            command.stringValue = values.string("startupCommand")
            self.toggleMultiplexer(tmux)
            loginText.string = values.string("loginCommand")
            forwards.stringValue = values.string("forwardPorts")
            charset.selectItem(at: values.string("telnetCharset") == "GB18030" ? 1 : 0)
            backspace.selectItem(at: values.string("telnetBackspace") == "CTRL_H" ? 1 : 0)
            showProtocolFields(values.isTelnet)
            let reset = result["resetPassword"] as? Bool == true
            self.routeCheck?()
            credentials.rebase(latest, values: values, candidates: self.cards ?? [], resetPassword: reset)
            clearConflict()
            if result["promptPassword"] as? Bool == true { credentials.promptPassword() }
            updateSubmitButtons()
        }

        func clearConflict() {
            conflictBox.arrangedSubviews.forEach { $0.removeFromSuperview() }
            warning.isHidden = true
        }

        func showConflictWarning(_ code: String) {
            clearConflict()
            document.scroll(.zero)
            draft.blocked = draft.blocked || code == "conflict" || code == "missing"
            let msg = NSTextField(wrappingLabelWithString: hostError(code, defaultKey: "write"))
            msg.textColor = .systemRed
            msg.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            let refresh = HostButton(label("retry")) { [weak self, weak credentials] in
                guard let self, let credentials, self.credentials === credentials, self.ticket == nil else { return }
                setFormEnabled(false)
                self.send(["op": "hosts"]) { [weak self, weak credentials] reply in
                    guard let self, let credentials, self.credentials === credentials else { return }
                    setFormEnabled(true)
                    guard reply.ok, let saved = reply.data["hosts"] as? [Payload], saved.allSatisfy(\.isSavedHost) else {
                        showConflictWarning(reply.string("code").isEmpty ? "read" : reply.string("code"))
                        return
                    }
                    self.cards = saved
                    // Keep the old jump in the form until the user chooses a new base.
                    guard let base = draft.base else {
                        guard let change = self.review?(nil, false) else { showConflictWarning("read"); return }
                        credentials.refreshJumpCandidates(saved, resetPassword: change["resetPassword"] as? Bool == true)
                        if change["promptPassword"] as? Bool == true { credentials.promptPassword() }
                        draft.blocked = false
                        clearConflict()
                        updateSubmitButtons()
                        return
                    }
                    guard let latest = saved.first(where: { $0.string("id") == base.string("id") }) else {
                        clearConflict()
                        draft.blocked = true
                        conflictBox.addArrangedSubview(NSTextField(wrappingLabelWithString: label("deletedHost")))
                        conflictBox.addArrangedSubview(HostButton(label("importNew")) { keep(nil) })
                        warning.isHidden = false
                        updateSubmitButtons()
                        return
                    }
                    guard let comparison = self.review?(latest, false) else { showConflictWarning("read"); return }
                    clearConflict()
                    draft.blocked = true
                    let title = NSTextField(labelWithString: label("latestHost"))
                    title.font = .systemFont(ofSize: 13, weight: .semibold)
                    let details = NSTextField(wrappingLabelWithString: comparison.string("summary"))
                    details.font = .systemFont(ofSize: 12)
                    details.textColor = .secondaryLabelColor
                    details.isSelectable = true
                    details.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
                    let useSaved = HostButton(label("loadSaved")) { [weak self] in
                        self?.edit(latest)
                    }
                    let keepDraft = HostButton(label("keepDraft")) { keep(latest) }
                    let choices = NSStackView(views: [useSaved, keepDraft])
                    choices.spacing = 8
                    [title, details, choices].forEach { conflictBox.addArrangedSubview($0) }
                    details.widthAnchor.constraint(equalTo: conflictBox.widthAnchor).isActive = true
                    warning.isHidden = false
                    updateSubmitButtons()
                }
            }
            conflictBox.addArrangedSubview(msg)
            conflictBox.addArrangedSubview(refresh)
            msg.widthAnchor.constraint(equalTo: conflictBox.widthAnchor).isActive = true
            warning.isHidden = false
            updateSubmitButtons()
        }

        let submit: (Bool) -> Void = { [weak self, weak credentials] connect in
            guard let self, let credentials, self.credentials === credentials, self.ticket == nil, !draft.blocked else { return }
            self.status.stringValue = ""
            clearConflict()
            clearValidation()
            let trimmedAddress = address.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmedAddress.isEmpty {
                reveal("address", address, in: basicGrid)
                return
            }
            let telnet = isTelnet()
            if !telnet && user.stringValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                reveal("user", user, in: basicGrid)
                return
            }
            let trimmedPort = port.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let parsedPort = Int(trimmedPort), (1...65535).contains(parsedPort) else {
                reveal("port", port, in: basicGrid)
                return
            }
            var request = draft.base?.reference ?? [:]
            request["op"] = "saveHost"
            request["protocol"] = telnet ? "telnet" : (isMosh() ? "mosh" : "ssh")
            request["name"] = name.stringValue
            request["group"] = group.stringValue
            request["user"] = telnet ? "" : user.stringValue
            request["address"] = address.stringValue
            request["networkId"] = networks.id
            request["port"] = parsedPort
            request["loginCommand"] = loginText.string
            request["telnetCharset"] = (charset.selectedItem?.representedObject as? String) ?? "UTF_8"
            request["telnetBackspace"] = (backspace.selectedItem?.representedObject as? String) ?? "DEL"
            if telnet {
                request["tmux"] = false
            } else {
                request["startupCommand"] = command.stringValue
                request["tmux"] = tmux.state == .on
                request["forwardPorts"] = forwards.stringValue
            }
            guard credentials.apply(to: &request) else { return }
            setFormEnabled(false)
            self.send(request) { [weak self, weak credentials] reply in
                guard let self, let credentials, self.credentials === credentials else { return }
                if reply.ok && reply.data.isSavedHost {
                    if connect { self.launcher?.refresh(); self.review = nil; self.open?(reply.data) }
                    else if let finish = self.returnToSession { self.review = nil; finish(reply.data) }
                    else { self.reload(draft.base == nil ? .reveal(reply.data.string("id")) : nil) }
                } else {
                    setFormEnabled(true)
                    let code = reply.string("code")
                    switch code {
                    case "conflict", "missing", "read", "write": showConflictWarning(code)
                    case "forwardPorts": reveal(code, forwards, in: sshOptionsGrid)
                    case "address": reveal(code, address, in: basicGrid)
                    case "user": reveal(code, user, in: basicGrid)
                    case "port": reveal(code, port, in: basicGrid)
                    default:
                        refused = about(code).map { ($0, $0()) }
                        self.status.stringValue = hostError(code, defaultKey: "write")
                        self.needsLayout = true
                    }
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

    fileprivate func duplicateEntry(_ entry: Payload) {
        guard ticket == nil, !entry.fromConfig else { return }
        var request = entry.reference
        request["op"] = "duplicateHost"
        send(request) { [weak self] reply in
            guard let self else { return }
            if reply.ok { reload() }
            else {
                status.stringValue = hostError(reply.string("code"), defaultKey: "write")
                needsLayout = true
            }
        }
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
    private var formLimit: CGFloat { credentials == nil ? 480 : HostFormLayout.width }

    private func installForm(_ view: NSStackView) {
        form = view
        view.translatesAutoresizingMaskIntoConstraints = false
        document.addSubview(view)
        formWidth = view.widthAnchor.constraint(equalToConstant: min(formLimit, max(0, scroll.contentSize.width - 32)))
        formWidth?.isActive = true
        view.centerXAnchor.constraint(equalTo: document.centerXAnchor).isActive = true
        view.topAnchor.constraint(equalTo: document.topAnchor, constant: 78).isActive = true
        needsLayout = true
    }

    override func layout() {
        super.layout()
        if let footer, !footer.isHidden {
            let size = footer.fittingSize
            let right = min(bounds.width - 16, floor((bounds.width + formLimit) / 2))
            footer.frame = NSRect(x: max(0, right - size.width), y: 12, width: size.width, height: size.height)
            let top = size.height + 24
            footerLine.frame = NSRect(x: 0, y: top - 2, width: bounds.width, height: 5)
            footerLine.isHidden = false
            scroll.frame = NSRect(x: 0, y: top + 1, width: bounds.width, height: max(0, bounds.height - top - 1))
        } else {
            footerLine.isHidden = true
            scroll.frame = bounds
        }
        let width = scroll.contentSize.width
        let inset: CGFloat = width < 632 ? 16 : 32
        let available = max(0, width - 2 * inset)
        let columns = max(1, min(3, Int((available + 8) / 288)))
        let cardWidth = floor((available + 8) / CGFloat(columns) - 8)
        var y: CGFloat = 24
        heading.frame = NSRect(x: inset, y: y, width: available, height: 30)
        if let form {
            let w = min(formLimit, available)
            formWidth?.constant = w
            heading.frame = NSRect(x: (width - w) / 2, y: y, width: w, height: 30)
            form.layoutSubtreeIfNeeded()
            y = 78 + form.fittingSize.height + 14
        } else {
            var right = width - inset
            for item in tools.reversed() {
                right -= item.frame.width
                item.frame.origin = NSPoint(x: right, y: y+2)
                right -= 8
            }
            returnButton.frame = NSRect(x:inset-4,y:y+1,width:28,height:28)
            let start = returnButton.frame.maxX + 8
            let inline = right - start >= 160
            if !inline { y += 40 }
            search.frame = NSRect(x:inline ? start : inset, y:y+2, width:inline ? right-start : available, height:26)
            y += 44
        }
        if !status.stringValue.isEmpty {
            let limit = min(formLimit, available)
            let (offset, span) = credentials == nil ? (0, limit) : HostFormLayout.inputFrame(in: limit)
            let sx = form == nil ? inset : (width - limit) / 2 + offset
            let sw = form == nil ? available : span
            status.frame = NSRect(x: sx, y: y, width: sw, height: 40)
            y += 48
        } else { status.frame = .zero }
        var col = 0
        var bottom = y
        for index in 0...groups.count {
            if index == savedStart {
                savedTitle.frame = NSRect(x:inset,y:bottom,width:available,height:22)
                bottom += 28
                y = bottom
                col = 0
            }
            if index == configStart {
                y = bottom
                col = 0
                let actionWidth = configAction.superview == nil ? 0 : configAction.frame.width
                let importWidth = importButton.superview == nil ? 0 : importButton.frame.width + (actionWidth > 0 ? 8 : 0)
                let titleWidth = configTitle.intrinsicContentSize.width
                configTitle.frame = NSRect(x: inset, y: y + 4, width: titleWidth, height: 22)
                let actions = actionWidth + importWidth
                if titleWidth + 8 + actions > available { y += 30 }
                importButton.frame.origin = NSPoint(x: width - inset - actions, y: y)
                configAction.frame.origin = NSPoint(x: width - inset - actionWidth, y: y)
                if matchesButton.superview != nil {
                    if titleWidth + 20 + matchesButton.frame.width + actions <= available {
                        matchesButton.frame.origin = NSPoint(x: configTitle.frame.maxX + 12, y: y)
                    } else {
                        y += 30
                        matchesButton.frame.origin = NSPoint(x: inset, y: y)
                    }
                    if !matchesList.isHidden {
                        matchesList.preferredMaxLayoutWidth = available
                        let height = matchesList.fittingSize.height
                        matchesList.frame = NSRect(x: inset, y: y + 30, width: available, height: height)
                        y += height + 6
                    }
                }
                configHelp.frame = NSRect(x: inset, y: y + 30, width: available, height: 36)
                y += 72
                bottom = y
            }
            guard index < groups.count else { break }
            let group = groups[index]
            let span = min(columns, group.items.count)
            let ungrouped = group.heading.isHidden
            if ungrouped || col + span > columns { y = bottom; col = 0 }
            group.heading.frame = NSRect(x: inset + CGFloat(col) * (cardWidth + 8), y: y,
                                         width: CGFloat(span) * (cardWidth + 8) - 8, height: 20)
            let firstRow = y + (ungrouped ? 0 : 26)
            for (offset, card) in group.items.enumerated() {
                card.fit(width: cardWidth)
                card.frame = NSRect(x: inset + CGFloat(col + offset % span) * (cardWidth + 8),
                                    y: firstRow + CGFloat(offset / span) * 72, width: cardWidth, height: 64)
                bottom = max(bottom, card.frame.maxY + 22)
            }
            col += span
            if ungrouped { col = 0; y = bottom }
        }
        document.frame = NSRect(x: 0, y: 0, width: width, height: max(bottom,scroll.contentSize.height))
    }
}
