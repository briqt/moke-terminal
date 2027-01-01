// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

/// Preview keeps the terminal views at their old sizes. Commit one total
/// displacement against the exact snapshot used at mouse-down.
@MainActor final class PaneDividers: NSView {
    weak var workspace: Workspace?
    private var geometry: PaneLayout?
    private var revision: UInt64?
    private var drag: (index: Int, origin: NSPoint, view: UInt64)?
    private(set) var preview: PaneLayout?
    var dragging: Bool { drag != nil }

    func update(_ layout: PaneLayout?) {
        let number = workspace?.tabs.revision
        if number != revision || geometry?.frames != layout?.frames || geometry?.scale != layout?.scale ||
            geometry?.grid.points != layout?.grid.points {
            cancel()
            geometry = layout
            revision = number
            window?.invalidateCursorRects(for: self)
            needsDisplay = true
        }
        isHidden = layout?.dividers.isEmpty != false
    }

    func cancel() {
        drag = nil
        preview = nil
        needsDisplay = true
    }

    func divider(at point: NSPoint) -> Int? {
        guard let geometry, !isHidden, bounds.contains(point) else { return nil }
        let p = [Int(floor(point.x * geometry.scale)),Int(floor((bounds.height - point.y) * geometry.scale))]
        return geometry.ask(["ask":"divider","point":p])["divider"] as? Int
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let geometry, !isHidden else { return nil }
        let local = convert(point, from:superview)
        guard geometry.dividers.contains(where: { $0.insetBy(dx:-4,dy:-4).contains(local) }) else { return nil }
        return divider(at:local) == nil ? nil : self
    }

    override func resetCursorRects() {
        for line in geometry?.dividers ?? [] {
            let vertical = line.width < line.height
            addCursorRect(line.insetBy(dx:vertical ? -3.5 : 0,dy:vertical ? 0 : -3.5).intersection(bounds),
                          cursor:vertical ? .resizeLeftRight : .resizeUpDown)
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard let workspace, workspace.canOperate, let geometry, let row = workspace.current else { return }
        let point = convert(event.locationInWindow, from:nil)
        guard let index = divider(at:point) else { return }
        if event.clickCount > 1 {
            var args = geometry.measurements
            args["divider"] = index
            workspace.editLayout("equalizePair",row,args,revision:revision)
        } else { drag = (index, point, row.id) }
    }

    private func displacement(_ event: NSEvent) -> Int? {
        guard let geometry, let drag else { return nil }
        let point = convert(event.locationInWindow, from:nil)
        let line = geometry.dividers[drag.index]
        let delta = line.width < line.height ? point.x - drag.origin.x : drag.origin.y - point.y
        return Int((delta * geometry.scale).rounded())
    }

    override func mouseDragged(with event: NSEvent) {
        guard let geometry, let drag, let delta = displacement(event) else { return }
        preview = geometry.resizing(drag.index, by:delta)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        defer { cancel() }
        guard let geometry, let drag, let row = workspace?.current, row.id == drag.view,
              let delta = displacement(event), delta != 0 else { return }
        var args = geometry.measurements
        args["divider"] = drag.index
        args["delta"] = delta
        workspace?.editLayout("resize",row,args,revision:revision)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let layout = preview ?? geometry else { return }
        for (index,line) in layout.dividers.enumerated() {
            let contrast = DisplayOptions.increasedContrast()
            let ink = NSColor.labelColor
            (drag?.index == index || contrast ? ink : ink.withAlphaComponent(0.24)).setFill()
            line.fill()
        }
        guard let preview, let geometry else { return }
        for (id,slot) in preview.frames {
            guard let old = geometry.frames[id], old != slot else { continue }
            let size = preview.grid.size(preview.terminal(slot), scale:preview.scale)
            let words = NSAttributedString(string:"\(size.cols) × \(size.rows)",
                attributes:[.font:NSFont.monospacedDigitSystemFont(ofSize:13, weight:.medium),
                            .foregroundColor:NSColor.white])
            let rect = geometry.terminal(old)
            let area = NSRect(x:floor(rect.midX - words.size().width/2),y:floor(rect.midY - words.size().height/2),
                              width:words.size().width,height:words.size().height)
            NSColor(white:0.15,alpha:0.95).setFill()
            NSBezierPath(roundedRect:area.insetBy(dx:-12,dy:-6),xRadius:6,yRadius:6).fill()
            words.draw(in:area)
        }
    }
}
