// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

private func networkText(_ key: String) -> String {
    sharedText("network." + key) ?? hostError("operation")
}

@MainActor private final class NetworkClip: NSClipView {
    override var isFlipped: Bool { true }
}

@MainActor private final class Choice: NSPopUpButton {
    var changed: () -> Void = {}
    private(set) var previous = 0
    init(_ items: [String], _ current: Int = 0) {
        super.init(frame: .zero, pullsDown: false)
        addItems(withTitles: items)
        previous = current
        selectItem(at: current)
        target = self
        action = #selector(selectValue)
    }
    required init?(coder: NSCoder) { fatalError() }
    @objc private func selectValue() {
        changed()
        previous = indexOfSelectedItem
    }
}

// A sheet owns its draft. Returning to the host form never reconstructs that form.
@MainActor final class NetworkSheet: NSViewController {
    private let host: Host
    private let content = NSStackView()
    private let titleField = NSTextField(labelWithString: "")
    private let note = NSTextField(wrappingLabelWithString: "")
    private let done = HostButton(label("netDone"))
    private weak var secret: NSSecureTextField?
    private var page = UUID()
    private var timer: Task<Void, Never>?
    private var listing = false
    private var polling = false
    private var writing = false
    private var current = [String: Payload]()
    private var update: (() -> Void)?
    private var control = ""
    private var opened: UInt64?
    private var attempt: UInt64 = 0
    private var picked: ((String) -> Void)?
    private var filter: ((String) -> Void)?
    private var parentPanel: NSPanel? { view.window as? NSPanel }

    init(_ host: Host) {
        self.host = host
        super.init(nibName: nil, bundle: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshAfterBackup),
            name: Host.backupRefresh, object: host)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func loadView() {
        let scroll = NSScrollView()
        scroll.contentView = NetworkClip()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        content.orientation = .vertical
        content.alignment = .leading
        content.spacing = 14
        content.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = content
        let clip = scroll.contentView
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: clip.leadingAnchor),
            content.widthAnchor.constraint(equalTo: clip.widthAnchor),
            content.topAnchor.constraint(equalTo: clip.topAnchor)
        ])
        titleField.font = .systemFont(ofSize: 18, weight: .semibold)
        done.keyEquivalent = "\u{1b}"
        done.invoke = { [weak self] in self?.dismissSheet() }
        let header = NSStackView(views: [titleField, NSView(), done])
        note.textColor = .systemRed
        note.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let stack = NSStackView(views: [header, NSBox.separator(), scroll, note])
        stack.orientation = .vertical
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 18, left: 22, bottom: 18, right: 22)
        stack.setFrameSize(NSSize(width: 510, height: 476))
        for v in stack.arrangedSubviews {
            v.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -44).isActive = true
        }
        view = stack
    }

    func present(on parent: NSWindow, devices: Payload? = nil, picked: ((String) -> Void)? = nil,
                 finished: @escaping () -> Void = {}) {
        guard parent.attachedSheet == nil else { return }
        self.picked = picked
        let panel = NSPanel(contentViewController: self)
        panel.styleMask = [.titled, .fullSizeContentView]
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.setContentSize(NSSize(width: 510, height: 476))
        parent.beginSheet(panel) { [self] _ in
            page = UUID()
            timer?.cancel()
            secret?.discardSecret()
            update = nil
            filter = nil
            host.send(["op":"networkWatch", "on":false])
            finished()
        }
        watch(devices)
    }

    private func watch(_ devices: Payload?) {
        reset(label(devices == nil ? "networks" : "netChoose"))
        read(["op":"networkWatch", "on":true], retry: { [weak self] in self?.watch(devices) }) { [weak self] _ in
            guard let self else { return }
            if let devices { showDevices(devices) } else { list() }
            poll()
            timer = Task { [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .seconds(2)) } catch { return }
                    self?.poll()
                }
            }
        }
    }

    private func dismissSheet() {
        guard !writing, let panel = parentPanel else { return }
        page = UUID()
        secret?.discardSecret()
        panel.sheetParent?.endSheet(panel)
    }

    @objc private func refreshAfterBackup() {
        if listing && !writing && isViewLoaded && parentPanel != nil { list() }
    }

    private func reset(_ title: String) {
        listing = false
        page = UUID()
        titleField.stringValue = title
        secret?.discardSecret()
        secret = nil
        note.stringValue = ""
        note.isHidden = true
        update = nil
        filter = nil
        attempt = 0
        opened = nil
        content.arrangedSubviews.forEach { $0.removeFromSuperview() }
    }

    private func report(_ code: String) {
        note.isHidden = false
        note.stringValue = networkText(code)
    }

    private func read(_ request: Payload, retry: @escaping () -> Void, then: @escaping (Payload) -> Void) {
        let message = line(label("loading"))
        message.setContentHuggingPriority(.init(1), for: .horizontal)
        let button = HostButton(label("netRetry"), action: retry)
        button.isHidden = true
        let row = NSStackView(views: [message, button])
        add(row)
        send(request, failed: { code in
            message.stringValue = networkText(code)
            button.isHidden = false
        }) { data in
            row.removeFromSuperview()
            then(data)
        }
    }

    private func send(_ request: Payload, write: Bool = false, failed: ((String) -> Void)? = nil,
                      then: @escaping (Payload) -> Void) {
        guard !writing else { return }
        let token = page
        if write {
            writing = true
            done.isEnabled = false
            note.isHidden = true
        }
        let reply: (Payload) -> Void = { [weak self] result in
            guard let self, page == token, parentPanel?.sheetParent != nil else { return }
            if write { writing = false; done.isEnabled = true }
            guard result.ok else {
                if let failed { failed(result.string("code")) }
                else { report(result.string("code")) }
                return
            }
            then(result.data)
        }
        if host.send(request, completion: reply) == nil { reply(["code":"busy"]) }
    }

    private func poll() {
        guard !polling, !writing, parentPanel?.sheetParent != nil else { return }
        polling = true
        if host.send(["op":"networkStatus"], completion: { [weak self] reply in
            guard let self else { return }
            polling = false
            guard parentPanel?.sheetParent != nil, !writing else { return }
            current.removeAll()
            guard reply.ok, let rows = reply.data["networks"] as? [Payload] else {
                secret?.discardSecret()
                update?()
                let failed = reply.data.string("state") == "failed"
                if failed { timer?.cancel(); timer = nil }
                report(failed ? "failed" : "read")
                return
            }
            for row in rows { current[row.string("id")] = row }
            update?()
        }) == nil { polling = false }
    }

    private func add(_ view: NSView) {
        content.addArrangedSubview(view)
        view.widthAnchor.constraint(equalTo: content.widthAnchor).isActive = true
    }

    private func line(_ text: String) -> NSTextField {
        let field = NSTextField(wrappingLabelWithString: text)
        field.textColor = .secondaryLabelColor
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    private func addNetworkRow(_ item: Payload) -> (String) -> Void {
        let state = line("")
        state.setAccessibilityElement(false)
        let name = NSTextField(labelWithString: item.string("name"))
        name.lineBreakMode = .byTruncatingMiddle
        name.setAccessibilityElement(false)
        name.setContentHuggingPriority(.init(1), for: .horizontal)
        name.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        let arrow = NSImageView()
        arrow.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil)
        arrow.contentTintColor = .secondaryLabelColor
        let row = NSStackView(views: [name, state, arrow])
        let open = HostButton("") { [weak self] in self?.edit(item) }
        open.isBordered = false
        open.setAccessibilityRole(.button)
        open.toolTip = name.stringValue
        open.translatesAutoresizingMaskIntoConstraints = false
        row.addSubview(open)
        NSLayoutConstraint.activate([
            open.leadingAnchor.constraint(equalTo: row.leadingAnchor),
            open.trailingAnchor.constraint(equalTo: row.trailingAnchor),
            open.heightAnchor.constraint(greaterThanOrEqualToConstant: 30),
            open.topAnchor.constraint(equalTo: row.topAnchor),
            open.bottomAnchor.constraint(equalTo: row.bottomAnchor)
        ])
        add(row)
        return { value in
            state.stringValue = value
            open.setAccessibilityLabel([name.stringValue, value].filter { !$0.isEmpty }.joined(separator: ", "))
        }
    }

    private func list(edit id: String? = nil, result: Payload = [:]) {
        reset(label("networks"))
        listing = true
        let notices = ["uploadStopped", "offline"].filter { result[$0] as? Bool == true }
        if !notices.isEmpty {
            note.stringValue = notices.map(networkText).joined(separator: "\n")
            note.isHidden = false
        }
        read(["op":"networkList"], retry: { [weak self] in self?.list() }) { [weak self] data in
            guard let self, let entries = data["items"] as? [Payload] else { return }
            control = data.string("defaultControl")
            if let id, let item = entries.first(where: { $0.string("id") == id }) {
                edit(item)
                return
            }
            var states = [(String, (String) -> Void)]()
            for tail in [true, false] {
                let rows = entries.filter { ($0.string("kind") == "TAILSCALE") == tail }
                let title = NSTextField(labelWithString: tail ? "Tailscale" : label("netProxy"))
                title.font = .systemFont(ofSize: 14, weight: .semibold)
                let addItem = HostButton(label(tail ? "netAddTail" : "netAddProxy")) { [weak self] in
                    self?.edit(["kind":tail ? "TAILSCALE" : "PROXY"])
                }
                addItem.isEnabled = !tail || rows.count < 8
                add(NSStackView(views: [title, NSView(), addItem]))
                for item in rows {
                    let show = addNetworkRow(item)
                    if tail { states.append((item.string("id"), show)) }
                    else { show(item.string("proxyType")) }
                }
                add(NSBox.separator())
            }
            add(line(label("netHint")))
            update = { [weak self, states] in
                for (id, show) in states { show(self?.summary(id) ?? "") }
            }
            update?()
        }
    }

    private func summary(_ id: String) -> String {
        let row = current[id] ?? [:]
        let code = (row["login"] as? Payload)?.string("code") ?? ""
        let phase = row.string("statusLabel")
        return networkText(code.isEmpty ? (phase.isEmpty ? "checking" : phase) : code)
    }

    private func edit(_ row: Payload) {
        let tail = row.string("kind") == "TAILSCALE"
        let id = row.string("id")
        reset(label(tail ? (id.isEmpty ? "netAddTail" : "netEditTail") : (id.isEmpty ? "netAddProxy" : "netEditProxy")))
        let grid = NSGridView()
        grid.rowSpacing = 10
        func field(_ key: String, _ value: NSControl) -> NSGridRow {
            value.setAccessibilityLabel(label(key))
            value.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            value.setContentHuggingPriority(.defaultLow, for: .horizontal)
            return grid.addRow(with: [NSTextField(labelWithString: label(key)), value])
        }
        let name = NSTextField(string: row.string("name"))
        _ = field("netName", name)
        let password = NSSecureTextField()
        secret = password
        let save = HostButton(label("save"))
        let login = HostButton(label("netLogin"))
        let back = HostButton(label("back")) { [weak self] in
            guard let self, !writing else { return }
            list()
        }
        let remove = HostButton(label("netDelete")) { [weak self] in self?.confirm(row, logout: false) }
        remove.isHidden = id.isEmpty
        let hint = line("")
        let actions = NSStackView()
        actions.orientation = .vertical
        actions.alignment = .leading
        let draft: (Bool) -> Payload
        if tail {
            let custom = !id.isEmpty && row.string("controlUrl") != control
            let server = Choice([label("netOfficial"),label("netCustom")],custom ? 1 : 0)
            _ = field("netServer",server)
            let url = NSTextField(string: custom ? row.string("controlUrl") : "")
            let urlRow = field("netURL",url)
            let device = NSTextField(string: row.string("deviceName"))
            _ = field("netDevice",device)
            let method = Choice([label("netBrowser"),label("netKey")])
            let methodRow = field("netMethod",method)
            let authRow = field("netKey",password)
            password.placeholderString = label("netOnce")
            let logout = HostButton(label("netLogout")) { [weak self] in self?.confirm(row, logout: true) }
            let reopen = HostButton(label("netReopen")) { [weak self] in self?.browser(id, auto: false) }
            let cancel = HostButton(label("netCancel")) { [weak self] in
                guard let self else { return }
                send(["op":"networkCancel","id":id,"attempt":attempt]) { [weak self] _ in self?.poll() }
            }
            actions.addArrangedSubview(NSStackView(views: [reopen, cancel, logout]))
            update = { [weak self] in
                guard let self else { return }
                let state = current[id] ?? [:]
                let rules = state["actions"] as? [String:Bool] ?? [:]
                let flow = state["login"] as? Payload ?? [:]
                let node = state["node"] as? Payload ?? [:]
                let invalid = row["invalidControl"] as? Bool == true
                let mayLogIn = id.isEmpty || invalid || rules["login"] == true
                server.isEnabled = id.isEmpty || invalid || rules["edit"] == true
                url.isEnabled = server.isEnabled
                urlRow.isHidden = server.indexOfSelectedItem == 0
                methodRow.isHidden = !mayLogIn
                authRow.isHidden = !mayLogIn || method.indexOfSelectedItem != 1
                if authRow.isHidden { password.discardSecret() }
                save.isEnabled = id.isEmpty || rules["save"] == true
                login.isHidden = !mayLogIn
                logout.isHidden = rules["logout"] != true
                cancel.isHidden = rules["cancel"] != true
                reopen.isHidden = rules["browser"] != true
                attempt = flow.number("attempt")
                hint.stringValue = id.isEmpty ? "" : ([summary(id), node.string("loginName"), node.string("tailnet")]
                    + (node["ips"] as? [String] ?? [])).filter { !$0.isEmpty }.joined(separator: " · ")
                if !reopen.isHidden && opened != attempt && !writing {
                    opened = attempt
                    browser(id, auto: true)
                }
            }
            server.changed = { [weak self] in self?.update?() }
            method.changed = server.changed
            let official = control
            draft = { sign in
                let use = sign && method.indexOfSelectedItem == 1
                return ["controlUrl":server.indexOfSelectedItem == 0 ? official : url.stringValue,
                        "deviceName":device.stringValue,"useKey":use,"password":use ? password.stringValue : ""]
            }
        } else {
            let types = ["SOCKS5","SOCKS4","HTTP","HTTPS"]
            let ports = [1080,1080,8080,443]
            let selected = types.firstIndex(of: row.string("proxyType")) ?? 0
            let kind = Choice(types, selected)
            let address = NSTextField(string: row.string("proxyHost"))
            let port = NSTextField(string: id.isEmpty ? "1080" : String(row.number("proxyPort")))
            let user = NSTextField(string: row.string("username"))
            _ = field("netType",kind)
            _ = field("netHost",address)
            _ = field("port",port)
            let userRow = field("netUser",user)
            let keep = Choice([label("netKeep"),label("password")])
            let keepRow = field("password",keep)
            let passRow = field("password",password)
            let ca = NSTextView()
            ca.isRichText = false
            ca.isVerticallyResizable = true
            ca.autoresizingMask = [.width]
            ca.textContainer?.widthTracksTextView = true
            ca.isAutomaticQuoteSubstitutionEnabled = false
            ca.string = row.string("extraCaPem")
            ca.setAccessibilityLabel(label("netCA"))
            let scroll = NSScrollView()
            scroll.contentView = NetworkClip()
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.documentView = ca
            scroll.heightAnchor.constraint(equalToConstant: 72).isActive = true
            let caRow = grid.addRow(with: [NSTextField(labelWithString: label("netCA")),scroll])
            login.isHidden = true
            update = {
                let next = kind.indexOfSelectedItem
                let socks4 = next == 1
                keepRow.isHidden = socks4 || row["hasPassword"] as? Bool != true
                passRow.isHidden = socks4 || (!keepRow.isHidden && keep.indexOfSelectedItem == 0)
                if passRow.isHidden { password.discardSecret() }
                caRow.isHidden = next != 3
                (userRow.cell(at: 0).contentView as? NSTextField)?.stringValue = label(socks4 ? "netUserId" : "netUser")
                hint.stringValue = networkText(next == 0 ? "udp" : "noUdp") + (next == 2 ? " " + networkText("plain") : "")
            }
            kind.changed = { [weak self, weak kind] in
                guard let kind else { return }
                if port.stringValue == String(ports[kind.previous]) {
                    port.stringValue = String(ports[kind.indexOfSelectedItem])
                }
                self?.update?()
            }
            keep.changed = { [weak self] in self?.update?() }
            draft = { _ in
                let selected = kind.indexOfSelectedItem
                return ["proxyType":types[selected],"proxyHost":address.stringValue,"proxyPort":Int(port.stringValue) ?? 0,
                 "username":user.stringValue,"keepPassword":!keepRow.isHidden && keep.indexOfSelectedItem == 0,
                 "password":passRow.isHidden ? "" : password.stringValue,
                 "extraCaPem":selected == 3 ? ca.string.replacingOccurrences(of:"\r\n",with:"\n") : ""]
            }
        }
        grid.column(at: 0).width = 126
        grid.column(at: 0).xPlacement = .trailing
        grid.column(at: 1).xPlacement = .fill
        add(grid)
        add(hint)
        add(actions)
        add(NSStackView(views: [remove,NSView(),back,save,login]))
        let submit: (Bool) -> Void = { [weak self] sign in
            guard let self, !writing else { return }
            var command = draft(sign)
            command["op"] = "networkSave"
            command["kind"] = row.string("kind")
            command["name"] = name.stringValue
            command["login"] = sign
            if !id.isEmpty { command["id"] = id; command["stamp"] = row.string("stamp") }
            password.discardSecret()
            send(command, write: true) { [weak self] data in
                guard let self else { return }
                list(edit: sign ? data.string("id") : nil)
                poll()
            }
        }
        save.invoke = { submit(false) }
        login.invoke = { submit(true) }
        update?()
        view.window?.makeFirstResponder(name)
    }

    private func browser(_ id: String, auto: Bool) {
        let expected = attempt
        send(["op":"networkLoginUrl","id":id,"attempt":expected,"auto":auto]) { [weak self] data in
            guard let self, expected == attempt, current[id]?.string("phase") == "waitingBrowser" else { return }
            let value = data.string("url")
            if auto && value.isEmpty { return }
            guard let url = URL(string: value), url.scheme?.lowercased() == "https",
                  url.host?.isEmpty == false, url.user == nil, url.password == nil, NSWorkspace.shared.open(url)
            else { report("browser"); return }
        }
    }

    private func confirm(_ row: Payload, logout: Bool) {
        guard !writing, let panel = parentPanel else { return }
        let alert = NSAlert()
        let verb = label(logout ? "netLogout" : "netDelete")
        alert.messageText = verb + " · " + row.string("name")
        var text = networkText(logout ? "logout" : "removal")
        if !logout, row.string("kind") == "TAILSCALE", current[row.string("id")]?.string("phase") != "notLoggedIn" {
            text = networkText("leaveTailnet") + "\n" + text
        }
        if !logout, let count = row["hosts"] as? Int { text += "\n" + label("netAffected") + "  " + String(count) }
        alert.informativeText = text
        alert.addButton(withTitle: label("cancel")).keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: verb).hasDestructiveAction = true
        let token = page
        alert.beginSheetModal(for: panel) { [weak self] result in
            guard let self, page == token, result == .alertSecondButtonReturn else { return }
            secret?.discardSecret()
            send(["op":logout ? "networkLogout" : "networkDelete","id":row.string("id"),
                  "stamp":row.string("stamp")], write:true) { [weak self] data in
                self?.list(result: data)
            }
        }
    }

    private func showDevices(_ row: Payload) {
        reset(label("netChoose"))
        read(["op":"networkDevices","id":row.string("id")], retry: { [weak self, row] in
            self?.showDevices(row)
        }) { [weak self, row] data in
            guard let self, let rows = data["items"] as? [Payload] else { return }
            let search = NSSearchField()
            search.placeholderString = label("netSearch")
            search.target = self
            search.action = #selector(searchDevices(_:))
            search.sendsSearchStringImmediately = true
            add(search)
            var items = [(String, NSButton)]()
            for device in rows {
                let address = device.string("address")
                let title = [device.string("name"), address, device.string("os"),
                             label(device["online"] as? Bool == true ? "netOnline" : "netOffline")].joined(separator:" · ")
                let button = HostButton(title) { [weak self] in
                    self?.send(["op":"networkList"]) { [weak self] list in
                        guard let self else { return }
                        guard let found = (list["items"] as? [Payload])?.first(where: { $0.string("id") == row.string("id") }),
                              found.string("stamp") == row.string("stamp")
                        else { report("conflict"); return }
                        picked?(address)
                        dismissSheet()
                    }
                }
                button.cell?.lineBreakMode = .byTruncatingMiddle
                items.append((title,button))
                add(button)
            }
            if rows.isEmpty { add(line(label("netNoDevices"))) }
            filter = { [items] term in
                for (title, button) in items { button.isHidden = !term.isEmpty && !title.localizedCaseInsensitiveContains(term) }
            }
        }
    }
    @objc private func searchDevices(_ sender: NSSearchField) { filter?(sender.stringValue) }
}

private extension NSBox {
    static func separator() -> NSBox {
        let box = NSBox()
        box.boxType = .separator
        return box
    }
}
