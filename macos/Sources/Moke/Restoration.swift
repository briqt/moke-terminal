// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension Workspace {
    func startWindow() {
        loadingWindow = true
        let load: (Payload) -> Void = { [weak self] reply in
            guard let self else { return }
            loadingWindow = false
            guard canOperate, rows.isEmpty else { return }
            if !reply.ok { report("layout",reply.string("code")) }
            guard reply.ok, let entries = reply.data["tabs"] as? [Payload], !entries.isEmpty else {
                newShell()
                return
            }
            installTabs(entries, active: Int(reply.data.number("active")))
        }
        if host.send(["op":"restoreWindow"], completion: load) == nil { load([:]) }
    }

    func restoredRow(_ entry: Payload) -> SessionRow {
        let row = SessionRow(entry.number("view"), host:entry["host"] as? Payload)
        row.userTitle = entry.string("title")
        if !row.userTitle.isEmpty { row.title = row.userTitle }
        else if let target = row.target {
            row.title = target.hostName.isEmpty ? label("unavailableHost") : target.hostName
        } else { row.title = label("shell") }
        row.deferred = row.target != nil && entry["start"] as? Bool != true
        row.phase = "failed"
        row.stage = "disconnected"
        row.reason = entry["manual"] as? Bool == true ? "manual" : ""
        return row
    }
}
