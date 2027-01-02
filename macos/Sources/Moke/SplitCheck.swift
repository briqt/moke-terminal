// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit
import Metal

extension Check {
    static func checkSplitWindow(_ home: URL, _ directory: URL) throws {
        var saved = [NSRect]()
        let key = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        for restoring in [false,true] {
            guard let host = Host(isolatedHome: home.path, testKey:key) else { throw Failure.failed("split profile") }
            var stopped = false
            let w = Workspace(host:host) { stopped = true }
            defer {
                if !stopped { host.shutdown(); try? wait("split shutdown") { stopped } }
            }
            let receive = host.receive
            host.receive = { [weak w] screen in
                receive?(screen)
                w?.owner(of:screen.frame.view)?.terminal.didPresent(screen)
            }
            var settings: Payload?
            host.send(["op":"settings"]) { settings = $0.data }
            try wait("split settings") { settings != nil }
            guard var data = settings else { throw Failure.failed("settings") }
            data["theme"] = "light"
            w.applySettings(data)
            w.startWindow()
            try wait("initial tab") { w.current?.stage == "ready" && w.pane.terminal.shown != nil && w.tabs.revision != nil }
            if restoring {
                try wait("all restored local shells") { w.rows.count == 5 && w.rows.allSatisfy { $0.stage == "ready" } }
                try require(w.panes.count == 1 && !w.rows.contains(where:\.deferred), "zoomed selection")
                guard let row = w.current, let tab = w.tabs.tab(row.id) else { throw Failure.failed("restored tab") }
                try require(tab.zoom == row.id && tab.views.count == 4, "restored zoom")
                w.zoom(row)
                try wait("restore siblings") { w.panes.count == 4 && w.panes.allSatisfy { $0.session?.stage == "ready" } }
                try require(w.panes.map(\.frame) == saved, "saved proportions")
                w.zoom(row)
                try wait("zoom before closing") { w.panes.count == 1 && w.current === row }
                w.closeSession(row)
                try wait("closing the zoomed pane selects a visible sibling") {
                    w.panes.count == 3 && w.current != nil && w.current !== row &&
                    w.pane.session === w.current && w.pane.terminal.keyboardFocus
                }
                try firstInput(w, after:"closing the zoomed pane")
            } else {
                try exercisePanes(w, directory, home, settings:data, saved:&saved)
            }
            w.placement.flush()
            host.shutdown()
            try wait("split shutdown") { stopped }
        }
    }

    private static func exercisePanes(_ w: Workspace, _ directory: URL, _ home: URL, settings: Payload, saved: inout [NSRect]) throws {
        let win = w.window
        let initial = w.pane.terminal.grid.size(w.pane.bounds, scale:win.backingScaleFactor)
        try require(initial.cols == 120 && initial.rows == 30, "first terminal size")
        win.setContentSize(NSSize(width:1233,height:602))
        win.contentView?.layoutSubtreeIfNeeded()
        func waitForTheme(dark: Bool) throws {
            try wait(dark ? "dark terminals" : "light terminals") {
                w.panes.allSatisfy { pane in
                    guard let background = pane.terminal.shown?.frame.background else { return false }
                    return (background & 255 < 128) == dark
                }
            }
            w.updateSidebar()
        }
        func screenshot(_ name: String) throws {
            win.contentView?.superview?.layoutSubtreeIfNeeded()
            try wait("geometry " + name) {
                w.panes.allSatisfy { pane in
                    let size = pane.terminal.grid.size(pane.bounds, scale:win.backingScaleFactor)
                    guard let frame = pane.terminal.shown?.frame else { return false }
                    return frame.cols == size.cols && frame.rows == size.rows
                }
            }
            if !w.side.isCollapsed {
                guard let list = Check.find(NSOutlineView.self, in:w.sidebar.view), let clip = list.enclosingScrollView?.contentView else {
                    throw Failure.failed("sidebar list")
                }
                try require(list.frame.width == clip.bounds.width, "sidebar width \(list.frame.width) vs \(clip.bounds.width)")
            }
            try capture(w,directory.appendingPathComponent(name + ".png"))
        }
        func key(_ code: UInt16, _ text: String, _ mods: NSEvent.ModifierFlags) throws -> Bool {
            guard let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:mods,
                timestamp:0,windowNumber:win.windowNumber,context:nil,characters:text,charactersIgnoringModifiers:text,
                isARepeat:false,keyCode:code) else { throw Failure.failed("pane key") }
            return w.paneShortcut(event)
        }
        func split(_ count: Int, down: Bool = false) throws {
            let used = try key(2, down ? "D" : "d", down ? [.command,.shift] : .command)
            try require(used,"split shortcut")
            try wait("split \(count)") {
                w.panes.count == count && w.panes.allSatisfy { $0.session?.stage == "ready" && $0.terminal.shown != nil }
            }
        }
        guard let first = w.current else { throw Failure.failed("first pane") }
        try require(try !key(124,"", [.command,.option]) && !key(123,"",[.command,.option,.shift])
                    && !key(6,"Z",[.command,.shift]), "single pane shortcuts")
        try require(try !key(109,"\u{f70d}",.shift) && !key(27,"_",[.option,.shift]) &&
                    !key(24,"+",[.option,.shift]),"terminal and punctuation keys")
        try split(2)
        guard let second = w.current, let left = w.owner(of:first.id), let right = w.owner(of:second.id),
              left !== right else { throw Failure.failed("two panes") }
        func contains(_ pane: PaneView, _ text: String) -> Bool {
            guard let frame = pane.terminal.shown?.frame, let raw = frame.text else { return false }
            return String(decoding:UnsafeBufferPointer(start:raw,count:frame.bytes),as:UTF8.self).contains(text)
        }
        func send(_ view: PaneView, _ text: String) {
            view.terminal.sendText?(text,false)
            view.terminal.sendKey?(36,13,0)
        }
        for (pane,row) in [(left,first),(right,second)] {
            w.select(row)
            send(pane, try catCommand("\u{1b}[2J\u{1b}[HSession \(row.id)\n", in: home))
            try wait("cat ready") { contains(pane,"Session \(row.id)") }
        }
        try screenshot("side")
        try checkPresentation(w, left.terminal, right.terminal)
        try movePointer(w, to:nil)
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[])
        try movePointer(w, to:left)
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[0,1,2,3], row:first)
        try require(w.current === second && right.terminal.keyboardFocus, "pointing leaves keyboard focus alone")
        guard let root = win.contentView?.superview,
              let title = find(PaneTitle.self,in:root,{ $0.row === first }),
              let close = title.subviews.compactMap({ $0 as? NSButton }).first(where:{ $0.tag == 3 }) else {
            throw Failure.failed("background title")
        }
        close.performClick(nil)
        try wait("background close asks about the command") { w.awaitingConfirmation }
        try require(w.current === second, "closing from a title must not switch panes")
        w.respond(false)
        try wait("back from inspecting sibling") { w.canOperate && right.terminal.keyboardFocus }
        try require(w.panes.count == 2 && w.current === second, "cancel keeps both panes")
        try movePointer(w, to:nil)
        try require(title.isAccessibilityElement() && title.accessibilityLabel() == w.paneName(first) &&
                    (NSApp.isFullKeyboardAccessEnabled || !title.canBecomeKeyView), "title accessibility")
        try require(win.makeFirstResponder(title), "keyboard enters pane title")
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[0,1,2,3], row:first)
        // AppKit may have made the clicked title the first responder.
        guard let currentTitle = find(PaneTitle.self,in:root,{ $0.row === second }),
              let click = NSEvent.mouseEvent(with:.leftMouseDown,location:.zero,modifierFlags:[],timestamp:0,
                  windowNumber:win.windowNumber,context:nil,eventNumber:1,clickCount:1,pressure:1) else {
            throw Failure.failed("current title")
        }
        try require(win.makeFirstResponder(currentTitle), "click focus")
        currentTitle.mouseDown(with:click)
        try require(right.terminal.keyboardFocus, "clicking the current title returns the keyboard")
        try movePointer(w, to:right)
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[0,1,2,3])
        let menu = w.paneMenu()
        menu.delegate?.menuNeedsUpdate?(menu)
        guard let fold = menu.items.firstIndex(where: { $0.title == label("collapseTab") }) else {
            throw Failure.failed("tab fold menu item")
        }
        menu.performActionForItem(at:fold)
        try require(w.sidebar.isTabFolded(first.id),"fold from the keyboard")
        w.sidebar.toggleTab(first.id)
        try exerciseDivider(w, directory, shift:244)
        try require(w.layout(for:first)?.needsSeparateTitle == true,"corner uses separate title")
        try movePointer(w, to:right)
        try checkTitleButtons(w, width:200..<320, visible:[2])
        try exerciseDivider(w, directory, shift:66)
        try movePointer(w, to:right)
        try checkTitleButtons(w, width:0..<200, visible:[])
        try exerciseDivider(w, directory, shift:-310)
        try require(w.layout(for:first)?.needsSeparateTitle == false,"corner returns to toolbar")
        let input = right.terminal
        input.setMarkedText("draft", selectedRange:NSRange(location:5,length:0),
                            replacementRange:NSRange(location:NSNotFound,length:0))
        try require(try !key(123,"",[.command,.option]) && !key(123,"",[.command,.option,.shift])
                    && w.current === second && input.hasMarkedText(), "composition keeps the pane and its text")
        input.unmarkText()
        try require(try key(123,"",[.command,.option]) && w.current === first, "change pane after composition")
        try firstInput(w, after:"pane direction")
        try require(!input.acceptsInput && left.terminal.acceptsInput, "only one input client")
        try checkPanePointer(w, right)
        w.select(first)
        left.terminal.sendText?("line one\nline two\n",true)
        try wait("local paste") { left.card != nil }
        w.select(second)
        try require(left.card == nil && right.terminal.acceptsInput, "leaving rejects the paste")
        w.select(first)
        w.host.event?(["event":"pasteConfirm", "view":second.id, "value":["token":7,"lines":2]])
        try require(right.card == nil && left.terminal.keyboardFocus,"discard a background paste question")
        let question: Payload = ["attempt":second.attempt,"ask":7,"kind":"password"]
        w.host.event?(["event":"ask","view":second.id,"value":question])
        guard let login = right.card as? QuestionPanel else { throw Failure.failed("pane login") }
        try require(left.terminal.keyboardFocus && w.card == nil, "a new password question cannot take focus")
        for (code,chars) in [(UInt16(36),"\r"),(53,"\u{1b}")] {
            guard let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:[],timestamp:0,
                windowNumber:win.windowNumber,context:nil,characters:chars,charactersIgnoringModifiers:chars,
                isARepeat:false,keyCode:code) else { throw Failure.failed("question key") }
            try require(!login.performKeyEquivalent(with:event) && !win.performKeyEquivalent(with:event) &&
                        right.card === login, "a background question cannot consume Return or Escape")
        }
        w.select(second)
        try require(try win.firstResponder is NSText && !key(2,"d",.command), "password owns its shortcuts")
        w.select(first)
        try require(right.card === login && left.terminal.keyboardFocus,"login stays on the right")
        try screenshot("login")
        w.host.event?(["event":"dismiss","view":second.id,"value":question])
        try firstInput(w,after:"other login withdrawn")
        w.select(second)
        right.openFind()
        w.select(first)
        left.openFind()
        try require(try !left.terminal.keyboardFocus && !key(2,"D",[.command,.shift]), "find owns its shortcuts")
        right.closeFind()
        guard let editor = left.findBar?.field.currentEditor() else { throw Failure.failed("lost find editor") }
        try require(win.firstResponder === editor, "closing another pane's find bar keeps the editor")
        left.closeFind()
        let board = NSPasteboard(name:.init(UUID().uuidString))
        defer { board.releaseGlobally() }
        board.clearContents()
        board.writeObjects([directory.appendingPathComponent("side.png") as NSURL])
        try require(right.terminal.drop(board, operations:.copy) && w.current === second, "drop selects target")
        try wait("dropped file") { contains(right,"side.png") }
        try require(!contains(left,"side.png"), "drop enters only the target")
        try require(!contains(left,"line one") && !contains(right,"line two"),"unconfirmed paste discarded")
        for (pane,row) in [(left,first),(right,second)] {
            w.select(row)
            pane.terminal.sendKey?(8,99,4)
            send(pane,"printf 'back %s\\n' \(row.id)")
            try wait("interrupt own process") { contains(pane,"back \(row.id)") }
            try require(!contains(pane === left ? right : left,"back \(row.id)"), "interrupt is local")
        }
        w.closeSession(second)
        try wait("close pane") { w.current === first && w.panes.count == 1 && w.tabs.tab(first.id)?.views.count == 1 }
        try firstInput(w, after:"closing sibling")
        left.openFind()
        let find = left.findBar
        w.host.send(["op":"undo","view":second.id])
        try wait("reopen with tree") { w.current === second && w.panes.count == 2 }
        try require(find != nil && left.findBar === find,"undo preserves the surviving pane")
        w.select(first)
        left.closeFind()
        send(left, try catCommand("checking running\n", in: home))
        try wait("process to confirm") { contains(left,"checking running") }
        w.requestClose()
        try wait("close confirmation") { w.awaitingConfirmation }
        w.host.send(["op":"close","view":second.id])
        try wait("sibling gone during confirmation") { w.tabs.tab(first.id)?.views.count == 1 }
        w.respond(false)
        try wait("cancel applies pending layout") {
            w.panes.count == 1 && w.dividers.isHidden && w.pane.frame == w.content.view.bounds
        }
        w.pane.terminal.sendKey?(8,99,4)
        send(w.pane,"printf 'returned %s\\n' ok")
        try wait("back after confirmation") { contains(w.pane,"returned ok") }
        try split(2,down:true)
        try screenshot("stack")
        guard let bottom = w.current else { throw Failure.failed("bottom") }
        try split(3)
        w.select(first)
        try split(4)
        try screenshot("four")
        let options = w.window(win, willUseFullScreenPresentationOptions:[.fullScreen,.autoHideMenuBar])
        try require(options.contains(.autoHideToolbar), "automatic full-screen toolbar")
        let normal = w.panes.map(\.frame)
        w.windowDidEnterFullScreen(Notification(name:NSWindow.didEnterFullScreenNotification))
        win.contentView?.layoutSubtreeIfNeeded()
        try require(w.layout(for:first)?.needsSeparateTitle == true &&
                    w.panes.allSatisfy { $0.frame.maxY <= w.content.view.bounds.height - PaneLayout.strip },
                    "separate titles in full screen")
        w.windowDidExitFullScreen(Notification(name:NSWindow.didExitFullScreenNotification))
        win.contentView?.layoutSubtreeIfNeeded()
        try wait("return to normal pane sizes") { w.panes.map(\.frame) == normal }
        guard let front = w.current else { throw Failure.failed("front") }
        w.sidebar.toggleTab(first.id)
        try screenshot("folded")
        w.sidebar.toggleTab(first.id)
        let hidden = w.panes.filter { $0 !== w.pane }.map(\.terminal)
        try require(try key(6,"Z",[.command,.shift]),"zoom shortcut")
        try wait("zoom") { w.panes.count == 1 }
        try screenshot("zoom")
        try require(w.panePresentation == nil, "one visible pane presents directly")
        try movePointer(w, to:nil)
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[1])
        try movePointer(w, to:w.pane)
        try checkTitleButtons(w, width:320..<CGFloat.infinity, visible:[0,1,2,3])
        w.connect()
        w.sidebar.choose?(first)
        try wait("select covered pane from hosts") {
            w.current === first && w.tabs.tab(first.id)?.zoom == first.id && w.pane.terminal.keyboardFocus
        }
        w.select(front)
        try wait("select covered pane directly") { w.current === front && w.tabs.tab(front.id)?.zoom == front.id }
        try require(hidden.allSatisfy { $0.retired && $0.presented == nil && $0.resized == nil },
                    "covered panes stop presenting and resizing")
        w.zoom(front)
        try wait("unzoom") { w.panes.count == 4 }
        for width in [910,760,590,470,440,1233] {
            win.setContentSize(NSSize(width:width,height:564))
            w.windowDidResize(Notification(name:NSWindow.didResizeNotification))
            win.contentView?.layoutSubtreeIfNeeded()
            try screenshot("width-\(width)")
            if w.side.isCollapsed {
                try require(win.toolbar?.visibleItems?.contains { $0.itemIdentifier.rawValue == "ssh" } == true,
                            "hosts button in narrow windows")
            }
        }
        var dark = settings
        dark["theme"] = "dark"
        w.applySettings(dark)
        try waitForTheme(dark:true)
        try screenshot("dark")
        try require(w.panes.filter { $0.terminal.keyboardFocus } == [w.pane], "only one keyboard cursor")
        w.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
        try require(!w.panes.contains { $0.terminal.keyboardFocus }, "inactive window has no keyboard cursor")
        try screenshot("inactive")
        w.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
        try require(w.pane.terminal.keyboardFocus, "return keyboard cursor")
        let contrast = DisplayOptions.increasedContrast
        func refresh() {
            NSWorkspace.shared.notificationCenter.post(name:NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,object:nil)
        }
        do {
            DisplayOptions.increasedContrast = { true }
            defer { DisplayOptions.increasedContrast = contrast; refresh() }
            refresh()
            try wait("all frames have increased contrast") {
                w.panes.allSatisfy { $0.terminal.shown?.frame.high_contrast == 1 }
            }
            try screenshot("contrast")
        }
        try exerciseDivider(w, directory)
        saved = w.panes.map(\.frame)
        w.select(bottom)
        w.newShell()
        try wait("background tab") { w.panes.count == 1 && w.current?.stage == "ready" && w.rows.count == 5 }
        w.select(front)
        w.zoom(front)
        try wait("saved zoom") { w.panes.count == 1 && w.tabs.tab(front.id)?.zoom == front.id }
    }

    private static func checkPresentation(_ w: Workspace, _ left: TerminalView, _ right: TerminalView) throws {
        guard let batch = w.panePresentation else { throw Failure.failed("split presentation") }
        try wait("previous display") { batch.command == nil }
        left.draw()
        guard let pair = batch.command else { throw Failure.failed("first drawable") }
        right.draw()
        try require(batch.command === pair, "drawables in the same pass share a command buffer")
        try wait("split display") { pair.status == .completed }
        // A context menu tracks events inside a main-queue callback. Only
        // the current pane needs a redraw, and the menu can remain open.
        var submitted: Bool?
        DispatchQueue.main.async {
            right.draw()
            guard let single = batch.command else { submitted = false; return }
            let deadline = Date(timeIntervalSinceNow: 2)
            while batch.command === single && Date() < deadline {
                _ = RunLoop.main.run(mode: .eventTracking, before: Date(timeIntervalSinceNow: 0.01))
            }
            submitted = single.status != .notEnqueued
        }
        try wait("menu tracking") { submitted != nil }
        try require(submitted == true, "display the current pane during menu tracking")
    }

    private static func movePointer(_ w: Workspace, to pane: PaneView?) throws {
        let point = pane.map { $0.convert(NSPoint(x:$0.bounds.midX,y:$0.bounds.midY),to:nil) } ?? .zero
        guard let event = NSEvent.mouseEvent(with:.mouseMoved,location:point,modifierFlags:[],timestamp:0,
                windowNumber:w.window.windowNumber,context:nil,eventNumber:0,clickCount:0,pressure:0) else {
            throw Failure.failed("pointer event")
        }
        w.window.sendEvent(event)
    }

    private static func checkTitleButtons(_ w: Workspace, width: Range<CGFloat>, visible: Set<Int>,
                                          row target: SessionRow? = nil) throws {
        guard let root = w.window.contentView?.superview else { throw Failure.failed("window frame") }
        root.layoutSubtreeIfNeeded()
        guard let row = target ?? w.current, let slot = w.layout(for:row)?.frames[row.id], width.contains(slot.width),
              let title = find(PaneTitle.self, in:root, { $0.row === row }) else {
            throw Failure.failed("current pane title at \(width)")
        }
        let buttons = title.subviews.compactMap { $0 as? NSButton }.sorted { $0.tag < $1.tag }
        try require(buttons.map(\.tag) == [0,1,2,3], "pane actions")
        var edge: CGFloat = 0
        for button in buttons {
            let frame = button.frame
            let image = button.image?.size ?? .zero
            let state = "pane \(slot.width) action \(button.tag) hidden \(button.isHidden) frame \(frame) image \(image)"
            print(state)
            try require(button.isHidden == !visible.contains(button.tag) && image.width > 1 && image.height > 1, state)
            if button.isHidden { continue }
            let center = title.convert(NSPoint(x:frame.midX,y:frame.midY), to:title.superview)
            try require(!frame.isEmpty && frame.minX >= edge && title.bounds.contains(frame) && title.hitTest(center) === button, state)
            edge = frame.maxX
        }
    }

    private static func checkPanePointer(_ w: Workspace, _ target: PaneView) throws {
        let terminal = target.terminal
        let original = terminal.sendPointer
        defer { terminal.sendPointer = original }
        var actions = [UInt8]()
        terminal.sendPointer = { _, event in actions.append(event.action) }
        let center = terminal.convert(NSPoint(x:terminal.bounds.midX,y:terminal.bounds.midY),to:nil)
        guard let wheel = CGEvent(scrollWheelEvent2Source:nil, units:.line, wheelCount:1, wheel1:1, wheel2:0, wheel3:0),
              let scroll = NSEvent(cgEvent:wheel) else { throw Failure.failed("wheel") }
        terminal.scrollWheel(with:scroll)
        try require(actions == [3] && w.pane !== target,"wheel without selection")
        for type in [NSEvent.EventType.leftMouseDown,.leftMouseUp] {
            guard let event = NSEvent.mouseEvent(with:type,location:center,modifierFlags:[],timestamp:0,
                windowNumber:w.window.windowNumber,context:nil,eventNumber:1,clickCount:1,pressure:1) else {
                throw Failure.failed("pane click")
            }
            // An unordered check window has no system mouse dispatch.
            // Hit test after taking focus, as the native event handler does.
            (w.window as? SessionWindow)?.selectForClick(event)
            guard let view = w.window.contentView?.hitTest(center), view === terminal else {
                throw Failure.failed("first click changed its target")
            }
            if type == .leftMouseDown { view.mouseDown(with:event) } else { view.mouseUp(with:event) }
        }
        try require(actions == [3,0,2] && w.pane === target, "select and deliver first click")
    }

    private static func exerciseDivider(_ w: Workspace, _ directory: URL, shift: CGFloat = 44) throws {
        guard let row = w.current, let layout = w.layout(for:row), let line = layout.dividers.first else {
            throw Failure.failed("divider")
        }
        let d = w.dividers
        let old = w.panes.map(\.frame)
        let clients = w.panes.map(\.terminal)
        let resize = clients.map(\.resized)
        var counts = clients.map { _ in 0 }
        for (index,client) in clients.enumerated() {
            client.resized = { size in counts[index] += 1; resize[index]?(size) }
        }
        defer { for (index,client) in clients.enumerated() { client.resized = resize[index] } }
        let point = NSPoint(x:line.midX,y:line.midY)
        func mouse(_ type: NSEvent.EventType, shift: CGFloat) throws -> NSEvent {
            let p = NSPoint(x:point.x + (line.width < line.height ? shift : 0),
                            y:point.y + (line.width < line.height ? 0 : shift))
            guard let event = NSEvent.mouseEvent(with:type, location:d.convert(p,to:nil),modifierFlags:[],timestamp:0,
                windowNumber:w.window.windowNumber,context:nil,eventNumber:1,clickCount:1,pressure:1) else {
                throw Failure.failed("divider event")
            }
            return event
        }
        d.mouseDown(with:try mouse(.leftMouseDown,shift:0))
        w.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
        try require(!d.dragging,"blur cancels divider tracking")
        w.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
        d.mouseDown(with:try mouse(.leftMouseDown,shift:0))
        d.mouseDragged(with:try mouse(.leftMouseDragged,shift:shift))
        guard let preview = d.preview else { throw Failure.failed("divider preview") }
        try require(w.panes.map(\.frame) == old && counts.allSatisfy { $0 == 0 },
                    "preview keeps all frames")
        if w.panes.count == 4 { try capture(w,directory.appendingPathComponent("resize.png")) }
        d.mouseUp(with:try mouse(.leftMouseUp,shift:shift))
        try wait("divider committed") { w.panes.map(\.frame) != old }
        try require(w.layout(for:row)?.frames == preview.frames,"committed the preview")
        let expected = zip(old,w.panes).map { $0.size == $1.frame.size ? 0 : 1 }
        try require(counts == expected, "one size per affected pane \(counts), expected \(expected)")
    }
}
#endif
