// Copyright (C) 2026 briqt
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
