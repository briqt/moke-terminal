// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation
import Metal
import QuartzCore
import Synchronization

/// Each window shares a command buffer only among the views AppKit
/// actually draws in one pass. Never request a drawable from a sibling.
@MainActor final class PanePresentation {
    typealias Receipt = @MainActor @Sendable (_ fallback: Bool) -> Void

    private(set) var command: MTLCommandBuffer?
    private var pending = [Receipt]()
    private let ready = Mutex<[Receipt]>([])

    func submit(_ buffer: MTLCommandBuffer, drawable: CAMetalDrawable, receipt: Receipt?) {
        if command == nil {
            command = buffer
            // A menu can keep the main queue inside a nested tracking loop.
            RunLoop.main.perform(inModes: [.common]) {
                MainActor.assumeIsolated { self.commit() }
            }
        }
        if let receipt {
            pending.append(receipt)
            drawable.addPresentedHandler { @Sendable [self] _ in
                presented(receipt)
            }
        }
        buffer.present(drawable)
    }

    private func commit() {
        let deadlines = pending
        pending = []
        let buffer = command
        command = nil
        buffer?.commit()
        if !deadlines.isEmpty {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                for receipt in deadlines { receipt(true) }
            }
        }
    }

    // Callbacks need not arrive together, in order, or on the main thread.
    // Only the first ready drawable needs to wake the UI.
    nonisolated func presented(_ receipt: @escaping Receipt) {
        let first = ready.withLock {
            $0.append(receipt)
            return $0.count == 1
        }
        if first {
            DispatchQueue.main.async { [self] in
                let arrived = ready.withLock { queue in
                    defer { queue = [] }
                    return queue
                }
                for receipt in arrived { receipt(false) }
            }
        }
    }
}
