// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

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
    private var volumes = [String]()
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
                return urls.map(\.path).filter { $0.hasPrefix("/Volumes/") }
            }.value
            self?.volumes = names
        }
    }

    func update(_ location: FileLocation?,fallback:String,remote:Bool = false) {
        local = !remote && location?.source != "remote" && location?.source != "telnet"
        let title = local ? fileLabel("local") : (location?.host ?? fallback)
        let home = location?.home ?? ""
        if let last, last.0.utf8.elementsEqual(title.utf8),last.1 == location?.path,last.2.utf8.elementsEqual(home.utf8) { return }
        last = (title,location?.path,home)
        for item in segments { item.button.removeFromSuperview() }
        separators.forEach { $0.removeFromSuperview() }
        segments.removeAll()
        separators.removeAll()
        append(title,nil)
        if let directory = location?.path {
            let bytes = directory.bytes
            let prefix = Data(home.utf8)
            let atHome = prefix.count > 1 && (bytes == prefix || bytes.starts(with:prefix + [47]))
            var parent = atHome ? prefix : Data()
            append(atHome ? "~" : "/",atHome ? FileKey(home) : FileKey("/"))
            for name in bytes.dropFirst(parent.count).split(separator:47) {
                parent.append(47)
                parent.append(contentsOf:name)
                append(String(decoding:name,as:UTF8.self), FileKey(raw:Array(parent)))
            }
        }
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
        guard let panel,segments.indices.contains(index) else { return }
        if let path = segments[index].path {
            panel.send("navigate",["path":path.value])
        } else if !local {
            panel.send("navigate",["path":"/"])
        } else {
            let menu = panel.menu()
            menu.addItem(SessionAction(fileLabel("home")) { [weak panel] in panel?.send("home") })
            menu.addItem(SessionAction("/") { [weak panel] in panel?.send("navigate",["path":"/"]) })
            for path in volumes {
                menu.addItem(SessionAction(path) { [weak panel] in panel?.send("navigate",["path":path]) })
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
    private func disabled(_ key:String) -> NSMenuItem {
        let item = NSMenuItem(title:fileLabel(key),action:nil,keyEquivalent:"")
        item.isEnabled = false
        return item
    }

    func moreMenu() -> NSMenu {
        let menu = menu()
        menu.addItem(disabled("newFolder"))
        menu.addItem(disabled("newFile"))
        if list.location?.source == "remote" { menu.addItem(disabled("upload")) }
        menu.addItem(.separator())
        let sort = NSMenu()
        for key in ["name","time","size"] {
            let item = SessionAction(fileLabel(key)) { [weak self] in self?.configureView(sort:key) }
            if list.location?.sort == key {
                item.state = .on
                item.image = NSImage(systemSymbolName:list.location?.reverse == true ? "arrow.down" : "arrow.up",accessibilityDescription:nil)
            }
            sort.addItem(item)
        }
        let sorts = NSMenuItem(title:fileLabel("sort"),action:nil,keyEquivalent:"")
        sorts.isEnabled = !list.disconnected
        sorts.submenu = sort
        menu.addItem(sorts)
        let hidden = list.location?.hidden == true
        let reveal = SessionAction(fileLabel("hidden")) { [weak self] in self?.configureView(hidden:!hidden) }
        reveal.state = hidden ? .on : .off
        reveal.isEnabled = !list.disconnected
        menu.addItem(reveal)
        menu.addItem(.separator())
        let revision = list.revision
        let copy = SessionAction(fileLabel("copyFolder")) { [weak self] in self?.send("copyPath",["keys":[]],revision:revision) }
        copy.isEnabled = list.location?.path != nil
        menu.addItem(copy)
        if list.location?.source == "local" { menu.addItem(disabled("finder")) }
        return menu
    }

    func rowMenu() -> NSMenu {
        let menu = menu()
        let selected = table.selectedRowIndexes.compactMap { list.entry($0) }
        let revision = list.revision, view = current
        let remote = list.location?.source == "remote"
        if selected.count == 1, let entry = selected.first {
            if entry.folder {
                menu.addItem(SessionAction(fileLabel("open")) { [weak self] in
                    self?.send("enter",["key":entry.key.value],pane:view,revision:revision)
                })
            } else {
                menu.addItem(disabled("preview"))
                menu.addItem(disabled("external"))
            }
            if !remote { menu.addItem(disabled("finder")) }
            menu.addItem(.separator())
        }
        if remote && !selected.contains(where:\.folder) {
            menu.addItem(disabled("download"))
            if selected.count == 1 { menu.addItem(disabled("save")) }
            menu.addItem(.separator())
        }
        let copy = SessionAction(fileLabel("copy")) { [weak self] in
            self?.copyPaths(selected.count,pane:view,revision:revision) { selected.map(\.key.value) }
        }
        copy.keyEquivalent = "c"
        copy.keyEquivalentModifierMask = [.command,.option]
        menu.addItem(copy)
        menu.addItem(disabled("insert"))
        menu.addItem(.separator())
        if selected.count == 1 { menu.addItem(disabled("rename")) }
        menu.addItem(disabled(remote ? "deleteRemote" : "delete"))
        return menu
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
        if focused && flags == [.command,.shift] && letter == "g" { editPath(); return true }
        if (focused || overlaid) && flags.isEmpty && code == 53 {
            if !path.isHidden { endPath() }
            else if !filter.isHidden { toggleFilter() }
            else if overlaid { setShown(false) }
            else if focused { owner.pane.focusTerminal() }
            else { return false }
            return true
        }
        guard owner.window.firstResponder === table, !list.disconnected else { return false }
        if flags == .command {
            switch letter {
            case "a": table.selectRowIndexes(IndexSet(integersIn:list.offset..<table.numberOfRows),byExtendingSelection:false); return true
            case "f": toggleFilter(); return true
            case "r": send("refresh"); return true
            default: break
            }
            switch code {
            case 125: openFolder(table.selectedRow)
            case 126: send("parent")
            case 51: return true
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
        return flags.isEmpty && [36,49].contains(code)
    }
}
