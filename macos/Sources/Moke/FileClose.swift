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
    private let title:String
    private let commit:(Bool,UInt64?)->Void
    private let reject:()->Void
    private var state:Payload
    private var pending:UUID?

    init(_ panel:FileInspector,view:UInt64,row:SessionRow?,title:String,note:String,button:String,
         guarded:Bool,commit:@escaping (Bool,UInt64?)->Void,reject:@escaping ()->Void) {
        self.panel = panel
        self.view = view
        target = row
        attempt = row?.attempt
        self.title = title
        self.commit = commit
        self.reject = reject
        let rows = panel.owner?.rows ?? []
        // Closing the last tab or window terminates the Mac application.
        state = ["views":row.map { [$0.id] } ?? rows.map(\.id),"tab":row != nil,
                 "exit":row == nil || rows.count == 1,"guarded":guarded,"note":note,"button":button,
                 "zh":Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true]
    }

    private var valid: Bool {
        guard let owner = panel?.owner, owner.checking, !owner.closing, panel?.closeDecision === self else { return false }
        if let target { return owner.rows.contains(target) && target.attempt == attempt }
        return true
    }

    func start() { advance("start") }
    func abandon() { advance("reject",abandoning:true) }

    private func advance(_ event:String,reply:Payload = [:],abandoning:Bool = false) {
        guard let panel, panel.closeDecision === self else { return }
        let result = filePresentation("close",["state":state,"event":valid ? event : "reject","reply":reply,
            "now":UInt64(ProcessInfo.processInfo.systemUptime * 1000)])
        let ticket = UUID()
        pending = ticket
        state = result["state"] as? Payload ?? state
        let request = (result["request"] as? NSNumber)?.uint64Value
        switch result.string("effect") {
        case "send":
            let delay = Int(result.number("afterMs"))
            if delay == 0 { send(result,ticket:ticket) }
            else {
                DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(delay)) { [weak self] in
                    self?.send(result,ticket:ticket)
                }
            }
        case "ask":
            panel.owner?.confirm(title,detail:result.string("detail"),confirm:result.string("button"),
                accept:{ [weak self] in self?.resume(ticket,"accept") },
                reject:{ [weak self] in self?.resume(ticket,"reject") })
        case "close":
            panel.closeDecision = nil
            commit(result["guarded"] as? Bool == true,request)
        default:
            panel.closeDecision = nil
            if let request { panel.reply(["action":"reopen","request":request],view:view) }
            let code = result.string("code")
            if !code.isEmpty { panel.owner?.feedback.show(sharedText(code) ?? hostError("busy")) }
            if !abandoning { reject() }
        }
    }

    private func resume(_ ticket:UUID,_ event:String,reply:Payload = [:]) {
        guard pending == ticket else { return }
        pending = nil
        advance(event,reply:reply)
    }

    private func send(_ result:Payload,ticket:UUID) {
        guard pending == ticket else { return }
        guard valid, let owner = panel?.owner, var command = result["command"] as? Payload else {
            resume(ticket,"reject")
            return
        }
        command["op"] = "files"
        command["view"] = view
        let receive: (Payload)->Void = { [weak self] reply in self?.resume(ticket,"reply",reply:reply) }
        let timeout = Int(result.number("timeoutMs"))
        DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(timeout)) { [weak self] in
            self?.resume(ticket,"timeout")
        }
        #if DEBUG
        if let intercept = panel?.isolatedClose { intercept(command,receive); return }
        #endif
        if owner.host.send(command,completion:receive) == nil { receive([:]) }
    }
}
