// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit

extension Check {
    static func checkFiles(_ output:URL) throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
        defer { try? FileManager.default.removeItem(at:root) }
        let project = root.appendingPathComponent("Studio/Atlas")
        for folder in ["Sources","Assets","Tests","Docs"] {
            try FileManager.default.createDirectory(at:project.appendingPathComponent(folder),withIntermediateDirectories:true)
        }
        try FileManager.default.createSymbolicLink(atPath:project.appendingPathComponent("Guide").path,withDestinationPath:"Docs")
        for (name,size) in [("README.md",3179),("Package.swift",926),("project.json",4150),("notes.txt",868),("icon.png",12366),
                            ("layout.png",255901),(".gitignore",115),("design-tokens-production.json",8122),("CHANGELOG.md",13500),("build.sh",558),("Preview.html",3562)] {
            let file = project.appendingPathComponent(name)
            try Data(repeating:0,count:size).write(to:file)
            try FileManager.default.setAttributes([.modificationDate:Date(timeIntervalSinceNow: -Double(size)*6)],ofItemAtPath:file.path)
        }
        let viewer = CommandLine.arguments.dropFirst(4).first == "viewer"
        if viewer { try previewSamples(project) }
        let timing = CommandLine.arguments.dropFirst(4).first == "performance"
        if timing {
            for count in [10_000,50_000] {
                let dir = root.appendingPathComponent("list-\(count)")
                try FileManager.default.createDirectory(at:dir,withIntermediateDirectories:false)
                for index in 0..<count {
                    try Data().write(to:dir.appendingPathComponent("item-\(index).txt"))
                }
            }
        }
        guard let host = Host(isolatedHome:root.path) else { throw Failure.failed("isolated host") }
        var stopped = false
        let w = Workspace(host:host) { stopped = true }
        defer { if !stopped { host.shutdown(); try? wait("shutdown") { stopped } } }
        let receive = host.receive
        host.receive = { [weak w] screen in
            receive?(screen)
            w?.owner(of:screen.frame.view)?.terminal.didPresent(screen)
        }
        var settings:Payload?
        host.send(["op":"settings"]) { settings = $0.data }
        try wait("settings and file host") { settings != nil && w.files != nil }
        guard let files = w.files, var options = settings else { throw Failure.failed("inspector") }
        try checkFileRevisions()
        try checkFileBlocks()
        var copied = ""
        files.isolatedCopy = { copied = $0 }
        options["theme"] = "light"
        options["font"] = 25
        w.applySettings(options)
        w.startWindow(directories:[project.path])
        try wait("initial terminal") { w.current?.stage == "ready" && w.pane.terminal.shown != nil }
        func outputText(_ pane:PaneView,_ text:String) throws {
            let cat = try catCommand("\u{1b}[2J\u{1b}[H" + text, in: root)
            pane.terminal.sendText?("cd '\(project.path)' && exec " + cat,false)
            pane.terminal.sendKey?(36,13,0)
            try wait("terminal example") {
                guard let f = pane.terminal.shown?.frame, let raw = f.text else { return false }
                let source = String(decoding:UnsafeBufferPointer(start:raw,count:f.bytes),as:UTF8.self)
                return source.contains("Atlas") && !source.contains("/bin/cat") && source.contains("❯")
            }
        }
        let prompt = "\u{1b}[1;34mAtlas\u{1b}[0m \u{1b}[32m❯\u{1b}[0m "
        try outputText(w.pane,prompt+"git status --short\n \u{1b}[31mM\u{1b}[0m README.md\n \u{1b}[31mM\u{1b}[0m Sources/Layout.swift\n\u{1b}[31m??\u{1b}[0m notes.txt\n\n"+prompt+"ls Docs\nGettingStarted.md    StyleGuide.md\n\n"+prompt)
        let win = w.window
        func frame(_ width:CGFloat,_ height:CGFloat = 646) {
            win.setFrame(NSRect(x:42,y:56,width:width,height:height),display:false)
            win.contentView?.superview?.layoutSubtreeIfNeeded()
            w.arrangeFiles()
            win.contentView?.superview?.layoutSubtreeIfNeeded()
        }
        func picture(_ name:String) throws {
            win.contentView?.superview?.layoutSubtreeIfNeeded()
            try wait("grid " + name) {
                w.panes.allSatisfy { p in
                    let size = p.terminal.grid.size(p.bounds,scale:win.backingScaleFactor)
                    guard let f = p.terminal.shown?.frame else { return false }
                    return size.cols == f.cols && size.rows == f.rows
                }
            }
            for row in w.rows {
                let folder = row.hostID == nil ? "~/Studio/Atlas" : "/srv/projects/preview/releases/atlas"
                row.state["detailAfter"] = ""
                row.state["detailBefore"] = ""
                row.state["directory"] = folder
                row.state["idle"] = folder
                row.state["message"] = folder
            }
            w.updateSidebar()
            files.body.layoutSubtreeIfNeeded()
            files.table.layoutSubtreeIfNeeded()
            print(name,"inspector",files.body.frame, "terminal",w.content.view.frame,"rows",files.table.numberOfRows)
            try capture(w,output.appendingPathComponent(name+".png"))
        }
        func shortcut(_ code: UInt16,_ text:String,_ flags:NSEvent.ModifierFlags) throws -> Bool {
            guard let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:flags,
                timestamp:0,windowNumber:win.windowNumber,context:nil,characters:text,charactersIgnoringModifiers:text,
                isARepeat:false,keyCode:code) else { throw Failure.failed("key") }
            return w.filesShortcut(event)
        }
        frame(1350)
        w.pane.focusTerminal()
        try require(!files.shown && !shortcut(15,"r",.command),"closed panel does not intercept refresh")
        if viewer {
            weak var former: NSView?
            try autoreleasepool {
                let showing = DispatchTime.now().uptimeNanoseconds
                w.toggleFiles()
                try wait("empty viewer") { files.preview.trusted?.loaded == true }
                print("empty viewer ready",Double(DispatchTime.now().uptimeNanoseconds-showing)/1e6,"ms")
                former = files.preview.trusted?.web
                try wait("initial preview list") { files.list.complete && files.list.indices[FileKey("README.md")] != nil }
                try checkViewer(w,files,options:options,picture:picture)
            }
            try wait("release viewer") { former == nil }
            print("Preview checks passed")
            return
        }
        w.toggleFiles()
        try require(win.firstResponder === w.pane.terminal,"mouse toggle keeps terminal focus")
        try wait("directory from terminal") { files.list.location?.path?.display.hasSuffix("/Atlas") == true && files.list.rows.count == 15 }
        try wait("file attributes") { files.list.rows.last?.size.isEmpty == false }
        try require(!files.overlaid && abs(files.body.bounds.width-340)<2,"default width")
        try require(files.list.rows.contains { $0.link && $0.folder },"directory link")
        try require(try !shortcut(97,"",.function) && win.firstResponder === w.pane.terminal,"plain F6 stays in the terminal")
        try require(try shortcut(97,"",.control) && files.focused,"Control-F6 reaches list")
        try require(try shortcut(97,"",.control) && !files.focused,"leave list for sidebar")
        try require(try shortcut(97,"",[]) && win.firstResponder === w.pane.terminal,"F6 reaches terminal")
        try require(try !shortcut(3,"f",.command),"terminal retains find")
        guard let readme = files.list.indices[FileKey("README.md")] else { throw Failure.failed("file key") }
        files.table.selectRowIndexes([readme+files.list.offset],byExtendingSelection:false)
        if timing {
            try measureFiles(files)
            return
        }
        try picture("01-local")
        files.focus()
        try require(try shortcut(8,"c",[.command,.option]),"copy path")
        try wait("literal path from host") { copied.hasSuffix("/Atlas/README.md") }
        w.pane.focusTerminal()
        try require(try shortcut(14,"E",[.command,.shift]) && !files.shown,"close from terminal")
        try require(try shortcut(14,"E",[.command,.shift]) && files.focused,"shortcut opens in list")
        try require(try shortcut(14,"E",[.command,.shift]) && !files.focused && files.shown,"shortcut returns to terminal")
        files.focus()
        try require(try !shortcut(0,"q",.command) && !shortcut(3,"u",.command),"commands follow the character, not the key position")
        try require(try shortcut(16,"f",.command),"list filter")
        func checkComposition(_ field:NSTextField) throws {
            guard let editor = field.currentEditor() as? NSTextView else { throw Failure.failed("active editor") }
            editor.setMarkedText("wen",selectedRange:NSRange(location:3,length:0),
                                 replacementRange:NSRange(location:NSNotFound,length:0))
            try require(try editor.hasMarkedText() && !shortcut(53,"\u{1b}",[]) && !field.isHidden,"composition receives Escape")
            editor.unmarkText()
        }
        try checkComposition(files.filter)
        files.filter.stringValue = ".png"
        files.controlTextDidChange(Notification(name:NSControl.textDidChangeNotification,object:files.filter))
        try wait("filtered") { files.list.rows.count == 2 && files.list.rows.allSatisfy(\.image) }
        try picture("05-filter")
        files.toggleFilter()
        try wait("clear filter") { files.list.rows.count == 15 }
        try require(try shortcut(5,"G",[.command,.shift]) && !files.path.isHidden,"path shortcut")
        try checkComposition(files.path)
        files.path.stringValue = "~/Studio/Archive"
        files.submitPath()
        // A previous refresh can finish between submission and acceptance.
        let before = files.list
        files.receive(files.current!, .listing("location",before))
        files.receive(files.current!, .listing("end",before))
        try require(!files.path.isHidden,"a late end does not accept new input")
        try wait("navigation failure") { files.info.stringValue == sharedText("files.pathNotFound") }
        try require(!files.path.isHidden && files.path.stringValue == "~/Studio/Archive" &&
                    files.info.stringValue == sharedText("files.pathNotFound"),"retain path and explain missing input")
        try picture("06-path")
        files.endPath()
        files.send("navigate",["path":"~/Studio/Archive"])
        try wait("explain failed visit") { files.info.stringValue == sharedText("files.folderMissing") }
        files.receive(files.current!, .listing("end",before))
        try require(!files.info.isHidden && files.retry.isHidden,"the old directory keeps the failure without a parent action")
        files.editPath()
        files.path.stringValue = "~/Studio/Atlas"
        files.submitPath()
        w.pane.focusTerminal()
        try wait("same directory read") { files.path.isHidden && files.info.isHidden }
        try require(win.firstResponder === w.pane.terminal,"a late listing cannot take back the keyboard")

        files.setShown(false)
        frame(ceil(w.pane.preferredWidth + 288))
        w.split.splitView.setPosition(340,ofDividerAt:0)
        win.contentView?.superview?.layoutSubtreeIfNeeded()
        w.updateSidebar()
        try require(!w.side.isCollapsed && w.sidebar.view.bounds.width > 330,"session events preserve a manually widened sidebar")
        w.split.splitView.setPosition(248,ofDividerAt:0)
        frame(1350)
        files.setShown(true)
        try wait("reopen file list") { files.list.rows.count == 15 }
        frame(1020)
        try require(w.side.isCollapsed && !files.overlaid,"sidebar yields first")
        frame(800)
        w.toggleSidebar()
        win.contentView?.superview?.layoutSubtreeIfNeeded()
        try require(!w.side.isCollapsed && files.overlaid && w.content.view.bounds.width >= w.pane.terminal.grid.width * 40,
                    "showing the sidebar accounts for its width")
        w.toggleSidebar()
        frame(1350)
        win.setFrame(NSRect(x:42,y:56,width:604,height:572),display:false)
        win.contentView?.superview?.layoutSubtreeIfNeeded()
        try require(files.overlaid && files.body.bounds.width == 340,"overlay width after a single window change: \(files.overlaid) \(files.body.bounds.width) \(files.width)")
        try picture("03-narrow")
        frame(1350)
        try require(!files.overlaid && !w.side.isCollapsed,"restore columns")
        let divider = w.split.splitView
        divider.setPosition(divider.bounds.width-448-divider.dividerThickness,ofDividerAt:1)
        divider.layoutSubtreeIfNeeded()
        try wait("drag inspector divider") { abs(files.width-448)<2 }
        w.arrangeFiles()
        let snapshot = w.sidebarSettings()
        try require(snapshot["filesOpen"] as? Bool == true && snapshot.number("filesWidth") == 448,"saved inspector geometry")
        win.contentView?.superview?.layoutSubtreeIfNeeded()
        try require(files.table.column(withIdentifier:.init("name")) == 0 && files.wide,"date column")
        w.placement.flush()
        var saved: Payload?
        host.send(["op":"settings"]) { saved = $0.data }
        try wait("inspector settings written") { saved != nil }
        try require(saved?["filesOpen"] as? Bool == true && saved?.number("filesWidth") == 448,"inspector settings read back")
        try require(FileKey("é") != FileKey("e\u{301}") && FileKey(raw:[UInt8(255)]) != FileKey("�"),"lossless keys")
        files.focus()
        try require(try shortcut(0,"a",.command) && files.table.selectedRowIndexes.count == 15 &&
            !files.table.selectedRowIndexes.contains(0),"select all excludes parent")
        files.table.deselectAll(nil)
        let partial = files.list
        try require(try shortcut(15,"r",.command),"list refresh")
        try wait("manual refresh") { files.list.revision > partial.revision }
        files.configureView(hidden:true)
        try wait("hidden items") { files.list.rows.contains(where:\.hidden) }
        files.configureView(hidden:false)
        try wait("hide hidden items") { files.list.rows.count == 15 }
        files.configureView(sort:"size")
        try wait("sort by size") { files.list.location?.sort == "size" }
        files.configureView(sort:"name")
        try wait("sort by name") { files.list.location?.sort == "name" }
        if let docs = files.list.indices[FileKey("Docs")] {
            files.table.selectRowIndexes([docs+files.list.offset],byExtendingSelection:false)
            try require(try shortcut(125,"",.command),"enter key")
            try wait("empty child") { files.list.location?.path?.display.hasSuffix("/Docs") == true && files.list.status?.text == sharedText("files.empty") }
            try require(try shortcut(126,"",.command),"parent key")
            try wait("parent directory") { files.list.rows.count == 15 && files.list.location?.following == false }
            files.send("follow")
            try wait("follow terminal") { files.list.location?.following == true && files.list.rows.count == 15 }
        } else { throw Failure.failed("folder") }
        if CommandLine.arguments.dropFirst(4).first == "actions" {
            try checkActions(w,files,root:root,project:project,picture:picture)
            print("File action checks passed")
            return
        }
        if Workspace.splits {
            w.pane.focusTerminal()
            try require(try shortcutForSplit(w),"split command")
            try wait("two panes") { w.panes.count == 2 && w.panes.allSatisfy { $0.session?.stage == "ready" && $0.terminal.shown != nil } }
            try outputText(w.pane,prompt+"git branch --show-current\nmain\n\n"+prompt)
            try wait("selected split") { files.current == w.current?.id && files.list.location != nil }
            files.send("navigate",["path":"~/Studio/Atlas"])
            try wait("file list of the selected pane") { files.list.location?.path?.display.hasSuffix("/Atlas") == true && files.list.rows.count == 15 }
            try wait("terminal directory button") { files.list.location?.atTerminal == true && files.follow.isHidden }
            frame(1490)
            try picture("04-split")
            files.setShown(false)
            for width in [1233, 604, 440] {
                frame(CGFloat(width))
                let visible = win.toolbar?.visibleItems?.map { $0.itemIdentifier.rawValue } ?? []
                try require(visible.contains("current") && visible.contains("files"), "pane titles beside file button")
            }
        } else {
            try exampleStates(w,files,options,picture)
        }
        print("File inspector checks passed")
    }

    private static func shortcutForSplit(_ w:Workspace) throws -> Bool {
        guard let key = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:.command,
            timestamp:0,windowNumber:w.window.windowNumber,context:nil,characters:"d",charactersIgnoringModifiers:"d",isARepeat:false,keyCode:2)
        else { throw Failure.failed("split shortcut") }
        return w.paneShortcut(key)
    }
}

extension Check {
    private static func milliseconds(_ duration:Duration)->Double {
        let pair = duration.components
        return Double(pair.seconds)*1000 + Double(pair.attoseconds)/1e15
    }
    static func measureFiles(_ files:FileInspector) throws {
        for count in [10_000,50_000] {
            var batches = [Double]()
            var first:Double?
            var done = false
            let start = ContinuousClock.now
            files.applied = { [weak files] kind,elapsed in
                guard let files,files.list.location?.path?.display.hasSuffix("list-\(count)") == true else { return }
                if kind == "rows" {
                    let layout = ContinuousClock.now
                    files.table.layoutSubtreeIfNeeded()
                    if first == nil && files.list.rows.first?.name.hasPrefix("item-") == true &&
                        files.table.view(atColumn:0,row:files.list.offset,makeIfNecessary:true) != nil {
                        first = milliseconds(ContinuousClock.now-start)
                    }
                    batches.append(milliseconds(elapsed + (ContinuousClock.now-layout)))
                }
                if kind == "end" { done = true }
            }
            files.send("navigate",["path":"~/list-\(count)"])
            try wait("full directory") { done }
            files.applied = nil
            try require(files.list.rows.count == count && first != nil,"visible rows")
            let finished = milliseconds(ContinuousClock.now-start)
            let table = files.table
            var times = [Double]()
            let viewport = files.scroll.contentView
            guard let bitmap = viewport.bitmapImageRepForCachingDisplay(in:viewport.bounds) else { throw Failure.failed("scroll surface") }
            for step in 0..<180 {
                let target = 1 + (count - 1)*step/179
                let start = ContinuousClock.now
                table.scrollRowToVisible(target)
                table.layoutSubtreeIfNeeded()
                _ = table.view(atColumn:0,row:target,makeIfNecessary:true)
                viewport.cacheDisplay(in:viewport.bounds,to:bitmap)
                times.append(milliseconds(ContinuousClock.now-start))
            }
            var cells = 0
            table.enumerateAvailableRowViews { _,_ in cells += 1 }
            let worst = batches.max() ?? 0
            print("FILES \(count) first \(first ?? 0) ms end \(finished) ms blocks \(batches.count) max \(worst) ms p95 \(batches.sorted()[Int(Double(batches.count)*0.95)]) ms scroll p95 \(times.sorted()[171]) ms max \(times.max() ?? 0) ms instantiated \(cells) rows")
            try require(cells < 200 && table.rows(in:table.visibleRect).location > count - 100, "virtualized scrolling")
            var copied = 0
            files.isolatedCopy = { copied = $0.utf8.reduce(1) { $1 == 10 ? $0 + 1 : $0 } }
            let all = ContinuousClock.now
            table.selectRowIndexes(IndexSet(integersIn:files.list.offset..<table.numberOfRows),byExtendingSelection:false)
            let elapsed = milliseconds(ContinuousClock.now-all)
            files.send("copySelection",["count":count])
            try wait("all visible paths") { copied == count }
            let one = ContinuousClock.now
            table.selectRowIndexes([8],byExtendingSelection:false)
            let deselect = milliseconds(ContinuousClock.now-one)
            try wait("single selection") { files.pendingSelection == nil && files.list.selectedRows == [8] }
            print("Selection",count,"all",elapsed,"ms single",deselect,"ms copied",copied)
        }
    }
}

extension Check {
    /// Only demonstration names go into the pictures. No server or
    /// external program is needed to inspect the remote controls.
    private static func exampleStates(_ w:Workspace,_ files:FileInspector,_ options:Payload,
                                      _ picture:(String)throws->Void) throws {
        guard let row = w.current else { throw Failure.failed("file view") }
        let original = files.list
        files.setShown(false)
        w.host.fileEvent = nil
        files.demonstration = true
        files.setShown(true)
        files.width = 448
        w.arrangeFiles()
        var example = original
        let server = "Atlas"
        let segments = [("/","/"),("srv","/srv"),("projects","/srv/projects"),("preview","/srv/projects/preview"),
                        ("releases","/srv/projects/preview/releases"),("atlas","/srv/projects/preview/releases/atlas")]
        let location:Payload = ["source":"remote","host":server,"home":"/home/demo","location":["path":"/srv/projects/preview/releases/atlas"],
                                "segments":segments.map { ["title":$0.0,"path":$0.1] },"parent":true,"showFollow":true,
                                "insertable":true,"following":false,"sort":"name","writable":true]
        example.location = FileLocation(location)
        example.status = nil
        example.error = nil
        example.selected = [FileKey("README.md")]
        example.indexSelection()
        row.resolve(["id":"demo","name":server,"tmux":false])
        row.title = "Atlas"
        w.sections = []
        func list(_ snapshot:FileListing) {
            files.receive(row.id,.listing("reset",FileListing()))
            files.receive(row.id,.listing("location",snapshot))
            files.receive(row.id,.listing("rows",snapshot))
            files.receive(row.id,.listing("end",snapshot))
            files.table.reloadData()
            files.table.selectRowIndexes([snapshot.indices[FileKey("README.md"),default:0]+snapshot.offset],byExtendingSelection:false)
        }
        list(example)
        try picture("02-remote")
        let menu = files.rowMenu()
        try require(menu.items.contains { $0.title == fileLabel("download") && $0.isEnabled } &&
                    menu.items.contains { $0.title == fileLabel("copy") && $0.isEnabled },"file commands")
        let overlay = menuExample(menu,in:files)
        try picture("07-menu")
        overlay.removeFromSuperview()
        for code in ["loading","empty","localDenied","remoteDenied","locationTimeout","telnet","disconnected"] {
            var status = FileListing()
            status.location = example.location
            var reason:Payload = ["code":"files."+code,"text":sharedText("files."+code) ?? ""]
            if code == "disconnected" { reason["button"] = ["label":label("reconnect"),"action":"reconnect"] }
            status.status = FileStatus(reason)
            files.receive(row.id,.listing("reset",status))
            files.receive(row.id,.listing("location",status))
            files.receive(row.id,.listing("status",status))
            files.body.layoutSubtreeIfNeeded()
            try require(!files.info.isHidden && !files.info.stringValue.isEmpty,"file status \(code)")
        }
        try require(files.list.offset == 0 && files.table.numberOfRows == 0 &&
                    !files.search.isEnabled && !files.reload.isEnabled && !files.follow.isEnabled,"disconnected controls")
        row.stage = "disconnected"
        row.phase = "ended"
        try picture("08-disconnected")
        row.stage = "ready"
        row.phase = "ready"
        list(example)
        var theme = options
        theme["theme"] = "dark"
        w.applySettings(theme)
        try wait("dark terminal") { (w.pane.terminal.shown?.frame.background ?? 255) & 255 < 128 }
        try picture("09-dark")
        let contrast = DisplayOptions.increasedContrast
        defer { DisplayOptions.increasedContrast = contrast }
        DisplayOptions.increasedContrast = { true }
        theme["theme"] = "light"
        w.applySettings(theme)
        try wait("light terminal") { (w.pane.terminal.shown?.frame.background ?? 0) & 255 > 128 }
        w.window.appearance = NSAppearance(named:.accessibilityHighContrastAqua)
        files.table.reloadData()
        try picture("10-contrast")
    }

    // A window that isn't ordered has no menu tracking window. Lay out
    // the menu titles and shortcuts as they will appear with all actions available.
    private static func menuExample(_ menu:NSMenu,in files:FileInspector)->NSView {
        let height = menu.items.reduce(CGFloat(12)) { $0 + ($1.isSeparatorItem ? 9 : 25) }
        let box = NSVisualEffectView(frame:NSRect(x:102,y:files.body.bounds.height-height-30,width:226,height:height))
        box.material = .menu
        box.blendingMode = .withinWindow
        box.state = .active
        box.wantsLayer = true
        box.layer?.cornerRadius = 11
        box.layer?.borderWidth = 0.5
        box.layer?.borderColor = NSColor.separatorColor.cgColor
        box.shadow = NSShadow()
        box.shadow?.shadowBlurRadius = 10
        box.shadow?.shadowOffset = NSSize(width:0,height:-2)
        box.shadow?.shadowColor = NSColor.black.withAlphaComponent(0.22)
        var y = height-6
        for item in menu.items {
            if item.isSeparatorItem {
                y -= 9
                let line = NSBox(frame:NSRect(x:12,y:y+3,width:202,height:1))
                line.boxType = .separator
                box.addSubview(line)
            } else {
                y -= 25
                let field = NSTextField(labelWithString:item.title)
                field.textColor = item.isEnabled ? .labelColor : .disabledControlTextColor
                field.frame = NSRect(x:22,y:y+3,width:180,height:18)
                box.addSubview(field)
                if !item.keyEquivalent.isEmpty {
                    let keys = NSTextField(labelWithString:"⌥⌘C")
                    keys.textColor = .secondaryLabelColor
                    keys.frame = NSRect(x:168,y:y+3,width:53,height:18)
                    box.addSubview(keys)
                }
            }
        }
        files.body.addSubview(box)
        return box
    }
}

extension Check {
    private static func checkFileBlocks() throws {
        let sample = filePresentation("fixture")
        guard let events = sample["events"] as? [Payload], let expected = sample["expected"] as? Payload,
              let keys = expected["keys"] as? [String], let selected = expected["selected"] as? [String],
              let anchor = expected["anchor"] as? Payload else { throw Failure.failed("listing fixture") }
        var result = FileListing()
        let feed = FileFeed { _,event in
            if case .listing(_,let value) = event { result = value }
        }
        for event in events {
            feed.submit(try JSONSerialization.data(withJSONObject:["view":9,"value":event] as Payload))
        }
        var done = false
        feed.afterPending { done = true }
        try wait("listing fixture delivered") { done }
        try require(result.revision == expected.number("revision") && result.rows.map(\.key) == keys.map(FileKey.init) &&
                    result.selected == Set(selected.map(FileKey.init)) && result.anchor?.0 == FileKey(anchor.string("key")) &&
                    result.anchor?.1 == Int(anchor.number("offset")),"directory blocks preserve order and identity")
        try require(result.rows.first(where: { $0.folder })?.key == FileKey(expected.string("folder")) &&
                    result.rows.first(where: { $0.key == FileKey(expected.string("sizeKey")) })?.size == expected.string("sizeLabel"),
                    "directory block metadata")
    }

    private static func checkFileRevisions() throws {
        var numbers = [UInt64]()
        let feed = FileFeed { view,update in
            if view == 7, case .listing(_,let snapshot) = update { numbers.append(snapshot.revision) }
        }
        func send(_ kind:String,_ revision:Int,_ extras:Payload = [:]) throws {
            let body = extras.merging(["kind":kind,"revision":revision]) { a,_ in a }
            feed.submit(try JSONSerialization.data(withJSONObject:["view":7,"value":body] as Payload))
        }
        try send("reset",1)
        try send("rows",1,["block":["insert":[[0,["key":"log","name":"log"] as Payload] as [Any]]]])
        try send("location",2)
        try send("end",2)
        try wait("staged refresh") { numbers.count == 4 }
        try require(numbers == [1,1,1,2],"a previous row never borrows a pending revision")
    }
}
#endif
