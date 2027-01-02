// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension NSSecureTextField {
    func discardSecret() {
        // The field editor can be shared with other controls in this window.
        currentEditor()?.string = ""
        abortEditing()
        stringValue = ""
    }
}

// The host draft remains in its parent editor while key changes commit
// independently. Only public summaries survive the operation.
@MainActor final class Credentials: NSStackView, NSTextFieldDelegate {
    private let host: Host
    private let authGrid: NSGridView
    private let jumpGrid: NSGridView
    private let auth = NSPopUpButton()
    private let password = NSSecureTextField()
    private let clearPassword = NSButton(checkboxWithTitle: label("clearPassword"), target: nil, action: nil)
    private let passwordLine = NSStackView()
    private let jump = NSPopUpButton()
    private let picker = NSPopUpButton()
    private let options = NSStackView()
    private let keyInfo = NSTextField(wrappingLabelWithString: "")
    private let add = HostButton(label("addKey"))
    private let copy = HostButton(label("copyPublic"))
    private let delete = HostButton(label("deleteKey"))
    private let message = NSTextField(wrappingLabelWithString: "")
    private var selfID: String
    private var originalPasswordSaved: Bool
    private var originalJumpID: String
    private var routeMatches = true
    private var chosenID: String
    private var telnetMode: Bool
    private var operation: UInt64?
    private var token: UUID?
    private var activeEditor: NSStackView?
    private weak var passphrase: NSSecureTextField?
    private var chooser: NSOpenPanel?
    private var ready = false
    var changed: (() -> Void)?

    init(host: Host, draft: Payload?, candidates: [Payload]) {
        self.host = host
        selfID = draft?.string("id") ?? ""
        originalPasswordSaved = draft?["passwordSaved"] as? Bool == true
        originalJumpID = draft?.string("jumpHostId") ?? ""
        chosenID = draft?.string("keyId") ?? ""
        telnetMode = draft?.isTelnet == true
        let authRow = NSGridView(views: [[NSTextField(labelWithString: label("authMethod")), auth]])
        let jumpRow = NSGridView(views: [[NSTextField(labelWithString: label("jumpHost")), jump]])
        authGrid = authRow
        jumpGrid = jumpRow
        super.init(frame: .zero)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshAfterBackup),
            name: Host.backupRefresh, object: host)
        orientation = .vertical
        alignment = .trailing
        spacing = 8
        for (code, key) in [("password", "password"), ("key", "privateKey"), ("agent", "agent")] {
            auth.addItem(withTitle: label(key))
            auth.lastItem?.representedObject = code
        }
        let initialAuth = telnetMode ? "password" : (draft?.string("auth") ?? "password")
        let idx = auth.indexOfItem(withRepresentedObject: initialAuth)
        auth.selectItem(at: idx >= 0 ? idx : 0)
        auth.target = self
        auth.action = #selector(updateAuth)
        picker.target = self
        picker.action = #selector(selectKey)
        for (button, title) in [(auth, "authMethod"), (picker, "privateKey"), (jump, "jumpHost")] {
            button.setAccessibilityLabel(label(title))
            button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            button.setContentHuggingPriority(.defaultLow, for: .horizontal)
            button.cell?.lineBreakMode = .byTruncatingMiddle
        }
        jump.target = self
        jump.action = #selector(jumpChanged)
        populateJumpCandidates(candidates, selecting: originalJumpID)
        HostFormLayout.align(authGrid)
        HostFormLayout.align(jumpGrid)
        addFullWidth(authGrid)
        password.delegate = self
        password.setAccessibilityLabel(label("password"))
        password.cell?.isScrollable = true
        password.setContentHuggingPriority(.defaultLow, for: .horizontal)
        password.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let secretRow = NSStackView(views: [password, clearPassword])
        let passwordGrid = NSGridView(views: [[NSGridCell.emptyContentView, secretRow]])
        HostFormLayout.align(passwordGrid)
        passwordLine.addArrangedSubview(passwordGrid)
        passwordGrid.widthAnchor.constraint(equalTo: passwordLine.widthAnchor).isActive = true
        clearPassword.target = self
        clearPassword.action = #selector(toggleClearPassword)
        addFullWidth(passwordLine)
        options.orientation = .vertical
        options.alignment = .leading
        options.spacing = 8
        let selection = NSStackView(views: [picker, add])
        let actions = NSStackView(views: [copy,delete])
        [selection,keyInfo,actions].forEach { options.addArrangedSubview($0) }
        selection.widthAnchor.constraint(equalTo: options.widthAnchor).isActive = true
        keyInfo.widthAnchor.constraint(equalTo: options.widthAnchor).isActive = true
        for text in [keyInfo, message] {
            text.font = .systemFont(ofSize: 12)
            text.lineBreakMode = .byCharWrapping
            text.isSelectable = true
            text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        keyInfo.textColor = .secondaryLabelColor
        addFullWidth(options, inset: HostFormLayout.inputInset)
        addFullWidth(message, inset: HostFormLayout.inputInset)
        addFullWidth(jumpGrid)
        add.invoke = { [weak self] in self?.addKey() }
        copy.invoke = { [weak self] in self?.copyPublic() }
        delete.invoke = { [weak self] in self?.removeKey() }
        message.isHidden = true
        options.isHidden = true
        refreshPasswordControl()
    }
    required init?(coder: NSCoder) { fatalError() }

    private func populateJumpCandidates(_ candidates: [Payload], selecting via: String) {
        jump.removeAllItems()
        jump.addItem(withTitle: label("none"))
        var matched = false
        for card in candidates where card.string("id") != selfID && !card.isTelnet && card.string("jumpHostId").isEmpty {
            let item = NSMenuItem(title: card.hostName + " · " + card.endpoint, action: nil, keyEquivalent: "")
            item.representedObject = card
            jump.menu?.addItem(item)
            if card.string("id") == via { jump.select(item); matched = true }
        }
        if !via.isEmpty && !matched {
            if let existing = candidates.first(where: { $0.string("id") == via }) {
                let item = NSMenuItem(title: existing.hostName + " · " + existing.endpoint, action: nil, keyEquivalent: "")
                item.representedObject = existing
                jump.menu?.addItem(item)
                jump.select(item)
            } else {
                // It keeps its place until another choice is made, but can't be saved.
                jump.addItem(withTitle: label("jumpDeleted"))
                jump.lastItem?.representedObject = via
                jump.select(jump.lastItem)
            }
        }
    }

    func refreshJumpCandidates(_ candidates: [Payload], resetPassword: Bool) {
        if resetPassword {
            password.discardSecret()
            clearPassword.state = .off
        }
        let current = selectedJumpID
        populateJumpCandidates(candidates, selecting: current)
        refreshPasswordControl()
        changed?()
    }

    var selectedJumpID: String {
        let item = jump.selectedItem?.representedObject
        return (item as? Payload)?.string("id") ?? item as? String ?? ""
    }
    var hasJumpHost: Bool { jump.indexOfSelectedItem > 0 }

    func keyName(_ id: String) -> String? {
        picker.itemArray.compactMap { $0.representedObject as? Payload }
            .first { $0.string("id") == id }?.string("name")
    }

    func snapshot(into draft: inout Payload, candidates: [Payload]) {
        draft["auth"] = method ?? "password"
        draft["keyId"] = chosenID
        draft["jumpHostId"] = selectedJumpID
        if !selectedJumpID.isEmpty {
            draft["jump"] = jump.selectedItem?.representedObject as? Payload
            draft["refreshedJump"] = candidates.first { $0.string("id") == selectedJumpID } as Any? ?? NSNull()
        }
        draft["passwordCleared"] = clearPassword.state == .on
        draft["passwordEdited"] = clearPassword.state == .on || !password.stringValue.isEmpty
    }

    func rebase(_ latest: Payload?, values: Payload, candidates: [Payload], resetPassword: Bool) {
        selfID = latest?.string("id") ?? ""
        originalPasswordSaved = latest?["passwordSaved"] as? Bool == true
        originalJumpID = latest?.string("jumpHostId") ?? ""
        let cleared = clearPassword.state == .on
        let typed = resetPassword ? "" : password.stringValue
        chosenID = values.string("keyId")
        auth.selectItem(at: auth.indexOfItem(withRepresentedObject: values.string("auth")))
        populateJumpCandidates(candidates, selecting: values.string("jumpHostId"))
        setTelnet(values.isTelnet)
        if !telnetMode && method == "password" && !resetPassword {
            password.stringValue = typed
            if cleared && !clearPassword.isHidden { clearPassword.state = .on }
        }
        refreshPasswordControl()
    }

    func setRouteMatches(_ matches: Bool) {
        routeMatches = matches
        refreshPasswordControl()
    }

    private func refreshPasswordControl() {
        let showSaved = originalPasswordSaved && routeMatches && selectedJumpID == originalJumpID
        clearPassword.isHidden = !showSaved
        if !showSaved { clearPassword.state = .off }
        let clearing = clearPassword.state == .on
        password.placeholderString = label(showSaved && !clearing ? "passwordSaved" : "passwordOnConnect")
        password.isEnabled = !clearing
    }

    func setTelnet(_ telnet: Bool) {
        telnetMode = telnet
        if telnet {
            retire()
            authGrid.isHidden = true
            passwordLine.isHidden = true
            options.isHidden = true
            message.isHidden = true
            changed?()
        } else {
            authGrid.isHidden = false
            updateAuth()
        }
    }

    private func addFullWidth(_ view: NSView, inset: CGFloat = 0) {
        addArrangedSubview(view)
        view.widthAnchor.constraint(equalTo: widthAnchor, constant: -inset).isActive = true
    }

    private var method: String? { auth.selectedItem?.representedObject as? String }
    /// The key that an error can be about, nil without one.
    var refusedKey: String? { telnetMode || method != "key" ? nil : chosenID }
    private var selected: Payload? { picker.selectedItem?.representedObject as? Payload }
    var editingKey: Bool { activeEditor != nil }
    var canSubmit: Bool {
        let jumpValid = jump.indexOfSelectedItem == 0 || jump.selectedItem?.representedObject is Payload
        if telnetMode { return operation == nil && jumpValid }
        return method != nil && activeEditor == nil && operation == nil &&
            (method != "key" || (ready && selected != nil)) && jumpValid
    }

    func apply(to request: inout Payload) -> Bool {
        guard canSubmit else { return false }
        if !telnetMode {
            guard let method else { return false }
            request["auth"] = method
            if method == "key" { request["keyId"] = chosenID }
            if method == "password" {
                if !clearPassword.isHidden && clearPassword.state == .on { request["password"] = "" }
                else if !password.stringValue.isEmpty { request["password"] = password.stringValue }
            }
        }
        if let via = jump.selectedItem?.representedObject as? Payload {
            request["jumpHostId"] = via.string("id")
            request["jumpRevision"] = via.string("revision")
        } else { request["jumpHostId"] = "" }
        return true
    }

    func setSaving(_ saving: Bool) {
        password.isEnabled = !saving && clearPassword.state != .on
        clearPassword.isEnabled = !saving
        auth.isEnabled = !saving
        jump.isEnabled = !saving
        options.isHidden = saving || telnetMode || method != "key"
    }

    func retire() {
        password.discardSecret()
        token = nil
        if let operation { host.cancel(operation) }
        operation = nil
        let open = chooser
        chooser = nil
        open?.cancel(nil)
        passphrase?.discardSecret()
        activeEditor?.removeFromSuperview()
        activeEditor = nil
    }

    func cancelEditor() {
        retire()
        updateAuth()
    }

    func promptPassword() { tell(label("routePassword")) }

    func controlTextDidChange(_ obj: Notification) {
        if message.stringValue == label("routePassword") { tell() }
    }

    private func tell(_ text: String = "") {
        message.stringValue = text
        message.isHidden = text.isEmpty
        changed?()
    }

    private func send(_ body: Payload, completion: @escaping (Payload) -> Void) {
        guard operation == nil else { return }
        let id = UUID()
        token = id
        operation = host.send(body) { [weak self] reply in
            guard let self, self.token == id else { return }
            self.token = nil
            self.operation = nil
            completion(reply)
            if self.keyRefreshPending { self.refreshAfterBackup() }
        }
        if operation == nil {
            token = nil
            completion(["code":"busy"])
        }
        changed?()
    }

    @objc private func jumpChanged() {
        refreshPasswordControl()
        changed?()
    }

    @objc private func toggleClearPassword() {
        password.discardSecret()
        refreshPasswordControl()
    }

    @objc func updateAuth() {
        retire()
        if telnetMode {
            authGrid.isHidden = true
            passwordLine.isHidden = true
            options.isHidden = true
            tell()
            return
        }
        passwordLine.isHidden = method != "password"
        clearPassword.state = .off
        refreshPasswordControl()
        tell()
        options.isHidden = method != "key"
        guard method == "key" else { return }
        reload()
    }

    private var keyRefreshPending = false

    @objc private func refreshAfterBackup() {
        guard method == "key", activeEditor == nil, !telnetMode else { return }
        if operation != nil { keyRefreshPending = true } else { reload() }
    }

    private func reload() {
        keyRefreshPending = false
        ready = false
        picker.isEnabled = false
        picker.removeAllItems()
        picker.addItem(withTitle: label("loading"))
        keyInfo.isHidden = true
        copy.isHidden = true
        delete.isHidden = true
        add.title = label("addKey")
        add.isEnabled = false
        send(["op":"keys"]) { [weak self] reply in
            guard let self else { return }
            picker.removeAllItems()
            add.isEnabled = true
            guard reply.ok, let list = reply.data["keys"] as? [Payload] else {
                picker.addItem(withTitle: label("keyList"))
                add.title = label("retry")
                tell(hostError(reply.string("code"), defaultKey:"keyRead"))
                return
            }
            picker.addItem(withTitle: chosenID.isEmpty ? label("pickKey") : hostError("keyMissing"))
            for summary in list {
                let item = NSMenuItem(title: summary.string("name") + " · " + summary.string("algorithm"),
                                      action: nil, keyEquivalent: "")
                item.representedObject = summary
                picker.menu?.addItem(item)
                if summary.string("id") == chosenID { picker.select(item) }
            }
            picker.isEnabled = true
            ready = true
            refreshSelection()
        }
    }

    @objc private func selectKey() {
        chosenID = selected?.string("id") ?? ""
        refreshSelection()
    }
    private func refreshSelection() {
        keyInfo.stringValue = selected?.string("fingerprint") ?? ""
        keyInfo.isHidden = selected == nil
        copy.isHidden = selected == nil
        delete.isHidden = selected == nil
        tell()
    }

    private func copyPublic() {
        guard let line = selected?.string("publicKey"), !line.isEmpty,
              line.rangeOfCharacter(from: .controlCharacters) == nil else { tell(hostError("invalidKey")); return }
        let board = NSPasteboard.general
        board.clearContents()
        if !board.setString(line, forType: .string) { tell(label("copyFailed")) }
    }

    private func beginEditor(_ title: String) -> NSStackView {
        activeEditor?.removeFromSuperview()
        let banner = NSTextField(labelWithString: label(title))
        banner.font = .systemFont(ofSize: 14, weight: .semibold)
        let stack = NSStackView(views: [banner])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        activeEditor = stack
        options.isHidden = true
        addFullWidth(stack)
        tell()
        return stack
    }

    private func removeKey(revision: String? = nil) {
        guard let selected, operation == nil else { return }
        let key = selected.filter { ["id","name","fingerprint"].contains($0.key) }
        let stack = beginEditor("deleteKey")
        let cancel = HostButton(label("cancel")) { [weak self] in self?.cancelEditor() }
        cancel.keyEquivalent = "\u{1b}"
        let detail = NSTextField(wrappingLabelWithString: label("loading"))
        detail.lineBreakMode = .byCharWrapping
        detail.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        stack.addArrangedSubview(detail)
        detail.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        let buttons = NSStackView(views: [cancel])
        buttons.edgeInsets = NSEdgeInsets(top: 0, left: HostFormLayout.inputInset, bottom: 0, right: 0)
        stack.addArrangedSubview(buttons)
        window?.makeFirstResponder(cancel)
        var request = key
        request["op"] = "deleteKey"
        request["confirm"] = revision != nil
        request["usersRevision"] = revision
        send(request) { [weak self, weak detail, weak buttons] reply in
            guard let self, let detail, let buttons else { return }
            guard reply.ok, let users = reply.data["users"] as? [Payload] else {
                detail.stringValue = hostError(reply.string("code"), defaultKey: "write")
                self.changed?()
                return
            }
            if reply.data["deleted"] as? Bool == true {
                self.chosenID = ""
                self.cancelEditor()
                return
            }
            let identity = selected.string("name") + "\n" + selected.string("fingerprint")
            let current = reply.data.string("usersRevision")
            guard !current.isEmpty, reply.data["deleted"] as? Bool == false else {
                detail.stringValue = hostError("write")
                self.changed?()
                return
            }
            var note = [identity]
            if !users.isEmpty {
                note.append(String(format: label("keyUsers"), users.count) + "\n" +
                    users.map { $0.hostName + " · " + $0.endpoint }.joined(separator:"\n"))
            }
            note.append(label("deleteKeyNote"))
            detail.stringValue = note.joined(separator:"\n\n")
            let remove = HostButton(label("delete")) { [weak self] in self?.removeKey(revision: current) }
            remove.hasDestructiveAction = true
            buttons.addArrangedSubview(remove)
            self.changed?()
        }
    }

    @objc private func inputMethodChanged(_ sender: NSPopUpButton) {
        passphrase?.discardSecret()
        tell()
    }

    private func addKey() {
        if !ready { reload(); return }
        let stack = beginEditor("addKey")
        let name = NSTextField()
        let secret = NSSecureTextField()
        passphrase = secret
        let method = NSPopUpButton()
        name.setAccessibilityLabel(label("keyLabel"))
        secret.setAccessibilityLabel(label("passphrase"))
        method.setAccessibilityLabel(label("keyMethod"))
        for control in [name,secret,method] as [NSControl] {
            control.setContentHuggingPriority(.defaultLow, for: .horizontal)
            control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        name.cell?.isScrollable = true
        secret.cell?.isScrollable = true
        for (code, title) in [("ed25519","Ed25519"), ("rsa4096","RSA 4096"),
                              ("file",label("keyFileMethod")), ("import",label("keyPasteMethod"))] {
            method.addItem(withTitle: title)
            method.lastItem?.representedObject = code
        }
        let remember = NSButton(checkboxWithTitle: label("rememberPass"), target: nil, action: nil)
        let controls = NSGridView(views: [[NSTextField(labelWithString:label("keyLabel")), name],
                                         [NSTextField(labelWithString:label("keyMethod")), method],
                                         [NSTextField(labelWithString:label("passphrase")), secret],
                                         [NSGridCell.emptyContentView, remember]])
        HostFormLayout.align(controls)
        stack.addArrangedSubview(controls)
        controls.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        let cancel = HostButton(label("cancel")) { [weak self] in self?.cancelEditor() }
        cancel.keyEquivalent = "\u{1b}"
        let save = HostButton(label("saveKey"))
        save.keyEquivalent = "\r"
        method.target = self
        method.action = #selector(inputMethodChanged(_:))
        let buttons = NSStackView(views: [cancel, save])
        buttons.edgeInsets = NSEdgeInsets(top: 0, left: HostFormLayout.inputInset, bottom: 0, right: 0)
        stack.addArrangedSubview(buttons)
        let submit: (String, URL?) -> Void = { [weak self, weak save] code, file in
            guard let self, self.operation == nil else { return }
            var request: Payload = ["op":"saveKey","name":name.stringValue,"method":code,"remember":remember.state == .on]
            if code == "file" {
                guard let file else { return }
                request["path"] = file.path
            } else if code == "import" {
                // The Finder offers the name of a copied file as text, which is not a key.
                guard !TerminalView.holdsFile(.general) else { self.tell(label("keyIsFile")); return }
                guard let pem = TerminalView.pasteText(from: .general) else { return }
                guard pem.utf8.count <= 256 * 1024 else { self.tell(hostError("keySize")); return }
                request["pem"] = pem
            }
            request["passphrase"] = secret.stringValue
            secret.discardSecret()
            save?.isEnabled = false
            for control in [name, secret, method, remember] as [NSControl] { control.isEnabled = false }
            self.send(request) { [weak self, weak save] result in
                guard let self else { return }
                save?.isEnabled = true
                for control in [name, secret, method, remember] as [NSControl] { control.isEnabled = true }
                guard result.ok, !result.data.string("id").isEmpty else {
                    self.tell(hostError(result.string("code"),defaultKey:"write"))
                    return
                }
                self.chosenID = result.data.string("id")
                self.cancelEditor()
            }
        }
        save.invoke = { [weak self] in
            guard let self, let code = method.selectedItem?.representedObject as? String else { return }
            guard code == "file" else { submit(code,nil); return }
            guard let window = self.window, self.chooser == nil else { return }
            let panel = NSOpenPanel()
            panel.canChooseDirectories = false
            panel.allowsMultipleSelection = false
            panel.prompt = label("chooseKey")
            self.chooser = panel
            panel.beginSheetModal(for: window) { [weak self, weak panel] response in
                guard let self, let panel, self.chooser === panel else { return }
                self.chooser = nil
                guard response == .OK, panel.url?.isFileURL == true else { return }
                submit(code,panel.url)
            }
        }
        changed?()
        window?.makeFirstResponder(name)
        stack.scrollToVisible(stack.bounds)
    }
}
