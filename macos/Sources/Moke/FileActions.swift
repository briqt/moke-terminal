// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

@MainActor func filePresentation(_ kind:String,_ args:Payload = [:])->Payload {
    var q = args
    q["ask"] = "files"
    q["kind"] = kind
    q["zh"] = Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true
    return nativeAnswer(q,moke_layout)
}

@MainActor final class FileCrumbs: NSView {
    weak var panel: FileInspector?
    private struct Segment {
        let title: String
        let path: FileKey?
        let button: HostButton
        let width: CGFloat
    }
    private var segments = [Segment]()
    private var separators = [NSImageView]()
    private var middle = [Int]()
    private let overflow = HostButton("…")
    private var local = true
    private var volumes = [FileKey]()
    private var last: (String,FileKey?,String)?

    override init(frame:NSRect) {
        super.init(frame:frame)
        overflow.isBordered = false
        overflow.setAccessibilityLabel(fileLabel("path"))
        overflow.invoke = { [weak self] in self?.showMiddle() }
        addSubview(overflow)
        overflow.isHidden = true
    }
    required init?(coder:NSCoder) { fatalError() }

    func loadVolumes() {
        Task { [weak self] in
            let names = await Task.detached(priority:.utility) {
                let urls = FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys:nil,options:[.skipHiddenVolumes]) ?? []
                return urls.compactMap(FileKey.init(url:))
            }.value
            self?.volumes = names
        }
    }

    func update(_ location: FileLocation?,fallback:String,remote:Bool = false) {
        let wasLocal = local
        local = location.map { $0.source == "local" } ?? !remote
        let title = local ? fileLabel("local") : (location?.host ?? fallback)
        let home = location?.home ?? ""
        if local == wasLocal, let last, last.0.utf8.elementsEqual(title.utf8),last.1 == location?.path,last.2.utf8.elementsEqual(home.utf8) { return }
        last = (title,location?.path,home)
        for item in segments { item.button.removeFromSuperview() }
        separators.forEach { $0.removeFromSuperview() }
        segments.removeAll()
        separators.removeAll()
        append(title,nil)
        for part in location?.segments ?? [] { append(part.title,part.path) }
        needsLayout = true
    }
    private func append(_ title:String,_ path:FileKey?) {
        let button = HostButton(title)
        button.font = .systemFont(ofSize:12, weight:segments.isEmpty ? .medium : .regular)
        button.isBordered = false
        button.bezelStyle = .inline
        button.cell?.lineBreakMode = .byTruncatingMiddle
        button.setAccessibilityLabel(title)
        button.toolTip = title
        if segments.isEmpty {
            button.image = NSImage(systemSymbolName:local ? "macbook" : "server.rack",accessibilityDescription:nil)?
                .withSymbolConfiguration(.init(pointSize:12,weight:.regular))
            button.imagePosition = .imageLeading
        } else {
            let arrow = NSImageView()
            arrow.image = NSImage(systemSymbolName:"chevron.right",accessibilityDescription:nil)?
                .withSymbolConfiguration(.init(pointSize:9,weight:.medium))
            arrow.contentTintColor = .tertiaryLabelColor
            addSubview(arrow)
            separators.append(arrow)
        }
        let index = segments.count
        button.invoke = { [weak self] in self?.go(index) }
        addSubview(button)
        let width = ceil((title as NSString).size(withAttributes:[.font:button.font!]).width) + (index == 0 ? 28 : 6)
        segments.append(Segment(title:title,path:path,button:button,width:width))
    }

    override func layout() {
        super.layout()
        guard let first = segments.first else { return }
        for part in segments { part.button.isHidden = true }
        for arrow in separators { arrow.isHidden = true }
        overflow.isHidden = true
        middle = []
        var x:CGFloat = 0
        var arrowIndex = 0
        func place(_ button:HostButton,_ width:CGFloat) {
            if x > 0 && arrowIndex < separators.count {
                let arrow = separators[arrowIndex]
                arrowIndex += 1
                arrow.frame = NSRect(x:x,y:9,width:12,height:14)
                arrow.isHidden = false
                x += 12
            }
            button.frame = NSRect(x:x,y:3,width:max(0,min(bounds.width-x,width)),height:26)
            button.isHidden = false
            x += width
        }
        let total = segments.reduce(CGFloat(0)) { $0 + $1.width + 12 } - 12
        if total <= bounds.width || segments.count == 1 {
            for part in segments { place(part.button,part.width) }
        } else {
            let last = segments.count-1
            let gap:CGFloat = last > 1 ? 45 : 12
            let lead = min(first.width,max(37,(bounds.width-gap)*0.46))
            place(first.button,lead)
            var cutoff = last
            var used = lead + gap + segments[last].width
            while cutoff > 1, used + 12 + segments[cutoff-1].width <= bounds.width {
                cutoff -= 1
                used += 12 + segments[cutoff].width
            }
            if cutoff > 1 {
                middle = Array(1..<cutoff)
                place(overflow,21)
            }
            for i in cutoff...last { place(segments[i].button,segments[i].width) }
        }
    }

    private func go(_ index:Int) {
        guard let panel, !panel.list.unavailable, segments.indices.contains(index) else { return }
        if let path = segments[index].path {
            panel.send("navigate",["path":path.value])
        } else if !local {
            panel.send("navigate",["path":"/"])
        } else {
            let menu = panel.menu()
            let answer = filePresentation("places",["volumes":volumes.map { ["path":$0.value] }])
            for item in answer["items"] as? [Payload] ?? [] {
                menu.addItem(SessionAction(item.string("title")) { [weak panel] in
                    if let path = item["path"] { panel?.send("navigate",["path":path]) }
                    else { panel?.send(item.string("action")) }
                })
            }
            menu.popUp(positioning:nil,at:NSPoint(x:0,y:0),in:self)
        }
    }
    private func showMiddle() {
        guard let panel else { return }
        let menu = panel.menu()
        for i in middle {
            let part = segments[i]
            menu.addItem(SessionAction(part.title) { [weak panel] in
                if let path = part.path { panel?.send("navigate",["path":path.value]) }
            })
        }
        menu.popUp(positioning:nil,at:.zero,in:overflow)
    }
    override func mouseDown(with event:NSEvent) { panel?.editPath() }
}

extension FileInspector: NSMenuDelegate {
    func menu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        return menu
    }
    func menuWillOpen(_ menu:NSMenu) {
        guard let current else { return }
        trackingMenu = (current,list.revision)
        send("interaction",["reason":"menu","active":true])
    }
    func menuDidClose(_ menu:NSMenu) {
        if let (view,revision) = trackingMenu { send("interaction",["reason":"menu","active":false],pane:view,revision:revision) }
        trackingMenu = nil
    }
    var canInsert: Bool {
        guard let owner else { return false }
        return list.location?.insertable == true && visible && owner.canOperate && !owner.composing && owner.card == nil &&
            owner.pane.terminal.acceptsInput && owner.current?.stage == "ready" &&
            current == owner.pane.session?.id && owner.window.attachedSheet == nil
    }

    var selectedEntries:[FileEntry] { table.selectedRowIndexes.compactMap { list.entry($0) } }

    func presentedMenu(_ kind:String,_ state:Payload = [:],perform:@escaping (String)->Void)->NSMenu {
        let location = list.location
        var args = state
        args["menu"] = kind
        args["source"] = location?.source
        args["disconnected"] = list.unavailable
        args["writable"] = location?.writable == true
        args["editing"] = editor.active
        args["hasPath"] = location?.path != nil
        args["sort"] = location?.sort ?? ""
        args["reverse"] = location?.reverse == true
        args["hidden"] = location?.hidden == true
        args["retryStorage"] = transfers.canRetry
        let answer = filePresentation("menu",args)
        func add(_ entries:[Payload],to menu:NSMenu) {
            menu.autoenablesItems = false
            for entry in entries {
                let id = entry.string("id")
                if id == "separator" { menu.addItem(.separator()); continue }
                let item = SessionAction(entry.string("title")) { perform(id) }
                item.isEnabled = entry["enabled"] as? Bool == true
                if let checked = entry["checked"] as? Bool { item.state = checked ? .on : .off }
                if let direction = entry["direction"] as? String {
                    item.image = NSImage(systemSymbolName:"arrow."+direction,accessibilityDescription:nil)
                }
                if id == "copy" {
                    item.keyEquivalent = "c"
                    item.keyEquivalentModifierMask = [.command,.option]
                }
                if id == "external", item.isEnabled, let row = selectedEntries.first, let current {
                    item.submenu = applications(for:row.key,view:current,revision:list.revision)
                } else if let children = entry["items"] as? [Payload] {
                    let submenu = NSMenu()
                    add(children,to:submenu)
                    item.submenu = submenu
                }
                menu.addItem(item)
            }
        }
        let result = menu()
        add(answer["items"] as? [Payload] ?? [],to:result)
        return result
    }

    func moreMenu() -> NSMenu {
        let view = current, revision = list.revision, hidden = list.location?.hidden == true
        return presentedMenu("more") { [weak self] id in
            guard let self, let view, current == view else { return }
            switch id {
            case "name","time","size": configureView(sort:id)
            case "hidden": configureView(hidden:!hidden)
            case "newFolder","newFile": send("create",["folder":id == "newFolder"],pane:view,revision:revision)
            case "upload","uploadFolder": send("import",["folders":id == "uploadFolder"],pane:view,revision:revision)
            case "reveal": send("reveal",pane:view,revision:revision)
            case "copyFolder": send("copyPath",["keys":[]],pane:view,revision:revision)
            case "retry": transfers.canRetry = false; send("retryStorage",pane:view,revision:revision)
            case "clear": send("clearRecords",pane:view,revision:revision)
            default: break
            }
        }
    }

    func rowMenu() -> NSMenu {
        let selected = selectedEntries
        let revision = list.revision, view = current
        let state:Payload = ["count":selected.count,"folders":selected.count(where:\.folder),
                             "insertable":canInsert && selected.allSatisfy(\.insertable)]
        return presentedMenu("rows",state) { [weak self] id in
            guard let self, let view, current == view, let first = selected.first else { return }
            @MainActor func act(_ action:String,_ args:Payload) { self.send(action,args,pane:view,revision:revision) }
            let one = ["key":first.key.value]
            switch id {
            case "preview","open": act("enter",one)
            case "reveal": act("reveal",one)
            case "rename": act("rename",one)
            case "download","save": act("download",["keys":selected.map(\.key.value),"choose":id == "save"])
            case "copy": copyPaths(selected.count,pane:view,revision:revision) { selected.map(\.key.value) }
            case "insert": act("insertPath",["keys":selected.map(\.key.value)])
            case "delete","deleteRemote": act("delete",["keys":selected.map(\.key.value)])
            default: break
            }
        }
    }

    private func copyPaths(_ count:Int, pane:UInt64?, revision:UInt64, keys:()->[Any]) {
        guard count > 0 else { return }
        if count > Self.selectionBatch {
            send("copySelection",["count":count],pane:pane,revision:revision)
        } else {
            send("copyPath",["keys":keys()],pane:pane,revision:revision)
        }
    }

    func openMore() {
        moreMenu().popUp(positioning:nil,at:.zero,in:more)
    }

    func key(_ event:NSEvent) -> Bool {
        guard let owner, visible, owner.canOperate, owner.card == nil else { return false }
        let flags = event.modifierFlags.intersection([.control,.command,.option,.shift])
        let code = event.keyCode
        let letter = event.charactersIgnoringModifiers?.lowercased()
        if editor.focused { return event.isARepeat && flags.isEmpty && (code == 36 || code == 76) }
        if preview.isOpen { return preview.handle(event,focused:focused) }
        if focused && flags == [.command,.shift] && letter == "g" { editPath(); return true }
        if (focused || overlaid) && flags.isEmpty && code == 53 {
            if !path.isHidden { endPath() }
            else if !filter.isHidden { toggleFilter() }
            else if overlaid { setShown(false) }
            else if focused { owner.pane.focusTerminal() }
            else { return false }
            return true
        }
        guard owner.window.firstResponder === table, !list.unavailable else { return false }
        if flags == .command {
            switch letter {
            case "a": table.selectRowIndexes(IndexSet(integersIn:list.offset..<table.numberOfRows),byExtendingSelection:false); return true
            case "f": toggleFilter(); return true
            case "r": send("refresh"); return true
            default: break
            }
            switch code {
            case 125: if !event.isARepeat { openFolder(table.selectedRow) }
            case 126: if !event.isARepeat { send("parent") }
            case 51:
                if event.isARepeat { return true }
                let keys = selectedEntries.map(\.key.value)
                if !keys.isEmpty && list.location?.writable == true { send("delete",["keys":keys]) }
            default: return false
            }
            return true
        }
        if flags == [.command,.option] && letter == "c" {
            copyPaths(table.numberOfSelectedRows,pane:current,revision:list.revision) {
                table.selectedRowIndexes.compactMap { list.entry($0)?.key.value }
            }
            return true
        }
        guard flags.isEmpty, [36,49,76].contains(code) else { return false }
        if event.isARepeat { return true }
        if table.numberOfSelectedRows == 1, let entry = list.entry(table.selectedRow) {
            if code == 49 { send("preview",["key":entry.key.value]) }
            else if list.location?.writable == true { send("rename",["key":entry.key.value]) }
        }
        return true
    }
}
