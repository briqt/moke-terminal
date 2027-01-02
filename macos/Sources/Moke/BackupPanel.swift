// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import UniformTypeIdentifiers

@MainActor final class BackupPanel: NSObject {
    private let host: Host
    private let resize: () -> Void
    private let zh = Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true
    private weak var window: NSWindow?
    let body = BackupBody()
    private(set) var action = ""
    private var command: UInt64?
    private var leaving = false
    private var next: (() -> Void)?
    private(set) var token: UInt64 = 0
    private var secrets: [NSSecureTextField] = []
    private(set) var status: Payload = [:]
    private var labels: Payload { status["labels"] as? Payload ?? [:] }
    private var attached: Bool { window != nil && window?.contentView === body }
    private var files: [Payload] = []
    private var shown = 30
    private(set) var current: Payload = [:]
    private(set) var mode = NSSegmentedControl()
    private var hint = NSTextField()
    private(set) var choices: [BackupChoice] = []
    private var changes = NSStackView()
    private var restore = HostButton("")
    private var revision = 0
    private var auto = false
    private let keys = ["hosts","keys","networks","fingerprints","settings"]
    private(set) var plan: Payload = [:]
    private var message = ""
    private var failed = false
    private var picker: NSSavePanel?
    private var reuse: NSSegmentedControl?
    private(set) var fields: [String:NSTextField] = [:]
    private var credentialRows: [NSView] = []
    private var passwordNote = NSTextField()
    private var fieldIssues = [String:NSTextField]()
    #if DEBUG
    var testTarget: URL?
    #endif
    private var openForm = false
    private var selectedFile = ""
    private var busy: NSControl?
    private var oldTitle = ""

    init(host: Host, resize: @escaping () -> Void) {
        self.host = host
        self.resize = resize
        super.init()
        body.back.invoke = { [weak self] in self?.home() }
        body.stop.invoke = { [weak self] in self?.home() }
    }
    func show(in panel: NSWindow) {
        if attached && !leaving { return }
        window = panel
        panel.contentView = body
        body.reset(nil, canBack: false)
        body.add(note(label("loading")))
        fit()
        home()
    }

    func leave() {
        window?.defaultButtonCell = nil
        window = nil
        clearSecrets()
        picker?.cancel(nil)
        picker = nil
        finish { }
    }

    private func clearSecrets() {
        secrets.forEach { $0.discardSecret() }
    }

    // A page change does not retire an accepted write. Wait for its actual
    // completion, collect even a late token and close it before opening another.
    private func finish(_ then: @escaping () -> Void) {
        leaving = true
        next = then
        if let command {
            if ["status","open","unlock","preview","list","download","upload","export","configure"].contains(action) {
                host.cancel(command)
            }
            return
        }
        if token != 0 {
            let held = token
            issue("close", ["token":held]) { _ in }
            return
        }
        let resume = next
        next = nil
        leaving = false
        resume?()
    }

    func home(_ notice: String = "", error: Bool = false) {
        clearSecrets()
        finish { [weak self] in
            guard let self, attached else { return }
            current = [:]
            plan = [:]
            selectedFile = ""
            files = []
            shown = 30
            message = notice
            failed = error
            issue("status") { [weak self] data in
                guard let self else { return }
                status = data
                let connected = data["connected"] as? Bool == true
                main(loading: connected)
                if connected { list() }
            }
        }
    }

    private func issue(_ name: String, _ args: Payload = [:], button: NSControl? = nil,
                       progress: String? = nil, done: @escaping (Payload) -> Void) {
        guard command == nil else { return }
        action = name
        busy = button
        button?.isEnabled = false
        if let progress {
            if let row = button as? BackupRow { row.progress(progress) }
            else if let button = button as? NSButton {
                oldTitle = button.title
                button.title = progress
            }
        }
        let cancel = ["upload","configure","export","download","open","unlock"].contains(name)
        body.showStop(cancel)
        body.back.isEnabled = !["save","clear","apply","delete","close"].contains(name)
        if cancel { body.stop.keyEquivalent = "\u{1b}"; body.back.keyEquivalent = "" }
        let complete: (Payload) -> Void = { [weak self] reply in
            guard let self else { return }
            command = nil
            action = ""
            busy?.isEnabled = true
            if progress != nil {
                if let row = busy as? BackupRow { row.progress(nil) }
                else if let button = busy as? NSButton { button.title = oldTitle }
            }
            busy = nil
            body.showStop(false)
            body.stop.keyEquivalent = ""
            body.back.isEnabled = true
            body.back.keyEquivalent = "\u{1b}"
            let data: Payload = reply.ok ? reply.data :
                ["error":"HOST","message":hostError(reply.string("code"),defaultKey:"prefs.readError")]
            if data.number("token") != 0 { token = data.number("token") }
            if name == "close" {
                if data["error"] != nil {
                    leaving = false
                    next = nil
                    report(data.string("message"))
                    return
                }
                token = 0
            }
            if leaving {
                finish(next ?? {})
            } else if attached { done(data); fit() }
        }
        var request = args
        request["op"] = "backup"
        request["action"] = name
        request["zh"] = zh
        command = host.send(request, completion: complete)
        if cancel { fit() }
        if command == nil { complete(["code":"busy"]) }
    }

    func fit() {
        guard attached else { return }
        body.measure()
        resize()
    }
    private func begin(_ title: String? = nil, back: Bool = true) {
        clearSecrets()
        fieldIssues.removeAll()
        fields.removeAll()
        secrets.removeAll()
        credentialRows.removeAll()
        reuse = nil
        window?.defaultButtonCell = nil
        body.reset(title,canBack: title != nil && back)
        body.back.invoke = { [weak self] in self?.home() }
        if !back { body.back.keyEquivalent = "" }
    }
    private func report(_ value: String, error: Bool = true) {
        body.note(value,error:error)
        fit()
    }
    private func note(_ value: String, secondary: Bool = true) -> NSTextField {
        let text = NSTextField(wrappingLabelWithString: value)
        text.preferredMaxLayoutWidth = 470
        text.font = .systemFont(ofSize: secondary ? 12 : 13)
        text.textColor = secondary ? .secondaryLabelColor : .labelColor
        text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return text
    }
    private func button(_ text: String, primary: Bool = false, danger: Bool = false,
                        _ invoke: @escaping () -> Void) -> HostButton {
        let control = HostButton(text,action:invoke)
        if primary {
            control.keyEquivalent = "\r"
            window?.defaultButtonCell = control.cell as? NSButtonCell
        }
        if danger { control.isBordered = false; control.contentTintColor = .systemRed }
        return control
    }
    private func main(loading: Bool = false, listError: String = "") {
        begin()
        let connected = status["connected"] as? Bool == true
        if connected {
            let server = URL(string: status.string("url"))?.host ?? status.string("url")
            let account = status.string("username") + " · " + status.string("directory")
            let time = status.string("lastBackup")
            let last = time.isEmpty ? "" : String(format: backupLabel("sync_last_backup"), time)
            let upload = BackupRow("square.and.arrow.up",backupLabel("sync_upload"), last) {}
            upload.invoke = { [weak self, weak upload] in
                self?.whenAvailable { [weak self, weak upload] in
                    self?.issue("upload",button:upload,progress:backupLabel("sync_uploading")) { [weak self] data in
                        if data["error"] != nil { self?.home(data.string("message"),error:true) }
                        else { self?.home(String(format:backupLabel("sync_uploaded"),data.string("name"))) }
                    }
                }
            }
            body.section("WebDAV")
            body.group([BackupRow("externaldrive.connected.to.line.below",server,account,opens:true) { [weak self] in
                self?.form(connection:true)
            },upload])
            let refresh = button(backupLabel("refresh")) { [weak self] in
                guard let self, command == nil else { return }
                files = []
                main(loading:true)
                list()
            }
            refresh.isEnabled = !loading
            refresh.controlSize = .small
            body.section(labels.string("backups"),action:refresh)
            if loading { body.add(note(label("loading"))) }
            else if !listError.isEmpty {
                let text = note(listError)
                text.textColor = .systemRed
                body.add(text)
            } else if files.isEmpty { body.add(note(backupLabel("sync_no_backups"))) }
            else {
                let rows = files.prefix(shown).map { item in
                    let title = item.string("title")
                    let row = BackupRow("doc.badge.clock",title,item.string("subtitle"),opens:true) {}
                    row.invoke = { [weak self,weak row] in
                        guard let self, command == nil else { return }
                        selectedFile = item.string("name")
                        issue("download", ["item":item],button:row,progress:backupLabel("sync_backup_loading")) { [weak self] in
                            self?.opened($0)
                        }
                    }
                    return row
                }
                body.group(rows)
                if shown < files.count {
                    body.actions(button(backupLabel("more")) { [weak self] in
                        guard let self else { return }
                        shown += 30
                        main()
                    })
                }
            }
        } else {
            body.add(note(backupLabel("sync_empty_hint")))
        }
        body.section(backupLabel("sync_files"))
        let load = BackupRow("doc.badge.arrow.up",backupLabel("sync_file_restore"),backupLabel("sync_file_restore_hint")) {}
        load.invoke = { [weak self,weak load] in
            self?.whenAvailable { [weak self,weak load] in self?.choose(load) }
        }
        body.group([BackupRow("square.and.arrow.down",backupLabel("sync_file_export"),backupLabel("sync_file_export_hint"),opens:true) { [weak self] in
            self?.form(connection:false)
        },load])
        if !connected {
            body.section("WebDAV")
            body.group([BackupRow("cloud",backupLabel("sync_setup_webdav"),opens:true) { [weak self] in self?.form(connection:true) }])
        }
        let problem = status.string("message")
        if !problem.isEmpty { report(problem) }
        else { report(message,error:failed) }
    }

    private func list() {
        issue("list") { [weak self] data in
            guard let self else { return }
            files = data["items"] as? [Payload] ?? []
            main(listError:data.string("message"))
        }
    }

    // A slow WebDAV listing must not block an offline import or export.
    private func whenAvailable(_ operation: @escaping () -> Void) {
        if action == "list" { finish { [weak self] in if self?.attached == true { operation() } } }
        else if command == nil && !leaving { operation() }
    }

    private func choose(_ source: NSControl?) {
        guard let window, picker == nil else { return }
        let dialog = NSOpenPanel()
        dialog.allowsMultipleSelection = false
        dialog.canChooseDirectories = false
        dialog.resolvesAliases = true
        picker = dialog
        dialog.beginSheetModal(for:window) { [weak self,weak source] response in
            guard let self else { return }
            picker = nil
            if response == .OK, let url = dialog.url, attached { read(url,source:source) }
        }
    }
    func read(_ url: URL, source: NSControl? = nil) {
        guard url.isFileURL else { return }
        selectedFile = url.lastPathComponent
        issue("open",["path":url.path],button:source,progress:backupLabel("sync_file_loading")) { [weak self] in self?.opened($0) }
    }
    private func save(_ name: String) {
        guard let window, picker == nil, token != 0 else { return }
        let dialog = NSSavePanel()
        let destination = BackupDestination()
        dialog.delegate = destination
        dialog.nameFieldStringValue = name
        dialog.canCreateDirectories = true
        if let type = UTType(filenameExtension:"mokesync") { dialog.allowedContentTypes = [type] }
        picker = dialog
        dialog.beginSheetModal(for:window) { [weak self] response in
            guard let self else { return }
            picker = nil
            guard attached, response == .OK, let url = dialog.url, url.isFileURL else { home(); return }
            save(to:url, name:name, replace:destination.confirmed(url))
        }
    }
    private func save(to url: URL, name: String, replace: Bool) {
        issue("save",["token":token,"path":url.path,"replace":replace]) { [weak self] data in
            guard let self else { return }
            if data["error"] == nil { home(backupLabel("sync_file_saved")) }
            else {
                begin(backupLabel("sync_file_export"))
                body.add(note(data.string("message"),secondary:false))
                body.actions(button(backupLabel("saveAgain"),primary:true) { [weak self] in self?.save(name) })
                fit()
            }
        }
    }

    private func confirm(_ title: String, _ message: String, _ answer: String, dangerous: Bool,
                         proceed: @escaping () -> Void) {
        guard let window, window.attachedSheet == nil, command == nil else { return }
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.addButton(withTitle:label("cancel")).keyEquivalent = "\r"
        let yes = alert.addButton(withTitle:answer)
        yes.hasDestructiveAction = dangerous
        yes.keyEquivalent = ""
        alert.beginSheetModal(for:window) { response in
            if response == .alertSecondButtonReturn { proceed() }
        }
    }
}

extension BackupPanel {
    @discardableResult
    private func field(_ id: String, _ title: String, _ value: String = "", secure: Bool = false,
                       help: String = "", placeholder: String = "", error: Bool = false) -> NSView {
        let input: NSTextField
        if secure {
            let secret = NSSecureTextField()
            secret.allowsEditingTextAttributes = false
            secrets.append(secret)
            input = secret
        } else { input = NSTextField() }
        fields[id] = input
        input.identifier = .init(id)
        input.stringValue = value
        input.placeholderString = placeholder
        input.setAccessibilityLabel(title)
        input.setAccessibilityHelp(help)
        input.setContentHuggingPriority(.defaultLow, for: .horizontal)
        input.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        input.lineBreakMode = .byTruncatingMiddle
        let name = NSTextField(labelWithString: title)
        name.alignment = .right
        name.widthAnchor.constraint(equalToConstant: zh ? 94 : 169).isActive = true
        let row = NSStackView(views: [name,input])
        row.alignment = .firstBaseline
        let block = NSStackView(views: [row])
        block.orientation = .vertical
        block.alignment = .leading
        block.spacing = 3
        row.widthAnchor.constraint(equalTo: block.widthAnchor).isActive = true
        let message = note("")
        message.textColor = .systemRed
        message.preferredMaxLayoutWidth = zh ? 365 : 290
        let indent = NSView()
        indent.widthAnchor.constraint(equalToConstant: zh ? 94 : 169).isActive = true
        let problem = NSStackView(views: [indent,message])
        problem.isHidden = true
        block.addArrangedSubview(problem)
        problem.widthAnchor.constraint(equalTo: block.widthAnchor).isActive = true
        fieldIssues[id] = message
        if !help.isEmpty {
            let text = note(help)
            if error { text.textColor = .systemRed }
            let guide = NSView()
            guide.widthAnchor.constraint(equalToConstant: zh ? 94 : 169).isActive = true
            let hint = NSStackView(views: [guide,text])
            text.preferredMaxLayoutWidth = zh ? 365 : 290
            block.addArrangedSubview(hint)
            hint.widthAnchor.constraint(equalTo: block.widthAnchor).isActive = true
        }
        body.add(block)
        return block
    }

    func form(connection: Bool) {
        whenAvailable { [weak self] in self?.editForm(connection:connection) }
    }

    private func editForm(connection: Bool) {
        let connected = status["connected"] as? Bool == true
        let saved = status["hasPassphrase"] as? Bool == true
        let serverTitle = connected ? "WebDAV" : backupLabel("sync_setup_webdav")
        begin(connection ? serverTitle : backupLabel("sync_file_export"))
        openForm = connection
        if connection {
            field("url",backupLabel("webdav_url"),status.string("url"),help:backupLabel("webdav_url_hint"))
            field("username",labels.string("username"),status.string("username"))
            field("password",label("password"),secure:true,help:backupLabel("webdav_password_hint"))
            field("directory",backupLabel("webdav_directory"),status.string("directory"),help:backupLabel("webdav_directory_hint"))
        }
        body.section(backupLabel("sync_encryption"))
        if saved && !connection {
            let options = NSSegmentedControl(labels: [backupLabel("sync_file_reuse"),backupLabel("sync_file_other")],
                                            trackingMode:.selectOne, target:self, action:#selector(passwordMode))
            options.selectedSegment = 0
            options.setAccessibilityLabel(backupLabel("sync_encryption"))
            reuse = options
            body.add(options)
        }
        credentialRows = [
            field("passphrase",backupLabel("sync_password"),secure:true,
                  placeholder: connection && saved ? backupLabel("sync_password_keep_hint") : ""),
            field("confirm",labels.string("confirmPassphrase"),secure:true)
        ]
        passwordNote = note("")
        body.add(passwordNote)
        let primary = connection ? label(connected ? "save" : "connect") : backupLabel("sync_file_encrypt")
        let submit = button(primary,primary:true) {}
        submit.invoke = { [weak self,weak submit] in self?.submit(submit) }
        body.actions(submit)
        if connection && (connected || status["unreadable"] as? Bool == true) {
            removeOption()
        }
        passwordMode()
        if let input = fields[connection ? "url" : "passphrase"], !input.isHiddenOrHasHiddenAncestor { window?.makeFirstResponder(input) }
    }

    @objc private func passwordMode() {
        fieldIssues.values.forEach { $0.superview?.isHidden = true }
        let existing = reuse?.selectedSegment == 0
        credentialRows.forEach { $0.isHidden = existing }
        if existing { clearSecrets() }
        passwordNote.stringValue = backupLabel(existing ? "sync_file_reuse_hint" :
            openForm && status["connected"] as? Bool == true ? "sync_password_note" : "sync_file_password_hint")
        fit()
    }

    private func removeOption() {
        let remove = button(backupLabel("webdav_remove"),danger:true) { [weak self] in
            self?.confirm(backupLabel("webdav_remove_title"),backupLabel("webdav_remove_message"),
                          backupLabel("webdav_remove_action"),dangerous:true) { [weak self] in
                self?.issue("clear",["confirmed":true]) { [weak self] data in
                    self?.home(data.string("message"),error:data["error"] != nil)
                }
            }
        }
        let line = NSBox()
        line.boxType = .separator
        body.add(line)
        body.actions(remove)
    }

    private func fieldProblem(_ key: String, _ reason: String) {
        guard let message = fieldIssues[key] else { report(reason); return }
        message.stringValue = reason
        message.superview?.isHidden = false
        if let input = fields[key] {
            window?.makeFirstResponder(input)
            if input is NSSecureTextField { input.selectText(nil) }
        }
        fit()
        message.scrollToVisible(message.bounds)
        NSAccessibility.post(element: message, notification: .valueChanged)
    }

    private func submit(_ submit: NSButton?) {
        guard command == nil else { return }
        fieldIssues.values.forEach { $0.superview?.isHidden = true }
        var args = Payload()
        func value(_ key: String) -> String { fields[key]?.stringValue ?? "" }
        func problem(_ key: String,_ reason: String) {
            fieldProblem(key,backupLabel(reason))
        }
        if openForm {
            for key in ["url","username","password","directory"] {
                if key != "directory" && value(key).isEmpty { problem(key,"webdav_required"); return }
                args[key] = value(key)
            }
        }
        let keep = openForm && status["hasPassphrase"] as? Bool == true &&
            value("passphrase").isEmpty && value("confirm").isEmpty
        if !keep && reuse?.selectedSegment != 0 {
            let pass = value("passphrase")
            if pass.unicodeScalars.count < 8 { problem("passphrase","sync_password_short"); return }
            if !pass.utf8.elementsEqual(value("confirm").utf8) { problem("confirm","sync_password_mismatch"); return }
            args["passphrase"] = pass
        }
        body.note("")
        setEditing(false)
        if openForm {
            issue("configure",args,button:submit,progress:backupLabel("sync_connecting")) { [weak self] data in
                guard let self else { return }
                if data["error"] == nil { home() }
                else {
                    setEditing(true)
                    switch data.string("error") {
                    case "AUTH": fieldProblem("password",data.string("message"))
                    case "INVALID_URL", "CERTIFICATE", "NETWORK": fieldProblem("url",data.string("message"))
                    case "FORBIDDEN", "NOT_FOUND": fieldProblem("directory",data.string("message"))
                    default: report(data.string("message"))
                    }
                    if data.string("error") == "UNCONFIRMED" {
                        issue("status") { [weak self] updated in self?.status = updated }
                    }
                }
            }
        } else {
            issue("export",args,button:submit,progress:backupLabel("encrypting")) { [weak self] data in
                guard let self else { return }
                setEditing(true)
                if data["error"] != nil { report(data.string("message")); return }
                clearSecrets()
                #if DEBUG
                if let target = testTarget { save(to:target,name:data.string("name"),replace:false); return }
                #endif
                save(data.string("name"))
            }
        }
    }

    private func setEditing(_ enabled: Bool) {
        fields.values.forEach { $0.isEnabled = enabled }
        reuse?.isEnabled = enabled
    }

    private func opened(_ data: Payload) {
        if data.number("token") == 0 { report(data.string("message")); return }
        current = data
        if data.number("file") != 0 { review(); return }
        begin(backupLabel("restoreTitle"))
        let row = data["item"] as? Payload
        body.add(note(row?.string("title") ?? selectedFile, secondary:false))
        let code = data.string("error")
        if code == "PASSWORD_REQUIRED" || code == "WRONG_PASSWORD" {
            body.section(backupLabel("sync_backup_password_title"))
            field("passphrase",backupLabel("sync_password"),secure:true,
                  help:code == "WRONG_PASSWORD" ? data.string("message") : backupLabel("sync_backup_password_hint"),
                  error:code == "WRONG_PASSWORD")
            let unlock = button(backupLabel("sync_backup_unlock"),primary:true) {}
            unlock.invoke = { [weak self,weak unlock] in self?.unlock(unlock) }
            body.actions(unlock)
            window?.makeFirstResponder(fields["passphrase"])
        } else { body.note(data.string("message")) }
        deleteOption()
        fit()
    }

    private func unlock(_ button: NSButton?) {
        guard command == nil else { return }
        guard let pass = fields["passphrase"]?.stringValue, !pass.isEmpty else {
            fieldProblem("passphrase",backupLabel("webdav_required"))
            return
        }
        setEditing(false)
        issue("unlock",["token":token,"passphrase":pass],button:button,progress:backupLabel("sync_file_loading")) { [weak self] data in
            guard let self else { return }
            setEditing(true)
            if data["error"] != nil {
                if data.number("token") != 0 { current = data }
                fieldProblem("passphrase",data.string("message"))
            } else { opened(data) }
        }
    }

    private func deleteOption() {
        guard let item = current["item"] as? Payload else { return }
        let control = button(backupLabel("sync_delete_backup"),danger:true) {}
        control.invoke = { [weak self,weak control] in
            guard let self, command == nil else { return }
            confirm(current.string("deleteTitle"),current.string("deleteMessage"),
                    backupLabel("sync_delete_backup"),dangerous:true) { [weak self,weak control] in
                self?.issue("delete",["item":item,"confirmed":true],button:control,progress:backupLabel("sync_deleting")) { [weak self] data in
                    self?.home(data.string("message"),error:data["error"] != nil)
                }
            }
        }
        let line = NSBox()
        line.boxType = .separator
        body.add(line)
        body.actions(control)
    }
}

extension BackupPanel {
    private func review() {
        auto = false
        begin(backupLabel("restoreTitle"))
        let source = [current.string("title"),current.string("subtitle")].filter { !$0.isEmpty }.joined(separator:" · ")
        body.add(note(source.isEmpty ? selectedFile : source,secondary:false))
        body.section(backupLabel("sync_restore_what"))
        let counts = current["counts"] as? Payload ?? [:]
        choices = keys.map { key in
            let n = Int(counts.number(key))
            let caption = n == 1 ? backupLabel("one") : String(format:backupLabel("count"),n)
            return BackupChoice(backupLabel("sync_cat_" + key),count:caption,selected:true) { [weak self] in
                self?.changed(key)
            }
        }
        body.group(choices)
        let title = NSTextField(labelWithString:backupLabel("sync_mode"))
        title.font = .systemFont(ofSize:13,weight:.semibold)
        mode = NSSegmentedControl(labels:[backupLabel("sync_mode_merge"),backupLabel("sync_mode_replace")],
                                  trackingMode:.selectOne,target:self,action:#selector(changeMode))
        mode.selectedSegment = 0
        mode.setAccessibilityLabel(title.stringValue)
        body.add(NSStackView(views:[title,NSView(),mode]))
        hint = note(labels.string("mergeHint"))
        body.add(hint)
        body.section(backupLabel("sync_preview"))
        changes = NSStackView()
        changes.orientation = .vertical
        changes.spacing = 5
        changes.alignment = .leading
        body.add(changes)
        restore = button(backupLabel("sync_restore"),primary:true) { [weak self] in self?.confirmRestore() }
        body.actions(restore)
        deleteOption()
        changed("")
        window?.makeFirstResponder(choices.first)
    }

    @objc private func changeMode() { changed("") }
    private func changed(_ key: String) {
        if key == "hosts" { auto = choices[0].state == .on }
        if key == "keys" || key == "networks" { auto = false }
        revision += 1
        plan = [:]
        restore.isEnabled = false
        hint.stringValue = labels.string(mode.selectedSegment == 1 ? "replaceHint" : "mergeHint")
        if command == nil { preview() }
    }

    private func preview() {
        let generation = revision
        let selected = zip(keys,choices).compactMap { $1.state == .on ? $0 : nil }
        let request: Payload = ["file":current.number("file"),"categories":selected,
                                "replace":mode.selectedSegment == 1,"auto":auto]
        issue("preview",request) { [weak self] data in
            guard let self else { return }
            if generation != revision { preview(); return }
            auto = false
            changes.arrangedSubviews.forEach { $0.removeFromSuperview() }
            if data["error"] != nil {
                let retry = button(backupLabel("sync_result_repreview")) { [weak self] in self?.preview() }
                changes.addArrangedSubview(retry)
                report(data.string("message"))
                return
            }
            body.note("")
            plan = data
            let applied = data["categories"] as? [String] ?? []
            for (key,control) in zip(keys,choices) { control.state = applied.contains(key) ? .on : .off }
            hint.stringValue = data.string("modeHint")
            for line in data["lines"] as? [String] ?? [] {
                let text = note(line,secondary:false)
                changes.addArrangedSubview(text)
                text.widthAnchor.constraint(equalTo: changes.widthAnchor).isActive = true
            }
            restore.isEnabled = data["canApply"] as? Bool == true
            fit()
        }
    }
    private func confirmRestore() {
        let number = plan.number("preview")
        guard restore.isEnabled, number != 0 else { return }
        confirm(plan.string("confirmTitle"),plan.string("confirmMessage"),backupLabel("sync_restore"),
                dangerous:plan["dangerous"] as? Bool == true) { [weak self] in self?.apply(number) }
    }

    func apply(_ number: UInt64) {
        guard number == plan.number("preview"), restore.isEnabled, command == nil else { return }
        choices.forEach { $0.isEnabled = false }
        mode.isEnabled = false
        issue("apply",["preview":number,"confirmed":true],button:restore,progress:backupLabel("sync_restoring")) { [weak self] data in
            guard let self else { return }
            if data["error"] != nil {
                mode.isEnabled = true
                choices.forEach { $0.isEnabled = true }
                restore.isEnabled = false
                let retry = button(backupLabel("sync_result_repreview")) { [weak self] in self?.changed("") }
                changes.addArrangedSubview(retry)
                report(data.string("message"))
                return
            }
            result(data)
        }
    }

    private func result(_ data: Payload) {
        begin(data.string("title"),back:false)
        for line in data["lines"] as? [String] ?? [] { body.add(note(line,secondary:false)) }
        if let networks = data["needsLogin"] as? [String], !networks.isEmpty {
            body.section(data.string("loginTitle"))
            body.add(note(networks.joined(separator:"\n"),secondary:false))
            body.add(note(backupLabel("sync_result_login_hint")))
        }
        let done = button(backupLabel("sync_done"),primary:true) { [weak self] in self?.home() }
        if data["retry"] as? Bool == true {
            body.actions(button(backupLabel("sync_result_repreview")) { [weak self] in self?.review() },done)
        } else { body.actions(done) }
        fit()
        window?.makeFirstResponder(done)
    }
}

// Remember the destination while the system save panel still owns the
// overwrite decision. A file appearing after dismissal is never authorized.
@MainActor private final class BackupDestination: NSObject, NSOpenSavePanelDelegate {
    private var existing: NSObject?

    private func identity(_ url: URL) -> NSObject? {
        try? url.resourceValues(forKeys:[.fileResourceIdentifierKey]).fileResourceIdentifier as? NSObject
    }

    func panel(_ sender: Any, validate url: URL) throws {
        existing = identity(url)
    }

    func confirmed(_ url: URL) -> Bool {
        guard let existing else { return false }
        var current = url
        current.removeAllCachedResourceValues()
        return existing.isEqual(identity(current))
    }
}
