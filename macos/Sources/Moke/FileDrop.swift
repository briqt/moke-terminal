// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

/// Only a drop inside the inspector imports a file. The terminal's own
/// file paste target stays independent.
@MainActor final class FileDropArea: NSScrollView {
    weak var panel: FileInspector?
    private var origin: (view:UInt64,revision:UInt64)?
    private var into: FileKey?
    private let outline = CAShapeLayer()

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        if outline.superlayer != nil { updateColors() }
    }

    private func updateColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let accent = NSColor.controlAccentColor
            outline.fillColor = accent.withAlphaComponent(into == nil ? 0.04 : 0.17).cgColor
            outline.strokeColor = accent.cgColor
        }
    }

    override func draggingEntered(_ sender:NSDraggingInfo)->NSDragOperation {
        guard sender.draggingSourceOperationMask.contains(.copy),
              sender.draggingPasteboard.types?.contains(.fileURL) == true else { return [] }
        return update(convert(sender.draggingLocation,from:nil))
    }
    override func draggingUpdated(_ sender:NSDraggingInfo)->NSDragOperation {
        guard origin != nil else { return [] }
        return update(convert(sender.draggingLocation,from:nil))
    }
    override func draggingExited(_ sender:NSDraggingInfo?) { leave() }
    override func concludeDragOperation(_ sender:NSDraggingInfo?) { leave() }

    func update(_ point:NSPoint)->NSDragOperation {
        guard let panel, let view = panel.current, panel.visible, panel.owner?.canOperate == true,
              !panel.preview.isOpen, !panel.editor.active, !panel.list.disconnected,
              let location = panel.list.location, location.writable, location.path != nil else {
            leave()
            return []
        }
        if origin == nil {
            origin = (view,panel.list.revision)
            panel.send("interaction",["reason":"drag","active":true])
        }
        let table = panel.table
        let row = table.row(at:table.convert(point,from:self))
        let folder = panel.list.entry(row).flatMap { $0.folder ? $0 : nil }
        into = folder?.key
        let rect = folder == nil ? bounds : table.convert(table.rect(ofRow:row),to:self).intersection(bounds)
        wantsLayer = true
        if outline.superlayer == nil { layer?.addSublayer(outline) }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        outline.frame = bounds
        outline.path = CGPath(roundedRect:rect.insetBy(dx:1,dy:1),cornerWidth:6,cornerHeight:6,transform:nil)
        updateColors()
        outline.lineWidth = 2
        CATransaction.commit()

        var target:Payload = ["remote":location.source == "remote","host":location.host,"short":location.short]
        target["folder"] = folder?.name
        panel.activity.drag(filePresentation("drop",target).string("title"))
        return .copy
    }

    override func performDragOperation(_ sender:NSDraggingInfo)->Bool {
        guard origin != nil, update(convert(sender.draggingLocation,from:nil)) == .copy else { return false }
        let options: [NSPasteboard.ReadingOptionKey:Any] = [.urlReadingFileURLsOnly:true]
        let urls = sender.draggingPasteboard.readObjects(forClasses:[NSURL.self],options:options) as? [URL] ?? []
        return accept(urls)
    }
    func accept(_ urls:[URL])->Bool {
        let paths = urls.compactMap { FileKey(url:$0)?.value }
        guard let origin, let panel, panel.current == origin.view, panel.owner?.canOperate == true,
              !paths.isEmpty, paths.count == urls.count else { leave(); return false }
        var args:Payload = ["paths":paths]
        if let into { args["into"] = into.value }
        // Once accepted, the host releases the interaction after obtaining
        // the source grants, even if one of the sources has disappeared.
        self.origin = nil
        leave()
        panel.send("drop",args,pane:origin.view,revision:origin.revision)
        return true
    }
    func endInteraction(view:UInt64) {
        panel?.reply(["action":"interaction","reason":"drag","active":false],view:view)
    }
    func leave() {
        if let origin { endInteraction(view:origin.view) }
        origin = nil
        into = nil
        outline.removeFromSuperlayer()
        panel?.activity.drag(nil)
    }
}
