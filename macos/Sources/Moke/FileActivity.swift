// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

/// A batch has its own stop number, independent of individual host jobs.
@MainActor final class FileActivity {
    private weak var panel: FileInspector?
    private let text = NSTextField(labelWithString:"")
    private let stop = StripButton(fileLabel("stop"))
    private var active: (view:UInt64,request:UInt64,text:String)?
    private var hint: String?
    private var backups = [Payload]()

    func install(in panel:FileInspector) {
        self.panel = panel
        text.lineBreakMode = .byTruncatingMiddle
        text.font = .systemFont(ofSize:12)
        text.isHidden = true
        stop.isHidden = true
        panel.body.addSubview(text)
        panel.body.addSubview(stop)
        stop.invoke = { [weak self] in
            guard let self, let active else { return }
            self.panel?.send("stop",["request":active.request],pane:active.view)
        }
    }

    func progress(_ value:Payload,in panel:FileInspector,view:UInt64) {
        let label = [value.string("name"),value.string("progress")].filter { !$0.isEmpty }.joined(separator:" · ")
        active = (view,value.number("request"),label)
        stop.isEnabled = value["stopping"] as? Bool != true
        panel.body.needsLayout = true
    }

    func drag(_ value:String?) {
        hint = value
        panel?.body.needsLayout = true
    }

    func finish(_ view:UInt64) {
        if active?.view == view { leave() }
    }
    func leave() {
        active = nil
        hint = nil
        panel?.body.needsLayout = true
    }

    func layout(width:CGFloat,height:CGFloat)->CGFloat {
        let label = hint ?? active?.text
        text.isHidden = label == nil
        stop.isHidden = active == nil || hint != nil
        guard let label else { return 0 }
        text.stringValue = label
        text.toolTip = label
        stop.frame.origin = NSPoint(x:width-12-stop.frame.width,y:height-26)
        text.frame = NSRect(x:12,y:height-25,width:max(0, width-24-(stop.isHidden ? 0 : stop.frame.width+8)),height:18)
        return 32
    }

    func retained(_ value:Payload,in panel:FileInspector) {
        if value["persistent"] as? Bool == true {
            backups.append(value)
            if backups.count == 1 { showBackup(value,persistent:true) }
        } else { showBackup(value,persistent:false) }
    }

    func resume() {
        if let first = backups.first { showBackup(first,persistent:true) }
    }
    private func showBackup(_ value:Payload,persistent:Bool) {
        guard let notice = panel?.owner?.feedback, let status = FileStatus(value),
              let url = FileKey(raw:value["path"])?.url else { return }
        let show = StripButton(status.button) { [weak self,weak notice] in
            Task { @MainActor in
                let missing = await Task.detached {
                    do {
                        _ = try FileManager.default.attributesOfItem(atPath:url.path)
                        return false
                    } catch { return (error as? CocoaError)?.code == .fileReadNoSuchFile }
                }.value
                guard let self, let notice, notice.text == status.text else { return }
                if missing {
                    if persistent { self.closeBackup() }
                    notice.show(value.string("gone"))
                } else {
                    #if DEBUG
                    if self.panel?.isolatedCopy != nil { return }
                    #endif
                    NSWorkspace.shared.activateFileViewerSelecting([url])
                }
            }
        }
        if persistent {
            let close = StripButton(label("close")) { [weak self] in self?.closeBackup() }
            notice.ended(status.text,actions:[show,close])
        } else { notice.show(status.text,action:show) }
    }

    private func closeBackup() {
        guard !backups.isEmpty else { return }
        backups.removeFirst()
        panel?.owner?.feedback.connection(nil)
        resume()
    }
}

private struct TransferLine {
    let task, name, target, state: String
    let status: FileStatus?
    let path: FileKey?
    let resume, current: Bool
    var draining: Bool
    var running: Bool { state == "running" || state == "queued" }
    init(_ value:Payload) {
        task = value.string("task")
        name = value.string("name")
        target = value.string("target")
        state = value.string("state")
        status = FileStatus(value["error"])
        path = FileKey(raw:value["path"])
        resume = value["resume"] as? Bool == true
        current = value["current"] as? Bool == true
        draining = value["draining"] as? Bool == true
    }
}

@MainActor private final class TransferCell: NSTableCellView {
    private let name = NSTextField(labelWithString:"")
    private let detail = NSTextField(labelWithString:"")
    private var first = HostButton("")
    private var second = HostButton("")
    private var task: String?
    private var running = false
    override init(frame:NSRect) {
        super.init(frame:frame)
        for item in [name,detail] {
            item.lineBreakMode = .byTruncatingMiddle
            addSubview(item)
        }
        name.font = .systemFont(ofSize:12,weight:.medium)
        detail.font = .systemFont(ofSize:11)
        detail.textColor = .secondaryLabelColor
        installButtons()
    }
    private func installButtons() {
        for button in [first,second] {
            button.isBordered = false
            button.imagePosition = .imageOnly
            addSubview(button)
        }
    }
    required init?(coder:NSCoder) { fatalError() }

    func show(_ row:TransferLine, in panel:FileInspector) {
        name.stringValue = row.name
        name.toolTip = row.name
        var status = row.status?.text
        if row.draining { status = sharedText("files.stopping") }
        else if row.state == "cancelled" { status = sharedText("files.cancelled") }
        else if row.state == "queued" { status = fileLabel("queued") }
        let description = [status,row.target].compactMap { $0 }.joined(separator:" · ")
        detail.stringValue = description
        detail.toolTip = description
        // A release over an old Stop must never turn into a Remove.
        if task != nil && (task != row.task || running != row.running) {
            for item in [first,second] {
                item.invoke = {}
                item.removeFromSuperview()
            }
            first = HostButton("")
            second = HostButton("")
            installButtons()
        }
        task = row.task
        running = row.running
        func button(_ item:HostButton,_ key:String,_ icon:String,_ operation:String,enabled:Bool = true) {
            let available = enabled && !row.draining
            if item.isEnabled != available { item.isEnabled = available }
            let identifier = NSUserInterfaceItemIdentifier(operation)
            guard item.identifier != identifier else { return }
            item.identifier = identifier
            let label = fileLabel(key)
            item.image = NSImage(systemSymbolName:icon,accessibilityDescription:label)
            item.toolTip = label
            item.setAccessibilityLabel(label)
            item.isHidden = false
            item.invoke = { [weak panel] in
                guard let panel else { return }
                if operation == "reveal" {
                    if let url = row.path?.url {
                        #if DEBUG
                        if panel.isolatedCopy != nil { return }
                        #endif
                        NSWorkspace.shared.activateFileViewerSelecting([url])
                    }
                } else {
                    panel.send("transfer",["operation":operation,"task":row.task])
                }
            }
        }
        let hideFirst = row.running || (row.state == "done" && row.path == nil)
        if first.isHidden != hideFirst { first.isHidden = hideFirst }
        if row.running {
            button(second,"stop","stop.circle","cancel")
        } else {
            if row.state == "done" {
                if row.path != nil { button(first,"finder","magnifyingglass","reveal") }
            } else {
                let key = row.resume ? "resume" : "retry"
                button(first,key,row.resume ? "play.circle" : "arrow.clockwise",key,enabled:row.current && !panel.list.disconnected)
            }
            button(second,"remove","xmark","remove")
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let right = bounds.width-28
        second.frame = NSRect(x:right,y:bounds.midY-13,width:26,height:26)
        first.frame = second.frame.offsetBy(dx:-28,dy:0)
        let width = max(0,right - (first.isHidden ? 10 : 38))
        name.frame = NSRect(x:4,y:bounds.midY+(isFlipped ? -17 : 0),width:width,height:17)
        detail.frame = NSRect(x:4,y:bounds.midY+(isFlipped ? 0 : -17),width:width,height:17)
    }
}

@MainActor final class FileTransfers: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    private weak var panel: FileInspector?
    private let scroll = NSScrollView()
    private let table = NSTableView()
    private let edge = NSBox()
    private let header = HostButton("")
    private let sidebar = HostButton("")
    private var order = [String]()
    private var displayed = [String]()
    private var rows = [String:TransferLine]()
    #if DEBUG
    var sidebarVisible: Bool { !sidebar.isHidden }
    func expand() { header.invoke() }
    #endif
    private var expanded = false
    private var count = 0
    private var active = 0
    var canRetry = false
    private(set) var height:CGFloat = 0

    func install(in panel:FileInspector) {
        self.panel = panel
        let column = NSTableColumn(identifier:.init("task"))
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column)
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.style = .plain
        table.headerView = nil
        table.rowHeight = 44
        table.intercellSpacing = .zero
        table.backgroundColor = .clear
        table.selectionHighlightStyle = .none
        table.dataSource = self
        table.delegate = self
        table.setAccessibilityLabel(fileLabel("transfers"))
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.documentView = table
        edge.boxType = .separator
        for item in [header,scroll,edge] { item.isHidden = true; panel.body.addSubview(item) }
        for button in [sidebar,header] {
            button.isBordered = false
            button.font = .systemFont(ofSize:12,weight:.medium)
            button.imagePosition = .imageLeading
        }
        header.invoke = { [weak self] in
            guard let self else { return }
            expanded.toggle()
            self.panel?.body.needsLayout = true
        }
        sidebar.isHidden = true
        sidebar.image = NSImage(systemSymbolName:"arrow.up.arrow.down",accessibilityDescription:nil)
        sidebar.invoke = { [weak panel] in panel?.setShown(true) }
        if let stack = panel.owner?.sidebar.view as? NSStackView {
            stack.addArrangedSubview(sidebar)
            sidebar.heightAnchor.constraint(equalToConstant:28).isActive = true
        }
    }

    func receive(_ value:Payload,in panel:FileInspector) {
        let task = value.string("task")
        switch value.string("kind") {
        case "resetTransfers": rows.removeAll(); order.removeAll()
        case "transfer":
            if rows[task] == nil { order.append(task) }
            rows[task] = TransferLine(value)
        case "removeTransfer": rows.removeValue(forKey:task); order.removeAll { $0 == task }
        case "drained": rows[task]?.draining = false
        case "transfers":
            count = order.count
            active = Int(value.number("active"))
            if count <= 2 { expanded = false }
            header.title = value.string("summary")
            sidebar.title = value.string("sidebar")
            syncSidebar()
            if order == displayed {
                // Keep the tracking button under the pointer until mouse-up.
                table.enumerateAvailableRowViews { view,index in
                    guard order.indices.contains(index), let item = rows[order[index]],
                          let cell = view.view(atColumn:0) as? TransferCell else { return }
                    cell.show(item,in:panel)
                }
            } else {
                displayed = order
                table.reloadData()
            }
            panel.body.needsLayout = true
        default: break
        }
    }
    func syncSidebar() { sidebar.isHidden = active == 0 || panel?.visible != false }
    func numberOfRows(in tableView:NSTableView)->Int { order.count }
    func tableView(_ tableView:NSTableView,shouldSelectRow row:Int)->Bool { false }
    func tableView(_ tableView:NSTableView,viewFor column:NSTableColumn?,row:Int)->NSView? {
        guard let panel, order.indices.contains(row), let item = rows[order[row]] else { return nil }
        let id = NSUserInterfaceItemIdentifier("file-task")
        let cell = tableView.makeView(withIdentifier:id,owner:self) as? TransferCell ?? TransferCell(frame:.zero)
        cell.identifier = id
        cell.show(item,in:panel)
        return cell
    }
    func layout(width:CGFloat,height h:CGFloat)->CGFloat {
        let folded = count > 2
        let headerHeight:CGFloat = folded ? 28 : 0
        let body:CGFloat = folded && !expanded ? 0 : min(max(0,h*0.4-headerHeight-8),CGFloat(count)*44)
        height = count == 0 ? 0 : body+headerHeight+8
        edge.isHidden = count == 0
        edge.frame = NSRect(x:12,y:h-height,width:width-24,height:1)
        header.isHidden = !folded
        if folded {
            header.image = NSImage(systemSymbolName:expanded ? "chevron.down" : "chevron.up",accessibilityDescription:nil)
            header.frame = NSRect(x:8,y:h-height+3,width:width-16,height:headerHeight)
        }
        scroll.isHidden = body == 0
        scroll.frame = NSRect(x:8,y:h-body-4,width:width-16,height:body)
        return height
    }
    func menu()->NSMenu {
        let menu = NSMenu()
        if canRetry {
            menu.addItem(SessionAction(fileLabel("retry")) { [weak self] in
                self?.canRetry = false
                self?.panel?.send("retryStorage")
            })
        }
        menu.addItem(SessionAction(fileLabel("clear")) { [weak self] in self?.panel?.send("clearRecords") })
        return menu
    }
}
