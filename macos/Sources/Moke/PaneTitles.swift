// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension SessionRow {
    var paneCaption: String {
        guard hostID != nil else { return sessionTitle }
        var input = captionInput
        input["ask"] = "paneTitle"
        input["width"] = 0
        let options = nativeAnswer(input, moke_layout)["captions"] as? [String]
        return options?.first ?? sessionTitle
    }

    var captionInput: Payload {
        ["view":id, "title":selecting ? label("chooseRemote") : title,
         "hostId":hostID ?? "", "host":hostID == nil ? "" : group,
         "user":target?.string("user") ?? "", "directory":state.string("directory"),
         "mark":mark.rawValue]
    }
}

extension NSTextField {
    func fitCaption(_ choices: [String], width: CGFloat) {
        let attributes: [NSAttributedString.Key:Any] = [.font:font ?? NSFont.systemFont(ofSize:13)]
        let name = choices.first { ceil(($0 as NSString).size(withAttributes:attributes).width) + 6 <= width }
        let next = name ?? choices.last ?? ""
        if next != stringValue { stringValue = next }
    }
}

/// Toolbar items have system margins. The pane edges belong to the full
/// title bar, independently of the space AppKit gives the controls.
@MainActor final class PaneEdges: NSView {
    weak var titles: PaneTitles?

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func draw(_ dirtyRect: NSRect) {
        guard let titles, let workspace = titles.workspace else { return }
        let area = workspace.content.view
        for (id, slot) in titles.positions {
            let rect = convert(slot, from:area)
            let box = NSRect(x:rect.minX, y:0, width:rect.width, height:bounds.height)
            if id == workspace.current?.id {
                NSColor.labelColor.setFill()
                NSRect(x:box.minX,y:box.maxY-2,width:box.width,height:2).fill()
            }
            if let row = workspace.owner(of:id)?.session, row.wantsUser || row.prompt != nil {
                PaneTitle.outline(box, scale:window?.backingScaleFactor ?? 1)
            }
        }
        let ink = NSColor.labelColor
        (DisplayOptions.increasedContrast() ? ink : ink.withAlphaComponent(0.24)).setFill()
        for line in titles.separators {
            let rect = convert(line, from:area)
            NSRect(x:rect.minX,y:0,width:rect.width,height:bounds.height).fill()
        }
    }
}

/// One toolbar item spans the terminal column. Its horizontal insets are
/// supplied by AppKit, including the window controls when the list folds.
@MainActor final class PaneTitles: NSView {
    weak var workspace: Workspace?
    private var width: CGFloat = 240
    private var titles = [UInt64: PaneTitle]()
    private let fallback = NSTextField(labelWithString: "")
    fileprivate private(set) var positions = [UInt64: NSRect]()
    fileprivate private(set) var separators = [NSRect]()
    private let edges = PaneEdges()

    func install(in window: NSWindow, above split: NSSplitViewController) {
        window.styleMask.insert(.fullSizeContentView)
        window.titlebarAppearsTransparent = true
        let body = NSViewController()
        let root = NSView()
        body.view = root
        body.addChild(split)
        let bar = NSVisualEffectView()
        bar.material = .titlebar
        edges.titles = self
        edges.autoresizingMask = [.width, .height]
        bar.addSubview(edges)
        for view in [bar, split.view] {
            view.translatesAutoresizingMaskIntoConstraints = false
            root.addSubview(view)
            view.leadingAnchor.constraint(equalTo:root.leadingAnchor).isActive = true
            view.trailingAnchor.constraint(equalTo:root.trailingAnchor).isActive = true
        }
        NSLayoutConstraint.activate([
            bar.topAnchor.constraint(equalTo:root.topAnchor),
            bar.bottomAnchor.constraint(equalTo:root.safeAreaLayoutGuide.topAnchor),
            split.view.topAnchor.constraint(equalTo:bar.bottomAnchor),
            split.view.bottomAnchor.constraint(equalTo:root.bottomAnchor)
        ])
        window.contentViewController = body
    }

    init() {
        super.init(frame: .zero)
        fallback.font = .systemFont(ofSize: 13, weight: .semibold)
        fallback.lineBreakMode = .byTruncatingTail
        addSubview(fallback)
        setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    }
    required init?(coder: NSCoder) { fatalError() }
    override var intrinsicContentSize: NSSize { NSSize(width: width, height: 32) }

    override func hitTest(_ point: NSPoint) -> NSView? {
        let hit = super.hitTest(point)
        return hit === self ? nil : hit
    }

    override func layout() {
        super.layout()
        guard let area = workspace?.content.view, window != nil else { return }
        fallback.frame = NSRect(x:0, y:floor((bounds.height - 18)/2), width:bounds.width, height:18)
        for (id, slot) in positions {
            guard let title = titles[id], title.superview === self else { continue }
            let rect = convert(slot, from: area)
            let slot = NSRect(x:rect.minX, y:0, width:rect.width, height:bounds.height).intersection(bounds)
            title.frame = slot.isNull ? .zero : slot
        }
    }

    func refreshPaper(_ id: UInt64) { titles[id]?.refreshPaper() }

    func update(_ layout: PaneLayout?) {
        guard let workspace else { return }
        let area = workspace.content.view
        let visible = workspace.hostsPage == nil && workspace.current != nil
        // Without a trailing column, the file button and its toolbar
        // margins share the terminal column with the pane titles.
        let trailing: CGFloat = workspace.files.map { $0.visible && !$0.overlaid ? 0 : 52 } ?? 0
        let next = max(120, area.bounds.width - (workspace.side.isCollapsed ? 236 : 30) - trailing)
        if width != next { width = next; invalidateIntrinsicContentSize() }
        let rows = visible ? workspace.panes.compactMap(\.session) : []
        let ids = Set(rows.map(\.id))
        for id in titles.keys where !ids.contains(id) {
            titles.removeValue(forKey: id)?.removeFromSuperview()
        }
        positions.removeAll(keepingCapacity: true)
        separators = visible ? layout?.dividers.filter { $0.maxY > area.bounds.height } ?? [] : []
        edges.needsDisplay = true
        for row in rows {
            let slot = layout?.frames[row.id] ?? area.bounds
            let top = layout == nil || slot.maxY > area.bounds.height
            let title = titles[row.id] ?? PaneTitle()
            titles[row.id] = title
            let parent = top ? self : area
            if title.superview !== parent {
                title.removeFromSuperview()
                if top { addSubview(title) }
                else { area.addSubview(title, positioned: .below, relativeTo: workspace.dividers) }
            }
            if top { positions[row.id] = slot }
            else {
                title.frame = NSRect(x:slot.minX, y:max(slot.minY, slot.maxY - PaneLayout.strip),
                                     width:slot.width, height:min(slot.height, PaneLayout.strip))
            }
            title.update(workspace, row, width:slot.width, top:top)
        }
        fallback.stringValue = workspace.window.title
        fallback.isHidden = !positions.isEmpty
        needsLayout = true
    }
}

@MainActor final class PaneTitle: NSView {
    private weak var workspace: Workspace?
    private(set) weak var row: SessionRow?
    private let name = NSTextField(labelWithString: "")
    private let path = NSTextField(labelWithString: "")
    private let icon = NSImageView()
    private var buttons = [NSButton]()
    private var active = false
    private var attention = false
    private var top = false
    private var width: CGFloat = 0
    private var multiple = false
    private var zoomed = false
    private var local: Bool?
    private var measured: Payload = [:]
    private var descriptionData: Payload = [:]

    init() {
        super.init(frame: .zero)
        clipsToBounds = true
        name.font = .systemFont(ofSize: 12, weight: .medium)
        name.lineBreakMode = .byTruncatingTail
        path.font = .systemFont(ofSize: 11)
        path.textColor = .secondaryLabelColor
        path.lineBreakMode = .byTruncatingHead
        for view in [icon,name,path] { addSubview(view) }
        for i in 0..<4 {
            let button = NSButton(title: "", target: self, action: #selector(invoke(_:)))
            button.tag = i
            button.isBordered = false
            button.imagePosition = .imageOnly
            addSubview(button)
            buttons.append(button)
        }
    }
    required init?(coder: NSCoder) { fatalError() }

    func update(_ workspace: Workspace, _ row: SessionRow, width: CGFloat, top: Bool) {
        let firstUpdate = self.row == nil
        self.workspace = workspace
        self.row = row
        self.top = top
        self.width = width
        active = row === workspace.current
        attention = row.wantsUser || row.prompt != nil
        multiple = (workspace.tabs.tab(row.id)?.views.count ?? 0) > 1
        let zoom = workspace.tabs.tab(row.id)?.zoom == row.id
        name.textColor = active ? .labelColor : .secondaryLabelColor
        if local != (row.hostID == nil) {
            local = row.hostID == nil
            icon.image = NSImage(systemSymbolName:row.hostID == nil ? "terminal" : "server.rack", accessibilityDescription:nil)
        }
        if firstUpdate || zoomed != zoom {
            zoomed = zoom
            let labels = ["splitRight",zoom ? "restorePane":"zoomPane","paneMore","closePane"]
            let symbols = ["rectangle.split.2x1", zoom ? "arrow.down.right.and.arrow.up.left":"arrow.up.left.and.arrow.down.right",
                           "ellipsis","xmark"]
            for (i,button) in buttons.enumerated() {
                let text = label(labels[i])
                button.image = NSImage(systemSymbolName:symbols[i], accessibilityDescription:text)
                button.toolTip = text
                button.setAccessibilityLabel(text)
                button.title = i == 1 && zoom ? text : ""
                button.imagePosition = button.title.isEmpty ? .imageOnly : .imageLeading
                button.font = .systemFont(ofSize:11,weight:.medium)
            }
        }
        if active { buttons[0].isEnabled = workspace.splitRequest(row, side:"right") != nil }
        refreshPaper()
        needsLayout = true
        needsDisplay = true
    }

    func refreshPaper() {
        if !top, let row, let bg = workspace?.owner(of: row.id)?.terminal.image?.frame.background {
            let dark = 299 * ((bg >> 16) & 255) + 587 * ((bg >> 8) & 255) + 114 * (bg & 255) < 128000
            if DisplayOptions.increasedContrast() {
                appearance = NSAppearance(named: dark ? .accessibilityHighContrastDarkAqua : .accessibilityHighContrastAqua)
            } else { appearance = NSAppearance(named: dark ? .darkAqua : .aqua) }
        } else { appearance = nil }
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        let center = floor(bounds.midY)
        var x = bounds.maxX - 4
        guard let row else { return }
        var input = row.captionInput
        input["ask"] = "paneTitle"
        input["width"] = width
        input["available"] = bounds.width
        input["active"] = active
        input["multiple"] = multiple
        input["zoom"] = zoomed
        if !NSDictionary(dictionary:measured).isEqual(to:input) {
            measured = input
            descriptionData = nativeAnswer(input, moke_layout)
        }
        let actions = descriptionData["buttons"] as? [String] ?? []
        let captions = descriptionData["captions"] as? [String] ?? []
        for button in buttons.reversed() {
            let i = button.tag
            let restore = zoomed && i == 1
            button.isHidden = !actions.contains(["split","zoom","more","close"][i])
            guard !button.isHidden else { continue }
            let length: CGFloat = restore ? ceil(button.intrinsicContentSize.width) + 8 : 26
            x -= length
            button.frame = NSRect(x:x,y:center-12,width:length,height:24)
        }
        icon.frame = NSRect(x:8,y:center-8,width:16,height:16)
        let available = max(0,x-36)
        name.fitCaption(captions, width:available)
        path.stringValue = descriptionData.string("directory")
        toolTip = [captions.first ?? "", input.string("directory")].filter { !$0.isEmpty }.joined(separator:"  ")
        let size = min(ceil(name.attributedStringValue.size().width) + 6, available)
        name.frame = NSRect(x:30,y:center-8,width:size,height:16)
        path.isHidden = path.stringValue.isEmpty || name.stringValue != captions.first || available - size < 60
        let pathWidth = min(max(0,available-size-8),ceil(path.attributedStringValue.size().width) + 6)
        path.frame = NSRect(x:name.frame.maxX + 8,y:center-8,width:pathWidth,height:16)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard !top else { return }
        if let background = row.flatMap({ workspace?.owner(of: $0.id) })?.terminal.image?.frame.background {
            color(background).setFill()
            bounds.fill()
        }
        let contrast = DisplayOptions.increasedContrast()
        NSColor.labelColor.withAlphaComponent(contrast ? 0.18 : active ? 0.11 : 0.055).setFill()
        bounds.fill()
        if active {
            NSColor.labelColor.setFill()
            NSRect(x:0,y:bounds.height-2,width:bounds.width,height:2).fill()
        }
        if attention { Self.outline(bounds, scale:window?.backingScaleFactor ?? 1) }
    }

    static func outline(_ box: NSRect, scale: CGFloat) {
        let pixel = 1 / scale
        Mark.attention.color.setStroke()
        let border = NSBezierPath(rect:box.insetBy(dx:pixel,dy:pixel))
        border.lineWidth = 2 * pixel
        border.stroke()
    }

    @objc private func invoke(_ sender: NSButton) {
        guard let workspace, let row, workspace.current === row else { return }
        switch sender.tag {
        case 0: workspace.splitPane(row, side:"right")
        case 1: workspace.zoom(row)
        case 2: workspace.sessionMenu(row, anchor: self).popUp(positioning: nil, at: NSPoint(x:0,y:0), in:sender)
        default: workspace.closeSession(row)
        }
    }

    // Only the caption is a pane target. Let AppKit handle the empty
    // part of the toolbar, including the user's double-click preference.
    override var mouseDownCanMoveWindow: Bool { !multiple }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { multiple }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let hit = super.hitTest(point) else { return nil }
        if hit is NSButton { return hit }
        if !top { return self }
        let p = convert(point, from:superview)
        guard multiple, [icon, name, path].contains(where: { !$0.isHidden && $0.frame.contains(p) }) else {
            return nil
        }
        return self
    }

    override func mouseDown(with event: NSEvent) {
        guard let workspace, let row else { return }
        if row !== workspace.current { workspace.select(row) }
        if event.clickCount == 2 { workspace.zoom(row) }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard let workspace, let row else { return nil }
        return workspace.sessionMenu(row, anchor:self)
    }
}
