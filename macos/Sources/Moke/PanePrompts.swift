// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension PaneView {
    // All questions live in the originating pane. Changing selection replaces
    // that pane's input client, never the connection or the underlying prompt.
    func showState(_ row: SessionRow) {
        guard !checking, !closing, !paused, row === session else { return }
        if let prompt = row.prompt, row.acceptsPrompt(prompt) {
            let trust = prompt.string("kind") == "trust"
            let passphrase = prompt.string("kind") == "passphrase"
            let password = NSSecureTextField()
            let save = NSButton(checkboxWithTitle: label("savePassword"), target: nil, action: nil)
            let canSave = !trust && !passphrase && !row.fromConfig
            let retry = prompt["again"] as? Bool == true ? "\n" + hostError("passwordRejected") : ""
            let name = label(passphrase ? "passphrase" : "password")
            password.placeholderString = name
            password.setAccessibilityLabel(name)
            let network = prompt.string("networkName")
            let detail = (prompt["jump"] as? Bool == true ? label("jumpHost") + " · " : "") + prompt.endpointWithPort
                + (network.isEmpty ? "" : " · " + network)
            panel(trust ? label("verify") : label(passphrase ? "passphrase" : "login"),
                  detail: trust ? detail + "\n" + prompt.string("algorithm") + "\n" + prompt.string("fingerprint") + "\n" + label("verifyNote") : detail + retry,
                  keepTogether: trust ? [prompt.string("fingerprint")] : [],
                  fields: trust ? [] : [password], accessory: canSave ? save : nil, confirm: label(trust ? "trust" : "connect"),
                  cancelByDefault: trust,
                  accept: { [weak self, weak row] in
                guard let self, let row, self.session === row,
                      row.samePrompt(prompt) else { return }
                var command: Payload = ["op":"answer","view":row.id,"attempt":prompt.number("attempt"),"ask":prompt.number("ask")]
                if trust { command["accept"] = true }
                else {
                    command["value"] = password.stringValue
                    if canSave && save.state == .on { command["save"] = true }
                }
                self.dismiss()
                let result: (Payload) -> Void = { [weak self, weak row] reply in
                    guard let self, let row, !reply.ok, self.session === row,
                          row.samePrompt(prompt), !self.closing, !self.checking else { return }
                    self.showState(row)
                }
                if self.host.send(command, completion: result) == nil { result([:]) }
            }, reject: { [weak self, weak row] in
                guard let self, let row, self.session === row, let id = row.openID,
                      row.samePrompt(prompt) else { return }
                self.dismiss()
                self.host.cancel(id)
            })
        } else if row.stage == "disconnected" {
            showDisconnect(row)
        } else if row.selecting {
            if let picker = card as? RemotePicker, picker.source === row, picker.attempt == row.attempt {
                picker.update()
            } else {
                clearPanel()
                let picker = remotePicker(row)
                picker.frame = bounds
                picker.autoresizingMask = [.width, .height]
                addSubview(picker)
                card = picker
                enableInput()
                if current { picker.showFocus() }
            }
        }
    }

    func showStatus() {
        guard !closing, !checking, !paused, let row = session,
              card == nil || card is RemotePicker else { return }
        if row.stage == "disconnected" { return }
        if !row.oldFingerprint.isEmpty && !row.newFingerprint.isEmpty {
            let verify = StripButton(label("clearPin")) { [weak self] in self?.confirmClear() }
            verify.isEnabled = !row.clearing
            feedback.ended(hostError("changed"), actions: [verify])
            return
        }
        if controlNotice(row, refresh: { [weak self, weak row] in
            guard let self, let row, self.session === row else { return }
            self.enableInput()
            self.showStatus()
        }) { return }
        if !row.waiting.isEmpty { feedback.connection(row.waiting) }
        else if row.hostID != nil && row.phase == "starting" && row.prompt == nil && row.question == 0 {
            let cancel = row.openID.map { id in
                (id, { [weak self, weak row] in
                    guard let self, let row, self.session === row, row.openID == id,
                          row.phase == "starting", row.prompt == nil, row.question == 0 else { return }
                    self.host.cancel(id)
                })
            }
            feedback.connection(label("connecting"), cancel: cancel)
        } else { feedback.connection(nil) }
        if row.phase == "ready", !row.warnings.isEmpty {
            feedback.show(row.warnings.joined(separator: "  ·  "))
            row.warnings.removeAll()
        }
    }

    private func showDisconnect(_ row: SessionRow) {
        clearPanel()
        terminal.acceptsInput = false
        let changed = !row.oldFingerprint.isEmpty && !row.newFingerprint.isEmpty
        var actions = [StripButton(label("close")) { [weak self] in self?.requestClose?(row) }]
        if !row.failureDetail.isEmpty && !changed {
            actions = [StripButton(label("failureDetails")) { [weak self, weak row] in
                guard let self, let row, self.session === row, row.stage == "disconnected" else { return }
                self.panel(row.detail, detail: row.failureDetail, confirm: label("ok"), accept: { [weak self] in
                    self?.dismiss()
                    self?.showState(row)
                })
            }]
        }
        if changed {
            let clear = StripButton(label("clearPin")) { [weak self] in self?.confirmClear() }
            clear.isEnabled = !row.clearing
            actions.append(clear)
            let retry = StripButton(label("reconnect")) { [weak self] in self?.retry?(row, nil) }
            retry.isEnabled = row.openID == nil && !row.clearing
            actions.append(retry)
        } else if row.reason != "manual" {
            // Trying again can't help. Its host was deleted or leads elsewhere by now.
            let stale = row.editedHost == nil && row.hostID != nil && ["missing", "conflict"].contains(row.reason)
            let again = row.hostID == nil ? "restart" : "reconnect"
            let retry = StripButton(label(stale ? "hosts" : again)) { [weak self] in
                if stale { self?.showHosts?(nil) } else { self?.retry?(row, nil) }
            }
            if !stale, row.phase == "failed", !row.fromConfig, row.hostID != nil {
                let attempt = row.attempt
                actions.append(StripButton(label("editHost")) { [weak self, weak row] in
                    guard let self, let row, self.session === row, row.attempt == attempt,
                          row.stage == "disconnected" else { return }
                    self.showHosts?(row)
                })
            }
            let alternate = row.state.string("alternative")
            if !stale && row.editedHost == nil && (alternate == "ssh" || alternate == "shell") {
                let attempt = row.attempt
                let action = StripButton(label(alternate == "shell" ? "plainShell" : "useSSH")) { [weak self, weak row] in
                    guard let self, let row, self.session === row, row.attempt == attempt else { return }
                    self.retry?(row, alternate)
                }
                action.isEnabled = row.openID == nil && !row.clearing
                actions.append(action)
            }
            retry.isEnabled = row.openID == nil && !row.clearing
            actions.append(retry)
        }
        let message = row.editedHost != nil ? label("hostUpdated") : (row.jump ? row.hopName + " · " : "") + row.detail
        feedback.ended(message, actions: actions, preferBottom: true)
    }

    private func finishFingerprintPanel(_ row: SessionRow) {
        guard session === row else { return }
        dismiss()
        showState(row)
    }

    private func confirmClear() {
        guard let row = session, !row.clearing,
              !row.oldFingerprint.isEmpty, !row.newFingerprint.isEmpty,
              !checking, !closing else { return }
        let attempt = row.attempt
        let comparison = row.comparison
        let currentPin = { [weak row] in
            guard let row else { return false }
            return row.attempt == attempt && row.comparison == comparison
        }
        let prints = [label("previousFingerprint") + " " + row.oldFingerprint,
                      label("presentedFingerprint") + " " + row.newFingerprint]
        let detail = ([row.hopName, hostError("changed")] + prints + ["", label("clearNote")]).joined(separator: "\n")
        panel(label("confirmClearPin"), detail: detail, keepTogether: prints,
              confirm: label("clear"), destructive: true, accept: { [weak self, weak row] in
            guard let self, let row, self.session === row, currentPin(), !row.clearing else { return }
            let result: (Payload) -> Void = { [weak self, weak row] reply in
                guard let self, let row, currentPin(), row.clearID == (reply["id"] as? NSNumber)?.uint64Value else { return }
                row.clearID = nil
                guard self.session === row, !self.paused, !self.checking, !self.closing else { return }
                if reply.ok {
                    // Keep an open picker and refresh its actions even if the pair is unchanged.
                    if self.card == nil { self.showState(row) }
                    self.showStatus()
                    return
                }
                self.panel(hostError("clearFailed"), detail: hostError(reply.string("code"), defaultKey: "conflict"),
                           confirm: label("ok"), accept: { [weak self, weak row] in
                    if let row { self?.finishFingerprintPanel(row) }
                })
            }
            let command: Payload = ["op":"clearFingerprint","view":row.id,"attempt":attempt,"jump":row.jump,"saved":row.oldFingerprint]
            row.clearID = self.host.send(command, completion: result)
            if !row.clearing { result(["code":"busy"]) }
            else if row.stage == "disconnected" { self.showDisconnect(row) }
            else { self.dismiss(); self.showStatus() }
        }, reject: { [weak self, weak row] in
            if let row { self?.finishFingerprintPanel(row) }
        })
        fingerprintPanel = card
    }

    /// Keep Return on Cancel when confirming would grant trust or discard work.
    func panel(_ title: String, detail: String, keepTogether: [String] = [], fields: [NSTextField] = [], accessory: NSView? = nil, confirm: String,
                       destructive: Bool = false, cancelByDefault: Bool = false, accept: @escaping () -> Void, reject: (() -> Void)? = nil) {
        dismiss()
        terminal.acceptsInput = false
        let question = QuestionPanel(title, detail: detail, keepTogether: keepTogether, fields: fields, accessory: accessory, confirm: confirm,
                                     destructive: destructive, cancelByDefault: cancelByDefault, accept: accept, reject: reject)
        card = question
        feedback.connection(nil)
        question.show(in: self, focusInitially: current)
    }
    func clearPanel() {
        if let question = card as? QuestionPanel { question.dismiss() }
        else { card?.removeFromSuperview() }
        card = nil
        fingerprintPanel = nil
    }
    func dismiss() {
        clearPanel()
        enableInput()
        if session != nil { focusTerminal(); showStatus() }
    }

    func remotePicker(_ row: SessionRow) -> RemotePicker {
        let picker = RemotePicker(row, inline: true)
        picker.close = { [weak self, weak picker] in
            guard let self, let picker, card === picker, session === row else { return }
            requestClose?(row)
        }
        picker.action = { [weak self, weak picker] operation, generation in
            guard let self, let picker, card === picker, session === row else { return }
            remoteAction?(picker, operation, generation)
        }
        return picker
    }
}
