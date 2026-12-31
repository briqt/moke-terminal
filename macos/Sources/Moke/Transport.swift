// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import Network

@MainActor final class TransportWatch: NSObject {
    private let monitor = NWPathMonitor()
    private weak var host: Host?

    init(_ host: Host) {
        self.host = host
        super.init()
        monitor.pathUpdateHandler = { [weak self] _ in
            Task { @MainActor in self?.changed("path") }
        }
        monitor.start(queue: .main)
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(woke), name: NSWorkspace.didWakeNotification, object: nil)
    }

    @objc private func woke() { changed("resume") }

    private func changed(_ kind: String) {
        host?.send(["op":"transportEvent", "kind":kind])
    }

    func stop() {
        host = nil
        monitor.cancel()
        NSWorkspace.shared.notificationCenter.removeObserver(self)
    }
}

@MainActor final class ControlOffer {
    var challenge = false
    var command: UInt64?
    var issue = ""
    var dismissed = false
}

extension SessionRow {
    func resetControl() {
        if control?.command != nil && openID == control?.command { openID = nil }
        control = nil
    }

    func requireControl(challenge: Bool) {
        let offer = control ?? ControlOffer()
        offer.challenge = challenge
        offer.dismissed = false
        control = offer
    }
}

extension Workspace {
    func controlNotice(_ row: SessionRow, refresh: @escaping () -> Void) -> Bool {
        guard let offer = row.control, !offer.dismissed, row.phase == "ready",
              row.openID == offer.command, row.prompt == nil else { return false }
        let attempt = row.attempt
        if let command = offer.command {
            feedback.ended(label("connecting"), actions: [
                StripButton(label("cancel")) { [weak host] in host?.cancel(command) }
            ])
            return true
        }
        var buttons = [StripButton]()
        if !offer.challenge {
            buttons.append(StripButton(label("login")) { [weak self, weak row, weak offer] in
                guard let self, let row, let offer, self.current === row,
                      row.control === offer, row.attempt == attempt, row.openID == nil,
                      row.phase == "ready", !offer.challenge, self.hostsPage == nil else { return }
                let args: Payload = ["op":"controlLogin","view":row.id,"attempt":attempt]
                guard let id = self.host.send(args, completion: { [weak row, weak offer] result in
                    guard let row, let offer, row.control === offer, row.attempt == attempt,
                          result.number("id") == offer.command else { return }
                    row.openID = nil
                    offer.command = nil
                    if result.ok { row.control = nil }
                    else if result.string("status") == "error" && !offer.challenge {
                        offer.issue = sharedText("control." + result.string("code")) ?? ""
                    }
                    refresh()
                }) else { return }
                offer.issue = ""
                offer.command = id
                row.openID = id
                refresh()
            })
        }
        buttons.append(StripButton(label("close")) { [weak offer] in
            offer?.dismissed = true
            refresh()
        })
        let text = label(offer.challenge ? "controlChallenge" : "controlLogin")
        feedback.ended(offer.issue.isEmpty ? text : offer.issue + "\n" + text, actions: buttons)
        return true
    }
}
