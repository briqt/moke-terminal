// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

// The text field's own bezel is translucent. Cover the old name and
// metadata while an inline edit is active.
@MainActor private final class NameField: NSTextField {
    override func draw(_ dirtyRect:NSRect) {
        NSColor.windowBackgroundColor.setFill()
        bounds.fill()
        super.draw(dirtyRect)
    }
}

/// The edit belongs to the row and pane captured by the file host. A
/// change of selection while the field is open never retargets it.
@MainActor final class FileNameEditor: NSObject, NSTextFieldDelegate {
    weak var panel: FileInspector?
    let field: NSTextField = NameField()
    private let icon = NSImageView()
    private let error = NSTextField(labelWithString:"")
    private var original: FileKey?
    private var pane: UInt64?
    private var submitted = false
    var active: Bool { pane != nil }
    var creating: Bool { active && original == nil }
    var height: CGFloat { creating ? error.isHidden ? 32 : 52 : 0 }
    var focused: Bool { field.currentEditor() != nil }

    override init() {
        super.init()
        field.delegate = self
        field.font = .systemFont(ofSize:13)
        field.bezelStyle = .roundedBezel
        field.lineBreakMode = .byTruncatingMiddle
        error.font = .systemFont(ofSize:11)
        error.textColor = .labelColor
        error.drawsBackground = true
        error.backgroundColor = .windowBackgroundColor
        error.lineBreakMode = .byTruncatingTail
    }

    func reset() {
        let held = focused
        pane = nil
        field.removeFromSuperview()
        icon.removeFromSuperview()
        error.removeFromSuperview()
        panel?.body.needsLayout = true
        if held && panel?.visible == true { panel?.focus() }
    }

    func show(_ value:Payload?, in panel:FileInspector, view:UInt64) {
        guard let value else { reset(); return }
        let first = !active
        self.panel = panel
        pane = view
        // Changing the responder can end the existing field editor. Its
        // delegate must not resubmit a name rejected by the host.
        submitted = true
        defer { submitted = false }
        original = FileKey(raw:value["key"])
        let text = value.string("text")
        field.stringValue = text
        field.setAccessibilityLabel(fileLabel(original == nil ? value.string("operation") == "createFolder" ? "newFolder" : "newFile" : "rename"))
        icon.isHidden = !creating
        let folder = value.string("operation") == "createFolder"
        icon.image = NSImage(systemSymbolName:folder ? "folder.fill" : "doc",accessibilityDescription:nil)
        icon.contentTintColor = folder ? .controlAccentColor : .secondaryLabelColor
        let message = FileStatus(value["error"])?.text ?? ""
        error.stringValue = message
        error.toolTip = message
        error.isHidden = message.isEmpty
        if field.superview == nil {
            panel.body.addSubview(icon)
            panel.body.addSubview(field)
            panel.body.addSubview(error)
        }
        if let original, let index = panel.list.indices[original] {
            panel.table.scrollRowToVisible(index + panel.list.offset)
        }
        panel.body.needsLayout = true
        panel.body.layoutSubtreeIfNeeded()
        if focused || (first && panel.focused) {
            if !focused { panel.owner?.window.makeFirstResponder(field) }
            let prefix = text.utf8.prefix(Int(value.number("selectionEnd")))
            let length = String(decoding:prefix,as:UTF8.self).utf16.count
            field.currentEditor()?.selectedRange = NSRange(location:0,length:length)
        }
        if !message.isEmpty {
            NSAccessibility.post(element:NSApp as Any, notification:.announcementRequested,
                                 userInfo:[.announcement:message,.priority:NSAccessibilityPriorityLevel.medium.rawValue])
        }
    }

    func layout(top:CGFloat,bottom:CGFloat) {
        guard active, let panel else { return }
        var y = top + 3
        if let original, let index = panel.list.indices[original] {
            let rect = panel.table.convert(panel.table.rect(ofRow:index + panel.list.offset),to:panel.body)
            y = min(max(top,rect.minY+3),max(top,bottom-28))
        }
        icon.frame = NSRect(x:17,y:y+4,width:18,height:18)
        let x:CGFloat = 42
        field.frame = NSRect(x:x,y:y,width:panel.body.bounds.width-x-10,height:26)
        error.frame = NSRect(x:x,y:y+46 > bottom ? y-20 : y+26,width:panel.body.bounds.width-x-10,height:20)
    }

    func controlTextDidChange(_ notification:Notification) {
        guard let pane, !submitted, (field.currentEditor() as? NSTextView)?.hasMarkedText() != true else { return }
        error.isHidden = true
        panel?.body.needsLayout = true
        panel?.send("draft",["text":field.stringValue],pane:pane)
    }
    func controlTextDidEndEditing(_ notification:Notification) { submit() }
    func submit() {
        guard let pane, let panel, pane == panel.current, !submitted else { return }
        submitted = true
        panel.send("submit",["text":field.currentEditor()?.string ?? field.stringValue],pane:pane)
    }
    func refused() { submitted = false }
    func cancel() {
        guard let pane, !submitted else { return }
        submitted = true
        panel?.send("cancelEdit",pane:pane)
    }
    func control(_ control:NSControl, textView:NSTextView, doCommandBy selector:Selector)->Bool {
        guard !textView.hasMarkedText() else { return false }
        switch selector {
        case #selector(NSResponder.cancelOperation(_:)): cancel()
        case #selector(NSResponder.insertNewline(_:)): submit()
        default: return false
        }
        return true
    }
}

/// A sheet has its own request number. A dismissal from an older pane
/// cannot answer a newer question, even when their titles are identical.
@MainActor final class FileSheets {
    private struct Question {
        let pane: UInt64
        let request: UInt64
        let alert: NSAlert
        let choices: [String]
    }
    private var waiting = [Question]()
    private var shown: Question?
    private weak var panel: FileInspector?
    #if DEBUG
    var example: NSAlert? { shown?.alert }
    func choose(_ index:Int) {
        if let question = shown { complete(question, index) }
    }
    #endif

    func ask(_ value:Payload, pane:UInt64, in panel:FileInspector) {
        let id = value.number("request")
        guard pane == panel.current, panel.visible, id != 0, shown?.request != id,
              !waiting.contains(where:{ $0.request == id }),
              let buttons = value["buttons"] as? [Payload],
              let initial = buttons.firstIndex(where:{ $0["default"] as? Bool == true }) else { return }
        self.panel = panel
        let alert = NSAlert()
        alert.messageText = value.string("title")
        alert.informativeText = value.string("message")
        let choices = buttons.map { $0.string("choice") }
        for button in buttons {
            let item = alert.addButton(withTitle:button.string("label"))
            item.keyEquivalent = button["default"] as? Bool == true ? "\r" : ""
            item.hasDestructiveAction = button["destructive"] as? Bool == true
        }
        alert.window.initialFirstResponder = alert.buttons[initial]
        waiting.append(Question(pane:pane,request:id,alert:alert,choices:choices))
        next()
    }
    func next() {
        guard let panel, let owner = panel.owner, !owner.closing, owner.canOperate, panel.visible,
              shown == nil, !waiting.isEmpty, owner.window.attachedSheet == nil else { return }
        let question = waiting.removeFirst()
        guard panel.current == question.pane else { next(); return }
        shown = question
        #if DEBUG
        if panel.isolatedCopy != nil { return }
        #endif
        question.alert.beginSheetModal(for:owner.window) { [weak self] response in
            self?.complete(question,response.rawValue-NSApplication.ModalResponse.alertFirstButtonReturn.rawValue)
        }
    }
    private func complete(_ q:Question,_ index:Int) {
        guard shown?.alert === q.alert else { return }
        shown = nil
        let choice = q.choices.indices.contains(index) ? q.choices[index] : "cancel"
        panel?.answer(q.request,pane:q.pane,choice:choice)
        next()
    }
    func dismiss(_ id:UInt64? = nil) {
        waiting.removeAll { id == nil || id == $0.request }
        guard let q = shown, id == nil || q.request == id else { return }
        shown = nil
        if let w = q.alert.window.sheetParent { w.endSheet(q.alert.window) }
        next()
    }
}

extension FileInspector {
    func answer(_ request:UInt64,pane:UInt64,choice:String) {
        reply(["action":"answer","request":request,"choice":choice],view:pane)
    }

    func changed(_ value:Payload, view:UInt64) {
        #if DEBUG
        inspected?(view,value)
        #endif
        let kind = value.string("kind")
        let request = value.number("request")
        switch kind {
        case "native": native.run(value,view:view,in:self)
        case "cancelNative": native.cancel(request)
        case "ask": sheets.ask(value,pane:view,in:self)
        case "dismiss": sheets.dismiss(request)
        case "edit":
            if current == view && visible { editor.show(value["field"] as? Payload,in:self,view:view) }
        case "progress":
            if current == view && visible { activity.progress(value,in:self,view:view) }
        case "item":
            if let backup = value["copy"] as? Payload { activity.retained(backup,in:self) }
        case "result":
            activity.finish(view)
            if let reason = FileStatus(value["notice"]) { showNotice(reason) }
            else if let text = value["moved"] as? String { owner?.feedback.show(text) }
        case "preview":
            if current == view && visible { preview.update(value,in:self,view:view) }
        case "transferIssues":
            if view == current && visible { transfers.issues(value,in:self) }
        case "resetTransfers", "transfer", "removeTransfer", "transfers", "drained":
            transfers.receive(value,in:self)
        default: break
        }
    }
}
