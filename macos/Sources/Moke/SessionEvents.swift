// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

extension SessionRow {
    struct Change {
        let connection: Bool
        let rebind: Bool
        let pin: Bool
        let wasSelecting: Bool
    }

    // A session can change or roll back even when its tab is hidden.
    func apply(_ value: Payload) -> Change? {
        let attempt = value.number("attempt")
        let rollback = value.number("rollbackFrom") == self.attempt && self.attempt > 0 &&
            attempt == previousAttempt && value.string("stage") == "disconnected"
        guard attempt != 0, rollback || (attempt >= self.attempt && attempt != retiredAttempt &&
              (!restarting || attempt > self.attempt)) else { return nil }
        let changed = self.attempt != attempt
        let wasSelecting = selecting
        if changed {
            editedHost = nil
            if rollback { retiredAttempt = self.attempt }
            resetControl()
            previousAttempt = self.attempt
            self.attempt = attempt
            managing = false
            remoteError = ""
            warnings.removeAll()
            restarting = false
            reason = ""
            if prompt?.number("attempt") != attempt { prompt = nil }
        }
        if !value.string("title").isEmpty { title = value.string("title") }
        if hostID == nil && !value.string("shell").isEmpty { shellID = value.string("shell") }
        userTitle = value.string("userTitle")
        automaticTitle = value.string("automaticTitle")
        let comparison = self.comparison
        state = value
        let pinChanged = comparison != self.comparison
        if changed || pinChanged { clearID = nil }
        var rebind = changed || question != value.number("question") ||
            paneSample != value.number("paneSample")
        failureDetail = value.string("failureDetail")
        phase = value.string("phase")
        stage = value.string("stage")
        telnet = TelnetMenu(value)
        question = value.number("question")
        waiting = SessionRow.waiting(value.string("moshWait"), seconds: value.number("moshSeconds"))
        if tmux {
            destination = value.string("destination")
            remoteName = value.string("remoteName")
            paneSample = value.number("paneSample")
            remote = RemoteList(otherSource ? value["remoteList"] as? Payload ?? [:] : [:])
        }
        if phase == "ended" || !value.string("reason").isEmpty {
            reason = value.string("reason")
            if ["missing","conflict","clearedPin"].contains(reason) { remoteError = "" }
        }
        if stage == "disconnected" || phase == "ready" { finishRetarget(rollback: rollback) }
        if stage == "disconnected" {
            resetControl()
            prompt = nil
        }
        // A shell of this computer can still be looked at when it has ended.
        if retained != nil && (stage == "ready" || stage == "asking" || hostID == nil && stage == "disconnected") {
            retained = nil
            rebind = true
        }
        return Change(connection: changed, rebind: rebind, pin: pinChanged, wasSelecting: wasSelecting)
    }
}

extension Workspace {
    /// Background sessions retain their own state. Only the pane currently
    /// bound to the session may change the displayed prompt.
    func sessionEvent(_ event: String, value: Payload, row: SessionRow, target: PaneView?) {
        switch event {
        case "controlRequired":
            guard value.number("attempt") == row.attempt, row.stage != "disconnected" else { return }
            row.requireControl(challenge: value["challenge"] as? Bool == true)
        case "trustNotSaved", "passwordNotSaved":
            guard let source = row.warningSource(value) else { return }
            let note = source + " · " + hostError(event)
            if !row.warnings.contains(note) { row.warnings.append(note) }
            if target?.card == nil { target?.showStatus() }
            return
        case "ask", "manageAsk":
            let attempt = value.number("attempt")
            guard attempt != 0 else { return }
            if event == "manageAsk" {
                guard value["command"] != nil, row.acceptsPrompt(value),
                      row.managementAttempt == 0 || row.managementAttempt == attempt else { return }
                row.managementAttempt = attempt
            } else if value["command"] != nil {
                guard row.acceptsPrompt(value), row.control?.command == value.number("command") else { return }
            } else {
                guard attempt >= row.attempt, attempt != row.retiredAttempt,
                      !row.restarting || attempt > row.attempt else { return }
            }
            guard row.matches(value) else {
                if let id = row.openID { host.cancel(id) }
                report("login", "conflict", about: row)
                return
            }
            row.prompt = value
            if row.acceptsPrompt(value) && !checking { target?.showState(row) }
        case "dismiss", "manageDismiss":
            if row.samePrompt(value) {
                row.prompt = nil
                if !checking {
                    target?.dismiss()
                    if row.selecting { target?.showState(row) }
                }
            }
        default: return
        }
        updateSidebar()
        target?.showStatus()
    }
}
