// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit

extension Check {
    static func checkDrag(_ directory:URL) throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:home,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
        defer { try? FileManager.default.removeItem(at:home) }
        guard Workspace.splits, let host = Host(isolatedHome:home.path) else { throw Failure.failed("drag host") }
        var stopped = false
        let w = Workspace(host:host) { stopped = true }
        defer { host.shutdown(); try? wait("drag shutdown") { stopped } }
        let receive = host.receive
        host.receive = { [weak w] screen in
            receive?(screen)
            w?.owner(of:screen.frame.view)?.terminal.didPresent(screen)
        }
        let win = w.window
        let dark = ProcessInfo.processInfo.environment["MOKE_DARK"] == "1"
        var options:Payload?
        host.send(["op":"settings"]) { options = $0.data }
        try wait("settings") { options != nil }
        options?["theme"] = dark ? "dark" : "light"
        w.applySettings(options ?? [:])
        w.startWindow()
        win.setContentSize(NSSize(width:1090,height:575))
        win.contentView?.layoutSubtreeIfNeeded()
        guard let outline = find(NSOutlineView.self,in:w.sidebar.view),
              let root = win.contentView else { throw Failure.failed("outline") }
        func ready(_ n:Int) throws {
            try wait("ready \(n)") {
                w.tabs.revision != nil && w.panes.count == n && w.panes.allSatisfy {
                    $0.session?.stage == "ready" && $0.terminal.shown != nil
                }
            }
            root.layoutSubtreeIfNeeded()
        }
        func shot(_ name:String) throws {
            root.layoutSubtreeIfNeeded()
            try wait("grids \(name)") {
                w.panes.allSatisfy { pane in
                    let size = pane.terminal.grid.size(pane.bounds,scale:win.backingScaleFactor)
                    return pane.terminal.shown?.frame.cols == size.cols && pane.terminal.shown?.frame.rows == size.rows
                }
            }
            // Replace temporary sandbox paths in the picture only.
            let original = w.rows.map { ($0,$0.state) }
            defer {
                for (row,state) in original { row.state = state }
                w.updateSidebar()
            }
            for row in w.rows {
                let folder = ["Build":"app","Logs":"logs","Tests":"tests"][row.title] ?? "project"
                row.state["directory"] = "~/project/" + folder
                row.state["detail"] = "directory"
                row.state["idle"] = ""
                row.state["message"] = ""
                row.state["detailBefore"] = ""
                row.state["detailAfter"] = ""
            }
            w.updateSidebar()
            try capture(w,directory.appendingPathComponent(name + ".png"))
        }
        func mouse(_ type:NSEvent.EventType, _ point:NSPoint, clicks:Int = 1) throws -> NSEvent {
            guard let event = NSEvent.mouseEvent(with:type,location:point,modifierFlags:[],timestamp:0,
                windowNumber:win.windowNumber,context:nil,eventNumber:0,clickCount:clicks,pressure:1)
            else { throw Failure.failed("drag event") }
            return event
        }
        func track(_ point:NSPoint) throws { win.sendEvent(try mouse(.leftMouseDragged,point)) }
        func drop(_ point:NSPoint) throws { win.sendEvent(try mouse(.leftMouseUp,point)) }
        func line(_ row:SessionRow) throws -> NSRect {
            let index = outline.row(forItem:row)
            try require(index >= 0,"listed row")
            return outline.convert(outline.rect(ofRow:index),to:nil)
        }
        func pick(_ row:SessionRow) throws {
            let r = try line(row)
            let point = NSPoint(x:r.midX,y:r.midY)
            win.sendEvent(try mouse(.leftMouseDown,point))
        }
        func title(_ row:SessionRow) throws {
            guard let view = find(PaneTitle.self,in:win.contentView!.superview!,{ $0.row === row }) else {
                throw Failure.failed("title")
            }
            let p = view.convert(NSPoint(x:18,y:view.bounds.midY),to:nil)
            win.sendEvent(try mouse(.leftMouseDown,p))
        }
        func focus(_ row:SessionRow,_ n:Int) throws {
            try wait("focus \(row.id)") { w.current === row && w.pane.terminal.keyboardFocus && w.panes.count == n }
            try ready(n)
        }
        func name(_ title:String,_ line:String) throws -> SessionRow {
            guard let row = w.current else { throw Failure.failed("row") }
            w.rename(row,title:title)
            let cat = try catCommand("\u{1b}[2J\u{1b}[H\u{1b}[36m\(title)\u{1b}[0m\n\n\(line)\n", in: home)
            w.pane.terminal.sendText?("exec " + cat,false)
            w.pane.terminal.sendKey?(36,13,0)
            try wait("title and program output") {
                guard row.userTitle == title, let frame = w.pane.terminal.shown?.frame, let raw = frame.text else { return false }
                return String(decoding: UnsafeBufferPointer(start: raw, count: frame.bytes), as: UTF8.self).contains(line)
            }
            return row
        }
        try ready(1)
        let first = try name("Build","Compiling workspace")
        w.open(nil,local:true)
        try wait("second") { w.current !== first && w.tabs.trees.count == 2 }
        try ready(1)
        let second = try name("Logs","Listening for changes")
        w.open(nil,local:true)
        try wait("third") { w.current !== second && w.tabs.trees.count == 3 }
        try ready(1)
        let third = try name("Tests","Running unit tests")
        w.select(first)
        try focus(first,1)
        let clickFrame = try line(second)
        let click = NSPoint(x:clickFrame.midX,y:clickFrame.midY)
        let rename = w.sidebar.rename
        var renamed:SessionRow?
        w.sidebar.rename = { renamed = $0 }
        try pick(second)
        try drop(click)
        try focus(second,1)
        try require(renamed == nil,"click chooses without renaming")
        win.sendEvent(try mouse(.leftMouseDown,click,clicks:2))
        try drop(click)
        try require(renamed === second,"double click renames exactly that row")
        w.sidebar.rename = rename
        let menu = outline.menu(for:try mouse(.rightMouseDown,click))
        try require(menu?.items.isEmpty == false && w.current === second,"context menu on a draggable row")
        w.select(first)
        try focus(first,1)
        try shot("01-tabs")
        let area = w.content.view.convert(w.content.view.bounds,to:nil)
        let right = NSPoint(x:area.maxX-30,y:area.midY)
        let bottom = NSPoint(x:area.midX,y:area.minY+24)
        let initial = w.tabs.revision
        let start = try line(second)
        try pick(second)
        try track(NSPoint(x:start.midX + 3,y:start.midY + 4))
        try require(w.paneDrag.overlay.superview == nil && w.current === first,"5 points are still a click")
        let terminal = w.pane.terminal
        let sendText = terminal.sendText, sendKey = terminal.sendKey
        var inputs = 0
        terminal.sendText = { _,_ in inputs += 1 }
        terminal.sendKey = { _,_,_ in inputs += 1 }
        let letter = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:[],timestamp:0,
                    windowNumber:win.windowNumber,context:nil,characters:"a",charactersIgnoringModifiers:"a",
                    isARepeat:false,keyCode:0)!
        win.sendEvent(letter)
        try require(inputs == 1,"typing before the drag threshold")
        try track(right)
        win.sendEvent(letter)
        try require(inputs == 1,"ignore keys only while dragging")
        terminal.sendKey = sendKey
        terminal.sendText = sendText
        try require(w.current === first && w.paneDrag.overlay.highlight != nil,"drag without selecting")
        try require(w.paneDrag.overlay.highlight?.maxY == root.bounds.maxY &&
                    w.paneDrag.overlay.faded.count == 1,"entire toolbar and source row")
        try shot("02-right")
        try track(bottom)
        try require(w.paneDrag.answer.string("hint") != "" && w.tabs.revision == initial,"hover")
        try shot("03-bottom")
        try track(right)
        try shot("03b-return")
        let predicted = w.paneDrag.overlay.highlight
        try drop(right)
        try focus(second,2)
        guard let layout = w.layout(for:second), let frame = layout.frames[second.id],
              let left = layout.frames[first.id], let predicted else { throw Failure.failed("placed") }
        var slotRect = root.convert(frame,from:w.content.view)
        slotRect.size.height = root.bounds.maxY-slotRect.minY
        try require(slotRect == predicted && w.paneDrag.overlay.faded.isEmpty,"landed exactly on highlight")
        try shot("04-merged")
        let center = w.content.view.convert(NSPoint(x:left.midX,y:left.midY),to:nil)
        try title(second)
        try track(center)
        try require((w.paneDrag.answer["command"] as? Payload)?.string("kind") == "swap","swap")
        try require(w.paneDrag.overlay.faded.count == 2 && w.paneDrag.overlay.highlight?.maxY == root.bounds.maxY,
                    "dim the title, pane and corresponding sidebar row")
        try shot("05-swap")
        let rev = w.tabs.revision
        try drop(center)
        try wait("swap result") { w.tabs.revision != rev && w.tabs.first(first.id) == second.id }
        try focus(second,2)
        try shot("06-swapped")
        try title(first)
        let slot = try line(third)
        let gap = NSPoint(x:slot.midX,y:slot.minY-60)
        try track(gap)
        try require(w.paneDrag.overlay.line != nil && w.current === second,"sidebar line without focus change")
        try shot("07-detach")
        try drop(gap)
        try focus(first,1)
        try wait("received split undo") { w.tabs.undo != nil && w.tabs.trees.count == 3 }
        try shot("08-detached")
        guard let undo = find(HostButton.self,in:w.sidebar.view,{ $0.title == label("undoMove") }) else {
            throw Failure.failed("undo strip")
        }
        undo.performClick(nil)
        try focus(second,2)
        try shot("09-undone")
        try title(first)
        let middle = NSPoint(x:slot.midX,y:slot.midY)
        try track(middle)
        try require(w.paneDrag.overlay.line != nil,"middle of a row snaps to a legal position")
        try drop(middle)
        try focus(first,1)
        try wait("detach in the middle of a row") { w.tabs.trees.count == 3 && w.tabs.undo != nil }
        w.editLayout("undo",first)
        try focus(second,2)
        let before = w.tabs.revision
        try pick(third)
        try track(bottom)
        let escape = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:[],timestamp:0,
            windowNumber:win.windowNumber,context:nil,characters:"\u{1b}",charactersIgnoringModifiers:"\u{1b}",
            isARepeat:false,keyCode:53)!
        win.sendEvent(escape)
        try drop(bottom)
        try require(w.paneDrag.overlay.superview == nil && w.current === second && w.tabs.revision == before &&
                    w.pane.terminal.keyboardFocus,"escape returns the original focus")
        try require(w.paneDrag.overlay.faded.isEmpty,"cancel restores opacity")
        try shot("10-cancelled")
        try pick(third)
        try track(bottom)
        let outside = NSPoint(x:-25,y:area.midY)
        try track(outside)
        try drop(outside)
        try require(w.current === second && w.tabs.revision == before &&
                    w.pane.terminal.keyboardFocus,"dropping outside restores focus")
        try pick(third)
        try track(right)
        win.setContentSize(NSSize(width:830,height:550))
        root.layoutSubtreeIfNeeded()
        try drop(right)
        try require(w.paneDrag.overlay.superview == nil && w.current === second &&
                    w.tabs.revision == before,"changed geometry invalidates a preview")
        win.setContentSize(NSSize(width:1090,height:575))
        root.layoutSubtreeIfNeeded()
        // A single click on a pane title still selects it. A folded row
        // moves its whole tab. Opening another view invalidates the press.
        try title(first)
        if let view = find(PaneTitle.self,in:root.superview!,{ $0.row === first }) {
            try drop(view.convert(NSPoint(x:18,y:view.bounds.midY),to:nil))
        }
        try focus(first,2)
        let head = w.tabs.first(first.id)
        w.sidebar.toggleTab(head)
        w.select(third)
        try focus(third,1)
        let pair: [SessionRow] = [first,second]
        guard let front = pair.first(where:{outline.row(forItem:$0)>=0}) else { throw Failure.failed("fold") }
        try pick(front)
        try track(right)
        try require((w.paneDrag.answer["command"] as? Payload)?.string("kind")=="merge","folded tab moves together")
        try require(w.paneDrag.overlay.faded.count == 1,"dim only the visible folded block")
        try shot("11-folded")
        try drop(right)
        try focus(front,3)
        try shot("12-joined")
        let old = w.tabs.revision
        try title(front)
        try track(bottom)
        w.zoom(front)
        try wait("new revision cancels") { w.tabs.revision != old && w.paneDrag.overlay.superview == nil }
        try drop(bottom)
        try require(w.panes.count==1,"no stale replay")
        w.zoom(front)
        try focus(front,3)
        let originalCount=w.rows.count
        for i in 1...12 {
            w.open(nil,local:true)
            try wait("extra tab") { w.rows.count==originalCount+i && w.current?.stage=="ready" &&
                                    w.tabs.trees.count==i+1 }
        }
        w.select(front)
        try focus(front,3)
        guard let clip=outline.enclosingScrollView?.contentView, let viewport=w.sidebar.dragViewport else {
            throw Failure.failed("scroll viewport")
        }
        let originalTop = clip.bounds.minY
        try title(front)
        try track(NSPoint(x:viewport.midX,y:viewport.minY+3))
        try wait("edge scroll") { clip.bounds.minY > originalTop + 30 }
        win.sendEvent(escape)
        try require(w.paneDrag.overlay.superview==nil && w.current===front,"cancel edge scrolling")
        print("Drag, highlight, swap, detach, undo, fold, revision, scrolling and cancellation passed")
    }
}
#endif
