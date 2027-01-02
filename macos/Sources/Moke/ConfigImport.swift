// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// Only public preview fields and choices cross this interface.
private final class ImportList {
    private let handle = moke_import_list()
    deinit { moke_import_release(handle) }

    func change(_ edit: Payload) -> Payload? {
        guard let bytes = try? JSONSerialization.data(withJSONObject: edit) else { return nil }
        return bytes.withUnsafeBytes { raw in
            guard let result = moke_import_edit(handle, raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
                else { return nil }
            return try? JSONSerialization.jsonObject(with: Data(bytes: result, count: strlen(result))) as? Payload
        }
    }
}

private final class ImportDocument: NSStackView {
    override var isFlipped: Bool { true }
}

@MainActor final class ConfigImport: NSPanel {
    private let host: Host
    private let only: String?
    private let paths: [String]
    private let list = ImportList()
    private var revision = ""
    private var snapshot = Payload()
    private var pending: UInt64?
    private var finished: ((String?) -> Void)?
    private var firstHost: String?
    private let rows = ImportDocument()
    private let scroll = NSScrollView()
    private let errorNote = NSTextField(wrappingLabelWithString: "")
    private var fieldError: NSView?
    private weak var pathLabel: NSTextField?
    private let keys = NSButton(checkboxWithTitle: label("importKeys"), target: nil, action: nil)
    private let keyFiles = NSTextField(wrappingLabelWithString: "")
    private let keyScroll = NSScrollView()
    private let keyNote = NSTextField(wrappingLabelWithString: label("importKeysNote"))
    private let progress = NSTextField(labelWithString:"")
    private var importing = false
    private let cancel = HostButton(label("cancel"))
    private let submit = HostButton(label("importHosts"))
    private var refresh = [() -> Void]()
    private var entries = [UInt64: Payload]()
    private let name = NSTextField()
    private let pass = NSSecureTextField()
    private let saved = NSPopUpButton()
    private let use = HostButton(label("importKeyUse"))
    private let read = HostButton(label("importHosts"))
    private var summaries = [Payload]()
    // Keys with no readable, approved path and keys that failed are the
    // only ones that will ever need a page in the sheet.
    private var remaining = ArraySlice<Payload>()
    private var needed = [(file: Payload, error: String?)]()
    private var total = 0
    private var agreed = Set<String>()
    private var imported = 0
    private var choosing = false

    init(host: Host, only: String?, paths: [String]) {
        self.host = host
        self.only = only
        self.paths = paths
        super.init(contentRect: NSRect(x: 0, y: 0, width: 700, height: 530),
                   styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        title = label("importTitle")
        isReleasedWhenClosed = false
        minSize = NSSize(width: 370, height: 340)
        let root = contentView!
        rows.orientation = .vertical
        rows.alignment = .leading
        rows.spacing = 10
        rows.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = rows
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        keys.target = self
        keys.action = #selector(includeKeys)
        keyFiles.textColor = .secondaryLabelColor
        keyFiles.font = .systemFont(ofSize: 12)
        errorNote.textColor = .systemRed
        cancel.invoke = { [weak self] in self?.leave() }
        cancel.keyEquivalent = "\u{1b}"
        submit.invoke = { [weak self] in self?.save() }
        submit.keyEquivalent = "\r"
        keyNote.textColor = .secondaryLabelColor
        keyNote.font = keyFiles.font
        progress.font = .systemFont(ofSize:12)
        progress.textColor = .secondaryLabelColor
        progress.setContentCompressionResistancePriority(.defaultLow,for:.horizontal)
        progress.lineBreakMode = .byTruncatingMiddle
        progress.isHidden = true
        let buttons = NSStackView(views: [NSView(), progress, cancel, submit])
        keyScroll.documentView = keyFiles
        keyScroll.drawsBackground = false
        keyScroll.hasVerticalScroller = true
        keyScroll.autohidesScrollers = true
        keyFiles.isSelectable = true
        keyFiles.lineBreakMode = .byCharWrapping
        keyFiles.translatesAutoresizingMaskIntoConstraints = false
        let body = NSStackView(views: [scroll, keys, keyScroll, keyNote, errorNote, buttons])
        body.orientation = .vertical
        body.setCustomSpacing(3, after: keys)
        body.setCustomSpacing(3, after: keyScroll)
        body.alignment = .leading
        body.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(body)
        let clip = scroll.contentView
        NSLayoutConstraint.activate([
            body.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            body.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            body.topAnchor.constraint(equalTo: root.topAnchor, constant: 16),
            body.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -16),
            rows.leadingAnchor.constraint(equalTo: clip.leadingAnchor),
            rows.topAnchor.constraint(equalTo: clip.topAnchor),
            rows.widthAnchor.constraint(equalTo: clip.widthAnchor),
            scroll.heightAnchor.constraint(greaterThanOrEqualToConstant: 110),
            keyFiles.leadingAnchor.constraint(equalTo: keyScroll.contentView.leadingAnchor),
            keyFiles.topAnchor.constraint(equalTo: keyScroll.contentView.topAnchor),
            keyFiles.widthAnchor.constraint(equalTo: keyScroll.contentView.widthAnchor),
            keyScroll.heightAnchor.constraint(equalToConstant: 54)
        ] + [scroll, keyScroll, keyNote, errorNote, buttons].map { $0.widthAnchor.constraint(equalTo: body.widthAnchor) })
        keys.isHidden = true
        keyScroll.isHidden = true
        keyNote.isHidden = true
        errorNote.isHidden = true
        submit.isEnabled = false
    }

    func start(finished: @escaping (String?) -> Void) {
        self.finished = finished
        load()
    }

    func retire() {
        if let pending { host.cancel(pending) }
        pending = nil
        finished = nil
        pass.discardSecret()
        sheetParent?.endSheet(self)
    }

    private func leave() {
        guard pending == nil else { return }
        let done = finished
        retire()
        done?(firstHost)
    }

    override func cancelOperation(_ sender: Any?) { leave() }

    private func warn(_ message: String, below field: NSView? = nil) {
        fieldError?.removeFromSuperview()
        fieldError = nil
        errorNote.isHidden = true
        guard !message.isEmpty else { return }
        guard let field, let index = rows.arrangedSubviews.firstIndex(where: {
            $0 === field || field.isDescendant(of: $0)
        }) else {
            errorNote.stringValue = message
            errorNote.isHidden = false
            return
        }
        let note = line(message)
        note.textColor = .systemRed
        let row = rows.arrangedSubviews[index]
        let error: NSView = row === field ? note : keyRow(note)
        rows.insertArrangedSubview(error, at: index + 1)
        error.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
        fieldError = error
        contentView?.layoutSubtreeIfNeeded()
        rows.scrollToVisible(row.frame.union(error.frame))
    }

    private var disabled = [NSControl]()
    private func setBusy(_ busy: Bool) {
        func disable(_ view: NSView) {
            if let control = view as? NSControl, control.isEnabled,
               (control as? NSTextField)?.isEditable != false {
                disabled.append(control)
                control.isEnabled = false
            }
            if let stack = view as? NSStackView { stack.arrangedSubviews.forEach(disable) }
            if let grid = view as? NSGridView { grid.subviews.forEach(disable) }
        }
        if busy {
            [rows, cancel, submit, keys].forEach(disable)
        } else {
            disabled.forEach { $0.isEnabled = true }
            disabled.removeAll()
        }
    }

    @discardableResult
    private func send(_ command: Payload, then receive: @escaping (ConfigImport, Payload) -> Void) -> Bool {
        guard pending == nil, finished != nil else { return false }
        warn("")
        pending = host.send(command) { [weak self] reply in
            guard let self, pending == reply.number("id") else { return }
            pending = nil
            if !importing { setBusy(false) }
            receive(self, reply)
        }
        guard pending != nil else { warn(hostError("busy")); return false }
        if !importing { setBusy(true) }
        return true
    }

    private func source(_ op: String) -> Payload {
        var args: Payload = ["op":op]
        if !paths.isEmpty { args["files"] = paths }
        return args
    }

    private func load(changed: Bool = false) {
        revision = ""
        submit.isEnabled = false
        send(source("importPreview")) { panel, reply in
            guard reply.ok else {
                panel.submit.isEnabled = false
                panel.warn(hostError("import." + reply.string("code"), defaultKey: "read"))
                return
            }
            let chinese = Bundle.main.preferredLocalizations.first?.hasPrefix("zh") == true
            var edit: Payload = ["preview":reply.data, "chinese":chinese]
            if let only = panel.only { edit["only"] = only }
            panel.revision = reply.data.string("revision")
            panel.change(edit, redraw: true)
            if changed { panel.warn(label("importChanged")) }
        }
    }

    private var choices: [Payload] { snapshot["choices"] as? [Payload] ?? [] }

    private func change(_ edit: Payload, redraw: Bool = false) {
        guard pending == nil, let view = list.change(edit) else { return }
        snapshot = view
        entries = Dictionary(uniqueKeysWithValues: (view["rows"] as? [Payload] ?? []).map { ($0.number("id"), $0) })
        if redraw { drawList() }
        refresh.forEach { $0() }
        submit.title = choices.count == 1 ? label("importOne") : String(format: label("importCount"), choices.count)
        submit.isEnabled = !revision.isEmpty && !choices.isEmpty
        let names = (view["keys"] as? [Payload] ?? []).map { $0.string(paths.isEmpty ? "name" : "path") }
        keys.isHidden = names.isEmpty
        keyScroll.isHidden = names.isEmpty
        keyNote.isHidden = names.isEmpty
        agreed = Set(view["agreed"] as? [String] ?? [])
        keys.state = agreed.isEmpty ? .off : .on
        keyFiles.stringValue = names.joined(separator: "\n")
        keyFiles.toolTip = keyFiles.stringValue
    }

    private func clear() {
        refresh.removeAll()
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        rows.scroll(.zero)
    }

    private func append(_ view: NSView) {
        rows.addArrangedSubview(view)
        view.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
    }

    private func line(_ text: String) -> NSTextField {
        let note = NSTextField(wrappingLabelWithString: text)
        note.font = .systemFont(ofSize: 12)
        note.textColor = .secondaryLabelColor
        note.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return note
    }

    @objc private func includeKeys() { change(["withKeys":keys.state == .on]) }
    @objc private func toggle(_ sender: NSButton) {
        change(["row":sender.tag, "on":sender.state == .on])
    }
    @objc private func group(_ sender: NSButton) {
        guard let groups = snapshot["groups"] as? [Payload] else { return }
        change(["group":sender.tag, "on":groups[sender.tag]["on"] as? Bool != true])
    }
    @objc private func pick(_ sender: NSPopUpButton) {
        guard let action = sender.selectedItem?.representedObject as? String else { return }
        change(["row":sender.tag, "action":action])
    }

    private func drawList() {
        clear()
        append(line(label("importHint")))
        let groups = snapshot["groups"] as? [Payload] ?? []
        if groups.isEmpty { append(line(label("importNone"))) }
        for (index, group) in groups.enumerated() {
            let ids = group["rows"] as? [NSNumber] ?? []
            var heading = group.string("name")
            if group["system"] as? Bool == true { heading = label("systemConfig") }
            else if heading.isEmpty || paths.isEmpty && heading == "config" { heading = label("configuration") }
            let choose = NSButton(checkboxWithTitle: heading, target: self, action: #selector(self.group(_:)))
            choose.tag = index
            choose.font = .boldSystemFont(ofSize: 14)
            choose.allowsMixedState = true
            if ids.contains(where: { (entries[$0.uint64Value]?["actions"] as? [String])?.isEmpty == false }) {
                append(choose)
                refresh.append { [weak self] in
                    guard let groups = self?.snapshot["groups"] as? [Payload] else { return }
                    choose.isEnabled = groups[index]["open"] as? Bool == true
                    choose.state = (groups[index]["on"] as? Bool).map { $0 ? .on : .off } ?? .mixed
                }
            } else { append(NSTextField(labelWithString: heading)) }
            for (position, id) in ids.enumerated() {
                if position > 0 {
                    let divider = NSBox()
                    divider.boxType = .separator
                    append(divider)
                }
                addHost(id.uint64Value)
            }
        }
        for note in snapshot["notes"] as? [String] ?? [] { append(line(note)) }
    }

    private func addHost(_ id: UInt64) {
        guard let entry = entries[id] else { return }
        let actions = entry["actions"] as? [String] ?? []
        let box = NSButton(checkboxWithTitle: "", target: self, action: #selector(toggle(_:)))
        box.tag = Int(id)
        box.setAccessibilityLabel(entry.string("name"))
        let text = line(entry.string("name") + "   " + entry.string("target"))
        text.font = .systemFont(ofSize: 13, weight: .medium)
        if !actions.isEmpty { text.textColor = .labelColor }
        let note = line("")
        let fields = NSStackView(views: [text, note])
        fields.orientation = .vertical
        fields.alignment = .leading
        fields.spacing = 3
        fields.setContentHuggingPriority(.init(1), for: .horizontal)
        fields.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for item in [text, note] { item.widthAnchor.constraint(equalTo: fields.widthAnchor).isActive = true }
        let row = NSStackView()
        row.alignment = .centerY
        if actions.isEmpty {
            let gap = NSView()
            gap.widthAnchor.constraint(equalToConstant: box.fittingSize.width).isActive = true
            row.addArrangedSubview(gap)
        } else { row.addArrangedSubview(box) }
        row.addArrangedSubview(fields)
        let picker = NSPopUpButton()
        if actions.count > 1 {
            for action in actions {
                picker.addItem(withTitle: label(action == "add" ? "importNew" : "importUpdate"))
                picker.lastItem?.representedObject = action
            }
            picker.tag = Int(id)
            picker.target = self
            picker.action = #selector(pick(_:))
            picker.setContentCompressionResistancePriority(.required, for: .horizontal)
            row.addArrangedSubview(picker)
        }
        row.heightAnchor.constraint(greaterThanOrEqualToConstant: 40).isActive = true
        append(row)
        refresh.append { [weak self] in
            guard let item = self?.entries[id] else { return }
            box.state = item["on"] as? Bool == true ? .on : .off
            box.isEnabled = item["open"] as? Bool == true && item["held"] as? Bool != true
            picker.isEnabled = box.isEnabled
            picker.selectItem(at: actions.firstIndex(of: item.string("action")) ?? -1)
            let lines = [item.string("note")] + (item["extras"] as? [String] ?? [])
            note.stringValue = lines.filter { !$0.isEmpty }.joined(separator: "\n")
            note.toolTip = note.stringValue
            note.isHidden = note.stringValue.isEmpty
        }
    }

    private func save() {
        guard !choosing, pending == nil, !choices.isEmpty, !revision.isEmpty else { return }
        var args = source("import")
        args["choices"] = choices
        args["revision"] = revision
        // The host write, all approved reads and the bindings are one
        // operation. Never offer Cancel between its individual requests.
        importing = send(args) { panel, result in
            guard result.ok else {
                panel.endImport()
                if result.string("code") == "conflict" { panel.load(changed:true) }
                else { panel.warn(hostError("import." + result.string("code"))) }
                return
            }
            panel.firstHost = result.data["firstHost"] as? String
            panel.choosing = true
            panel.imported = Int(result.data.number("added") + result.data.number("updated"))
            panel.remaining = (result.data["keys"] as? [Payload] ?? [])[...]
            panel.total = panel.remaining.count
            if panel.total > 0 && !panel.agreed.isEmpty {
                DispatchQueue.main.asyncAfter(deadline:.now()+1) { [weak panel] in
                    guard let panel, panel.importing, panel.finished != nil else { return }
                    panel.progress.isHidden = false
                }
            }
            panel.readApproved()
        }
    }

    private func readApproved() {
        while let file = remaining.popFirst() {
            let path = file.string("path")
            guard !path.isEmpty, agreed.remove(path) != nil else {
                needed.append((file, nil))
                continue
            }
            progress.stringValue = String(format:label("importReadingKeys"),total-remaining.count,total)
            let args = keyCommand(file, name:file.string("name"), passphrase:"")
            let sent = send(args) { panel, reply in
                guard reply.ok else {
                    panel.needed.append((file, reply.string("code")))
                    panel.readApproved()
                    return
                }
                panel.assign(reply.data.string("id"), to:file) { panel, code in
                    if let code { panel.needed.append((file,code)) }
                    panel.readApproved()
                }
            }
            if sent { return }
            needed.append((file,"busy"))
        }
        guard !needed.isEmpty else { leave(); return }
        // A saved-key list is needed only for a choice. Leave the import
        // list in place until all automatic assignments have finished.
        let sent = send(["op":"keys"]) { panel, reply in
            panel.summaries = reply.data["keys"] as? [Payload] ?? []
            panel.chooseKeys(warning:reply.ok ? nil : reply.string("code"))
        }
        if !sent { chooseKeys(warning:"busy") }
    }

    private func endImport() {
        importing = false
        progress.isHidden = true
        setBusy(false)
    }

    private func chooseKeys(warning:String?) {
        endImport()
        title = label("importKeysTitle")
        keys.isHidden = true
        keyScroll.isHidden = true
        keyNote.isHidden = true
        cancel.isHidden = true
        submit.title = label("importFinish")
        submit.invoke = { [weak self] in self?.finishKeys() }
        saved.target = self
        saved.action = #selector(keySelectionChanged)
        use.invoke = { [weak self] in
            guard let self, let id = selectedKey else { return }
            apply(id)
        }
        read.invoke = { [weak self] in self?.readKey() }
        nextKey()
        if let warning, needed.first?.error == nil { warn(hostError(warning, defaultKey:"keyRead")) }
    }

    private func keyRow(_ control: NSView, title: String? = nil) -> NSGridView {
        let caption: NSView = title.map { NSTextField(labelWithString: label($0)) } ?? NSGridCell.emptyContentView
        let grid = NSGridView(views: [[caption, control]])
        HostFormLayout.align(grid)
        if control is NSButton { grid.column(at: 1).xPlacement = .leading }
        return grid
    }

    private func nextKey() {
        pass.discardSecret()
        clear()
        warn("")
        guard let item = needed.first else { leave(); return }
        let file = item.file
        let count = imported == 1 ? label("importStoredOne") : String(format: label("importStored"), imported)
        append(NSTextField(labelWithString: count))
        append(line(label("importKeyPick")))
        let path = file.string("path")
        let names = (file["names"] as? [String] ?? []).joined(separator: " · ")
        let source = path.isEmpty ? file.string("name") : path
        let location = line(names.isEmpty ? source : source + "\n" + String(format: label("importKeyFor"), names))
        location.isSelectable = true
        location.lineBreakMode = .byCharWrapping
        pathLabel = location
        append(location)
        if !summaries.isEmpty {
            saved.removeAllItems()
            saved.addItem(withTitle: label("pickKey"))
            for key in summaries {
                let item = NSMenuItem(title: key.string("name") + " · " + key.string("algorithm"),
                                      action: nil, keyEquivalent: "")
                item.representedObject = key.string("id")
                saved.menu?.addItem(item)
            }
            saved.selectItem(at: 0)
            keySelectionChanged()
            saved.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            saved.cell?.lineBreakMode = .byTruncatingMiddle
            append(keyRow(NSStackView(views: [saved,use])))
        }
        if !path.isEmpty {
            name.setAccessibilityLabel(label("hostName"))
            name.stringValue = file.string("name")
            pass.setAccessibilityLabel(label("passphrase"))
            pass.target = self
            pass.action = #selector(readKey)
            for field in [name, pass] {
                field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
                field.cell?.isScrollable = true
            }
            append(keyRow(name, title: "hostName"))
            append(keyRow(pass, title: "passphrase"))
            append(keyRow(read))
        }
        if needed.count > 1 {
            let skip = HostButton(label("importSkip")) { [weak self] in
                guard let self, pending == nil else { return }
                needed.removeFirst()
                nextKey()
            }
            append(keyRow(skip))
        }
        if item.error == "passphraseRequired" { makeFirstResponder(pass) }
        else if let error = item.error { showKeyError(error) }
    }

    private func showKeyError(_ code:String) {
        let field:NSTextField?
        switch code {
        case "keyName", "keyExists": field = name
        case "passphraseRequired", "wrongPassphrase": field = pass
        case "keyFile", "invalidKey", "keySize": field = pathLabel
        default: field = nil
        }
        if let field, field.isEditable { makeFirstResponder(field) }
        warn(hostError(code), below:field)
    }

    private func keyCommand(_ file:Payload, name:String, passphrase:String) -> Payload {
        ["op":"saveKey", "method":"file", "reuse":true, "remember":false,
         "name":name, "path":file.string("path"), "passphrase":passphrase]
    }

    private var selectedKey: String? { saved.selectedItem?.representedObject as? String }

    @objc private func keySelectionChanged() {
        use.isEnabled = selectedKey != nil
        for control in [name, pass, read] { control.isEnabled = !use.isEnabled }
    }

    // The sheet presents one unresolved key at a time. Done commits this
    // choice and leaves the untouched keys alone. Import and Use advance.
    private func finishKeys() {
        guard let file = needed.first?.file, pending == nil else { return }
        if let id = selectedKey { apply(id, finish: true) }
        else if !file.string("path").isEmpty && (!pass.stringValue.isEmpty || name.stringValue != file.string("name")) {
            importKey(finish: true)
        } else { leave() }
    }

    @objc private func readKey() { importKey(finish: false) }

    private func importKey(finish: Bool) {
        guard let file = needed.first?.file, !file.string("path").isEmpty, pending == nil else { return }
        let args = keyCommand(file, name:name.stringValue, passphrase:pass.stringValue)
        pass.discardSecret()
        send(args) { panel, reply in
            guard reply.ok else { panel.showKeyError(reply.string("code")); return }
            let id = reply.data.string("id")
            if !panel.summaries.contains(where: { $0.string("id") == id }) { panel.summaries.append(reply.data) }
            panel.apply(id, finish: finish)
        }
    }

    private func apply(_ id:String, finish: Bool = false) {
        guard let file = needed.first?.file, pending == nil else { return }
        pass.discardSecret()
        assign(id,to:file) { panel, error in
            if let error { panel.warn(hostError(error)); return }
            if finish { panel.leave(); return }
            panel.needed.removeFirst()
            panel.nextKey()
        }
    }

    private func assign(_ id:String, to file:Payload, then done:@escaping (ConfigImport,String?)->Void) {
        guard !id.isEmpty, let ids = file["hosts"] as? [String], !ids.isEmpty else {
            done(self,"keyFile")
            return
        }
        let sent = send(["op":"useKey", "hosts":ids, "keyId":id]) { panel, reply in
            done(panel,reply.ok ? nil : reply.string("code"))
        }
        if !sent { done(self,"busy") }
    }
}
