// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension Workspace {
    func openDirectories(_ paths: [String]) {
        guard !closing else { return }
        let idle = pendingDirectories.isEmpty
        pendingDirectories.append(contentsOf: paths)
        if idle && !loadingWindow { openPendingDirectories() }
    }

    func openPendingDirectories() {
        while !closing && !pendingDirectories.isEmpty {
            guard canRequestQuit, !loadingWindow, NSApp.modalWindow == nil,
                  card == nil || card is RemotePicker || current?.prompt != nil,
                  remotePopup?.isShown != true else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
                    self?.openPendingDirectories()
                }
                return
            }
            open(nil, directory: pendingDirectories.removeFirst())
        }
    }

    func startWindow(directories: [String] = []) {
        pendingDirectories.append(contentsOf: directories)
        loadingWindow = true
        let load: (Payload) -> Void = { [weak self] reply in
            guard let self else { return }
            loadingWindow = false
            guard canOperate, rows.isEmpty else { return }
            if !reply.ok { report("layout",reply.string("code")) }
            if reply.ok, let entries = reply.data["tabs"] as? [Payload], !entries.isEmpty {
                installTabs(entries, active: Int(reply.data.number("active")))
                if loadingWindow { return }
            } else if pendingDirectories.isEmpty {
                newShell()
            }
            openPendingDirectories()
        }
        if host.send(["op":"restoreWindow"], completion: load) == nil { load([:]) }
    }

    func restoredRow(_ entry: Payload) -> SessionRow {
        let row = SessionRow(entry.number("view"), host:entry["host"] as? Payload)
        row.userTitle = entry.string("title")
        let name = entry.string("label")
        row.title = !name.isEmpty ? name : label(row.target == nil ? "shell" : "unavailableHost")
        // Its host was deleted before the window was opened again.
        if row.group.isEmpty { row.group = label("unavailableHost") }
        row.deferred = row.target != nil && entry["start"] as? Bool != true && entry["manual"] as? Bool != true
        row.phase = "failed"
        row.stage = "disconnected"
        row.reason = entry["manual"] as? Bool == true ? "manual" : ""
        return row
    }
}
