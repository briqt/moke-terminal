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
    private var finished: (() -> Void)?
    private let rows = ImportDocument()
    private let scroll = NSScrollView()
    private let errorNote = NSTextField(wrappingLabelWithString: "")
    private var fieldError: NSView?
    private weak var pathLabel: NSTextField?
    private let keys = NSButton(checkboxWithTitle: label("importKeys"), target: nil, action: nil)
    private let keyFiles = NSTextField(wrappingLabelWithString: "")
    private let keyScroll = NSScrollView()
    private let cancel = HostButton(label("cancel"))
    private let submit = HostButton(label("importHosts"))
    private var refresh = [() -> Void]()
    private var entries = [UInt64: Payload]()
    private let name = NSTextField()
    private let pass = NSSecureTextField()
    private let saved = NSPopUpButton()
    private var summaries = [Payload]()
    private var needed = [Payload]()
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
        let buttons = NSStackView(views: [NSView(), cancel, submit])
        keyScroll.documentView = keyFiles
        keyScroll.drawsBackground = false
        keyScroll.hasVerticalScroller = true
        keyScroll.autohidesScrollers = true
        keyFiles.isSelectable = true
        keyFiles.lineBreakMode = .byCharWrapping
        keyFiles.translatesAutoresizingMaskIntoConstraints = false
        let body = NSStackView(views: [scroll, keys, keyScroll, errorNote, buttons])
        body.orientation = .vertical
        body.setCustomSpacing(3, after: keys)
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
        ] + [scroll, keyScroll, errorNote, buttons].map { $0.widthAnchor.constraint(equalTo: body.widthAnchor) })
        keys.isHidden = true
        keyScroll.isHidden = true
        errorNote.isHidden = true
        submit.isEnabled = false
    }

    func start(finished: @escaping () -> Void) {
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
        done?()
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

    private func send(_ command: Payload, then receive: @escaping (ConfigImport, Payload) -> Void) {
        guard pending == nil, finished != nil else { return }
        warn("")
        pending = host.send(command) { [weak self] reply in
            guard let self, pending == reply.number("id") else { return }
            pending = nil
            setBusy(false)
            receive(self, reply)
        }
        if pending != nil { setBusy(true) }
        else { warn(hostError("busy")) }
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
        agreed = Set(view["agreed"] as? [String] ?? [])
        keys.state = agreed.isEmpty ? .off : .on
        keyFiles.stringValue = (names + [label("importKeysNote")]).joined(separator: "\n")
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
        send(args) { panel, result in
            if result.string("code") == "conflict" { panel.load(changed: true); return }
            guard result.ok else { panel.warn(hostError("import." + result.string("code"))); return }
            panel.needed = result.data["keys"] as? [Payload] ?? []
            if panel.needed.isEmpty { panel.leave(); return }
            panel.choosing = true
            panel.imported = Int(result.data.number("added") + result.data.number("updated"))
            panel.title = label("importKeysTitle")
            panel.keys.isHidden = true
            panel.keyScroll.isHidden = true
            panel.cancel.title = label("importFinish")
            panel.submit.isHidden = true
            panel.send(["op":"keys"]) { view, result in
                guard result.ok, let keys = result.data["keys"] as? [Payload] else {
                    view.keyListFailed(result.string("code"))
                    return
                }
                view.summaries = keys
                view.nextKey()
            }
            if panel.pending == nil { panel.keyListFailed("busy") }
        }
    }

    private func keyListFailed(_ code: String) {
        agreed.removeAll()
        nextKey()
        warn(hostError(code, defaultKey: "keyRead"))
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
        guard let file = needed.first else { leave(); return }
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
            for key in summaries {
                saved.menu?.addItem(NSMenuItem(title: key.string("name") + " · " + key.string("algorithm"),
                                               action: nil, keyEquivalent: ""))
            }
            saved.selectItem(at: 0)
            let use = HostButton(label("importKeyUse")) { [weak self] in
                guard let self, summaries.indices.contains(saved.indexOfSelectedItem) else { return }
                assign(summaries[saved.indexOfSelectedItem].string("id"))
            }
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
            let read = HostButton(label("importHosts")) { [weak self] in self?.readKey() }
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
        if agreed.remove(path) != nil { readKey() }
    }

    @objc private func readKey() {
        guard let file = needed.first, !file.string("path").isEmpty, pending == nil else { return }
        let args: Payload = ["op":"saveKey", "method":"file", "reuse":true, "remember":false,
                             "name":name.stringValue, "path":file.string("path"), "passphrase":pass.stringValue]
        pass.discardSecret()
        send(args) { panel, reply in
            guard reply.ok else {
                let code = reply.string("code")
                let field: NSTextField?
                switch code {
                case "keyName", "keyExists": field = panel.name
                case "passphraseRequired", "wrongPassphrase": field = panel.pass
                case "keyFile", "invalidKey", "keySize": field = panel.pathLabel
                default: field = nil
                }
                if let field, field.isEditable { panel.makeFirstResponder(field) }
                panel.warn(hostError(code), below: field)
                return
            }
            let id = reply.data.string("id")
            if !panel.summaries.contains(where: { $0.string("id") == id }) { panel.summaries.append(reply.data) }
            panel.assign(id)
        }
    }

    private func assign(_ id: String) {
        guard let file = needed.first, let ids = file["hosts"] as? [String] else { return }
        pass.discardSecret()
        send(["op":"useKey", "hosts":ids, "keyId":id]) { panel, reply in
            guard reply.ok else { panel.warn(hostError(reply.string("code"))); return }
            panel.needed.removeFirst()
            panel.nextKey()
        }
    }
}
