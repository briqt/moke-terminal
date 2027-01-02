// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor private var fileLabels = [String:String]()
@MainActor func fileLabel(_ key: String) -> String {
    if let text = fileLabels[key] { return text }
    let text = sharedText("files.ui." + key) ?? key
    fileLabels[key] = text
    return text
}

@MainActor final class FileCell: NSTableCellView {
    private var entry: FileEntry?
    private var initialized = false
    private let title = NSTextFieldCell(textCell:"")
    private var symbol = ""
    private var badge: (String,CGFloat)?
    private var size = ""
    private var date = ""
    var expanded = false { didSet { needsDisplay = true } }
    private static let timestamp: DateFormatter = {
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate("MMMd HHmm")
        return f
    }()
    private static let fullDate: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .medium
        f.timeStyle = .medium
        return f
    }()
    private static var icons = [String:NSImage]()

    private static func image(_ name: String, point:CGFloat = 14,selected:Bool) -> NSImage? {
        let key = selected ? name + "!" : name
        if let cached = icons[key] { return cached }
        let ink:NSColor = selected ? .alternateSelectedControlTextColor : name == "folder.fill" ? .controlAccentColor : .secondaryLabelColor
        let style: NSImage.SymbolConfiguration
        if name == "arrow.up.right.circle.fill" {
            style = NSImage.SymbolConfiguration(pointSize:point,weight:.bold)
                .applying(.init(paletteColors:[.windowBackgroundColor,.labelColor]))
        } else {
            style = NSImage.SymbolConfiguration(pointSize:point,weight:.regular)
                .applying(.init(hierarchicalColor:ink))
        }
        let image = NSImage(systemSymbolName:name,accessibilityDescription:nil)?.withSymbolConfiguration(style)
        icons[key] = image
        return image
    }

    override init(frame: NSRect) {
        super.init(frame:frame)
        title.font = .systemFont(ofSize:13)
        title.lineBreakMode = .byTruncatingMiddle
        title.usesSingleLineMode = true
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
    }
    required init?(coder: NSCoder) { fatalError() }

    func show(_ row: FileEntry?, wide: Bool) {
        if expanded != wide { expanded = wide }
        guard !initialized || entry !== row else { return }
        initialized = true
        entry = row
        let kind = row.map { $0.folder ? "folder" : $0.image ? "picture" : "file" } ?? "parent"
        let name = row?.name ?? ".."
        symbol = row.map { $0.folder ? "folder.fill" : $0.image ? "photo" : "doc" } ?? "arrow.up"
        badge = row?.link == true ? ("arrow.up.right.circle.fill",12) :
                row?.offline == true ? ("icloud",10) : nil
        title.stringValue = name
        size = row?.folder == false ? row?.size ?? "" : ""
        date = row?.modified.map { Self.timestamp.string(from:$0) } ?? ""
        needsDisplay = true
        let fullDate = row?.modified.map { Self.fullDate.string(from:$0) }
        let permission = row?.mode.map { fileLabel("permissions") + " " + $0 }
        let properties = [row?.link == true ? fileLabel("link") : nil, row?.offline == true ? fileLabel("offline") : nil, fullDate, permission].compactMap { $0 }
        toolTip = ([name] + properties).joined(separator:"\n")
        setAccessibilityLabel(([name,fileLabel(kind),size]+properties).filter { !$0.isEmpty }.joined(separator:", "))
        alphaValue = row?.hidden == true && !DisplayOptions.increasedContrast() ? 0.6 : 1
    }

    override func draw(_ dirtyRect:NSRect) {
        super.draw(dirtyRect)
        let y = bounds.midY
        let ink:NSColor = backgroundStyle == .emphasized ? .alternateSelectedControlTextColor : .labelColor
        let detail:NSColor = DisplayOptions.increasedContrast() || backgroundStyle == .emphasized ? ink : .secondaryLabelColor
        func icon(_ image:NSImage?,at x:CGFloat,center:CGFloat) {
            guard let image else { return }
            let size = image.size
            image.draw(in:NSRect(x:(x-size.width/2).rounded(),y:(center-size.height/2).rounded(),
                                 width:size.width,height:size.height),from:.zero,operation:.sourceOver,
                       fraction:1,respectFlipped:true,hints:nil)
        }
        let selected = backgroundStyle == .emphasized
        icon(Self.image(symbol,selected:selected),at:16,center:y)
        icon(badge.flatMap { Self.image($0.0,point:$0.1,selected:selected) },at:23,center:y+(isFlipped ? 6 : -6))
        let right = bounds.width-6
        let font = NSFont.systemFont(ofSize:11)
        func value(_ text:String,_ end:CGFloat){
            guard !text.isEmpty else { return }
            let style:[NSAttributedString.Key:Any] = [.font:font,.foregroundColor:detail]
            let string = text as NSString
            let area = string.size(withAttributes:style)
            string.draw(at:NSPoint(x:floor(end-area.width),y:floor(y-area.height/2)),withAttributes:style)
        }
        value(size,right)
        if expanded { value(date,right-78) }
        title.textColor = ink
        // Center the name's visible ink, accounting for the extra descent
        // below the baseline in the larger text field cell.
        let lift = ceil(abs(title.font?.descender ?? 0) / 2)
        title.draw(withFrame:NSRect(x:34,y:y-9+(isFlipped ? -lift : lift),width:max(0,right-34-(expanded ? 189 : 77)),height:18),in:self)
    }
}

/// Match the sidebar selection, keeping the table's first row flush with
/// the controls instead of adding the inset style's second top margin.
@MainActor private final class FileSelection: NSTableRowView {
    override func drawSelection(in dirtyRect:NSRect) {
        guard selectionHighlightStyle != .none else { return }
        (isEmphasized ? NSColor.selectedContentBackgroundColor : NSColor.unemphasizedSelectedContentBackgroundColor).setFill()
        NSBezierPath(roundedRect:bounds.insetBy(dx:0,dy:1),xRadius:6,yRadius:6).fill()
    }
}

@MainActor final class FileTable: NSTableView {
    weak var panel: FileInspector?
    override func mouseDown(with event:NSEvent) {
        if panel?.list.offset == 1 && row(at:convert(event.locationInWindow,from:nil)) == 0 {
            if event.clickCount == 2 { panel?.send("parent") }
            return
        }
        super.mouseDown(with:event)
    }
    override func menu(for event: NSEvent) -> NSMenu? {
        let index = row(at:convert(event.locationInWindow,from:nil))
        guard let panel else { return nil }
        if panel.list.entry(index) == nil { return panel.moreMenu() }
        if !selectedRowIndexes.contains(index) { selectRowIndexes([index],byExtendingSelection:false) }
        return panel.rowMenu()
    }

    override func keyDown(with event: NSEvent) {
        if panel?.key(event) != true { super.keyDown(with:event) }
    }
}

extension FileInspector: NSTableViewDataSource, NSTableViewDelegate {
    func numberOfRows(in tableView: NSTableView) -> Int { list.offset + list.rows.count }
    func tableView(_ tableView:NSTableView,rowViewForRow row:Int) -> NSTableRowView? {
        let id = NSUserInterfaceItemIdentifier("file-selection")
        let view = tableView.makeView(withIdentifier:id,owner:self) as? FileSelection ?? FileSelection()
        view.identifier = id
        return view
    }
    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { row >= list.offset }
    func tableView(_ tableView:NSTableView, selectionIndexesForProposedSelection proposedSelectionIndexes:IndexSet) -> IndexSet {
        if list.offset == 0 { return proposedSelectionIndexes }
        return proposedSelectionIndexes.subtracting([0])
    }
    func tableView(_ tableView: NSTableView, typeSelectStringFor tableColumn: NSTableColumn?, row: Int) -> String? {
        list.entry(row)?.name
    }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let identifier = NSUserInterfaceItemIdentifier("file")
        let cell = tableView.makeView(withIdentifier:identifier,owner:self) as? FileCell ?? FileCell(frame:.zero)
        cell.identifier = identifier
        cell.show(list.entry(row), wide:wide)
        return cell
    }
    static let selectionBatch = 2000
    func tableViewSelectionDidChange(_ note: Notification) {
        guard !applying else { return }
        let next = table.selectedRowIndexes
        var previous = selection
        selection = next
        if list.complete, list.rows.count > Self.selectionBatch, let location = list.location {
            func selectAll(_ selected:Bool) {
                send("selectAll",["selected":selected,"count":list.rows.count,
                                  "hidden":location.hidden,"filter":location.filter])
            }
            if next.count == list.rows.count {
                selectAll(true)
                return
            }
            if previous.count == list.rows.count && next.count < previous.count / 2 {
                selectAll(false)
                previous = []
            }
        }
        for (indices,on) in [(previous.subtracting(next),false),(next.subtracting(previous),true)] {
            var keys = [Any]()
            for index in indices {
                if let key = list.entry(index)?.key { keys.append(key.value) }
                if keys.count == Self.selectionBatch {
                    send("select",["keys":keys,"selected":on])
                    keys.removeAll(keepingCapacity:true)
                }
            }
            if !keys.isEmpty { send("select",["keys":keys,"selected":on]) }
        }
    }

    func applySelection(_ indices: IndexSet) {
        selection = indices
        guard table.selectedRowIndexes != indices else { return }
        let wasApplying = applying
        applying = true
        table.selectRowIndexes(indices,byExtendingSelection:false)
        applying = wasApplying
    }
    @objc func activateFile() {
        let row = table.clickedRow
        if row == 0 && list.offset == 1 { send("parent") }
        else { openFolder(row) }
    }

    func openFolder(_ index: Int) {
        guard let item = list.entry(index), !editor.active else { return }
        send("enter",["key":item.key.value])
    }

    @objc func rememberPosition() {
        if editor.active { body.needsLayout = true }
        guard !applying, shown, list.revision > 0 else { return }
        let y = scroll.contentView.bounds.minY
        let row = max(list.offset, table.row(at:NSPoint(x:6,y:y)))
        guard let file = list.entry(row) else { return }
        let offset = Int((y-table.rect(ofRow:row).minY).rounded())
        send("anchor",["key":file.key.value,"offset":offset])
    }

    func render(_ kind: String, _ value: FileListing) {
        applying = true
        defer { applying = false }
        let top = scroll.contentView.bounds.minY
        let first = table.row(at:NSPoint(x:6,y:top))
        let previous = list.entry(first)?.key
        let delta = first >= 0 ? top - table.rect(ofRow:first).minY : 0
        let oldCount = list.rows.count + list.offset
        let oldOffset = list.offset
        // Keep the user's choice until the host has processed it. Incoming
        // name blocks can move the same item to a different index.
        if kind == "reset" {
            pendingSelection = nil
        } else if kind == "rows", pendingSelection != nil, !selection.isEmpty,
                  selection.count != list.rows.count || value.rows.count != list.rows.count {
            selection = IndexSet(selection.compactMap { index in
                guard let key = list.entry(index)?.key, let row = value.indices[key] else { return nil }
                return row + value.offset
            })
        }
        let previousList = list
        list = value
        if kind == "reset" || previousList.selected.count > Self.selectionBatch {
            feed.retire(previousList)
        }
        if kind == "reset" || oldOffset != list.offset {
            table.reloadData()
        } else if kind == "rows" {
            let count = list.rows.count + list.offset
            if oldCount != count {
                if count < oldCount || CGFloat(oldCount)*table.rowHeight < scroll.contentSize.height {
                    table.reloadData()
                } else { table.noteNumberOfRowsChanged() }
            }
            table.enumerateAvailableRowViews { [self] view,index in
                if index >= 0 && index < count {
                    (view.view(atColumn:0) as? FileCell)?.show(list.entry(index),wide:wide)
                }
            }
        }
        if kind == "rows" || kind == "reset" || kind == "end" {
            applySelection(pendingSelection == nil ? list.selectedRows : selection)
            if kind == "reset" {
                scroll.contentView.scroll(to:.zero)
            } else if kind == "end", let (key,offset) = list.anchor, let index = list.indices[key] {
                scroll(to:index+list.offset,delta:CGFloat(offset))
            } else if let previous, let index = list.indices[previous] {
                scroll(to:index+list.offset,delta:delta)
            }
        }
    }

    private func scroll(to index: Int,delta: CGFloat) {
        var area = scroll.contentView.bounds
        area.origin.y = table.rect(ofRow:index).minY + delta
        let target = scroll.contentView.constrainBoundsRect(area).origin
        if abs(scroll.contentView.bounds.minY-target.y) >= 0.5 {
            scroll.contentView.scroll(to:target)
            scroll.reflectScrolledClipView(scroll.contentView)
        }
    }
}
