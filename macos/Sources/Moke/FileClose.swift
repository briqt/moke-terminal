// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension Workspace {
    func decideClose(_ row:SessionRow?,title:String,note:String,button:String,guarded:Bool,
                     commit:@escaping (Bool,UInt64?)->Void,reject:@escaping ()->Void) {
        guard let files, let view = row?.id ?? current?.id ?? rows.first?.id else {
            if note.isEmpty { commit(guarded,nil) }
            else { confirm(title,detail:note,confirm:button,accept:{ commit(false,nil) },reject:reject) }
            return
        }
        let decision = FileCloseDecision(files,view:view,row:row,title:title,note:note,button:button,
                                         guarded:guarded,commit:commit,reject:reject)
        files.closeDecision = decision
        decision.start()
    }
}

/// One decision covers the foreground process and transfers. Confirmation
/// freezes admission for just these panes. Cancellation releases that hold.
@MainActor final class FileCloseDecision {
    private weak var panel: FileInspector?
    private let view: UInt64
    private let target: SessionRow?
    private let attempt: UInt64?
    private let title, note, button:String
    private let guarded:Bool
    private let commit:(Bool,UInt64?)->Void
    private let reject:()->Void
    private var request:UInt64?
    private var pending:UUID?
    private var deadline:ContinuousClock.Instant?
    private var waitingForUser = false

    init(_ panel:FileInspector,view:UInt64,row:SessionRow?,title:String,note:String,button:String,
         guarded:Bool,commit:@escaping (Bool,UInt64?)->Void,reject:@escaping ()->Void) {
        self.panel = panel
        self.view = view
        target = row
        attempt = row?.attempt
        self.title = title
        self.note = note
        self.button = button
        self.guarded = guarded
        self.commit = commit
        self.reject = reject
    }

    var valid: Bool {
        guard let owner = panel?.owner, owner.checking, !owner.closing, panel?.closeDecision === self else { return false }
        if let target { return owner.rows.contains(target) && target.attempt == attempt }
        return true
    }

    func start() {
        guard let owner = panel?.owner else { return }
        let ids = target.map { [$0.id] } ?? owner.rows.map(\.id)
        // The last window terminates this app, including when its last tab closes.
        send("prepareClose",["views":ids,"exit":target == nil || owner.rows.count == 1])
    }
    func abandon() {
        pending = nil
        if let request { panel?.reply(["action":"reopen","request":request],view:view) }
        panel?.closeDecision = nil
    }
    private func cancel() {
        guard panel?.closeDecision === self else { return }
        abandon()
        reject()
    }

    private func send(_ action:String,_ extras:Payload = [:]) {
        guard valid, let owner = panel?.owner else { cancel(); return }
        var command = extras
        command["op"] = "files"
        command["view"] = view
        command["action"] = action
        if let request { command["request"] = request }
        let ticket = UUID()
        pending = ticket
        let receive: (Payload)->Void = { [weak self] reply in
            guard let self, pending == ticket else { return }
            pending = nil
            guard valid else { cancel(); return }
            if reply.ok { received(reply.data) }
            else { failed(reply.string("code")) }
        }
        DispatchQueue.main.asyncAfter(deadline:.now()+2) { receive([:]) }
        #if DEBUG
        if let intercept = panel?.isolatedClose { intercept(command,receive); return }
        #endif
        if owner.host.send(command,completion:receive) == nil { receive([:]) }
    }

    private func ask(_ detail:String,button:String,action:@escaping ()->Void) {
        waitingForUser = true
        panel?.owner?.confirm(title,detail:detail,confirm:button,accept:{ [weak self] in
            guard let self, waitingForUser else { return }
            guard valid else { cancel(); return }
            waitingForUser = false
            action()
        },reject:{ [weak self] in self?.cancel() })
    }

    private func received(_ data:Payload) {
        if request == nil {
            guard data.number("request") != 0 else { failed("files.stale"); return }
            request = data.number("request")
            let combined = [note,data.string("note")].filter { !$0.isEmpty }.joined(separator:"\n\n")
            let accept = { [weak self] in
                guard let self else { return }
                deadline = .now + .seconds(6)
                send("confirmClose")
            }
            if combined.isEmpty { accept() } else { ask(combined,button:button,action:accept) }
        } else if data["waiting"] as? Bool == true {
            guard let deadline, .now < deadline else { failed("files.stopping"); return }
            DispatchQueue.main.asyncAfter(deadline:.now()+0.1) { [weak self] in self?.send("closeState") }
        } else if data["unsaved"] as? Bool == true {
            ask(data.string("note"),button:data.string("button")) { [weak self] in
                self?.send("closeState",["exitAnyway":true])
            }
        } else if data["ready"] as? Bool == true {
            panel?.closeDecision = nil
            commit(guarded && note.isEmpty,request)
        } else { failed("files.stale") }
    }

    private func failed(_ code:String) {
        if target != nil && request == nil {
            // Fall back to the terminal's normal confirmation. The host
            // checks transfers again when it receives the close command.
            let close = { [weak self] in
                guard let self else { return }
                panel?.closeDecision = nil
                commit(guarded && note.isEmpty,nil)
            }
            if note.isEmpty { close() } else { ask(note,button:button,action:close) }
            return
        }
        guard target == nil else {
            panel?.owner?.feedback.show(sharedText(code) ?? hostError("busy"))
            cancel()
            return
        }
        // A failed worker must not make the app impossible to quit.
        let detail = [note,fileLabel("quitUnverified")].filter { !$0.isEmpty }.joined(separator:"\n\n")
        ask(detail,button:fileLabel("quitAnyway")) { [weak self] in
            guard let self else { return }
            panel?.closeDecision = nil
            commit(false,nil)
        }
    }
}
