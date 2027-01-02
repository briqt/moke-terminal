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
    private var safeTop: NSLayoutConstraint?
    private var fullTop: NSLayoutConstraint?
    private var pointer: NSPoint?
    private var active = true
    private weak var keyboard: PaneTitle?
    private weak var menuTitle: PaneTitle?
    private weak var pointed: PaneTitle?
    private var voiceOver: NSKeyValueObservation?
    var fullScreen = false {
        didSet {
            if fullScreen == oldValue { return }
            (fullScreen ? safeTop : fullTop)?.isActive = false
            (fullScreen ? fullTop : safeTop)?.isActive = true
            pointer = nil
            refreshPointer()
        }
    }

    func point(_ location: NSPoint?) {
        guard active else { return }
        pointer = location
        refreshPointer()
    }

    override func mouseEntered(with event: NSEvent) {
        if NSEvent.pressedMouseButtons == 0 { point(event.locationInWindow) }
    }

    override func mouseExited(with event: NSEvent) {
        if NSEvent.pressedMouseButtons == 0 { point(nil) }
    }

    func setActive(_ value: Bool) {
        active = value
        pointer = value ? workspace?.window.mouseLocationOutsideOfEventStream : nil
        refreshPointer(force:true)
    }

    func keyboardChanged(_ view: NSView?) {
        let target = view.flatMap { view in titles.values.first { view === $0 || view.isDescendant(of:$0) } }
        if target === keyboard { return }
        keyboard = target
        updateActions()
    }

    func trackingMenu(_ target: PaneTitle?) {
        menuTitle = target
        if target == nil { pointer = workspace?.window.mouseLocationOutsideOfEventStream }
        refreshPointer(force:true)
    }

    private func refreshPointer(force: Bool = false) {
        let target = pointer.flatMap { p -> PaneTitle? in
            if let panel = workspace?.files, panel.overlaid, panel.visible,
               panel.body.bounds.contains(panel.body.convert(p,from:nil)) { return nil }
            return titles.first { id, title in
                if title.window === workspace?.window && title.bounds.contains(title.convert(p, from:nil)) { return true }
                guard let pane = workspace?.owner(of:id) else { return false }
                return pane.bounds.contains(pane.convert(p, from:nil))
            }?.value
        }
        if !force && target === pointed { return }
        pointed = target
        updateActions()
    }

    private func updateActions() {
        guard !titles.isEmpty, let current = workspace?.current else { return }
        var facts: Payload = ["ask":"paneButtons", "views":Array(titles.keys),
                              "foreground":active, "current":current.id,
                              "reader":NSWorkspace.shared.isVoiceOverEnabled]
        facts["menu"] = menuTitle?.row?.id
        facts["pointer"] = pointed?.row?.id
        facts["keyboard"] = keyboard?.row?.id
        let answer = nativeAnswer(facts, moke_layout)
        let shown = Set((answer["views"] as? [NSNumber] ?? []).map(\.uint64Value))
        for (id, title) in titles { title.showActions(shown.contains(id)) }
    }

    func install(in window: NSWindow, above split: NSSplitViewController) {
        window.styleMask.insert(.fullSizeContentView)
        window.titlebarAppearsTransparent = true
        let body = NSViewController()
        let root = NSView()
        body.view = root
        voiceOver = NSWorkspace.shared.observe(\.isVoiceOverEnabled) { [weak self] _, _ in
            DispatchQueue.main.async { [weak self] in self?.updateActions() }
        }
        window.acceptsMouseMovedEvents = true
        root.addTrackingArea(NSTrackingArea(rect:.zero, options:[.activeInKeyWindow,.mouseEnteredAndExited,.inVisibleRect],
                                           owner:self, userInfo:nil))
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
        let top = split.view.topAnchor.constraint(equalTo:bar.bottomAnchor)
        safeTop = top
        fullTop = split.view.topAnchor.constraint(equalTo:root.topAnchor)
        NSLayoutConstraint.activate([
            bar.topAnchor.constraint(equalTo:root.topAnchor),
            bar.bottomAnchor.constraint(equalTo:root.safeAreaLayoutGuide.topAnchor),
            top,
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
            let rect = window === area.window ? convert(slot, from:area) : bounds
            let slot = NSRect(x:rect.minX, y:0, width:rect.width, height:bounds.height).intersection(bounds)
            title.frame = slot.isNull ? .zero : slot
        }
        refreshPointer()
    }

    func refreshPaper(_ id: UInt64) { titles[id]?.refreshPaper() }

    func update(_ layout: PaneLayout?) {
        guard let workspace else { return }
        let area = workspace.content.view
        let visible = workspace.hostsPage == nil && workspace.current != nil
        // Without a trailing column, the file button and its toolbar
        // margins share the terminal column with the pane titles.
        let trailing: CGFloat = workspace.files.map { $0.visible && !$0.overlaid ? 0 : 52 } ?? 0
        // AppKit leaves one point before this item and four after it.
        let leading: CGFloat = workspace.side.isCollapsed ? 207 : 1
        let next = max(120, area.bounds.width - leading - 4 - trailing)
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
        refreshPointer(force:true)
        fallback.stringValue = workspace.window.title
        fallback.isHidden = !positions.isEmpty
        needsLayout = true
    }
}

// A neighboring pane can expand under the pointer after the first click.
@MainActor private final class ClosePaneButton: NSButton {
    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 1 { super.mouseDown(with:event) }
    }
}

@MainActor final class PaneTitle: NSView, NSMenuDelegate {
    private weak var workspace: Workspace?
    private(set) weak var row: SessionRow?
    private let caption = NSView()
    private let name = NSTextField(labelWithString: "")
    private let path = NSTextField(labelWithString: "")
    private let icon = NSImageView()
    private var buttons = [NSButton]()
    private var active = false
    private var attention = false
    private var show = false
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
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        focusRingType = .exterior
        addSubview(caption)
        caption.clipsToBounds = true
        for view in [icon,name,path] { caption.addSubview(view) }
        for i in 0..<4 {
            let button = i == 3 ? ClosePaneButton() : NSButton()
            button.target = self
            button.action = #selector(invoke(_:))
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
        setAccessibilityLabel(workspace.paneName(row) ?? row.sessionTitle)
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
        refreshPaper()
        needsLayout = true
        needsDisplay = true
    }

    override var acceptsFirstResponder: Bool { multiple }
    override var canBecomeKeyView: Bool { multiple && NSApp.isFullKeyboardAccessEnabled && super.canBecomeKeyView }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() { bounds.fill() }

    func showActions(_ value: Bool) {
        guard show != value else { return }
        show = value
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
        // The last toolbar item already includes its outside margin.
        let trailing: CGFloat = top && frame.maxX == superview?.bounds.maxX ? 0 : 4
        var x = bounds.maxX - trailing
        guard let row else { return }
        var input = row.captionInput
        input["ask"] = "paneTitle"
        input["width"] = width
        input["available"] = bounds.width
        input["active"] = active
        input["showButtons"] = show
        input["multiple"] = multiple
        input["zoom"] = zoomed
        if !NSDictionary(dictionary:measured).isEqual(to:input) {
            measured = input
            descriptionData = nativeAnswer(input, moke_layout)
        }
        let actions = descriptionData["buttons"] as? [String] ?? []
        let pinned = descriptionData["pinned"] as? [String] ?? []
        var reserved: CGFloat = 0
        let captions = descriptionData["captions"] as? [String] ?? []
        for button in buttons.reversed() {
            let i = button.tag
            let restore = zoomed && i == 1
            let action = ["split","zoom","more","close"][i]
            button.isHidden = !actions.contains(action)
            guard !button.isHidden else { continue }
            if i == 0 { button.isEnabled = workspace?.splitRequest(row, side:"right") != nil }
            let length: CGFloat = restore ? ceil(button.intrinsicContentSize.width) + 8 : 26
            if pinned.contains(action) { reserved += length }
            x -= length
            let h = min(24, bounds.height)
            button.frame = NSRect(x:x,y:bounds.midY-h/2,width:length,height:h)
        }
        // Clip the existing label under the controls without fitting it again.
        caption.frame = NSRect(x:0,y:0,width:max(0,x),height:bounds.height)
        icon.frame = NSRect(x:10,y:center-8,width:16,height:16)
        let available = max(0, bounds.width - 38 - trailing - reserved)
        name.fitCaption(captions, width:available)
        path.stringValue = descriptionData.string("directory")
        toolTip = [captions.first ?? "", input.string("directory")].filter { !$0.isEmpty }.joined(separator:"  ")
        let size = min(ceil(name.attributedStringValue.size().width) + 6, available)
        name.frame = NSRect(x:32,y:center-8,width:size,height:16)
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
        if show {
            NSColor.labelColor.withAlphaComponent(contrast ? 0.18 : 0.07).setFill()
            bounds.fill()
        }
        if contrast {
            NSColor.labelColor.setFill()
            NSRect(x:0,y:0,width:bounds.width,height:1).fill()
        }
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
        guard let workspace, let row, workspace.canOperate, workspace.owner(of: row.id)?.session === row else { return }
        switch sender.tag {
        case 0: workspace.splitPane(row, side:"right")
        case 1: workspace.zoom(row)
        case 2: actions(workspace,row).popUp(positioning: nil, at: NSPoint(x:0,y:0), in:sender)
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

    func dragSource(_ point:NSPoint) -> SessionRow? {
        let location = caption.convert(point,from:nil)
        guard multiple && [icon,name].contains(where:{ !$0.isHidden && $0.frame.contains(location) }) else { return nil }
        return row
    }

    override func mouseDown(with event: NSEvent) {
        guard let workspace, let row else { return }
        if row === workspace.current { workspace.pane.focusTerminal() }
        else { workspace.select(row) }
        if event.clickCount == 2 { workspace.zoom(row) }
    }

    private func actions(_ workspace: Workspace, _ row: SessionRow) -> NSMenu {
        let menu = workspace.sessionMenu(row, anchor:self)
        menu.delegate = self
        return menu
    }
    func menuWillOpen(_ menu: NSMenu) { workspace?.paneTitles.trackingMenu(self) }
    func menuDidClose(_ menu: NSMenu) { workspace?.paneTitles.trackingMenu(nil) }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard let workspace, let row else { return nil }
        return actions(workspace,row)
    }
}
