// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension Workspace {
    func remoteMenu(_ source: SessionRow) -> RemotePicker {
        let picker = RemotePicker(source, inline: false)
        picker.close = { [weak self] in self?.remotePopup?.close() }
        picker.action = { [weak self, weak picker] operation, generation in
            guard let self, let picker else { return }
            self.chooseRemote(picker, operation, generation)
        }
        return picker
    }

    func showOthers(_ row: SessionRow, _ anchor: NSView, rename: Payload? = nil) {
        guard !checking, !closing, rows.contains(row), row.otherSource else { return }
        if hostsPage?.deferLeaving(then: { [weak self, weak row] in
            if let self, let row { self.showOthers(row, anchor, rename: rename) }
        }) == true { return }
        if hostsPage != nil { select(row) }
        remotePopup?.close()
        let picker = remoteMenu(row)
        let controller = NSViewController()
        controller.view = picker
        let popup = NSPopover()
        popup.behavior = .transient
        popup.contentViewController = controller
        remotePopup = popup
        let source = anchor.window == nil || anchor.isHiddenOrHasHiddenAncestor || anchor.visibleRect.isEmpty ? pane.terminal : anchor
        popup.show(relativeTo: source.bounds, of: source, preferredEdge: .maxX)
        if let rename { picker.beginEditing(rename) }
        else {
            picker.showFocus()
            if row.destination == "shell" && row.openID == nil && !row.remote.busy &&
                ["idle", "known", "unreadable"].contains(row.remote.state) {
                chooseRemote(picker, .refresh, row.remote.generation)
            }
        }
    }

    func chooseRemote(_ picker: RemotePicker, _ operation: RemoteAction, _ generation: UInt64) {
        let source = picker.source
        let list = source.remote
        guard !checking, !closing, rows.contains(source), source.otherSource,
              source.attempt == picker.attempt, source.openID == nil, !list.busy,
              list.generation == generation,
              picker.inline ? card === picker : (remotePopup?.isShown == true &&
                                                 remotePopup?.contentViewController?.view === picker)
        else { picker.showError(hostError("manage.stale")); return }
        var command: Payload = ["attempt":source.attempt,"generation":generation]
        var landing = source.id
        var management = false
        var follow = false
        var draft: (name: String, token: String?, was: String)?
        switch operation {
        case .refresh:
            command["op"] = "remoteRefresh"
        case .shell:
            guard picker.inline, list.shell, source.selecting else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteShell"
        case .select(let token):
            guard let item = list.item(token) else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteSelect"
            command["token"] = token
            landing = item.number("landing")
            follow = true
        case .create(let name):
            guard list.canCreate else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteCreate"
            command["name"] = name
            draft = (name, nil, "")
            landing = list.landing
            management = true
            follow = true
        case .rename(let token, let name):
            guard list.item(token)?["canManage"] as? Bool == true else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteRename"
            command["token"] = token
            command["name"] = name
            draft = (name, token, list.item(token)?.string("name") ?? "")
            management = true
        }
        let fresh = landing == 0
        let target: SessionRow
        let original = current
        if fresh {
            target = newRow(host: source.target)
        } else if let row = rows.first(where: { $0.id == landing && $0.hostID == source.hostID }),
                  row.tmux, row.openID == nil, !row.disconnecting {
            target = row
        } else { picker.showError(hostError("manage.stale")); return }
        command["view"] = target.id
        let before = target.attempt
        let reuse = !fresh && target.destination != "pending" && target.stage != "disconnected"
        if follow {
            command["sourceView"] = source.id
            command["targetAttempt"] = before
            if !management { command["reuseOnly"] = reuse }
        }
        if fresh || ((management || (follow && !reuse)) && (current !== target || hostsPage != nil)) {
            select(target)
        }
        let origin = navigation
        target.managementAttempt = 0
        target.managing = management
        target.remoteError = ""
        let complete: (Payload) -> Void = { [weak self, weak target, weak source, weak picker, draft] result in
            guard let self, let target, !self.closing, self.rows.contains(target),
                  target.openID == result.number("id") || (target.openID == nil && result["id"] == nil) else { return }
            target.openID = nil
            target.managing = false
            if target.prompt?["command"] != nil {
                target.prompt = nil
                if self.current === target && !self.checking { self.pane.dismiss() }
            }
            let active = self.navigation == origin && !self.checking && self.hostsPage == nil
            let refused = result["notApplied"] as? Bool == true && target.attempt == before
            let actual = self.rows.first { $0.id == result.data.number("view") && $0.hostID == target.hostID }
            if fresh && target.attempt == 0 && (!result.ok || actual !== target) {
                self.discardUnopened(target, previous: original)
            }
            if refused && active, let draft, let source,
               self.review(draft.name, for: draft.token, was: draft.was, in: source, result.string("code")) {
                return
            }
            if result.ok {
                if active && follow, let actual { self.select(actual) }
                else if active && self.current === target && target.selecting && management {
                    self.pane.clearPanel()
                    self.pane.showState(target)
                }
            } else if target.attempt != before && target.stage == "disconnected" {
                self.connectionFailed(target,result.string("code"))
            } else if let source, self.rows.contains(source) {
                let cancelled = result.string("status") == "cancelled"
                let unknown = management && result["notApplied"] as? Bool != true
                let code = cancelled ? "cancelled" : result.string("code")
                if moke_notice("manage", code, 1) != 0 {
                    let text = unknown ? hostError("manage.unknown") : hostError("manage." + code, defaultKey: "manage.stale")
                    source.remoteError = text
                    let here = active && self.current === source
                    if here, let picker, self.card === picker { picker.showError(text) }
                    else if here, source.selecting { self.pane.showState(source); (self.card as? RemotePicker)?.showError(text) }
                    else { self.report("manage", code, about: source, text) }
                }
            }
            if self.current === target && !self.checking && target.selecting && self.card == nil { self.pane.showState(target) }
            (self.card as? RemotePicker)?.update()
            (self.remotePopup?.contentViewController?.view as? RemotePicker)?.update()
            self.updateSidebar()
        }
        target.openID = host.send(command,completion:complete)
        if target.openID == nil { complete(["code":"busy","notApplied":true]); return }
        if !picker.inline && (follow || management) { remotePopup?.close() }
        picker.update()
        updateSidebar()
    }

    private func review(_ name: String, for token: String?, was: String, in source: SessionRow, _ code: String) -> Bool {
        guard rows.contains(source), source.otherSource else { return false }
        updateSidebar()
        if source.selecting {
            guard current === source else { return false }
            if card == nil { pane.showState(source) }
        } else if remotePopup?.isShown != true {
            guard !side.isCollapsed, let anchor = sidebar.others(of: source) else { return false }
            showOthers(source, anchor)
        }
        let picker = card as? RemotePicker ?? remotePopup?.contentViewController?.view as? RemotePicker
        guard let picker, picker.source === source else { return false }
        picker.update()
        return picker.review(name, for: token, was: was, hostError("manage." + (code == "stale" ? "review" : code)))
    }
}
