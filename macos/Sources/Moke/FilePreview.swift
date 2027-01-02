// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke
import ImageIO
import WebKit

/// The desktop host supplies UTF-8 offsets to bound paragraph layout.
/// AppKit addresses the selection in UTF-16. Keep the source independent
/// of these display-only line breaks, including when copying part of a line.
private struct PreviewDocument: Sendable {
    let source: String
    let display: String
    let separators: [Int]

    init(_ text: String, _ breaks: [Int]) {
        source = text
        guard !breaks.isEmpty else {
            display = text
            separators = []
            return
        }
        let bytes = text.utf8
        var start = bytes.startIndex
        var positions: [Int] = []
        var result = ""
        result.reserveCapacity(bytes.count + breaks.count)
        let bom = bytes.starts(with:[0xef,0xbb,0xbf]) ? 3 : 0
        var length = 0
        for offset in breaks {
            guard let end = bytes.index(bytes.startIndex,offsetBy:offset + bom,limitedBy:bytes.endIndex),
                  end > start, end < bytes.endIndex, bytes[end] & 0xc0 != 0x80 else { break }
            let part = String(decoding:bytes[start..<end],as:UTF8.self)
            result += part
            length += part.utf16.count
            positions.append(length)
            result += "\n"
            length += 1
            start = end
        }
        result += String(decoding:bytes[start...],as:UTF8.self)
        display = result
        separators = positions
    }

    func original(_ range:NSRange) -> String {
        let start = range.location - separators.prefix { $0 < range.location }.count
        let end = NSMaxRange(range) - separators.prefix { $0 < NSMaxRange(range) }.count
        return (source as NSString).substring(with:NSRange(location:start,length:end-start))
    }
}

@MainActor private final class PreviewText: NSTextView {
    var document: PreviewDocument?
    override var writablePasteboardTypes: [NSPasteboard.PasteboardType] {
        document?.separators.isEmpty == false ? [.string] : super.writablePasteboardTypes
    }
    override func writeSelection(to board:NSPasteboard,type:NSPasteboard.PasteboardType) -> Bool {
        guard type == .string, let document, !document.separators.isEmpty else {
            return super.writeSelection(to:board,type:type)
        }
        let selection = selectedRanges.map { document.original($0.rangeValue) }.joined(separator:"\n")
        return board.setString(selection,forType:type)
    }
}

private enum PreviewBody: Sendable {
    private static let fontData = Bundle.moke.url(forResource:"jetbrains_mono",withExtension:"ttf").flatMap { try? Data(contentsOf:$0) }
    case text(PreviewDocument,Data?,CGFloat)
    case image(CGImage)
    case unreadable

    static func decode(_ bytes:Data,path:Bool,image:Bool,encoding:String,breaks:[Int],size:CGFloat)->Self {
        if !image {
            guard !path else { return .unreadable }
            let text: String
            if encoding == "UTF-16LE" || encoding == "UTF-16BE" {
                guard let decoded = String(data:bytes,encoding:.utf16) else { return .unreadable }
                text = decoded
            } else {
                text = String(decoding:bytes.dropFirst(bytes.starts(with:[0xef,0xbb,0xbf]) ? 3 : 0),as:UTF8.self)
            }
            return .text(PreviewDocument(text,breaks),fontData,size)
        }
        let source: CGImageSource?
        if path {
            guard let url = FileKey(raw:Array(bytes))?.url else { return .unreadable }
            source = CGImageSourceCreateWithURL(url as CFURL,nil)
        } else { source = CGImageSourceCreateWithData(bytes as CFData,nil) }
        guard let source, let info = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any],
              let w = info[kCGImagePropertyPixelWidth] as? Int, let h = info[kCGImagePropertyPixelHeight] as? Int,
              h > 0, w > 0, w <= moke_image_pixels() / h else { return .unreadable }
        let options: [CFString:Any] = [kCGImageSourceCreateThumbnailFromImageAlways:true,
                                      kCGImageSourceCreateThumbnailWithTransform:true,
                                      kCGImageSourceThumbnailMaxPixelSize:max(w,h),
                                      kCGImageSourceShouldCacheImmediately:true]
        guard let result = CGImageSourceCreateThumbnailAtIndex(source,0,options as CFDictionary) else { return .unreadable }
        return .image(result)
    }
}

@MainActor final class FilePreview: NSView {
    private weak var panel:FileInspector?
    private let title = NSTextField(labelWithString:"")
    private let details = NSTextField(labelWithString:"")
    private let back = HostButton("")
    private let external = HostButton("")
    private let more = HostButton("")
    private let reload = HostButton(fileLabel("reload"))
    private let scroller = NSScrollView()
    private let message = NSTextField(wrappingLabelWithString:"")
    private let file = NSImageView()
    private let launch = HostButton(fileLabel("external"))
    private let download = HostButton(fileLabel("download"))
    private var photo: NSButton?
    private(set) var text: NSTextView?
    private var original = false
    private var wrapped = false
    private var ticket: UUID?
    private var content: UInt64?
    private var key:FileKey?
    private var pane:UInt64?
    private var revision:UInt64 = 0
    private var confirm:UInt64?
    private var kind = ""
    private(set) var viewer: FileViewer?
    private(set) var trusted: FileViewer?
    private var document: (PreviewDocument,Data?,CGFloat)?
    private var tail = false
    private var findBar: FindBar?
    private let incomplete = NSTextField(labelWithString:label("viewer.incomplete"))
    private let openOther = HostButton(fileLabel("external"))
    private var canSearch: Bool {
        text != nil || (viewer?.ready == true && viewer?.source.sandbox == false)
    }

    func prepareViewer(_ shown:Bool) {
        if shown {
            if trusted == nil { trusted = try? FileViewer() }
        } else {
            hideViewer()
            trusted = nil
        }
    }
    private lazy var mode: NSSegmentedControl = {
        let control = NSSegmentedControl(labels:[fileLabel("preview"),label("viewer.source")],
                                         trackingMode:.selectOne,target:self,action:#selector(selectMode))
        control.controlSize = .small
        control.segmentStyle = .rounded
        control.sizeToFit()
        return control
    }()
    #if DEBUG
    var sourceText: String? { document?.0.source }
    var showingImage: Bool { photo != nil }
    var showingInfo: Bool { !file.isHidden && !message.isHidden }
    var canReload: Bool { !reload.isHidden && reload.isEnabled }
    #endif
    var isOpen:Bool { superview != nil }
    var focusTarget:NSView {
        if let viewer, viewer.ready { return viewer.web }
        return text ?? self
    }
    override var isFlipped:Bool { true }
    override var acceptsFirstResponder:Bool { true }

    override init(frame:NSRect) {
        super.init(frame:frame)
        func icon(_ button:HostButton,_ name:String,_ key:String) {
            let label = fileLabel(key)
            button.image = NSImage(systemSymbolName:name,accessibilityDescription:label)
            button.setAccessibilityLabel(label)
            button.toolTip = label
            button.imagePosition = .imageOnly
            button.isBordered = false
        }
        icon(back,"chevron.left","back")
        icon(external,"arrow.up.forward.square","external")
        icon(more,"ellipsis","more")
        back.invoke = { [weak self] in self?.backToList() }
        external.invoke = { [weak self] in self?.open(self?.external) }
        launch.invoke = { [weak self] in self?.open(self?.launch) }
        openOther.invoke = { [weak self] in self?.open(self?.openOther) }
        openOther.controlSize = .small
        incomplete.font = .systemFont(ofSize:11)
        incomplete.textColor = .secondaryLabelColor
        incomplete.lineBreakMode = .byTruncatingTail
        incomplete.toolTip = incomplete.stringValue
        incomplete.isHidden = true
        openOther.isHidden = true
        addSubview(incomplete)
        addSubview(openOther)
        download.invoke = { [weak self] in self?.save(false) }
        more.invoke = { [weak self] in self?.options() }
        reload.invoke = { [weak self] in self?.panel?.send("reload") }
        title.font = .systemFont(ofSize:13,weight:.medium)
        title.lineBreakMode = .byTruncatingMiddle
        details.font = .systemFont(ofSize:11)
        details.textColor = .secondaryLabelColor
        details.lineBreakMode = .byTruncatingMiddle
        message.alignment = .center
        message.font = .systemFont(ofSize:13)
        file.image = NSImage(systemSymbolName:"doc",accessibilityDescription:fileLabel("file"))
        file.imageScaling = .scaleProportionallyUpOrDown
        scroller.hasVerticalScroller = true
        scroller.hasHorizontalScroller = true
        scroller.autohidesScrollers = true
        scroller.drawsBackground = false
        for item in [back,title,details,reload,external,more,file,message,launch,download,scroller] { addSubview(item) }
    }
    required init?(coder:NSCoder) { fatalError() }
    override func draw(_ dirtyRect:NSRect) {
        NSColor.windowBackgroundColor.setFill()
        bounds.fill()
    }

    func leave() {
        if let confirm { panel?.sheets.dismiss(confirm) }
        confirm = nil
        ticket = nil
        hideViewer()
        document = nil
        mode.selectedSegment = 0
        content = nil
        key = nil
        pane = nil
        text = nil
        photo = nil
        original = false
        scroller.documentView = nil
        removeFromSuperview()
    }

    func update(_ value:Payload,in panel:FileInspector,view:UInt64) {
        guard let owner = panel.owner else { return }
        if value["closed"] as? Bool == true {
            let held = panel.focused
            leave()
            if held { panel.focus() }
            return
        }
        let first = !isOpen
        self.panel = panel
        if first {
            pane = view
            revision = panel.list.revision
            key = FileKey(raw:value["key"])
            panel.body.addSubview(self)
            panel.body.needsLayout = true
            if panel.focused { owner.window.makeFirstResponder(self) }
        }
        let change = FileStatus(value["change"])
        let failed = FileStatus(value["error"])
        title.stringValue = value.string("name")
        title.toolTip = title.stringValue
        if let line = value["line"] as? Payload, let parts = line["parts"] as? [Payload] {
            details.stringValue = parts.map { part in
                guard let raw = part["date"] as? NSNumber else { return part.string("text") }
                let date = Date(timeIntervalSince1970:raw.doubleValue)
                let formatter = DateFormatter()
                let chinese = Bundle.moke.preferredLocalizations.first?.hasPrefix("zh") == true
                formatter.locale = Locale(identifier:chinese ? "zh_Hans_CN" : "en_US")
                formatter.dateStyle = .short
                formatter.timeStyle = .short
                return formatter.string(from:date)
            }.joined(separator:line.string("separator"))
        }
        details.toolTip = details.stringValue
        reload.isHidden = change == nil && failed == nil
        reload.isEnabled = !panel.list.disconnected
        external.isEnabled = change == nil && !panel.list.disconnected && key != nil
        openOther.isEnabled = external.isEnabled
        launch.isEnabled = external.isEnabled
        download.isEnabled = external.isEnabled
        needsLayout = true
        if let question = value["confirm"] as? Payload {
            confirm = question.number("request")
            panel.sheets.ask(question,pane:view,in:panel)
        }
        guard let id = value["content"] as? NSNumber else {
            if first || failed != nil { showMessage(failed?.text ?? change?.text ?? sharedText("files.loading") ?? "") }
            return
        }
        confirm = nil
        guard content != id.uint64Value else { return }
        content = id.uint64Value
        let type = value.string("type")
        kind = type
        tail = value.number("offset") != 0
        let generation = UUID()
        ticket = generation
        guard type != "info" else { showMessage(value.string("note"),actions:true); return }
        guard let (bytes,path) = owner.host.fileContent(id.uint64Value,view:view) else { return }
        let size = owner.pane.terminal.grid.points
        let encoding = value.string("encoding")
        let breaks = value["breaks"] as? [Int] ?? []
        Task { [weak self] in
            let decoded = await Task.detached(priority:.userInitiated) {
                PreviewBody.decode(bytes,path:path,image:type == "image",encoding:encoding,breaks:breaks,size:size)
            }.value
            guard let self, ticket == generation, self.panel?.current == view,
                  self.panel?.owner?.closing == false, isOpen else { return }
            display(decoded)
        }
    }

    private func showMessage(_ value:String,actions:Bool = false) {
        hideViewer()
        text = nil
        document = nil
        scroller.documentView = nil
        message.stringValue = value
        scroller.isHidden = true
        file.isHidden = !actions
        message.isHidden = false
        launch.isHidden = !actions
        download.isHidden = !actions || panel?.list.location?.source != "remote"
        needsLayout = true
    }

    private func display(_ body:PreviewBody) {
        let held = panel?.focused == true
        if held { window?.makeFirstResponder(self) }
        for view in [message,file,launch,download] { view.isHidden = true }
        scroller.isHidden = false
        original = false
        hideViewer()
        text = nil
        photo = nil
        document = nil
        scroller.documentView = nil
        switch body {
        case .text(let source,let font,let size):
            document = (source,font,size)
            selectMode()
            return
        case .image(let image):
            let size = NSSize(width:image.width,height:image.height)
            let button = NSButton(image:NSImage(cgImage:image,size:size),target:self,action:#selector(zoom))
            button.isBordered = false
            button.imageScaling = .scaleProportionallyUpOrDown
            button.setAccessibilityLabel(fileLabel("zoom"))
            photo = button
            scroller.documentView = button
        case .unreadable:
            showMessage(kind == "image" ? fileLabel("imageError") : (sharedText("files.localRead") ?? ""),actions:true)
        }
        scroller.contentView.scroll(to:.zero)
        if held { window?.makeFirstResponder(focusTarget) }
        needsLayout = true
    }

    #if DEBUG
    func togglePreview() {
        mode.selectedSegment = 1 - mode.selectedSegment
        selectMode()
    }
    var showingWarning: Bool { !incomplete.isHidden && !openOther.isHidden }
    #endif

    private func hideViewer() {
        closeFind()
        viewer?.hide()
        viewer = nil
        mode.removeFromSuperview()
        incomplete.isHidden = true
        openOther.isHidden = true
        details.isHidden = false
    }

    private func fallback() {
        guard let (source,font,size) = document else { return }
        let held = panel?.focused == true
        if held { window?.makeFirstResponder(self) }
        if trusted === viewer { trusted = nil }
        hideViewer()
        scroller.isHidden = false
        message.isHidden = true
        let view = PreviewText(frame:scroller.contentView.bounds)
        view.document = source
        view.isEditable = false
        view.isRichText = false
        view.isSelectable = true
        view.drawsBackground = false
        if let font, let provider = CGDataProvider(data:font as CFData), let face = CGFont(provider) {
            view.font = CTFontCreateWithGraphicsFont(face,size,nil,nil) as NSFont
        } else { view.font = .monospacedSystemFont(ofSize:size,weight:.regular) }
        view.textColor = .labelColor
        view.textContainerInset = NSSize(width:8,height:6)
        view.usesFindBar = true
        view.isIncrementalSearchingEnabled = true
        view.isVerticallyResizable = true
        view.maxSize = NSSize(width:CGFloat.greatestFiniteMagnitude,height:CGFloat.greatestFiniteMagnitude)
        view.layoutManager?.allowsNonContiguousLayout = true
        text = view
        scroller.documentView = view
        applyWrap()
        view.string = source.display
        view.setSelectedRange(NSRange(location:0,length:0))
        if held { window?.makeFirstResponder(view) }
        needsLayout = true
    }

    @objc private func selectMode() {
        guard let (source,_,size) = document else { return }
        let name = title.stringValue
        let suffix = (name as NSString).pathExtension.lowercased()
        // A tail is an excerpt, never a complete page to run.
        let html = !tail && ["html","htm"].contains(suffix)
        let markdown = !tail && ["md","markdown"].contains(suffix)
        let raw = mode.selectedSegment == 1
        let dark = effectiveAppearance.bestMatch(from:[.aqua,.darkAqua]) == .darkAqua
        let held = panel?.focused == true
        if held { window?.makeFirstResponder(self) }
        hideViewer()
        do {
            let body: FileViewer
            if html && !raw {
                body = try FileViewer(html:source.source)
            } else {
                if let trusted, !trusted.failed { body = trusted }
                else {
                    body = try FileViewer()
                    trusted = body
                }
            }
            viewer = body
            let generation = ticket
            body.finished = { [weak self,weak body] success in
                guard let self, let body, viewer === body, generation == ticket, isOpen,
                      panel?.current == pane else { return }
                guard success else { fallback(); return }
                body.web.isHidden = false
                message.isHidden = true
                if held && window?.firstResponder === self { window?.makeFirstResponder(body.web) }
            }
            body.missing = { [weak self,weak body] in
                guard let self, let body, viewer === body, generation == ticket else { return }
                details.isHidden = true
                incomplete.isHidden = false
                openOther.isHidden = false
                needsLayout = true
            }
            if markdown || html { addSubview(mode) }
            scroller.isHidden = true
            body.web.isHidden = !body.source.sandbox
            addSubview(body.web)
            needsLayout = true
            layoutSubtreeIfNeeded()
            if !body.source.sandbox {
                let paper = panel?.owner?.pane.terminal.shown?.frame.background ?? (dark ? 0x0d0d0d : 0xfcfcfc)
                body.load(source.source,name:name,markdown:markdown && !raw,dark:dark,size:size,paper:paper,wrap:wrapped)
            }
        } catch {
            fallback()
        }
    }

    func appearance(dark:Bool, paper:UInt32, size:CGFloat) {
        document?.2 = size
        viewer?.appearance(dark:dark,paper:paper,size:size)
    }

    @objc private func zoom() { original.toggle(); needsLayout = true }
    private func applyWrap() {
        viewer?.wrap(wrapped)
        guard let text else { return }
        text.isHorizontallyResizable = !wrapped
        text.autoresizingMask = wrapped ? [.width] : []
        let width = max(1,scroller.contentSize.width)
        text.textContainer?.containerSize = NSSize(width:wrapped ? width : CGFloat.greatestFiniteMagnitude,
                                                   height:CGFloat.greatestFiniteMagnitude)
        text.textContainer?.widthTracksTextView = wrapped
        text.setFrameSize(NSSize(width:width,height:max(1,scroller.contentSize.height)))
    }
    private func open(_ sender:NSButton?) {
        guard let sender, let key, let pane, let panel, external.isEnabled else { return }
        panel.applications(for:key,view:pane,revision:revision).popUp(positioning:nil,at:.zero,in:sender)
    }
    private func save(_ choose:Bool) {
        if let key, download.isEnabled {
            panel?.send("download",["keys":[key.value],"choose":choose],pane:pane,revision:revision)
        }
    }
    private func closeFind() {
        guard let bar = findBar else { return }
        viewer?.search("") { _ in }
        findBar = nil
        bar.removeFromSuperview()
    }
    private func find() {
        if let viewer, !viewer.source.sandbox, let pane {
            if let bar = findBar {
                window?.makeFirstResponder(bar.field)
                bar.field.selectText(nil)
                return
            }
            let bar = FindBar(view:pane)
            bar.field.placeholderString = fileLabel("find")
            bar.field.setAccessibilityLabel(fileLabel("find"))
            bar.dismiss = { [weak self] in
                guard let self else { return }
                closeFind()
                window?.makeFirstResponder(focusTarget)
                needsLayout = true
            }
            bar.changed = { [weak viewer,weak bar] query in
                bar?.reset()
                viewer?.search(query) { [weak bar] counts in
                    guard bar?.field.stringValue == query && !query.isEmpty else { return }
                    bar?.update(counts)
                }
            }
            bar.step = { [weak viewer,weak bar] next in
                guard let bar, !bar.field.stringValue.isEmpty else { return }
                viewer?.search(bar.field.stringValue,step:next) { [weak bar] in bar?.update($0) }
            }
            findBar = bar
            addSubview(bar)
            needsLayout = true
            layoutSubtreeIfNeeded()
            window?.makeFirstResponder(bar.field)
            return
        }
        guard let text else { return }
        let command = NSMenuItem()
        command.tag = NSTextFinder.Action.showFindInterface.rawValue
        text.performFindPanelAction(command)
    }
    private func options() {
        guard let panel else { return }
        let menu = panel.presentedMenu("preview",["text":canSearch,"wrapped":wrapped,
                                                    "changed":!external.isEnabled]) { [weak self] id in
            guard let self else { return }
            switch id {
            case "wrap": wrapped.toggle(); applyWrap()
            case "find": find()
            case "reload": self.panel?.send("reload")
            case "download","save": save(id == "save")
            default: break
            }
        }
        menu.popUp(positioning:nil,at:.zero,in:more)
    }
    func backToList() { panel?.send("back",pane:pane) }
    func handle(_ event:NSEvent,focused:Bool)->Bool {
        guard focused else { return false }
        let flags = event.modifierFlags.intersection([.command,.option,.control,.shift])
        if flags == .command && event.charactersIgnoringModifiers?.lowercased() == "f" && canSearch {
            find()
            return true
        }
        if let editor = window?.firstResponder as? NSTextView, editor !== text && editor.isFieldEditor { return false }
        if flags.isEmpty && (event.keyCode == 53 || event.keyCode == 49) {
            if !event.isARepeat { backToList() }
            return true
        }
        return false
    }

    override func layout() {
        super.layout()
        let w = bounds.width, h = bounds.height
        back.frame = NSRect(x:6,y:6,width:28,height:28)
        title.frame = NSRect(x:36,y:11,width:max(0,w-104),height:20)
        external.frame = NSRect(x:w-64,y:6,width:28,height:28)
        more.frame = external.frame.offsetBy(dx:28,dy:0)
        let right = reload.isHidden ? 12 : min(w/2,reload.fittingSize.width+16)
        reload.frame = NSRect(x:w-right,y:34,width:right-6,height:24)
        details.frame = NSRect(x:12,y:38,width:max(0,w-14-right),height:18)
        scroller.frame = NSRect(x:4,y:62,width:max(0,w-8),height:max(0,h-66))
        if let viewer {
            let top:CGFloat = findBar == nil ? 60 : 102
            findBar?.frame = NSRect(x:6,y:60,width:max(0,w-12),height:40)
            viewer.web.frame = NSRect(x:0,y:top,width:w,height:max(0,h-top))
            let openWidth = min(openOther.fittingSize.width+12,w*0.45)
            openOther.frame = NSRect(x:w-right-openWidth,y:35,width:openWidth,height:22)
            incomplete.frame = NSRect(x:12,y:38,width:max(0,w-right-openWidth-16),height:18)
            if mode.superview != nil {
                mode.setFrameOrigin(NSPoint(x:external.frame.minX - mode.frame.width - 6,y:20-mode.frame.height/2))
                title.frame.size.width = max(0,mode.frame.minX-title.frame.minX-5)
            }
        }
        if let photo, let size = photo.image?.size, size.width > 0 {
            let width = original ? size.width : scroller.contentSize.width
            photo.setFrameSize(NSSize(width:width,height:size.height*width/size.width))
        }
        let center = max(116,h*0.5)
        file.frame = NSRect(x:w/2-20,y:center-56,width:40,height:40)
        message.frame = NSRect(x:12,y:center-6,width:w-24,height:40)
        let n = min(w-16,launch.fittingSize.width)
        let m = download.isHidden ? 0 : min(max(0,w-n-24),download.fittingSize.width+6)
        launch.frame = NSRect(x:(w-n-m)/2,y:center+36,width:n,height:26)
        download.frame = NSRect(x:launch.frame.maxX+6,y:center+36,width:max(0,m-6),height:26)
    }
}
