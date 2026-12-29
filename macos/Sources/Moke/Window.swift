// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

@MainActor final class Workspace: NSObject, NSWindowDelegate, NSToolbarDelegate {
    let window: NSWindow
    let host: Host
    let sidebar = Sidebar()
    let split = NSSplitViewController()
    let content = NSViewController()
    let side: NSSplitViewItem
    private(set) var terminal = TerminalView()
    private(set) var rows = [SessionRow]()
    private(set) var current: SessionRow?
    private var nextView: UInt64 = 0
    private var binding: UInt64 = 0
    private var prefersSidebar = true
    private var narrow = false
    private var sidebarWidth: CGFloat = 248
    private let sessionTitle = NSTextField(labelWithString: "")
    private var closing = false
    private var checking = false
    var canRequestQuit: Bool { !checking || closing }
    private var card: NSView?
    private weak var passwordField: NSSecureTextField?
    private var inactive = false
    private var complete: (() -> Void)?
    private var cancel: (() -> Void)?
    private var stopped: () -> Void
    #if DEBUG
    var awaitingConfirmation: Bool { checking && card != nil && inspection == nil }
    func respond(_ yes: Bool) { if yes { acceptPanel() } else { rejectPanel() } }
    var inspect: ((Payload) -> Void)?
    var snapshot: ((Screen) -> Void)?
    #endif

    init(host: Host, stopped: @escaping () -> Void) {
        self.host = host
        self.stopped = stopped
        side = NSSplitViewItem(sidebarWithViewController: sidebar)
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1233, height: 564),
                          styleMask: [.titled, .resizable, .closable, .miniaturizable],
                          backing: .buffered, defer: true)
        super.init()
        window.isReleasedWhenClosed = false
        window.tabbingMode = .disallowed
        window.minSize = NSSize(width: 440, height: 360)
        content.view = NSView()
        content.view.wantsLayer = true
        content.view.layer?.backgroundColor = NSColor.black.cgColor
        split.splitView.isVertical = true
        side.minimumThickness = 200
        side.maximumThickness = 360
        side.canCollapse = true
        side.allowsFullHeightLayout = true
        split.addSplitViewItem(side)
        split.addSplitViewItem(NSSplitViewItem(viewController: content))
        window.contentViewController = split
        window.titleVisibility = .hidden
        sessionTitle.font = .systemFont(ofSize: 13, weight: .semibold)
        sessionTitle.lineBreakMode = .byTruncatingTail
        window.toolbarStyle = .unified
        let toolbar = NSToolbar(identifier: "sessions")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window.toolbar = toolbar
        window.setContentSize(NSSize(width: 1233, height: 564))
        split.view.layoutSubtreeIfNeeded()
        split.splitView.setPosition(248, ofDividerAt: 0)
        window.center()
        window.delegate = self
        sidebar.choose = { [weak self] row in self?.select(row) }
        host.event = { [weak self] in self?.handle($0) }
        host.receive = { [weak self] in self?.display($0) }
        host.failed = { [weak self] in self?.notice("busy") }
        host.stopped = { [weak self] in
            guard let self else { return }
            self.retire()
            window.delegate = nil
            window.close()
            self.stopped()
        }
    }

    private var focus: MokeFocus {
        MokeFocus(view: current?.id ?? 0, binding: binding, attempt: current?.id ?? 0,
                  question: current?.question ?? 0)
    }

    @objc func newShell() { open(nil) }
    func open(_ target: Payload?) {
        guard !closing, !checking else { return }
        nextView += 1
        let row = SessionRow(nextView, host: target)
        rows.append(row)
        select(row)
        var command: Payload = ["op": "open", "view": row.id]
        if let target { command["host"] = target }
        row.openID = host.send(command) { [weak self, weak row] result in
            guard let self, let row, !self.closing, self.rows.contains(row) else { return }
            row.openID = nil
            if !result.ok {
                row.reason = result.string("code")
                row.phase = "failed"
                row.prompt = nil
                self.updateSidebar()
                if self.current === row && !self.checking { self.showState(row) }
            }
        }
        if row.openID == nil { row.phase = "failed"; showState(row) }
    }

    func select(_ row: SessionRow) {
        guard !checking, !closing, rows.contains(row) else { return }
        dismiss()
        current = row
        bind()
        updateSidebar()
        showState(row)
    }

    private func bind() {
        terminal.retire()
        terminal.removeFromSuperview()
        binding += 1
        let next = TerminalView()
        terminal = next
        next.frame = content.view.bounds
        next.autoresizingMask = [.width, .height]
        content.view.addSubview(next, positioned: .below, relativeTo: nil)
        let target = focus
        next.sendKey = { [weak host] in host?.key(target, $0, $1, $2) }
        next.sendText = { [weak host] in host?.text(target, $0, paste: $1) }
        next.presented = { [weak host] in host?.presented(target.binding, $0) }
        next.resized = { [weak host] size in host?.surface(target, size) }
        next.hiddenInput = target.question != 0
        next.updateSize()
        enableInput()
        if card == nil { window.makeFirstResponder(next) }
    }

    private func enableInput() {
        let stage = current?.stage
        terminal.acceptsInput = !inactive && !closing && !checking && card == nil && (stage == "ready" || stage == "asking")
    }
    private func updateSidebar() {
        window.title = current?.title ?? label("app")
        sessionTitle.stringValue = window.title
        sidebar.update(rows, current: current)
    }
    private func display(_ screen: Screen) {
        guard screen.frame.view == current?.id, screen.frame.binding == binding,
              screen.frame.attempt == current?.id else { return }
        terminal.image = screen
        #if DEBUG
        snapshot?(screen)
        #endif
    }

    private func handle(_ message: Payload) {
        #if DEBUG
        defer { inspect?(message) }
        #endif
        guard !closing, let row = rows.first(where: { $0.id == message.number("view") }) else { return }
        let value = message["value"] as? Payload ?? [:]
        switch message.string("event") {
        case "session":
            guard value.number("attempt") == row.id else { return }
            if !value.string("name").isEmpty && value.string("source") == "local" { row.title = value.string("name") }
            let rebind = row.question != value.number("question")
            row.phase = value.string("phase")
            row.stage = value.string("stage")
            row.question = value.number("question")
            if current === row {
                if rebind { bind() }
                enableInput()
                if row.stage == "disconnected" && !checking { showState(row) }
            }
        case "trustNotSaved":
            guard value.number("attempt") == row.id else { return }
            row.trustNotSaved = true
        case "ask":
            guard value.number("attempt") == row.id else { return }
            row.prompt = value
            if row === current && !checking { showState(row) }
        case "dismiss":
            if row.prompt?.number("ask") == value.number("ask"), value.number("attempt") == row.id {
                row.prompt = nil
                if row === current && !checking { dismiss() }
            }
        case "pasteConfirm":
            guard current === row && !checking else { return }
            let preview = (value["first"] as? [String] ?? []).joined(separator: "\n")
            let answer = { [weak self] (yes: Bool) in
                self?.dismiss()
                _ = self?.host.send(["op":"pasteDecision", "view":row.id, "token":value.number("token"), "accept":yes])
            }
            panel(label("pasteTitle"), detail: preview, confirm: label("paste"),
                  accept: { answer(true) }, reject: { answer(false) })
        case "exit":
            rows.removeAll { $0 === row }
            if current === row {
                current = nil
                if let next = rows.last {
                    // A pending inspection and its confirmation belong to
                    // the departed row. Neither may close its replacement.
                    let interrupted = checking
                    inspection = nil
                    checking = false
                    select(next)
                    if interrupted { cancelledQuit?() }
                } else { finish() }
            }
        case "error":
            if current === row && message.string("code") != "stale" { notice("failed") }
        default: break
        }
        updateSidebar()
    }

    @objc func nextSession() {
        guard let row = current, let index = rows.firstIndex(of: row), rows.count > 1 else { return }
        select(rows[(index + 1) % rows.count])
    }
    @objc func toggleSidebar() {
        guard !checking else { return }
        side.isCollapsed.toggle()
        if !narrow { prefersSidebar = !side.isCollapsed }
    }
    func windowDidResize(_ note: Notification) {
        if !side.isCollapsed { sidebarWidth = max(200, sidebar.view.bounds.width) }
        let width = sidebarWidth
        let compact = split.view.bounds.width - width - 1 < 80 * terminal.grid.width + 2 * terminal.grid.inset
        if compact != narrow {
            narrow = compact
            side.isCollapsed = narrow || !prefersSidebar
        }
    }
    func windowDidResignKey(_ note: Notification) {
        inactive = true
        terminal.acceptsInput = false
    }
    func windowDidBecomeKey(_ note: Notification) {
        inactive = false
        if current != nil && card == nil && !closing { bind() }
    }
    func windowDidChangeOcclusionState(_ note: Notification) {
        guard !closing, current != nil, window.isVisible || window.isMiniaturized else { return }
        if window.occlusionState.contains(.visible) {
            bind()
        } else {
            terminal.retire()
            host.surface(MokeFocus(view: 0, binding: binding, attempt: 0, question: 0), MokeSize())
        }
    }

    // All questions live in the originating pane. Changing selection replaces
    // that pane's input client, never the connection or the underlying prompt.
    private func showState(_ row: SessionRow) {
        if let prompt = row.prompt {
            let trust = prompt.string("kind") == "trust"
            let password = NSSecureTextField()
            password.placeholderString = label("password")
            var detail = prompt.string("user") + "@" + prompt.string("address") + " · " + String(prompt.number("port"))
            if row.trustNotSaved { detail += "\n" + label("trustNotSaved") }
            panel(trust ? label("verify") : label("login"),
                  detail: trust ? detail + "\n" + prompt.string("algorithm") + "\n" + prompt.string("fingerprint") + "\n" + label("temporary") : detail,
                  fields: trust ? [] : [password], confirm: label(trust ? "trust" : "connect"),
                  accept: { [weak self, weak row] in
                guard let self, let row, self.current === row,
                      row.prompt?.number("ask") == prompt.number("ask") else { return }
                var command: Payload = ["op":"answer","view":row.id,"attempt":prompt.number("attempt"),"ask":prompt.number("ask")]
                if trust { command["accept"] = true } else { command["value"] = password.stringValue }
                self.dismiss()
                self.host.send(command) { [weak self, weak row] reply in
                    guard let self, let row, !reply.ok, self.current === row,
                          !self.closing, !self.checking else { return }
                    self.showState(row)
                }
            }, reject: { [weak self, weak row] in
                guard let self, let row, let id = row.openID else { return }
                self.dismiss()
                self.host.cancel(id)
            })
        } else if row.phase == "failed" || row.phase == "ended" {
            panel(row.detail, detail: "", confirm: label("close"), accept: { [weak self] in
                self?.dismiss()
                self?.closeCurrent()
            })
        }
    }

    @objc func connect() {
        guard !checking && !closing else { return }
        let address = NSTextField()
        let user = NSTextField()
        let port = NSTextField(string: "22")
        for (field, key) in [(address,"address"),(user,"user"),(port,"port")] {
            field.placeholderString = label(key)
            field.setAccessibilityLabel(label(key))
        }
        panel(label("ssh"), detail: label("ephemeral"), fields: [address,user,port], confirm: label("connect"),
              accept: { [weak self] in
            guard let self else { return }
            let request: Payload = ["op":"saveHost","address":address.stringValue,
                                    "port":Int(port.stringValue) ?? 0,"user":user.stringValue]
            self.dismiss()
            self.host.send(request) { [weak self] reply in
                if reply.ok { self?.open(reply.data) } else { self?.notice("invalid") }
            }
        }, reject: { [weak self] in self?.dismiss() })
    }

    private func notice(_ key: String) {
        guard !closing && !checking else { return }
        panel(label(key), detail: "", confirm: label("ok"), accept: { [weak self] in self?.dismiss() })
    }

    private func panel(_ title: String, detail: String, fields: [NSTextField] = [], confirm: String,
                       accept: @escaping () -> Void, reject: (() -> Void)? = nil) {
        dismiss()
        terminal.acceptsInput = false
        let pane = NSVisualEffectView()
        pane.material = .contentBackground
        pane.blendingMode = .withinWindow
        pane.frame = content.view.bounds
        pane.autoresizingMask = [.width, .height]
        let heading = NSTextField(labelWithString: title)
        heading.font = .systemFont(ofSize: 19, weight: .semibold)
        let notes = NSTextField(wrappingLabelWithString: detail)
        notes.lineBreakMode = .byCharWrapping
        notes.isSelectable = true
        notes.textColor = .secondaryLabelColor
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        stack.addArrangedSubview(heading)
        if !detail.isEmpty { stack.addArrangedSubview(notes) }
        for field in fields {
            field.target = self
            field.action = #selector(acceptPanel)
            stack.addArrangedSubview(field)
            field.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        let actions = NSStackView()
        if reject != nil {
            let no = NSButton(title: label("cancel"), target: self, action: #selector(rejectPanel))
            no.keyEquivalent = "\u{1b}"
            actions.addArrangedSubview(no)
        }
        let yes = NSButton(title: confirm, target: self, action: #selector(acceptPanel))
        yes.keyEquivalent = "\r"
        actions.addArrangedSubview(yes)
        stack.addArrangedSubview(actions)
        pane.addSubview(stack)
        stack.translatesAutoresizingMaskIntoConstraints = false
        let width = stack.widthAnchor.constraint(equalToConstant: 372)
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([width, stack.centerXAnchor.constraint(equalTo: pane.centerXAnchor),
                                     stack.centerYAnchor.constraint(equalTo: pane.centerYAnchor),
                                     stack.widthAnchor.constraint(lessThanOrEqualTo: pane.widthAnchor, constant: -48)])
        if !detail.isEmpty { notes.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true }
        content.view.addSubview(pane)
        card = pane
        passwordField = fields.first { $0 is NSSecureTextField } as? NSSecureTextField
        complete = accept
        cancel = reject
        window.makeFirstResponder((fields.first as NSView?) ?? yes)
    }
    @objc private func acceptPanel() { complete?() }
    @objc private func rejectPanel() { cancel?() }
    private func clearPanel() {
        complete = nil
        cancel = nil
        if let passwordField {
            // The window shares its editor. Clear only the one still
            // attached to this field, before removing it from the window.
            passwordField.currentEditor()?.string = ""
            passwordField.abortEditing()
            passwordField.stringValue = ""
            self.passwordField = nil
        }
        card?.removeFromSuperview()
        card = nil
    }
    private func dismiss() {
        clearPanel()
        enableInput()
        window.makeFirstResponder(terminal)
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { requestClose(); return false }
    @objc func closeCurrent() { requestClose(one: rows.count > 1) }
    var cancelledQuit: (() -> Void)?
    func requestClose(one: Bool = false) {
        guard !closing, !checking else { return }
        checking = true
        terminal.acceptsInput = false
        let row = one ? current : nil
        var command: Payload = ["op":"foreground"]
        if let row { command["view"] = row.id }
        let ticket = UUID()
        inspection = ticket
        let decide: (Payload) -> Void = { [weak self] reply in
            guard let self, self.inspection == ticket else { return }
            self.inspection = nil
            let running = reply.data.number("running") > 0
            let unknown = !reply.ok || reply.data.number("unknown") > 0
            let close = { [weak self] in
                guard let self else { return }
                if let row {
                    self.checking = false
                    self.dismiss()
                    self.host.send(["op":"close","view":row.id])
                } else { self.finish() }
            }
            if !running && !unknown { close(); return }
            self.panel(label(one ? "closeSession" : "closeWindow"),
                       detail: label(running ? "running" : "unknown"), confirm: label("close"),
                       accept: close, reject: { [weak self] in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                if let row = self.current { self.showState(row) }
                self.cancelledQuit?()
            })
        }
        if host.send(command, completion: decide) == nil { decide([:]) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { decide([:]) }
    }
    private var inspection: UUID?
    private func retire() {
        closing = true
        inspection = nil
        checking = false
        clearPanel()
        terminal.retire()
    }
    private func finish() {
        retire()
        host.shutdown()
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.init("sidebar"), .init("new"), .init("ssh"), .sidebarTrackingSeparator, .init("current"), .flexibleSpace]
    }
    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let action: Selector
        let symbol: String
        switch identifier.rawValue {
        case "current":
            let item = NSToolbarItem(itemIdentifier: identifier)
            item.view = sessionTitle
            item.label = label("sessions")
            return item
        case "sidebar": action = #selector(toggleSidebar); symbol = "sidebar.left"
        case "new": action = #selector(newShell); symbol = "plus"
        case "ssh": action = #selector(connect); symbol = "server.rack"
        default: return nil
        }
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = label(identifier.rawValue)
        item.toolTip = item.label
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: item.label)
        item.action = action
        item.target = self
        return item
    }
}
