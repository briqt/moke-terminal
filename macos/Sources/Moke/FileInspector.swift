// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor final class FileBody: NSVisualEffectView {
    weak var panel: FileInspector?
    override var isFlipped: Bool { true }
    override func layout() {
        super.layout()
        panel?.layoutContent()
    }
    override func mouseDown(with event: NSEvent) {
        if convert(event.locationInWindow,from:nil).y < 42 { panel?.editPath() }
        else { super.mouseDown(with:event) }
    }
}

@MainActor final class FileInspector: NSViewController, NSTextFieldDelegate {
    weak var owner: Workspace?
    let body = FileBody()
    let scroll = FileDropArea()
    var closeDecision:FileCloseDecision?
    let editor = FileNameEditor()
    let sheets = FileSheets()
    let native = FileNative()
    let activity = FileActivity()
    let transfers = FileTransfers()
    let preview = FilePreview()
    var inputBinding: UInt64?
    var inputAttempt: UInt64?
    let table = FileTable()
    let path = NSTextField()
    let filter = NSSearchField()
    let follow = HostButton("")
    let search = HostButton("")
    let reload = HostButton("")
    let more = HostButton("")
    let info = NSTextField(wrappingLabelWithString:"")
    let retry = HostButton("")
    private let edge = NSBox()
    let crumbs = FileCrumbs()
    var list = FileListing()
    var applying = false
    var selection = IndexSet()
    var pendingSelection: UUID?
    var wide = false
    var shown = false
    var width: CGFloat = 340
    var overlaid = false
    var current: UInt64?
    var sent: UInt64?
    private var submission: UUID?
    private var acceptedPath = false
    private var destinationRevision: UInt64?
    var arranged = false
    var trackingMenu: (UInt64,UInt64)?
    private var announced = ""
    private var lastQuery = ""
    private var receivedPath: FileKey?
    private var arrangedWidth: CGFloat = 0
    private weak var inspector: NSSplitViewItem?
    private var pathError: FileStatus?
    private var failure: FileStatus?
    lazy var feed = FileFeed { [weak self] view, update in self?.receive(view,update) }
    #if DEBUG
    var applied: ((String,Duration)->Void)?
    var inspected: ((UInt64,Payload)->Void)?
    var isolatedCopy: ((String)->Void)?
    var isolatedClose: ((Payload,@escaping (Payload)->Void)->Void)?
    var demonstration = false
    #endif

    init(_ workspace: Workspace) {
        owner = workspace
        super.init(nibName:nil,bundle:nil)
        view = NSView()
        body.panel = self
        body.material = .sidebar
        body.blendingMode = .behindWindow
        body.state = .followsWindowActiveState
        body.autoresizingMask = [.width,.height]
        view.addSubview(body)
        let inspector = NSSplitViewItem(inspectorWithViewController:self)
        self.inspector = inspector
        inspector.isCollapsed = true
        inspector.maximumThickness = 560
        inspector.minimumThickness = 280
        inspector.allowsFullHeightLayout = false
        inspector.canCollapse = false
        inspector.collapseBehavior = .preferResizingSiblingsWithFixedSplitView
        inspector.holdingPriority = .init(251)
        workspace.split.addSplitViewItem(inspector)
        crumbs.panel = self
        let column = NSTableColumn(identifier:.init("name"))
        column.title = fileLabel("name")
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column)
        table.headerView = nil
        table.style = .plain
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.backgroundColor = .clear
        table.rowHeight = 32
        table.intercellSpacing = .zero
        table.usesAutomaticRowHeights = false
        table.allowsMultipleSelection = true
        table.allowsTypeSelect = true
        table.allowsColumnReordering = false
        table.panel = self
        table.dataSource = self
        table.delegate = self
        table.target = self
        table.doubleAction = #selector(activateFile)
        table.setAccessibilityLabel(fileLabel("title"))
        scroll.panel = self
        scroll.registerForDraggedTypes([.fileURL])
        scroll.drawsBackground = false
        scroll.autohidesScrollers = true
        scroll.hasVerticalScroller = true
        scroll.documentView = table
        scroll.automaticallyAdjustsContentInsets = false
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(self,selector:#selector(rememberPosition),
            name:NSView.boundsDidChangeNotification,object:scroll.contentView)
        NotificationCenter.default.addObserver(self,selector:#selector(dividerChanged),
            name:NSSplitView.didResizeSubviewsNotification,object:workspace.split.splitView)
        configure(follow,"follow","location") { [weak self] in self?.send("follow") }
        configure(search,"filter","line.3.horizontal.decrease") { [weak self] in self?.toggleFilter() }
        configure(reload,"refresh","arrow.clockwise") { [weak self] in self?.send("refresh") }
        configure(more,"more","ellipsis") { [weak self] in self?.openMore() }
        for field in [path,filter] {
            field.font = .systemFont(ofSize:13)
            field.isHidden = true
            field.delegate = self
            (field.cell as? NSTextFieldCell)?.sendsActionOnEndEditing = false
        }
        path.bezelStyle = .roundedBezel
        path.placeholderString = fileLabel("path")
        path.setAccessibilityLabel(fileLabel("location"))
        path.target = self
        path.action = #selector(submitPath)
        filter.placeholderString = fileLabel("filterHere")
        filter.setAccessibilityLabel(fileLabel("filter"))
        info.font = .systemFont(ofSize:13)
        info.textColor = .secondaryLabelColor
        info.alignment = .center
        info.maximumNumberOfLines = 3
        retry.invoke = { [weak self] in self?.recover() }
        for item in [scroll,crumbs,path,filter,follow,search,reload,more,info,retry] { body.addSubview(item) }
        edge.boxType = .separator
        edge.isHidden = true
        body.addSubview(edge)
        transfers.install(in:self)
        activity.install(in:self)
        NotificationCenter.default.addObserver(self,selector:#selector(sheetEnded),
            name:NSWindow.didEndSheetNotification,object:workspace.window)
        workspace.host.fileEvent = { [weak self] data in self?.feed.submit(data) }
        refreshStatus()
    }
    required init?(coder: NSCoder) { fatalError() }

    private func configure(_ button: HostButton,_ key:String,_ image:String,_ action:@escaping ()->Void) {
        let title = fileLabel(key)
        button.isBordered = false
        button.image = NSImage(systemSymbolName:image,accessibilityDescription:title)?
            .withSymbolConfiguration(.init(pointSize:13,weight:.regular))
        button.imagePosition = .imageOnly
        button.contentTintColor = .secondaryLabelColor
        button.toolTip = title
        button.setAccessibilityLabel(title)
        button.invoke = action
    }

    var visible: Bool { shown && owner?.hostsPage == nil && owner?.current != nil }
    var focused: Bool {
        guard let responder = owner?.window.firstResponder as? NSView else { return false }
        return responder.isDescendant(of:body) || responder === path.currentEditor() || responder === filter.currentEditor()
    }
    func toggle(keyboard: Bool) {
        guard let owner,owner.canOperate,owner.hostsPage == nil else { return }
        if keyboard && focused { owner.pane.focusTerminal(); return }
        setShown(!shown)
        if shown && keyboard { focus() }
    }
    func setShown(_ on: Bool) {
        guard let owner else { return }
        if !on && focused { owner.pane.focusTerminal() }
        shown = on
        owner.arrangeFiles()
        owner.placement.changed()
        sync()
    }
    func focus() { owner?.window.makeFirstResponder(preview.isOpen ? preview.focusTarget : table) }
    @objc private func sheetEnded() {
        DispatchQueue.main.async { [weak self] in self?.sheets.next() }
    }
    func retire() {
        closeDecision = nil
        leavePanel()
    }
    private func leavePanel() {
        scroll.leave()
        sheets.dismiss()
        native.leave()
        inputBinding = nil
        editor.reset()
        activity.leave()
        preview.leave()
    }

    func select(_ row: SessionRow?) {
        let id = row?.id
        if current != id {
            leavePanel()
            current = id
            if path.currentEditor() != nil || filter.currentEditor() != nil { focus() }
            path.isHidden = true
            filter.isHidden = true
            clearSubmission()
            receivedPath = nil
            lastQuery = ""
            pathError = nil
            failure = nil
            render("reset",FileListing())
            crumbs.update(nil, fallback: row?.hostID == nil ? fileLabel("local") : row?.group ?? "", remote:row?.hostID != nil)
            refreshStatus()
        }
        sync()
    }
    func sync() {
        guard let owner, !owner.closing else { return }
        transfers.syncSidebar()
        let wanted = visible && !owner.window.isMiniaturized ? current : nil
        guard wanted != sent, let id = wanted ?? sent else { return }
        let previous = sent
        if wanted == nil { leavePanel() }
        if previous == nil && wanted != nil && owner.hostsPage == nil {
            #if DEBUG
            if !demonstration && isolatedCopy == nil { crumbs.loadVolumes() }
            #else
            crumbs.loadVolumes()
            #endif
        }
        sent = wanted
        if wanted != nil { activity.resume() }
        let message:Payload = ["op":"files","action":"visible","view":id,"visible":wanted != nil]
        #if DEBUG
        if demonstration { return }
        #endif
        let result = owner.host.send(message) { [weak self, weak owner] reply in
            guard let self,let owner,!reply.ok,sent == wanted else { return }
            sent = nil
            if reply.string("code") != "files.stale" { owner.feedback.show(sharedText(reply.string("code")) ?? label("unavailable")) }
        }
        if result == nil {
            sent = previous
            DispatchQueue.main.asyncAfter(deadline:.now()+0.016) { [weak self] in self?.sync() }
        }
    }
    func send(_ action: String,_ extras: Payload = [:], pane: UInt64? = nil, revision: UInt64? = nil) {
        guard let id = pane ?? current, let owner,owner.canOperate else { return }
        // Move focus for the gesture, never for a later replay from the host.
        if ["preview","enter","rename","create"].contains(action), id == current, visible, !focused {
            focus()
        }
        if action == "insertPath" {
            guard id == current, canInsert else { return }
            inputBinding = owner.pane.binding
            inputAttempt = owner.pane.focus.attempt
        }
        let typed = action == "navigate" && extras["typed"] as? Bool == true
        if ["enter","navigate","parent","follow","home","refresh"].contains(action) {
            clearSubmission()
            if typed { submission = UUID() }
            failure = nil
            pathError = nil
            refreshStatus()
        }
        let ticket = typed ? submission : nil
        var message = extras
        message["op"] = "files"
        message["view"] = id
        message["action"] = action
        message["revision"] = revision ?? list.revision
        #if DEBUG
        if demonstration { return }
        #endif
        let selectionID = (action == "select" || action == "selectAll") ? UUID() : nil
        let accepted = owner.host.send(message) { [weak self, weak owner] reply in
            guard let self, let owner, current == id else { return }
            let code = reply.string("code")
            if let selectionID {
                feed.afterPending { [weak self] in
                    guard let self, pendingSelection == selectionID else { return }
                    pendingSelection = nil
                    applySelection(list.selectedRows)
                }
            }
            if let ticket {
                let ok = reply.ok
                feed.afterPending { [weak self] in
                    guard let self, submission == ticket else { return }
                    if ok { acceptedPath = true }
                    else {
                        clearSubmission()
                        pathError = FileStatus(["text":sharedText(code) ?? label("unavailable")])
                        refreshStatus()
                    }
                }
                return
            }
            guard !reply.ok else { return }
            if action == "drop" { scroll.endInteraction(view:id) }
            if action == "submit" || action == "cancelEdit" {
                editor.refused()
                if ["files.invalidName","files.exists"].contains(code) { return }
            }
            if code != "files.stale", code != "files.itemChanged", let text = sharedText(code) {
                owner.feedback.show(text)
            }
        }
        if let selectionID, accepted != nil { pendingSelection = selectionID }
        if accepted == nil {
            if ticket != nil { clearSubmission() }
            if action == "drop" { scroll.endInteraction(view:id) }
            if action == "submit" || action == "cancelEdit" { editor.refused() }
            let tooLarge = ((try? JSONSerialization.data(withJSONObject:message))?.count ?? 0) > 1_048_576
            owner.feedback.show(tooLarge ? fileLabel("tooMany") : hostError("busy"))
        }
    }
    func receive(_ view:UInt64,_ event: FileUpdate) {
        guard let owner, !owner.closing else { return }
        switch event {
        case .action(let message): changed(message.value,view:view)
        case .notice(let note):
            if view == 0 || view == current { showNotice(note) }
        case .copy(let request,let text):
            var ok = false
            if view == current && visible {
                #if DEBUG
                if let isolatedCopy { isolatedCopy(text); ok = true }
                else { ok = copy(text) }
                #else
                ok = copy(text)
                #endif
            }
            reply(["action":"nativeReply","request":request,"result":["status":ok ? "ok" : "cancelled"]],view:view)
        case .listing(let kind,let next):
            guard current == view, visible else { return }
            #if DEBUG
            let start = ContinuousClock.now
            defer { applied?(kind, ContinuousClock.now-start) }
            #endif
            render(kind,next)
            if kind == "location" || kind == "home" {
                if let location = next.location {
                    crumbs.update(location,fallback:fileLabel("local"))
                    if location.path != receivedPath {
                        receivedPath = location.path
                        failure = nil
                        if location.filter.isEmpty {
                            if filter.currentEditor() != nil { focus() }
                            filter.isHidden = true
                        }
                    }
                    if filter.currentEditor() == nil || filter.isHidden {
                        lastQuery = location.filter
                        filter.stringValue = lastQuery
                        if !lastQuery.isEmpty { filter.isHidden = false }
                    }
                }
            }
            if kind == "navigationError" {
                if acceptedPath {
                    clearSubmission()
                    pathError = next.error
                } else if submission == nil {
                    failure = next.error
                }
            }
            if acceptedPath {
                if kind == "location" { destinationRevision = next.location?.revision }
                if kind == "end" && destinationRevision == next.revision { endPath() }
            }
            if kind != "rows" { refreshStatus() }
        }
    }

    private func copy(_ text: String) -> Bool {
        let board = NSPasteboard.general
        board.clearContents()
        return board.setString(text,forType:.string)
    }
    func configureView(sort:String? = nil, hidden:Bool? = nil, query:String? = nil) {
        guard let location = list.location else { return }
        let order = sort ?? location.sort
        let reverse = sort == nil ? location.reverse : sort == location.sort && !location.reverse
        send("view",["sort":order,"reverse":reverse,"hidden":hidden ?? location.hidden,"filter":query ?? lastQuery])
    }
    func editPath() {
        guard let owner else { return }
        path.isHidden = false
        path.stringValue = list.location?.path?.display ?? "~"
        body.needsLayout = true
        body.layoutSubtreeIfNeeded()
        owner.window.makeFirstResponder(path)
        path.selectText(nil)
    }
    private func clearSubmission() {
        submission = nil
        acceptedPath = false
        destinationRevision = nil
    }
    @objc func submitPath() {
        send("navigate",["path":path.stringValue,"typed":true])
    }
    func endPath() {
        let held = path.currentEditor() != nil
        path.isHidden = true
        clearSubmission()
        pathError = nil
        list.error = nil
        refreshStatus()
        if held { focus() }
    }
    func toggleFilter() {
        if filter.isHidden {
            filter.isHidden = false
            body.needsLayout = true
            body.layoutSubtreeIfNeeded()
            owner?.window.makeFirstResponder(filter)
            filter.selectText(nil)
        } else {
            filter.stringValue = ""
            lastQuery = ""
            pathError = nil
            configureView(query:"")
            filter.isHidden = true
            body.needsLayout = true
            focus()
        }
    }
    func controlTextDidChange(_ notification: Notification) {
        if notification.object as? NSTextField === path {
            clearSubmission()
            pathError = nil
            refreshStatus()
        } else if notification.object as? NSSearchField === filter {
            lastQuery = filter.stringValue
            configureView(query:lastQuery)
        }
    }
    func control(_ control:NSControl, textView:NSTextView, doCommandBy selector:Selector)->Bool {
        guard !textView.hasMarkedText(), selector == #selector(NSResponder.cancelOperation(_:)) else { return false }
        if control === path { endPath() } else { toggleFilter() }
        return true
    }
    private var status:FileStatus? { (path.isHidden ? failure : pathError) ?? list.status }
    func refreshStatus() {
        let message = status?.text ?? ""
        info.stringValue = message
        info.isHidden = message.isEmpty
        // A failed visit leaves the original directory on screen. A
        // parent action for the failed destination would go up twice.
        retry.isHidden = status?.action.isEmpty != false || (path.isHidden ? failure : pathError) != nil
        retry.title = status?.button ?? ""
        if message != announced {
            announced = message
            if !message.isEmpty && owner?.window.isVisible == true {
                NSAccessibility.post(element:NSApp as Any,notification:.announcementRequested,
                     userInfo:[.announcement:message,.priority:NSAccessibilityPriorityLevel.medium.rawValue])
            }
        }
        body.needsLayout = true
    }
    private func recover() {
        switch status?.action {
        case "showHidden": configureView(hidden:true)
        case "clearFilter": if !filter.isHidden { toggleFilter() }
        case "reconnect": owner?.reconnect()
        case "retry","refresh": send("refresh")
        case "parent": send("parent")
        case "home": send("home")
        default: break
        }
    }

    func layoutContent() {
        let w = body.bounds.width, h = body.bounds.height
        guard w > 0 && h > 0 else { return }
        let isWide = w >= 420
        if isWide != wide {
            wide = isWide
            table.enumerateAvailableRowViews { row,_ in
                (row.view(atColumn:0) as? FileCell)?.expanded = isWide
            }
        }
        var right = w-8
        edge.isHidden = !overlaid
        edge.frame = NSRect(x:0,y:0,width:1,height:h)
        follow.isHidden = list.location?.following != false || list.location?.atTerminal == true || !path.isHidden
        for button in [follow,search,reload] {
            button.isEnabled = !list.disconnected
            button.contentTintColor = list.disconnected ? .disabledControlTextColor : .secondaryLabelColor
        }
        filter.isEnabled = !list.disconnected
        for button in [more,reload,search,follow] where !button.isHidden {
            right -= 28
            button.frame = NSRect(x:right,y:9,width:28,height:24)
        }
        crumbs.isHidden = !path.isHidden
        crumbs.frame = NSRect(x:10,y:5,width:max(1,right-16),height:32)
        path.frame = NSRect(x:10,y:9,width:max(1,right-13),height:24)
        var top:CGFloat = 33
        if !filter.isHidden {
            filter.frame = NSRect(x:12,y:top+4,width:w-24,height:24)
            top = filter.frame.maxY
        }
        let empty = list.rows.isEmpty && pathError == nil
        let buttonWidth = retry.isHidden ? 0 : min(w-24,retry.fittingSize.width+12)
        if !info.isHidden {
            top += 5
            let textWidth = max(30,w-32-(empty ? 0 : buttonWidth))
            let height = min(56, max(18,info.cell?.cellSize(forBounds:NSRect(x:0,y:0,width:textWidth,height:80)).height ?? 18))
            info.alignment = empty ? .center : .left
            info.frame = NSRect(x:16,y:empty ? (h-height)/2-10 : top+3,width:textWidth,height:height)
            retry.frame = NSRect(x:empty ? (w-buttonWidth)/2 : w-buttonWidth-9,
                y:empty ? info.frame.maxY+8 : top,width:buttonWidth,height:24)
            if !empty { top += max(height+10,32) }
        }
        let bottom = h - transfers.layout(width:w,height:h) - activity.layout(width:w,height:h-transfers.height)
        editor.layout(top:top,bottom:bottom)
        top += editor.height
        scroll.frame = NSRect(x:10,y:top,width:w-20,height:max(0,bottom-top))
        preview.frame = NSRect(x:0,y:0,width:w,height:max(0,bottom))
    }

    func layoutPanel(overlay:Bool) {
        guard let owner, let inspector else { return }
        let wasFocused = focused
        defer {
            arrangedWidth = owner.split.splitView.bounds.width
            if wasFocused && visible && !focused { focus() }
        }
        overlaid = visible && overlay
        owner.window.titlebarSeparatorStyle = visible ? .none : .automatic
        let inline = visible && !overlay
        if inspector.isCollapsed == inline { inspector.isCollapsed = !inline }
        let container = overlaid ? owner.content.view : self.view
        if body.superview !== container {
            body.removeFromSuperview()
            container.addSubview(body)
        }
        if overlaid {
            owner.split.splitView.layoutSubtreeIfNeeded()
            var rect = container.bounds
            rect.size.width = min(width,rect.width-32)
            rect.origin.x = container.bounds.maxX - rect.width
            body.frame = rect
            body.autoresizingMask = [.minXMargin,.height]
            body.blendingMode = .withinWindow
        } else {
            body.autoresizingMask = [.width,.height]
            body.blendingMode = .behindWindow
            if inline {
                let split = owner.split.splitView
                split.layoutSubtreeIfNeeded()
                if abs(view.bounds.width-width) > 0.5 {
                    split.setPosition(split.bounds.width-width-split.dividerThickness,ofDividerAt:1)
                }
            }
            body.frame = view.bounds
        }
        body.isHidden = !visible
    }

    @objc private func dividerChanged() {
        // AppKit may resize the split view before windowDidResize. Do
        // not persist an intermediate width as a divider drag.
        guard visible, !overlaid, inspector?.isCollapsed == false,
              let owner, !owner.placingFiles, !owner.window.inLiveResize,
              owner.split.splitView.bounds.width == arrangedWidth, view.bounds.width >= 280 else { return }
        let next = min(560,view.bounds.width.rounded())
        guard next != width else { return }
        width = next
        owner.placement.changed()
        DispatchQueue.main.async { [weak owner] in owner?.arrangeFiles() }
    }
}
