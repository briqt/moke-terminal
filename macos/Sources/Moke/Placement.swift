// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

/// Save the normal frame separately from the system zoom state.
@MainActor final class Placement {
    private var ready = false
    private var normal = NSRect.zero
    private var pending: Task<Void, Never>?
    private var saved = NSDictionary()

    func restore(_ owner: Workspace, _ data: Payload) {
        guard !ready else { return }
        let window = owner.window
        if let frame = data["window"] as? Payload,
           let x = frame["x"] as? NSNumber, let y = frame["y"] as? NSNumber {
            let requested = NSRect(x: x.doubleValue, y: y.doubleValue, width: Double(frame.number("width")),
                                   height: Double(frame.number("height")))
            let screens = NSScreen.screens
            let screen = screens.first { $0.visibleFrame.contains(NSPoint(x: requested.midX, y: requested.maxY - 16)) }
                ?? window.screen ?? NSScreen.main ?? screens.first
            if let screen {
                let visible = screen.visibleFrame
                let w = min(visible.width, max(window.minSize.width,requested.width))
                let h = min(visible.height, max(window.minSize.height,requested.height))
                let x = min(visible.maxX-w,max(visible.minX,requested.minX))
                let y = min(visible.maxY-h,max(visible.minY,requested.minY))
                window.setFrame(NSRect(x:x,y:y,width:w,height:h),display:false)
            }
        }
        normal = window.frame
        owner.restoreSidebar(data)
        if let frame = data["window"] as? Payload, frame["maximized"] as? Bool == true && !window.isZoomed {
            window.zoom(nil)
        }
        NotificationCenter.default.addObserver(self, selector: #selector(divider(_:)),
            name: NSSplitView.didResizeSubviewsNotification, object: owner.split.splitView)
        saved = snapshot(owner) as NSDictionary
        workspace = owner
        ready = true
    }

    private weak var workspace: Workspace?
    @objc private func divider(_ note: Notification) { changed() }

    func changed() {
        guard ready else { return }
        pending?.cancel()
        pending = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            self?.flush()
        }
    }

    func flush() {
        pending?.cancel()
        guard ready, let owner = workspace, !owner.window.styleMask.contains(.fullScreen) else { return }
        let patch = snapshot(owner)
        guard !saved.isEqual(to: patch) else { return }
        if owner.host.send(["op":"set","patch":patch]) != nil { saved = patch as NSDictionary }
    }

    private func snapshot(_ owner: Workspace) -> Payload {
        let zoom = owner.window.isZoomed
        if !zoom { normal = owner.window.frame }
        var patch = owner.sidebarSettings()
        patch["window"] = ["x":Int(normal.minX.rounded()),"y":Int(normal.minY.rounded()),
                           "width":Int(normal.width.rounded()),"height":Int(normal.height.rounded()),"maximized":zoom] as Payload
        return patch
    }
}
