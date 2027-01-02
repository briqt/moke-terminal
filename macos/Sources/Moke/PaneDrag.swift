// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

// Window-local tracking. No pasteboard or system file drag is involved.
// A click stays pending until mouse-up so that a sidebar drag can target
// the tab that was on screen when the user pressed the mouse.
@MainActor final class PaneDrag {
    private weak var owner: Workspace?
    private struct Press {
        let row: SessionRow
        let original: SessionRow
        let point: NSPoint
        let revision: UInt64
        let navigation: UInt64
        let source: TabList.Tab
        let folded: Bool
        let scale: CGFloat
    }
    private var press: Press?
    private var kind = ""
    private var previous: Payload?
    private var location = NSPoint.zero
    private var scrolling: Task<Void,Never>?
    private var speed: CGFloat = 0
    private(set) var answer: Payload = [:]
    let overlay = PaneDropOverlay()
    private let zh = Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true

    init(_ workspace: Workspace) { owner = workspace }

    private func arm(_ row: SessionRow, _ event:NSEvent, sidebar:Bool) -> Bool {
        guard Workspace.splits, let w = owner, w.canOperate, w.hostsPage == nil,
              !w.composing, !w.dividers.dragging, w.window.attachedSheet == nil,
              event.clickCount == 1, event.type == .leftMouseDown, !event.modifierFlags.contains(.control),
              let original = w.current, let source = w.tabs.tab(row.id), let rev = w.tabs.revision else { return false }
        cancel()
        press = Press(row:row,original:original,point:event.locationInWindow,revision:rev,
                      navigation:w.navigation,source:source,folded:sidebar && w.sidebar.isTabFolded(w.tabs.first(row.id)),
                      scale:w.window.backingScaleFactor)
        return true
    }

    func changed() {
        guard let p = press, let w = owner else { return }
        if p.revision != w.tabs.revision || p.navigation != w.navigation || !w.canOperate ||
            w.current !== p.original || !w.rows.contains(p.row) || w.hostsPage != nil ||
            p.scale != w.window.backingScaleFactor { cancel() }
    }

    func consumesKey(_ event:NSEvent) -> Bool {
        guard !kind.isEmpty else { return false }
        if event.keyCode == 53 { cancel() }
        return true
    }

    func cancel() {
        let original = press?.original
        reset()
        if let original, let w = owner, w.current === original, w.canOperate, w.hostsPage == nil {
            w.pane.focusTerminal()
        }
    }

    private func reset() {
        press = nil
        kind = ""
        previous = nil
        answer = [:]
        overlay.clear()
        overlay.removeFromSuperview()
        autoScroll(0)
    }

    func handle(_ event:NSEvent) -> Bool {
        if event.type == .leftMouseDown {
            cancel()
            guard let w = owner, let frame = w.window.contentView?.superview,
                  let hit = frame.hitTest(event.locationInWindow) else { return false }
            if let row = w.sidebar.dragSource(event.locationInWindow,hit:hit) {
                // The outline did not receive the first click of this pair.
                if event.clickCount == 2 && !event.modifierFlags.contains(.control) &&
                    w.canOperate && w.hostsPage == nil && w.window.attachedSheet == nil {
                    w.sidebar.rename?(row)
                    return true
                }
                return arm(row,event,sidebar:true)
            }
            if let title = hit as? PaneTitle, let row = title.dragSource(event.locationInWindow) {
                return arm(row,event,sidebar:false)
            }
            return false
        }
        guard press != nil else { return false }
        switch event.type {
        case .leftMouseDragged: update(event.locationInWindow)
        case .leftMouseUp: release(event.locationInWindow)
        case .rightMouseDown,.otherMouseDown:
            cancel()
            return false
        default: return false
        }
        return true
    }

    private func update(_ point:NSPoint) {
        changed()
        guard let w = owner, let p = press, let root = w.window.contentView else { return }
        location = point
        let scale = p.scale
        func px(_ n:CGFloat) -> Int { Int((n * scale).rounded()) }
        if kind.isEmpty {
            let start = nativeAnswer(["ask":"dragStart","view":p.row.id,"source":p.source.tree,
                                      "folded":p.folded,"scale":scale,
                                      "start":[px(p.point.x),px(-p.point.y)],"point":[px(point.x),px(-point.y)]],moke_layout)
            guard start["started"] as? Bool == true else { return }
            kind = start.string("drag")
            w.sidebar.hideMove()
            overlay.frame = root.bounds
            overlay.autoresizingMask = [.width,.height]
            root.addSubview(overlay,positioned:.above,relativeTo:nil)
        }

        let area = w.content.view
        let local = area.convert(point,from:nil)
        let sidebar = w.side.isCollapsed ? nil : w.sidebar.dragViewport
        var question: Payload = ["view":p.row.id,"revision":p.revision,"drag":kind,"zh":zh]
        var highlight: NSRect?
        var line: NSRect?
        var scroll: CGFloat = 0
        // The layout reserves a common strip for every row. A slot sharing
        // the toolbar actually extends to the window edge.
        func fullSlot(_ box:NSRect) -> NSRect {
            var result = root.convert(box,from:area)
            if box.maxY > area.bounds.maxY { result.size.height = root.bounds.maxY-result.minY }
            return result
        }
        if let sidebar, sidebar.contains(point) {
            previous = nil
            let top = sidebar.maxY - point.y, bottom = point.y - sidebar.minY
            if min(top,bottom) < 24 { scroll = (top < bottom ? -1 : 1) * max(2,(24-min(top,bottom))*0.6) }
            question.merge(w.sidebar.dragMeasurements(scale:scale)) { _,v in v }
            question["scale"] = scale
            question["ask"] = "dragSidebar"
            question["point"] = [px(point.x),px(-point.y)]
            question["bounds"] = [px(sidebar.minX),px(-sidebar.maxY),px(sidebar.maxX),px(-sidebar.minY)]
            answer = nativeAnswer(question,moke_layout)
            if let r = answer["line"] as? [Int], r.count == 4 {
                let box = NSRect(x:CGFloat(r[0])/scale,y:CGFloat(-r[3])/scale,
                                 width:CGFloat(r[2]-r[0])/scale,height:CGFloat(r[3]-r[1])/scale)
                line = root.convert(box.intersection(sidebar),from:nil)
            }
        } else if let tab = w.tabs.tab(p.original.id), area.bounds.contains(local),
                  !(w.files?.visible == true && w.files?.overlaid == true &&
                    w.files?.body.frame.contains(local) == true) {
            let layout = w.measured(tab)
            question["ask"] = "hit"
            question["point"] = [px(local.x),px(area.bounds.height-local.y)]
            question["previous"] = previous
            if tab.index != p.source.index { question["source"] = p.source.tree }
            var titles = [String:String]()
            for pane in w.panes {
                if let row = pane.session { titles[String(row.id)] = row.paneCaption }
            }
            question["titles"] = titles
            answer = layout.ask(question)
            previous = answer["action"] as? Payload
            if let r = layout.rect(answer["highlight"]) { highlight = fullSlot(r) }
        } else {
            previous = nil
            answer = [:]
        }
        autoScroll(scroll)
        let ids: Set<UInt64> = kind == "tab" ? Set(p.source.views) : [p.row.id]
        var faded = w.side.isCollapsed ? [] : w.sidebar.draggedRows(ids).map { root.convert($0,from:nil) }
        if let tab = w.tabs.tab(p.original.id), tab.index == p.source.index {
            let slots = w.measured(tab).frames
            for id in ids {
                if let slot = slots[id] { faded.append(fullSlot(slot)) }
            }
        }
        overlay.show(at:root.convert(point,from:nil),highlight:highlight,line:line,
                     text:answer.string("hint"),faded:faded)
    }

    private func autoScroll(_ dy:CGFloat) {
        speed = dy
        if dy == 0 {
            scrolling?.cancel()
            scrolling = nil
            return
        }
        guard scrolling == nil else { return }
        scrolling = Task { [weak self] in
            while !Task.isCancelled {
                do { try await Task.sleep(for:.milliseconds(20)) } catch { return }
                guard let self, press != nil, let owner else { return }
                if owner.sidebar.dragScroll(speed) { update(location) }
            }
        }
    }

    private func release(_ point:NSPoint) {
        changed()
        guard let p = press, let w = owner else { return }
        if kind.isEmpty {
            reset()
            if p.row === w.current { w.pane.focusTerminal() }
            else { w.select(p.row) }
            return
        }
        let last = answer["command"] as? Payload
        update(point)
        guard press != nil, let last, let command = answer["command"] as? Payload,
              NSDictionary(dictionary:last).isEqual(to:command) else { cancel(); return }
        let done = answer.string("done")
        reset()
        w.editLayout(command.string("kind"),p.row,command,revision:p.revision,dropped:done)
    }
}

@MainActor final class PaneDropOverlay:NSView {
    private(set) var highlight: NSRect?
    private(set) var line: NSRect?
    private var point = NSPoint.zero
    private var hint = ""
    private(set) var faded: [NSRect] = []

    func clear() {
        line = nil
        highlight = nil
        faded.removeAll()
        hint = ""
    }
    override func hitTest(_ point:NSPoint) -> NSView? { nil }

    func show(at location:NSPoint,highlight:NSRect?,line:NSRect?,text:String,faded:[NSRect]) {
        self.faded = faded
        point = location
        self.highlight = highlight
        self.line = line
        hint = text
        needsDisplay = true
    }

    override func draw(_ dirtyRect:NSRect) {
        NSColor.windowBackgroundColor.withAlphaComponent(0.5).setFill()
        for mask in faded { mask.fill() }
        let accent = NSColor.controlAccentColor
        if let highlight {
            let width: CGFloat = DisplayOptions.increasedContrast() ? 3 : 2
            let path = NSBezierPath(roundedRect:highlight.insetBy(dx:width/2,dy:width/2),xRadius:6,yRadius:6)
            accent.withAlphaComponent(DisplayOptions.increasedContrast() ? 0.36 : 0.22).setFill()
            path.fill()
            accent.setStroke()
            path.lineWidth = width
            path.stroke()
        }
        if let line { accent.setFill(); line.insetBy(dx:6,dy:0).fill() }
        guard !hint.isEmpty else { return }
        let style = NSMutableParagraphStyle()
        style.lineBreakMode = .byTruncatingTail
        let text = NSAttributedString(string:hint,attributes:[.font:NSFont.systemFont(ofSize:12,weight:.medium),
                                                             .foregroundColor:NSColor.white,.paragraphStyle:style])
        let width = min(300,bounds.width-16,ceil(text.size().width)+20)
        let x = max(8,min(bounds.maxX-width-8,point.x+13))
        let y = max(8,min(bounds.height-34,point.y < 42 ? point.y+16 : point.y-38))
        let box = NSRect(x:x,y:y,width:width,height:26)
        NSColor.black.withAlphaComponent(0.85).setFill()
        NSBezierPath(roundedRect:box,xRadius:7,yRadius:7).fill()
        text.draw(in:box.insetBy(dx:10,dy:5))
    }

    #if DEBUG
    func drawCheckPointer() {
        let cursor = NSCursor.arrow
        let image = cursor.image
        image.draw(at:NSPoint(x:point.x-cursor.hotSpot.x,y:point.y-image.size.height+cursor.hotSpot.y),
                   from:.zero,operation:.sourceOver,fraction:1)
    }
    #endif
}
