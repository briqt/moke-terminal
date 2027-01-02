// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit

extension Check {
    static func checkActions(_ w:Workspace,_ panel:FileInspector,root:URL,project:URL,
                             picture:(String)throws->Void) throws {
        guard let view = panel.current else { throw Failure.failed("pane") }
        func select(_ name:String) throws {
            do { try wait("listed " + name) {
                panel.list.complete && panel.list.location?.writable == true &&
                panel.list.indices[FileKey(name)] != nil && !panel.editor.active
            }
            } catch {
                print("Unable to select",name,"listing",panel.list.rows.map { $0.name },"complete",panel.list.complete,
                      "writable",panel.list.location?.writable as Any,"editing",panel.editor.active,
                      "reason",panel.info.stringValue,w.feedback.text)
                throw error
            }
            let index = panel.list.indices[FileKey(name)]! + panel.list.offset
            panel.focus()
            panel.table.selectRowIndexes([index],byExtendingSelection:false)
            panel.table.scrollRowToVisible(index)
        }
        func run(_ menu:NSMenu,_ label:String) throws {
            guard let index = menu.items.firstIndex(where:{ $0.title == fileLabel(label) }),
                  menu.items[index].isEnabled else { throw Failure.failed("menu " + label) }
            menu.performActionForItem(at:index)
        }
        func submit(_ name:String) {
            panel.editor.field.stringValue = name
            panel.editor.field.currentEditor()?.string = name
            panel.editor.submit()
        }
        var outcomes = [Payload]()
        var native = [String]()
        panel.inspected = { pane,value in
            if pane == view && value.string("kind") == "result" { outcomes.append(value) }
        }
        defer {
            panel.inspected = nil
            panel.native.isolated = nil
            panel.isolatedClose = nil
        }
        // An oversize command is refused as a command, not a transient
        // queue failure. It must complete with the original request ID.
        var rejection:Payload?
        let oversized = w.host.send(["op":"files","view":view,"action":"draft",
                                     "text":String(repeating:"x",count:1_100_000)]) { rejection = $0 }
        try wait("oversize command") { rejection != nil }
        try require(rejection?.number("id") == oversized && rejection?.string("code") == "commandTooLarge",
                    "host reports an oversize command")
        try select("README.md")
        try run(panel.moreMenu(),"newFolder")
        try wait("create field") { panel.editor.focused }
        submit("Docs")
        try wait("duplicate") { panel.editor.field.superview != nil &&
            panel.body.subviews.compactMap { $0 as? NSTextField }.contains { $0.stringValue == sharedText("files.exists") && !$0.isHidden } }
        try require(panel.editor.field.stringValue == "Docs","failed name is preserved")
        try picture("11-create")
        submit("Reports")
        try select("Reports")
        try run(panel.moreMenu(),"newFile")
        try wait("new file field") { panel.editor.focused }
        submit("记录.txt")
        try select("记录.txt")
        try run(panel.rowMenu(),"rename")
        try wait("rename field") { panel.editor.focused }
        try require(panel.editor.field.currentEditor()?.selectedRange == NSRange(location:0,length:2),"byte selection ends before suffix")
        try picture("12-rename")
        panel.editor.field.currentEditor()?.string = "preview.md"
        panel.focus()
        try select("preview.md")
        try run(panel.rowMenu(),"rename")
        try wait("second rename") { panel.editor.focused }
        panel.editor.cancel()
        try wait("cancel rename") { !panel.editor.active }
        let source = project.appendingPathComponent("preview.md")
        try require(FileManager.default.fileExists(atPath:source.path),"focus loss commits and Escape cancels")
        let sample = "# Atlas\n\n<source> 纯文本 · sample\n"
        try Data(sample.utf8).write(to:source)
        func refresh(_ name:String) throws {
            let old = panel.list.revision
            panel.send("refresh")
            try wait("changed directory") { panel.list.revision > old && panel.list.complete }
            try select(name)
        }
        try refresh("preview.md")
        try run(panel.rowMenu(),"preview")
        try wait("rendered sample") { panel.preview.sourceText == sample && panel.preview.viewer?.ready == true }
        guard let firstViewer = panel.preview.viewer else { throw Failure.failed("viewer") }
        firstViewer.webViewWebContentProcessDidTerminate(firstViewer.web)
        try wait("native fallback") { panel.preview.text?.string == sample }
        try require(panel.preview.text?.isEditable == false,"read only")
        try picture("13-text")
        try repeatKey(w,49," ")
        try fileBarrier(w,panel)
        try require(panel.preview.isOpen,"holding Space cannot close the preview")
        try Data((sample+"updated").utf8).write(to:source)
        panel.send("refresh")
        try wait("changed preview") { panel.preview.canReload }
        try require(panel.preview.text?.string == sample,"keep the old content until reload")
        panel.send("reload")
        try wait("preview reload") { panel.preview.sourceText == sample+"updated" && panel.preview.viewer?.ready == true }
        try require(panel.focused,"focus remains inside preview after reload")
        panel.preview.backToList()
        try wait("back") { !panel.preview.isOpen && panel.focused }
        try require(panel.selectedEntries.first?.key == FileKey("preview.md"),"keep selection behind preview")
        let compact = String(repeating:"x",count:4094) + "ab🙂cd" + String(repeating:"y",count:8000)
        try Data(compact.utf8).write(to:source)
        try refresh("preview.md")
        try run(panel.rowMenu(),"preview")
        try wait("long source") { panel.preview.viewer?.ready == true }
        guard let longViewer = panel.preview.viewer else { throw Failure.failed("long viewer") }
        longViewer.webViewWebContentProcessDidTerminate(longViewer.web)
        try wait("long paragraph") { panel.preview.text?.string.contains("\n") == true }
        guard let text = panel.preview.text else { throw Failure.failed("long text") }
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        text.selectAll(nil)
        try require(text.writeSelection(to:pasteboard,types:[.string]) && pasteboard.string(forType:.string) == compact,
                    "display separators stay out of copied text")
        text.setSelectedRange(NSRange(location:4094,length:7))
        pasteboard.clearContents()
        try require(text.writeSelection(to:pasteboard,types:[.string]) && pasteboard.string(forType:.string) == "ab🙂cd",
                    "copy part of a long paragraph")
        panel.preview.backToList()
        try wait("back after copy") { !panel.preview.isOpen && panel.focused }
        try Data((sample+"updated").utf8).write(to:source)
        try refresh("preview.md")
        var chosen: UInt64 = 0
        panel.native.isolated = { _,value in
            native.append(value.string("operation"))
            if value.string("operation") == "open" { chosen = value.number("handler") }
            return ["status":"ok"]
        }
        try run(panel.rowMenu(),"finder")
        guard let applications = panel.rowMenu().items.first(where:{ $0.title == fileLabel("external") })?.submenu,
              applications.items.last?.title == label("file.otherApplication") else { throw Failure.failed("applications menu") }
        if let preferred = NSWorkspace.shared.urlForApplication(toOpen:source) {
            let name = FileManager.default.displayName(atPath:preferred.path)
            try require(applications.items.first?.title == String(format:label("file.defaultApplication"),name),
                        "the default app is first and labeled")
        }
        try fileBarrier(w,panel)
        try require(!native.contains("open"), "building a submenu does not open a file")
        if let first = applications.items.first, first.image != nil {
            applications.performActionForItem(at:0)
        } else {
            panel.native.select(URL(fileURLWithPath:"/unavailable.app"),key:FileKey("preview.md"),
                                view:view,revision:panel.list.revision,in:panel)
        }
        try wait("reveal and open") { chosen != 0 && native.contains("reveal") }
        let png = project.appendingPathComponent("icon.png")
        guard let rep = NSBitmapImageRep(bitmapDataPlanes:nil,pixelsWide:96,pixelsHigh:56,
                                         bitsPerSample:8,samplesPerPixel:3,hasAlpha:false,isPlanar:false,
                                         colorSpaceName:.deviceRGB,bytesPerRow:0,bitsPerPixel:0) else { throw Failure.failed("image") }
        guard let pixels = rep.bitmapData else { throw Failure.failed("image pixels") }
        for x in 0..<96 { for y in 0..<56 {
            let i = rep.bytesPerRow*y + x*3
            pixels[i] = UInt8(x*2)
            pixels[i+1] = UInt8(y*4)
            pixels[i+2] = 178
        }}
        try rep.representation(using:.png,properties:[:])?.write(to:png)
        try refresh("icon.png")
        panel.openFolder(panel.table.selectedRow)
        try wait("image") { panel.preview.showingImage }
        try picture("14-image")
        panel.preview.backToList()
        try wait("image closed") { !panel.preview.isOpen }
        try select("project.json")
        try run(panel.rowMenu(),"preview")
        try wait("unsupported") { panel.preview.showingInfo }
        try picture("15-info")
        panel.preview.backToList()
        try wait("info closed") { !panel.preview.isOpen }

        // Only the isolated file can be moved, and only under the test home.
        let dropped = root.appendingPathComponent("drop.txt")
        try Data(sample.utf8).write(to:dropped)
        let target = project.appendingPathComponent("drop.txt")
        func drop() throws {
            let area = panel.scroll
            let point = area.convert(panel.table.rect(ofRow:0),from:panel.table)
            try require(area.update(NSPoint(x:point.midX,y:point.midY)) == .copy && area.accept([dropped]),"file drop")
        }
        panel.scroll.leave()
        try drop()
        try select("drop.txt")
        try require(try String(contentsOf:target,encoding:.utf8) == sample,"copied bytes")
        try drop()
        try wait("collision question") { panel.sheets.example != nil }
        try require(panel.sheets.example?.buttons.count == 4 && panel.sheets.example?.buttons.first?.keyEquivalent == "\r",
                    "cancel is first in the collision sheet")
        panel.sheets.choose(2)
        try wait("both copies") { panel.list.rows.filter { $0.name.hasPrefix("drop") }.count == 2 }
        try select("drop.txt")
        let before = outcomes.count
        panel.native.isolated = { _,_ in ["status":"moved"] }
        try repeatKey(w,51,"\u{7f}",.command)
        try repeatKey(w,49," ")
        try repeatKey(w,36,"\r")
        try fileBarrier(w,panel)
        try require(!panel.editor.active && !panel.preview.isOpen && outcomes.count == before,
                    "held file commands are not new gestures")
        try run(panel.rowMenu(),"delete")
        try wait("verification after a move report") { outcomes.count > before }
        try require(outcomes.last?.number("recycled") == 0 && FileManager.default.fileExists(atPath:target.path),
                    "a shell report cannot remove a row")
        try refresh("drop.txt")
        panel.native.isolated = { _,value in
            guard value.string("operation") == "trash", let url = FileKey(raw:value["path"])?.url,
                  url.resolvingSymlinksInPath() == target.resolvingSymlinksInPath(),
                  (try? FileManager.default.moveItem(at:target,to:root.appendingPathComponent("moved"))) != nil
            else { return ["status":"cancelled"] }
            return ["status":"moved"]
        }
        try run(panel.rowMenu(),"delete")
        try wait("verified move") { outcomes.last?.number("recycled") == 1 && panel.list.indices[FileKey("drop.txt")] == nil }
        try select("preview.md")
        panel.native.isolated = { _,_ in ["status":"unavailable"] }
        try run(panel.rowMenu(),"delete")
        try wait("permanent removal question") { panel.sheets.example != nil }
        try require(panel.sheets.example?.buttons.first?.keyEquivalent == "\r" &&
                    panel.sheets.example?.buttons.last?.keyEquivalent == "","return does not delete")
        panel.sheets.choose(0)
        try require(FileManager.default.fileExists(atPath:source.path),"cancel keeps file")
        try refresh("preview.md")
        try run(panel.rowMenu(),"delete")
        try wait("repeat removal question") { panel.sheets.example != nil }
        panel.sheets.choose(1)
        try wait("confirmed isolated deletion") { panel.list.indices[FileKey("preview.md")] == nil }
        try require(!FileManager.default.fileExists(atPath:source.path),"only confirmed item removed")
        try select("Reports")
        try checkFilePickers()
        try checkTransferDisplay(w,panel,view:view,picture:picture)
        try checkFileFocusAndClosing(w,panel)
    }

    private static func repeatKey(_ w:Workspace,_ code:UInt16,_ text:String,_ flags:NSEvent.ModifierFlags = []) throws {
        guard let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:flags,timestamp:0,
                    windowNumber:w.window.windowNumber,context:nil,characters:text,charactersIgnoringModifiers:text,
                    isARepeat:true,keyCode:code) else { throw Failure.failed("repeated key") }
        try require(w.filesShortcut(event),"consume repeated file key")
    }

    private static func fileBarrier(_ w:Workspace,_ panel:FileInspector) throws {
        var processed = false
        guard let view = panel.current else { throw Failure.failed("missing pane") }
        w.host.send(["op":"files","view":view,"action":"select","keys":[],"selected":false,
                     "revision":panel.list.revision]) { reply in
            if reply.ok { panel.feed.afterPending { processed = true } }
        }
        try wait("file commands delivered") { processed }
    }

    private static func checkFileFocusAndClosing(_ w:Workspace,_ panel:FileInspector) throws {
        guard let first = w.current else { throw Failure.failed("original tab") }
        w.newShell()
        try wait("other active tab") { w.current !== first && w.current?.stage == "ready" && w.canOperate }
        guard let other = w.current else { throw Failure.failed("second tab") }
        func go(_ row:SessionRow) throws {
            w.select(row)
            try wait("switched file pane") { panel.current == row.id && panel.list.complete && w.current === row }
        }
        try go(first)
        guard let name = panel.list.rows.first(where:{ $0.name.hasPrefix("drop") })?.key else {
            throw Failure.failed("retained text file")
        }
        for (action,body) in [("rename",["key":name.value]),("create",["folder":true]),
                              ("preview",["key":name.value])] as [(String,Payload)] {
            // The user goes back to the terminal before the requested
            // field or preview arrives, then leaves the tab and returns.
            panel.send(action,body)
            try require(panel.focused,"a new file command enters the panel")
            w.pane.focusTerminal()
            for replay in [false,true] {
                if replay { try go(other); try go(first) }
                try wait("file response") { action == "preview" ? panel.preview.viewer?.ready == true : panel.editor.active }
                try require(w.window.firstResponder === w.pane.terminal,"file responses preserve terminal focus")
            }
            if panel.editor.active { panel.editor.cancel() }
            else { panel.preview.backToList() }
            try wait("leave file interaction") { !panel.editor.active && !panel.preview.isOpen }
        }
        for refuse in [true,false] {
            panel.isolatedClose = { _,answer in
                if refuse { answer(["status":"error","code":"unsupported"]) }
            }
            w.closeSession(other)
            try wait("ordinary close when files are unavailable") { w.awaitingConfirmation || !w.rows.contains(other) }
            if w.awaitingConfirmation { w.respond(true) }
            try wait("background tab closed") { !w.rows.contains(other) }
            try require(w.current === first && !w.closing,"only the requested tab closed")
            if refuse {
                w.closed.button.invoke()
                try wait("undo before the timeout case") { w.rows.contains(other) && w.canOperate }
                try go(first)
            }
        }
        panel.isolatedClose = nil
    }

    private static func checkFilePickers() throws {
        for operation in ["chooseSources", "chooseFolders", "chooseDirectory"] {
            guard let dialog = FileNative.dialog(for:operation,name:"") as? NSOpenPanel else {
                throw Failure.failed("file picker")
            }
            try require(dialog.canChooseDirectories == (operation != "chooseSources") &&
                        dialog.canChooseFiles == (operation == "chooseSources") &&
                        dialog.allowsMultipleSelection == (operation != "chooseDirectory") &&
                        !dialog.resolvesAliases, operation)
        }
        let save = FileNative.dialog(for:"saveAs",name:"notes.txt")
        try require(!(save is NSOpenPanel) && save.nameFieldStringValue == "notes.txt", "save one file")
    }

    private static func checkTransferDisplay(_ w:Workspace,_ panel:FileInspector,view:UInt64,
                                             picture:(String)throws->Void) throws {
        func send(_ value:Payload) { panel.changed(value,view:0) }
        func summary(_ count:Int) {
            send(["kind":"transfers","active":1,"count":count,"showSidebar":true,"foldable":count == 5,"summary":"Transfers · \(count)","sidebar":"Transferring 1 file"])
            panel.body.layoutSubtreeIfNeeded()
        }
        let stopAction:Payload = ["action":"cancel","title":fileLabel("stop"),"enabled":true]
        send(["kind":"resetTransfers"])
        for n in 1...5 {
            send(["kind":"transfer","task":String(n),"state":n == 1 ? "running" : "queued",
                  "name":"atlas-\(n).txt","buttons":[stopAction],
                  "detail":(n == 1 ? "" : fileLabel("queued")+" · ")+"~/Studio/Atlas · 42.0 MB / 96.4 MB"])
            if n == 2 {
                summary(2)
                try picture("16-transfers")
                guard let stop = find(HostButton.self,in:panel.body,{ $0.toolTip == fileLabel("stop") }) else {
                    throw Failure.failed("visible stop button")
                }
                try require(w.window.makeFirstResponder(stop),"keyboard on stop")
                send(["kind":"transfer","task":"1","name":"atlas-1.txt","buttons":[stopAction],"detail":"51 MB"])
                summary(2)
                try require(stop.window === w.window && w.window.firstResponder === stop,
                            "a progress update keeps the focused button")
                panel.focus()
            }
        }
        let actions = ["issues", "resume", "remove"].map { ["action":$0, "title":fileLabel($0), "enabled":true] as Payload }
        send(["kind":"transfer","task":"1","name":"Atlas","buttons":actions,"detail":"1 failed"])
        summary(2)
        guard let issues = find(HostButton.self,in:panel.body,{ $0.identifier?.rawValue == "issues" }),
              let cell = issues.superview else { throw Failure.failed("folder actions") }
        let buttons = cell.subviews.compactMap { $0 as? HostButton }.filter { !$0.isHidden }
        try require(buttons.count == 3 && buttons.allSatisfy { $0.isEnabled && $0.image != nil } &&
                    buttons[0].frame.maxX <= buttons[1].frame.minX && buttons[1].frame.maxX <= buttons[2].frame.minX,
                    "three separate actions on a folder")
        func chunk(_ task:String,_ start:Int,_ text:String,_ end:Bool) {
            panel.changed(["kind":"transferIssues","task":task,"start":start,"end":end,
                           "title":"Details","text":text,"copy":"Copy","close":"Close"],view:view)
        }
        let original = panel.isolatedCopy
        var copied = ""
        panel.isolatedCopy = { copied = $0 }
        defer { panel.isolatedCopy = original }
        chunk("1",0,"目录/one\n",false)
        chunk("2",0,"other\n",false)
        chunk("2",2,"gap\n",true)
        try require(panel.transfers.details == nil, "missing chunk")
        chunk("1",1,"two\n",true)
        guard let alert = panel.transfers.details,
              let text = (alert.accessoryView as? NSScrollView)?.documentView as? NSTextView else {
            throw Failure.failed("transfer details sheet")
        }
        try require(!text.isEditable && text.isSelectable && text.string == "目录/one\ntwo\n", "ordered issues per task")
        w.window.endSheet(alert.window,returnCode:.alertSecondButtonReturn)
        try wait("copy all reported paths") { copied == text.string && panel.transfers.details == nil }
        summary(5)
        let folded = panel.transfers.height
        panel.transfers.expand()
        panel.body.layoutSubtreeIfNeeded()
        try require(folded < panel.transfers.height && panel.transfers.height <= panel.body.bounds.height*0.4,
                    "bounded transfer list")
        try picture("17-expanded")
        panel.setShown(false)
        send(["kind":"transfer","task":"1","state":"running","name":"atlas-1.txt","buttons":[stopAction]])
        summary(5)
        try require(panel.transfers.sidebarVisible,"transfer link while the inspector is closed")
        panel.setShown(true)
        try wait("return to the panel") { panel.list.complete && panel.visible && !panel.transfers.sidebarVisible }

        var commands = [String]()
        panel.isolatedClose = { command,answer in
            let action = command.string("action")
            commands.append(action)
            var data:Payload = [:]
            switch action {
            case "prepareClose": data = ["request":41,"count":1,"note":"Transferring 1 file"]
            case "confirmClose": data = ["waiting":true]
            case "closeState": data = ["unsaved":true,"note":sharedText("files.unsavedExit") ?? "","button":fileLabel("quitAnyway")]
            default: break
            }
            answer(["status":"ok","data":data])
        }
        w.requestClose(quitting:true)
        try wait("combined quit question") { w.awaitingConfirmation }
        try require(commands == ["prepareClose"],"no interrupt before confirmation")
        w.respond(true)
        try wait("unsaved progress") { commands.last == "closeState" }
        try require(!w.closing && w.awaitingConfirmation,"unsaved progress takes another decision")
        w.respond(false)
        try wait("cancel quit") { w.canOperate }
        panel.isolatedClose = nil
        try require(!w.closing,"cancelled quit keeps the session")
        // The isolated shell is still running cat. Only insert a path
        // after every picture, so its temporary directory stays private.
        try wait("current list after quit cancellation") {
            panel.list.indices[FileKey("Reports")] != nil && panel.list.complete
        }
        panel.focus()
        let index = panel.list.indices[FileKey("Reports")]! + panel.list.offset
        panel.table.selectRowIndexes([index],byExtendingSelection:false)
        let menu = panel.rowMenu()
        guard let insert = menu.items.firstIndex(where:{ $0.title == fileLabel("insert") }),
              menu.items[insert].isEnabled else { throw Failure.failed("insert is available") }
        var sent = ""
        panel.inspected = { _,body in
            if body.string("operation") == "insert" { sent = body.string("text") }
        }
        menu.performActionForItem(at:insert)
        try wait("terminal got the selected path") {
            guard w.window.firstResponder === w.pane.terminal, let frame = w.pane.terminal.shown?.frame,
                  let raw = frame.text else { return false }
            return String(decoding:UnsafeBufferPointer(start:raw,count:frame.bytes),as:UTF8.self).contains("Reports")
        }
        try require(sent.contains("Atlas/Reports") && !sent.contains("\n") && !sent.contains("\r"),"no return in inserted paths")
    }
}
#endif
