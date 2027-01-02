// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

func label(_ key: String) -> String { NSLocalizedString(key, bundle: .moke, comment: "") }

@MainActor final class SessionRow: NSObject {
    let id: UInt64
    private(set) var hostID: String?
    var shellID: String
    var group: String
    var title: String
    var userTitle = ""
    var automaticTitle = ""
    var phase = "starting"
    var stage = "connecting"
    /// All that was last told of the session, and when.
    var state = Payload() { didSet { told = .now } }
    private(set) var told = ContinuousClock.now
    var attempt: UInt64 = 0
    var question: UInt64 = 0
    var warnings = [String]()
    var waiting = ""
    /// What a mosh session waits for.
    static func waiting(_ state: String, seconds: UInt64) -> String {
        switch state {
        case "first": label("waitingFirst")
        case "server": String(format: label("waitingServer"), seconds)
        case "ack": String(format: label("waitingAck"), seconds)
        case "offline": label("waitingOffline")
        case "unreachable": label("waitingUnreachable")
        default: ""
        }
    }
    var managementAttempt: UInt64 = 0
    func warningSource(_ value: Payload) -> String? {
        let attempt = value.number("attempt")
        guard attempt != 0 else { return nil }
        if value["command"] != nil {
            guard acceptsPrompt(value), managementAttempt == 0 || managementAttempt == attempt else { return nil }
            managementAttempt = attempt
        } else if attempt != self.attempt || restarting { return nil }
        if value["jump"] as? Bool == true {
            guard let gateway else { return nil }
            return label("jumpHost") + " " + gateway.endpointWithPort
        }
        return target?.endpointWithPort
    }
    var upload: Payload?
    var prompt: Payload?
    var telnet: TelnetMenu?
    var control: ControlOffer?
    var openID: UInt64?
    var reason = ""
    var failureDetail = ""
    var retained: Screen?
    var restarting = false
    var editedHost: Payload?
    private var previousHost: Payload?
    var deferred = false
    private(set) var target: Payload?
    var tmux = false
    var remote = RemoteList()
    var destination = ""
    var remoteName = ""
    var paneSample: UInt64 = 0
    var previousAttempt: UInt64 = 0
    var retiredAttempt: UInt64 = 0
    var managing = false
    var disconnecting = false
    var remoteError = ""
    var fallback: String?
    func acceptsPrompt(_ question: Payload) -> Bool {
        if question["command"] != nil {
            if question["ownerAttempt"] == nil {
                return control?.command == question.number("command") && attempt == question.number("attempt")
            }
            return managing && openID == question.number("command") && attempt == question.number("ownerAttempt")
        }
        return attempt == question.number("attempt")
    }
    func samePrompt(_ question: Payload) -> Bool {
        acceptsPrompt(question) && prompt?.number("ask") == question.number("ask") &&
            prompt?.number("attempt") == question.number("attempt") &&
            (prompt?.number("command") == question.number("command") ||
             (question["command"] == nil && control?.command != nil && prompt?.number("command") == control?.command))
    }
    var selecting: Bool { tmux && stage == "selecting" }
    var otherSource: Bool { tmux && (stage == "ready" || selecting) && phase == "ready" }
    var sessionTitle: String {
        let name = selecting ? label("chooseRemote") : title
        let endpoint = state.string("endpoint")
        return endpoint.isEmpty || editedHost != nil ? name : endpoint + " · " + name
    }
    func resolve(_ card: Payload) {
        if restarting, card.isSavedHost, represents(card) {
            previousHost = target
        } else if target != nil && !(attempt == 0 && target?.string("address").isEmpty == true) {
            return
        }
        setTarget(card)
    }

    func finishRetarget(rollback: Bool) {
        if rollback, let previousHost { setTarget(previousHost) }
        previousHost = nil
    }

    private func setTarget(_ card: Payload) {
        target = card
        hostID = card.string("id")
        group = card.hostName.isEmpty ? label("unavailableHost") : card.hostName
        if attempt == 0 && userTitle.isEmpty { title = group }
        tmux = card["tmux"] as? Bool == true
        gateway = card["jump"] as? Payload
    }
    private var gateway: Payload?
    var jump: Bool { state["jump"] as? Bool == true }
    var oldFingerprint: String { state.string("oldFingerprint") }
    var newFingerprint: String { state.string("newFingerprint") }
    var comparison: (Bool, String, String) { (jump, oldFingerprint, newFingerprint) }
    var clearID: UInt64?
    var clearing: Bool { clearID != nil }
    init(_ id: UInt64, host: Payload?, shell: String? = nil) {
        self.id = id
        self.hostID = host?.string("id")
        self.shellID = host == nil ? (shell ?? "") : ""
        self.target = host
        self.tmux = host?["tmux"] as? Bool == true
        self.gateway = host?["jump"] as? Payload
        self.group = host?.hostName ?? label("local")
        self.title = host?.endpoint ?? label("shell")
    }
    var fromConfig: Bool { target?.fromConfig == true }
    func represents(_ card: Payload?) -> Bool {
        guard hostID == card?.string("id"), fromConfig == (card?.fromConfig == true) else { return false }
        return !fromConfig || target?.string("route") == card?.string("route")
    }
    func representsShell(_ id: String) -> Bool {
        guard hostID == nil else { return false }
        return id.isEmpty || shellID == id
    }
    func matches(_ prompt: Payload) -> Bool {
        let via = prompt["jump"] as? Bool == true
        guard let expected = via ? gateway : target else { return !via && target == nil }
        return expected.string("address") == prompt.string("address") &&
            expected.number("port") == prompt.number("port") && expected.string("user") == prompt.string("user")
    }
    var hopName: String {
        if jump { return label("jumpHost") + " · " + (gateway?.endpointWithPort ?? hostError("jumpMissing")) }
        return target?.endpointWithPort ?? title
    }
    /// The second line of its row. Why it has ended is told in its place.
    var line: String {
        guard !deferred, prompt == nil, remoteError.isEmpty else { return detail }
        let words: String
        if stage == "ready" || selecting { words = news }
        else if stage == "disconnected" { words = label(hostID == nil ? "ended" : "disconnected") }
        else { return detail }
        return state.string("detailBefore") + words + state.string("detailAfter")
    }
    var detail: String {
        if deferred { return label("notConnected") }
        if prompt != nil { return label("waitingLogin") }
        if !remoteError.isEmpty { return remoteError }
        switch phase {
        case "ended" where reason != "missing" && reason != "conflict":
            return label(hostID == nil ? "ended" : "disconnected")
        case "failed" where hostID == nil && reason.isEmpty: return label("ended")
        case "failed" where reason == "clearedPin": return label("clearedPin")
        case "failed", "ended": return hostError(reason.isEmpty ? "" : (fromConfig ? "session.config." : "session.") + reason)
        default: return label("connecting")
        }
    }
}

@MainActor final class Sidebar: NSViewController, NSOutlineViewDelegate, NSOutlineViewDataSource {
    @MainActor private final class Group: NSObject {
        let hostID: String?
        var rows = [SessionRow]()
        var visible = [SessionRow]()
        var section: Section?
        let other = Other()
        var title: String {
            if let name = section?.name, !name.isEmpty { return name }
            return rows.first?.group ?? label("unavailableHost")
        }
        var hasOthers: Bool { section.map { $0.source != 0 } == true }
        init(_ id: String?) { self.hostID = id }
    }
    private final class Other: NSObject {
        weak var group: Group?
    }
    private final class Sessions: NSOutlineView {
        var context: ((SessionRow) -> NSMenu)?
        weak var sidebar: Sidebar?

        override func drawBackground(inClipRect clipRect: NSRect) {
            super.drawBackground(inClipRect:clipRect)
            guard Workspace.splits, let sidebar else { return }
            var first = 0
            while first < numberOfRows {
                defer { first += 1 }
                guard let row = item(atRow:first) as? SessionRow,
                      let tab = sidebar.tabs.tab(row.id), tab.views.count > 1 else { continue }
                var last = first
                while last + 1 < numberOfRows, let next = item(atRow:last + 1) as? SessionRow,
                      sidebar.tabs.tab(next.id)?.index == tab.index { last += 1 }
                let box = rect(ofRow:first).union(rect(ofRow:last)).insetBy(dx:3,dy:0)
                first = last
                guard box.intersects(clipRect) else { continue }
                let path = NSBezierPath(roundedRect:box,xRadius:8,yRadius:8)
                NSColor.labelColor.withAlphaComponent(0.045).setFill()
                path.fill()
                NSColor.separatorColor.setStroke()
                path.lineWidth = 1
                path.stroke()
            }
        }
        override func menu(for event: NSEvent) -> NSMenu? {
            let index = row(at: convert(event.locationInWindow, from: nil))
            guard index >= 0, let item = item(atRow: index) as? SessionRow else { return nil }
            return context?(item)
        }
    }
    private final class Cell: NSTableCellView {
        private let title = NSTextField(labelWithString: "")
        private let detail = NSTextField(labelWithString: "")
        private let mark = MarkView()
        private var indents = [NSLayoutConstraint]()
        private var fold: HostButton?
        private var joined = false
        private var foreignIcon: NSImageView?
        private var captions = [String]()

        override func layout() {
            super.layout()
            if !captions.isEmpty { title.fitCaption(captions, width:max(0,mark.frame.minX - title.frame.minX - 4)) }
        }
        init() {
            super.init(frame: .zero)
            title.lineBreakMode = .byTruncatingTail
            detail.font = .systemFont(ofSize: 11)
            detail.textColor = .secondaryLabelColor
            for item in [title, detail, mark] {
                item.translatesAutoresizingMaskIntoConstraints = false
                addSubview(item)
            }
            for text in [title, detail] {
                text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
                let leading = text.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 6)
                indents.append(leading)
                NSLayoutConstraint.activate([leading, text.trailingAnchor.constraint(lessThanOrEqualTo: mark.leadingAnchor, constant: -4)])
            }
            NSLayoutConstraint.activate([
                title.bottomAnchor.constraint(equalTo: centerYAnchor, constant: 1),
                detail.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2),
                mark.centerYAnchor.constraint(equalTo: centerYAnchor),
                mark.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4)
            ])
        }
        required init?(coder: NSCoder) { fatalError() }
        override func draw(_ rect: NSRect) {
            super.draw(rect)
            if joined {
                NSColor.secondaryLabelColor.setFill()
                NSRect(x:9,y:0,width:1,height:bounds.height).fill()
            }
        }
        func show(_ row: SessionRow, in list: Sidebar) {
            let tab = list.tabs.tab(row.id)
            let first = tab?.views.first ?? row.id
            let multiple = (tab?.views.count ?? 0) > 1
            let folded = list.foldedTabs.contains(first)
            joined = multiple && !folded && first != row.id
            needsDisplay = true
            let info = list.details[row.id]
            let foreign = info?["crossHost"] as? Bool == true
            for indent in indents { indent.constant = foreign ? 43 : multiple ? 23 : 6 }
            if foreign {
                let icon = foreignIcon ?? NSImageView()
                if foreignIcon == nil {
                    foreignIcon = icon
                    icon.translatesAutoresizingMaskIntoConstraints = false
                    addSubview(icon)
                    NSLayoutConstraint.activate([icon.leadingAnchor.constraint(equalTo:leadingAnchor,constant:22),
                        icon.centerYAnchor.constraint(equalTo:centerYAnchor),icon.widthAnchor.constraint(equalToConstant:16),
                        icon.heightAnchor.constraint(equalToConstant:16)])
                }
                icon.image = NSImage(systemSymbolName:row.hostID == nil ? "terminal" : "server.rack",accessibilityDescription:nil)
                icon.isHidden = false
            } else { foreignIcon?.isHidden = true }
            if multiple && (first == row.id || folded) {
                let button = fold ?? HostButton("")
                if fold == nil {
                    fold = button
                    button.isBordered = false
                    button.imagePosition = .imageOnly
                    button.translatesAutoresizingMaskIntoConstraints = false
                    addSubview(button)
                    NSLayoutConstraint.activate([button.leadingAnchor.constraint(equalTo: leadingAnchor),
                        button.centerYAnchor.constraint(equalTo: centerYAnchor),button.widthAnchor.constraint(equalToConstant: 20),
                        button.heightAnchor.constraint(equalToConstant: 26)])
                }
                let text = label(folded ? "expandTab" : "collapseTab")
                button.image = NSImage(systemSymbolName:folded ? "chevron.right" : "chevron.down",accessibilityDescription:text)
                button.setAccessibilityLabel(text)
                button.toolTip = text
                button.isHidden = false
                button.invoke = { [weak list] in list?.toggleTab(first) }
            } else { fold?.isHidden = true }
            let kind = info.flatMap { Mark(rawValue:$0.string("mark")) } ?? row.mark
            captions = info?["captions"] as? [String] ?? []
            title.stringValue = captions.first ?? row.sessionTitle
            title.toolTip = captions.isEmpty && row.state.string("endpoint").isEmpty ? nil : title.stringValue
            needsLayout = true
            title.font = .systemFont(ofSize: 13, weight: kind != .none && row.state["bold"] as? Bool == true ? .semibold : .regular)
            title.textColor = row.stage == "disconnected" ? .secondaryLabelColor : .labelColor
            let path = !row.deferred && row.prompt == nil && row.remoteError.isEmpty &&
                (row.stage == "ready" || row.selecting) && row.state["detailPath"] as? Bool == true
            detail.lineBreakMode = path ? .byTruncatingHead : .byTruncatingTail
            detail.stringValue = row.line
            mark.mark = kind
        }
    }
    /// The last line of a host with remote sessions. What is known of them is never cut.
    private final class OtherLine: NSTableCellView {
        private let name = HostButton(label("otherSessions"))
        private let state = HostButton("")
        init(_ open: @escaping (NSView) -> Void) {
            super.init(frame: .zero)
            name.alignment = .left
            name.lineBreakMode = .byTruncatingTail
            name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            name.setContentHuggingPriority(.defaultLow, for: .horizontal)
            // Read together with the name, and one stop for the keyboard with it.
            state.setAccessibilityElement(false)
            state.refusesFirstResponder = true
            state.setContentCompressionResistancePriority(.required, for: .horizontal)
            state.setContentHuggingPriority(.required, for: .horizontal)
            for button in [name, state] {
                button.isBordered = false
                button.font = .systemFont(ofSize: 12)
                button.invoke = { [weak self] in self.map(open) }
                button.translatesAutoresizingMaskIntoConstraints = false
                addSubview(button)
                button.centerYAnchor.constraint(equalTo: centerYAnchor).isActive = true
            }
            NSLayoutConstraint.activate([
                name.leadingAnchor.constraint(equalTo: leadingAnchor),
                name.trailingAnchor.constraint(equalTo: state.leadingAnchor, constant: -4),
                state.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4)
            ])
        }
        required init?(coder: NSCoder) { fatalError() }
        func show(_ section: Section) {
            state.title = section.others
            name.isEnabled = section.opensOthers
            state.isEnabled = section.opensOthers
            let whole = name.title + "  " + section.others
            name.setAccessibilityLabel(whole)
            toolTip = whole
        }
    }
    var tabs = TabList() {
        didSet { if tabs.revision != oldValue.revision { outline.needsDisplay = true } }
    }
    private var foldedTabs = Set<UInt64>()
    private var details = [UInt64:Payload]()
    var rebuild: (() -> Void)?

    func isTabFolded(_ first: UInt64) -> Bool { foldedTabs.contains(first) }

    func toggleTab(_ first: UInt64) {
        if !foldedTabs.insert(first).inserted { foldedTabs.remove(first) }
        rebuild?()
    }

    private var moveRevision: UInt64?
    private var moveLine: NSStackView?
    private var moveTimeout: Task<Void,Never>?
    private let outline = Sessions()
    private var shape = [[ObjectIdentifier]]()
    private weak var shown: SessionRow?
    /// The list keeps the session on show in view until the user scrolls it.
    private var follows = true
    /// Where the part of the list that was in view last begins.
    private var place = NSPoint.zero
    private var read = true
    private var clock: Timer?
    func focusSessions() { view.window?.makeFirstResponder(outline) }
    var rename: ((SessionRow) -> Void)?
    var sessionMenu: ((SessionRow, NSView) -> NSMenu?)?
    @objc private func doubleClick() {
        guard outline.clickedRow >= 0, let row = outline.item(atRow: outline.clickedRow) as? SessionRow else { return }
        rename?(row)
    }
    private let hosts = NSButton()
    private var groups = [Group]()
    private var updating = false
    var choose: ((SessionRow) -> Void)?
    var showHosts: (() -> Void)?
    var otherSessions: ((SessionRow, NSView) -> Void)?
    @objc private func openHosts() { showHosts?() }
    /// The user scrolls it in many ways, and AppKit doesn't tell of all of them.
    @objc private func moved() {
        guard let clip = outline.enclosingScrollView?.contentView else { return }
        // A list that gets shorter takes a view near its end along.
        let kept = clip.constrainBoundsRect(NSRect(origin: place, size: clip.bounds.size)).origin
        if clip.bounds.origin != kept { follows = false }
        place = clip.bounds.origin
    }
    /// Brings the session on show into view.
    func seek() {
        view.layoutSubtreeIfNeeded()
        follows = true
        follow()
    }
    private func follow() {
        guard follows, let index = shown.map({ outline.row(forItem: $0) }), index >= 0 else { return }
        outline.scrollRowToVisible(index)
        // That was not the user.
        follows = true
    }

    override func loadView() {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        let column = NSTableColumn(identifier: .init("session"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.headerView = nil
        outline.style = .inset
        outline.floatsGroupRows = false
        outline.sidebar = self
        outline.target = self
        outline.doubleAction = #selector(doubleClick)
        outline.context = { [weak self] row in
            guard let self else { return NSMenu() }
            return sessionMenu?(row, outline) ?? NSMenu()
        }
        outline.backgroundColor = .clear
        // Keep indentation inside the sidebar when the first group expands.
        outline.autoresizesOutlineColumn = false
        outline.indentationPerLevel = 12
        outline.delegate = self
        outline.dataSource = self
        outline.allowsEmptySelection = true
        outline.setAccessibilityLabel(label("sessions"))
        scroll.documentView = outline
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(self, selector: #selector(moved), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        hosts.title = label("hosts")
        hosts.image = NSImage(systemSymbolName: "server.rack", accessibilityDescription: nil)
        hosts.imagePosition = .imageLeading
        hosts.alignment = .left
        hosts.bezelStyle = .inline
        hosts.font = .systemFont(ofSize: 13, weight: .medium)
        hosts.isBordered = false
        hosts.setButtonType(.momentaryChange)
        hosts.target = self
        hosts.action = #selector(openHosts)
        let columnView = NSStackView(views: [hosts, scroll])
        columnView.orientation = .vertical
        columnView.spacing = 4
        columnView.edgeInsets = NSEdgeInsets(top: 8, left: 0, bottom: 0, right: 0)
        columnView.alignment = .centerX
        hosts.widthAnchor.constraint(equalTo: columnView.widthAnchor, constant: -20).isActive = true
        hosts.heightAnchor.constraint(equalToConstant: 30).isActive = true
        scroll.widthAnchor.constraint(equalTo: columnView.widthAnchor).isActive = true
        view = columnView
    }

    func update(_ rows: [SessionRow], _ sections: [Section], current: SessionRow?, showingHosts: Bool) {
        if let moveRevision, tabs.revision != moveRevision { hideMove() }
        updating = true
        defer { updating = false }
        hosts.isBordered = showingHosts
        hosts.setAccessibilitySelected(showingHosts)
        let previous = groups, before = shape
        groups = []
        func group(_ id: String?) -> Group {
            if let group = groups.first(where: { $0.hostID == id }) { return group }
            let group = previous.first { $0.hostID == id } ?? Group(id)
            group.rows = []
            group.section = nil
            groups.append(group)
            return group
        }
        // A tab belongs to the host of its first pane. A remote session
        // list may also have a heading of its own with no rows below it.
        var placed = [UInt64: Section]()
        for section in sections {
            for view in section.views { placed[view] = section }
        }
        for row in rows {
            if let section = placed[row.id] {
                group(section.host.isEmpty ? nil : section.host).rows.append(row)
            } else {
                group(row.hostID).rows.append(row)
            }
        }
        for section in sections where section.views.isEmpty && section.source != 0 {
            _ = group(section.host)
        }
        for heading in groups { heading.section = sections.first { $0.host == heading.hostID ?? "" } }
        details.removeAll(keepingCapacity:true)
        var hidden = Set<UInt64>()
        if Workspace.splits {
            foldedTabs = foldedTabs.filter { tabs.first($0) == $0 && (tabs.tab($0)?.views.count ?? 0) > 1 }
            let byID = Dictionary(uniqueKeysWithValues:rows.map { ($0.id,$0) })
            for first in rows where tabs.first(first.id) == first.id {
                guard let tab = tabs.tab(first.id), tab.views.count > 1 else { continue }
                let input = tab.views.compactMap { byID[$0]?.captionInput }
                guard input.count == tab.views.count else { continue }
                let answer = nativeAnswer(["ask":"tabRows", "rows":input, "folded":isTabFolded(first.id),
                                           "current":current?.id ?? 0, "zoom":tab.zoom ?? 0],moke_layout)
                guard let display = answer["rows"] as? [Payload], !display.isEmpty else { continue }
                for info in display { details[info.number("view")] = info }
                hidden.formUnion(tab.views.filter { details[$0] == nil })
            }
        }
        for group in groups { group.visible = group.rows.filter { !hidden.contains($0.id) } }
        shape = groups.map { group in
            [ObjectIdentifier(group)] + group.visible.map(ObjectIdentifier.init) + (group.hasOthers ? [ObjectIdentifier(group.other)] : [])
        }
        if shape == before { refresh() } else { outline.reloadData() }
        keepTime()
        // Whoever goes to a session gets to see it. One that is looked at already can be folded away.
        for group in groups where !previous.contains(group) || current !== shown && group.rows.contains(where: { $0 === current }) {
            outline.expandItem(group)
        }
        if current !== shown { follows = true }
        shown = current
        if showingHosts { outline.deselectAll(nil) }
        else if let current {
            let index = outline.row(forItem: current)
            if index >= 0 { outline.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false) }
        }
        follow()
    }

    /// The words and marks of what is there already. Nothing that moves starts anew.
    private func refresh(_ fits: (SessionRow) -> Bool = { _ in true }) {
        for index in 0..<outline.numberOfRows {
            guard let view = outline.view(atColumn: 0, row: index, makeIfNecessary: false) else { continue }
            switch outline.item(atRow: index) {
            case let row as SessionRow: if fits(row) { (view as? Cell)?.show(row, in:self) }
            case let group as Group: (view as? SectionHeader)?.show(group.title, group.rows, folded: !outline.isItemExpanded(group))
            case let other as Other: if let section = other.group?.section { (view as? OtherLine)?.show(section) }
            default: break
            }
        }
    }
    /// The times go on while somebody can read them.
    func keepTime(_ read: Bool) {
        if read && !self.read { refresh(\.ticks) }
        self.read = read
        keepTime()
    }
    var tellsTime: Bool { clock != nil }
    private func keepTime() {
        guard read, groups.contains(where: { $0.rows.contains(where: \.ticks) }) else {
            clock?.invalidate()
            clock = nil
            return
        }
        guard clock == nil else { return }
        clock = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh(\.ticks) }
        }
    }

    var foldedHosts: [String] {
        groups.filter { !outline.isItemExpanded($0) }.map { $0.hostID ?? "" }
    }

    /// Whether the section of a session is folded away.
    func folds(_ row: SessionRow) -> Bool {
        groups.first { $0.rows.contains(row) }.map { !outline.isItemExpanded($0) } ?? false
    }

    /// Where the list of other remote sessions of a host opens.
    func others(of row: SessionRow) -> NSView? {
        guard let group = groups.first(where: { $0.hasOthers && $0.hostID == row.hostID }) else { return nil }
        let index = outline.row(forItem: group.other)
        return index < 0 ? nil : outline.view(atColumn: 0, row: index, makeIfNecessary: true)
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        guard let group = item as? Group else { return groups.count }
        return group.visible.count + (group.hasOthers ? 1 : 0)
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        if let group = item as? Group {
            group.other.group = group
            return index < group.visible.count ? group.visible[index] : group.other
        }
        return groups[index]
    }
    func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool { item is Group }
    func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool { item is SessionRow }
    func outlineView(_ outlineView: NSOutlineView, heightOfRowByItem item: Any) -> CGFloat { item is SessionRow ? 44 : 28 }
    func outlineView(_ outlineView: NSOutlineView, viewFor column: NSTableColumn?, item: Any) -> NSView? {
        if let group = item as? Group {
            let header = SectionHeader()
            header.show(group.title, group.rows, folded: !outline.isItemExpanded(group))
            return header
        }
        if let other = item as? Other {
            let line = OtherLine { [weak self, weak other] line in
                guard let id = other?.group?.section?.source,
                      let source = self?.groups.lazy.flatMap(\.rows).first(where: { $0.id == id }) else { return }
                self?.otherSessions?(source, line)
            }
            if let section = other.group?.section { line.show(section) }
            return line
        }
        guard let row = item as? SessionRow else { return nil }
        let cell = Cell()
        cell.show(row, in:self)
        return cell
    }
    func outlineViewItemDidExpand(_ note: Notification) { refresh() }
    func outlineViewItemDidCollapse(_ note: Notification) {
        refresh()
        // Folding away the session on show is no choice of another one.
        updating = true
        defer { updating = false }
        if let shown, outline.row(forItem: shown) < 0 { outline.deselectAll(nil) }
    }
    func outlineViewSelectionDidChange(_ note: Notification) {
        if !updating, let row = outline.item(atRow: outline.selectedRow) as? SessionRow { choose?(row) }
    }
}

extension Sidebar {
    func dragSource(_ location: NSPoint, hit: NSView) -> SessionRow? {
        guard !(hit is NSButton), hit === outline || hit.isDescendant(of: outline) else { return nil }
        let index = outline.row(at: outline.convert(location,from:nil))
        guard index >= 0, let row = outline.item(atRow:index) as? SessionRow else { return nil }
        return row
    }

    // Return every member, including the original host of a row grouped
    // with a different host. Only visible rows have positions in the list.
    var dragViewport: NSRect? {
        guard let clip = outline.enclosingScrollView?.contentView, !view.isHiddenOrHasHiddenAncestor,
              clip.window != nil, !clip.visibleRect.isEmpty else { return nil }
        return clip.convert(clip.visibleRect,to:nil)
    }

    func draggedRows(_ ids: Set<UInt64>) -> [NSRect] {
        guard let clip = dragViewport else { return [] }
        return groups.flatMap(\.rows).compactMap { row in
            guard ids.contains(row.id) else { return nil }
            let index = outline.row(forItem:row)
            guard index >= 0 else { return nil }
            let box = outline.convert(outline.rect(ofRow:index),to:nil).intersection(clip)
            return box.isEmpty ? nil : box
        }
    }

    func dragMeasurements(scale: CGFloat) -> Payload {
        func span(_ item: Any) -> [Int]? {
            let index = outline.row(forItem:item)
            guard index >= 0 else { return nil }
            let box = outline.convert(outline.rect(ofRow:index),to:nil)
            return [Int((-box.maxY * scale).rounded()),Int((-box.minY * scale).rounded())]
        }
        var headers = [Payload]()
        var members = [Payload]()
        for group in groups {
            if let position = span(group) {
                headers.append(["host":group.hostID ?? "","name":group.title,"header":position,
                                "folded":!outline.isItemExpanded(group)])
            }
            for row in group.rows {
                var value: Payload = ["view":row.id,"host":row.hostID ?? "","name":row.group]
                value["span"] = span(row)
                members.append(value)
            }
        }
        return ["rows":members,"groups":headers,"tabs":tabs.trees]
    }

    @discardableResult
    func dragScroll(_ amount: CGFloat) -> Bool {
        guard let scroll = outline.enclosingScrollView else { return false }
        let clip = scroll.contentView
        let old = clip.bounds.origin
        let next = clip.constrainBoundsRect(clip.bounds.offsetBy(dx:0,dy:amount))
        guard next.origin != old else { return false }
        follows = false
        clip.scroll(to:next.origin)
        scroll.reflectScrolledClipView(clip)
        return true
    }

    func hideMove() {
        moveTimeout?.cancel()
        moveTimeout = nil
        moveLine?.removeFromSuperview()
        moveLine = nil
        moveRevision = nil
    }

    func showMove(_ message:String, revision:UInt64, undo:@escaping () -> Void) {
        hideMove()
        guard let stack = view as? NSStackView, tabs.revision == revision else { return }
        let words = NSTextField(labelWithString:message)
        words.font = .systemFont(ofSize:12)
        words.lineBreakMode = .byTruncatingMiddle
        words.toolTip = message
        words.setContentCompressionResistancePriority(.defaultLow, for:.horizontal)
        let button = HostButton(label("undoMove")) { [weak self] in
            guard let self, tabs.revision == revision else { return }
            hideMove()
            undo()
        }
        button.controlSize = .small
        let row = NSStackView(views:[words,NSView(),button])
        row.alignment = .centerY
        row.edgeInsets = .init(top:5,left:11,bottom:8,right:11)
        stack.addArrangedSubview(row)
        row.widthAnchor.constraint(equalTo:stack.widthAnchor).isActive = true
        moveLine = row
        moveRevision = revision
        NSAccessibility.post(element:words,notification:.valueChanged)
        moveTimeout = Task { [weak self] in
            do { try await Task.sleep(for:.seconds(5)) } catch { return }
            self?.hideMove()
        }
    }
}
