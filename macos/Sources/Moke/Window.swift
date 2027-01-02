// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

@MainActor enum DisplayOptions {
    static var increasedContrast = { NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast }
}

/// Window overlays and terminal views have independent lifetimes.
@MainActor private final class WindowContent: NSView {
    var resized: (() -> Void)?
    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        resized?()
    }
    var appearanceChanged: (() -> Void)?
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        appearanceChanged?()
    }
}

@MainActor final class Workspace: NSObject, NSWindowDelegate, NSToolbarDelegate {
    let window: NSWindow
    let host: Host
    private let transport: TransportWatch
    let sidebar = Sidebar()
    lazy var paneDrag = PaneDrag(self)
    let closed = ClosedTabs()
    let launcher = Launcher()
    let placement = Placement()
    var loadingWindow = false
    var pendingDirectories = [String]()
    var canOperate: Bool { !closing && !checking }
    let split = NSSplitViewController()
    let content = NSViewController()
    let side: NSSplitViewItem
    private(set) var files: FileInspector?
    private var fileSettings: Payload?
    private(set) var placingFiles = false
    private(set) var pane: PaneView
    private(set) var panes: [PaneView]
    private lazy var presentation = PanePresentation()
    var panePresentation: PanePresentation? { panes.count > 1 ? presentation : nil }
    private var paneSettings = Payload()
    private var paper: UInt32 = 0
    private var pendingSplit: (view: UInt64, navigation: UInt64)?
    private var pendingSelection: (view: UInt64, navigation: UInt64)?
    private var waitingForTabs: (() -> Void)?
    let feedback = Notice()
    private var inactive = false
    private(set) var rows = [SessionRow]()
    private(set) var current: SessionRow?
    var sections = [Section]()
    var tabs = TabList()
    /// The window is minimized, hidden, on another desktop or behind others.
    private(set) var covered = false
    private var sideWatch: NSKeyValueObservation?
    private(set) var hostsPage: HostsView?
    private var confirmClose = true
    private var transparent = true
    private(set) var nextView: UInt64 = 0
    private(set) var navigation: UInt64 = 0
    var remotePopup: NSPopover?
    private var prefersSidebar = true
    private var narrow = false
    private var sidebarWidth: CGFloat = 248
    let dividers = PaneDividers(frame: .zero)
    let paneTitles = PaneTitles()
    private let sessionTitle = NSTextField(labelWithString: "")
    private(set) var closing = false
    private(set) var checking = false {
        didSet {
            if checking { dividers.cancel() }
            for view in panes { view.checking = checking }
            if oldValue && !checking {
                files?.closeDecision?.abandon()
                reconcilePanes()
                files?.sheets.next()
            }
        }
    }
    var canRequestQuit: Bool {
        closing || (!checking && window.attachedSheet == nil && hostsPage?.canRequestQuit != false)
    }
    private(set) var endingSession = false

    func sessionWillEnd() {
        endingSession = true
        host.sessionEnding(true)
    }

    func resumeSession() {
        guard endingSession, !closing else { return }
        endingSession = false
        host.sessionEnding(false)
    }

    private var confirmation: NSAlert?
    var card: NSView? { confirmation?.window.contentView ?? (hostsPage == nil ? pane.card : nil) }

    func owner(of view: UInt64) -> PaneView? {
        panes.first { $0.session?.id == view && !$0.paused }
    }

    private func updateNotices() {
        let occupied = pane.feedback.superview != nil && pane.feedback.hasAction
        feedback.isHidden = occupied || confirmation != nil
        for view in panes {
            view.feedback.isHidden = view === pane && !occupied && feedback.superview != nil
        }
    }
    private var stopped: () -> Void
    #if DEBUG
    var awaitingConfirmation: Bool {
        guard let confirmation else { return false }
        return checking && inspection == nil && confirmation.window.sheetParent === window
    }
    var asking: Bool { card != nil }
    func respond(_ yes: Bool) {
        guard let confirmation else { (card as? QuestionPanel)?.respond(yes); return }
        window.endSheet(confirmation.window,returnCode:yes ? .alertFirstButtonReturn : .alertSecondButtonReturn)
    }
    var inspect: ((Payload) -> Void)?
    #endif

    init(host: Host, stopped: @escaping () -> Void) {
        self.host = host
        pane = PaneView(host: host)
        panes = [pane]
        transport = TransportWatch(host)
        self.stopped = stopped
        side = NSSplitViewItem(sidebarWithViewController: sidebar)
        window = SessionWindow(contentRect: NSRect(x: 0, y: 0, width: 1233, height: 564),
                          styleMask: [.titled, .resizable, .closable, .miniaturizable],
                          backing: .buffered, defer: true)
        super.init()
        (window as? SessionWindow)?.owner = self
        window.isReleasedWhenClosed = false
        window.tabbingMode = .disallowed
        window.minSize = NSSize(width: 440, height: 360)
        let area = WindowContent()
        content.view = area
        pane.frame = area.bounds
        if !Self.splits { pane.autoresizingMask = [.width, .height] }
        area.addSubview(pane)
        if Self.splits {
            paneTitles.workspace = self
            dividers.workspace = self
            dividers.isHidden = true
            dividers.frame = area.bounds
            dividers.autoresizingMask = [.width,.height]
            area.addSubview(dividers)
        }
        feedback.install(in: area) { [weak self] in
            guard let self, !pane.paused, pane.session != nil else { return nil }
            return pane.terminal
        }
        feedback.changed = { [weak self] in self?.updateNotices() }
        configure(pane)
        area.resized = { [weak self] in self?.resizePanes() }
        content.view.wantsLayer = true
        split.splitView.isVertical = true
        side.minimumThickness = 200
        side.maximumThickness = 360
        side.canCollapse = true
        side.allowsFullHeightLayout = true
        split.addSplitViewItem(side)
        split.addSplitViewItem(NSSplitViewItem(viewController: content))
        if Self.splits { paneTitles.install(in:window, above:split) }
        else { window.contentViewController = split }
        window.titleVisibility = .hidden
        sessionTitle.font = .systemFont(ofSize: 13, weight: .semibold)
        sessionTitle.lineBreakMode = .byTruncatingTail
        window.toolbarStyle = .unifiedCompact
        launcher.workspace = self
        // AppKit mirrors insertions across toolbars with the same identifier.
        // The host and file buttons belong to this window alone.
        let toolbar = NSToolbar(identifier: "sessions-\(UUID().uuidString)")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window.toolbar = toolbar
        let extra = Self.splits ? window.frame.height - window.contentLayoutRect.height : 0
        let grid = GridMetrics(scale:window.backingScaleFactor)
        window.setContentSize(NSSize(width:248 + split.splitView.dividerThickness + 120 * grid.width + 2 * grid.inset,
                                     height:extra + 30 * grid.height + 2 * grid.inset))
        window.contentView?.layoutSubtreeIfNeeded()
        split.splitView.setPosition(248, ofDividerAt: 0)
        window.center()
        window.delegate = self
        area.appearanceChanged = { [weak self] in self?.refreshAppearance() }
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(refreshAppearance),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        refreshAppearance()
        closed.install(self)
        sidebar.sessionMenu = { [weak self] row, anchor in self?.sessionMenu(row, anchor: anchor) }
        host.programCopy.visibility(window,host,active:window.isKeyWindow,covered:covered)
        // The divider can hide the list, too.
        sideWatch = side.observe(\.isCollapsed) { [weak self] _, _ in
            MainActor.assumeIsolated {
                self?.syncHostButton()
                self?.closed.layout()
                self?.showNews()
                if self?.side.isCollapsed == false { self?.sidebar.seek() }
            }
        }
        sidebar.otherSessions = { [weak self] row, anchor in self?.showOthers(row, anchor) }
        sidebar.showHosts = { [weak self] in self?.connect() }
        sidebar.rename = { [weak self] row in self?.editTitle(row) }
        sidebar.rebuild = { [weak self] in self?.updateSidebar() }
        sidebar.choose = { [weak self] row in self?.select(row) }
        host.event = { [weak self] in self?.handle($0) }
        host.send(["op":"info"]) { [weak self] reply in
            guard let self, !closing, reply.data["files"] as? Bool == true else { return }
            let panel = FileInspector(self)
            files = panel
            toolbar.insertItem(withItemIdentifier:.init("files"),at:toolbar.items.count)
            if let fileSettings { restoreFiles(fileSettings) }
            panel.select(current)
        }
        host.receive = { [weak self] screen in
            guard let self, !closing, let target = owner(of: screen.frame.view) else { return }
            let before = target.terminal.image?.frame.background
            target.receive(screen)
            if Self.splits, before != target.terminal.image?.frame.background { paneTitles.refreshPaper(screen.frame.view) }
            if target.session === current { feedback.position() }
        }
        host.failed = { [weak self] in self?.report("window", "host") }
        host.stopped = { [weak self] in
            guard let self else { return }
            self.retire()
            for view in panes { view.finish() }
            window.delegate = nil
            window.close()
            self.stopped()
        }
    }

    private func configure(_ pane: PaneView) {
        pane.feedback.changed = { [weak self] in self?.updateNotices() }
        pane.requestClose = { [weak self] row in self?.closeSession(row) }
        pane.showHosts = { [weak self] row in self?.presentHosts(editing: row) }
        pane.updateHeader = { [weak self] in self?.updateSidebar() }
        pane.restorePageFocus = { [weak self] in self?.restorePageFocus() }
        pane.retry = { [weak self] row, alternative in
            guard let self, self.current === row else { return }
            self.restart(alternative: alternative)
        }
        pane.changeDefault = { [weak self] in self?.launcher.changeDefault?() }
        pane.sessionMenu = { [weak self] menu, row, anchor in self?.addSessionActions(to: menu, row: row, anchor: anchor) }
        pane.remoteAction = { [weak self] picker, action, generation in self?.chooseRemote(picker,action,generation) }
        pane.reportIssue = { [weak self] place, code, row in self?.report(place, code, about: row) }
    }

    private var defaultShell: NSObject?
    private var schemes = (dark: "default", light: "default_light")

    func applySettings(_ data: Payload) {
        placement.restore(self, data)
        let theme = data.string("theme")
        NSApp.appearance = theme == "light" ? NSAppearance(named: .aqua) :
                           theme == "dark" ? NSAppearance(named: .darkAqua) : nil
        window.appearance = NSApp.appearance
        paneSettings = data.filter { ["copyOnSelect","rightClickPaste","font"].contains($0.key) }
        for view in panes { view.applySettings(data) }
        resizePanes()
        confirmClose = data["confirmClose"] as? Bool != false
        transparent = data["transparent"] as? Bool != false
        schemes = (data.string("schemeDark"), data.string("schemeLight"))
        launcher.refresh()
        let selected = data["defaultShell"] as? NSObject
        if selected != defaultShell {
            defaultShell = selected
            hostsPage?.refreshSource()
        }
        refreshAppearance()
        updateSidebarWidth()
    }

    @objc private func refreshAppearance() {
        guard !closing else { return }
        let dark = window.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let system = NSWorkspace.shared
        host.appearance(dark: dark, high: DisplayOptions.increasedContrast())
        if Self.splits {
            dividers.needsDisplay = true
            paneTitles.update(current.flatMap { layout(for:$0) })
        }
        let clear = transparent && !system.accessibilityDisplayShouldReduceTransparency
        sidebar.view.wantsLayer = true
        window.effectiveAppearance.performAsCurrentDrawingAppearance {
            sidebar.view.layer?.backgroundColor = clear ? nil : NSColor.windowBackgroundColor.cgColor
        }
        // A terminal without a picture looks like an empty one, and not black in a light window.
        var palette = [UInt32](repeating: 0, count: 18)
        _ = moke_palette(dark ? schemes.dark : schemes.light, "", &palette)
        content.view.layer?.backgroundColor = color(palette[17]).cgColor
        feedback.refresh(paper: palette[17])
        paper = palette[17]
        files?.preview.appearance(dark:dark,paper:paper,size:pane.terminal.grid.points)
        for view in panes { view.feedback.refresh(paper: paper) }
    }

    func installTabs(_ entries: [Payload], active: Int) {
        rows = entries.map { restoredRow($0) }
        nextView = rows.map(\.id).max() ?? 0
        let selected = rows[rows.indices.contains(active) ? active : 0]
        if Self.splits && tabs.revision == nil {
            loadingWindow = true
            waitingForTabs = { [weak self] in
                guard let self, !closing else { return }
                loadingWindow = false
                startRestored(entries, selected: selected)
                openPendingDirectories()
            }
        } else { startRestored(entries, selected: selected) }
    }

    private func startRestored(_ entries: [Payload], selected: SessionRow) {
        for (entry,row) in zip(entries,rows) where entry["start"] as? Bool == true {
            row.deferred = true
        }
        select(selected)
        // The host plan starts local shells even in background tabs. Give
        // each its own rectangle without taking the keyboard or showing it.
        for (entry,row) in zip(entries,rows) where entry["start"] as? Bool == true && row.deferred {
            var rect = content.view.bounds
            if Self.splits, let tab = tabs.tab(row.id), tab.views.count > 1 {
                let layout = measured(tab, includeCovered: tabs.visible(row.id) != row.id)
                if let slot = layout.frames[row.id] { rect = layout.terminal(slot) }
            }
            pane.prepare(row, in:rect) { resume(row) }
        }
    }

    private func resume(_ row: SessionRow) {
        row.deferred = false
        row.restarting = true
        row.phase = "starting"
        row.stage = "connecting"
        submit(["op":"restart","view":row.id],row:row)
    }

    @objc func newShell() { open(nil) }
    func open(_ target: Payload?, duplicate: SessionRow? = nil, shell: String? = nil, clean: Bool = false, local: Bool = false, directory: String? = nil, split: Payload? = nil) {
        guard !closing, !checking, !loadingWindow else { return }
        if hostsPage?.deferLeaving(then: { [weak self] in
            self?.open(target, duplicate: duplicate, shell: shell, clean: clean, local: local, directory: directory)
        }) == true { return }
        if let target, target.fromConfig && (!target.isConfigHost || target.string("mode") != "native") { return }
        let previous = current
        if split != nil && pendingSplit != nil { return }
        let row = newRow(host: target, shell: shell ?? duplicate?.shellID)
        var command: Payload = ["op":"open", "view":row.id]
        if let split {
            pendingSplit = (row.id, navigation)
            command["split"] = split
        } else { select(row) }
        if let duplicate {
            command["duplicate"] = duplicate.id
            command["sourceAttempt"] = duplicate.attempt
        } else {
            if let target { command["host"] = target.reference }
            else if let shell, !shell.isEmpty { command["shell"] = shell; command["clean"] = clean }
            if let previous {
                command["after"] = previous.id
                command["sourceAttempt"] = previous.attempt
            }
        }
        if local { command["local"] = true }
        if let directory { command["directory"] = directory }
        submit(command, row: row, previous: previous)
    }

    func reconnect() { restart(alternative: nil) }
    private func restart(alternative: String?) {
        guard let row = current, row.stage == "disconnected",
              row.openID == nil, !row.clearing, hostsPage == nil, !closing, !checking else { return }
        // What it said last stays until the next one can be used.
        pane.retainFrame(for: row)
        row.restarting = true
        row.phase = "starting"
        row.stage = "connecting"
        row.prompt = nil
        dismiss()
        updateSidebar()
        var command: Payload = ["op":"restart", "view":row.id]
        if let edited = row.editedHost {
            command["host"] = edited
            command["attempt"] = row.attempt
            row.editedHost = nil
        } else if let alternative {
            command[alternative == "shell" ? "useShell" : "useSsh"] = true
            command["attempt"] = row.attempt
        }
        submit(command, row: row)
    }

    private func submit(_ command: Payload, row: SessionRow, previous: SessionRow? = nil) {
        let origin = navigation
        row.openID = host.send(command) { [weak self, weak row] result in
            guard let self, let row, !self.closing, self.rows.contains(row),
                  row.openID == result.number("id") else { return }
            row.openID = nil
            if !result.ok {
                if self.pendingSplit?.view == row.id && self.tabs.tab(row.id) == nil {
                    self.pendingSplit = nil
                    self.rows.removeAll { $0 === row }
                    self.updateSidebar()
                    self.report("launch", result.string("code"))
                } else { self.connectionFailed(row, result.string("code")) }
            } else if let actual = self.rows.first(where: { $0.id == result.data.number("view") && $0.hostID == row.hostID }),
                    actual !== row, self.current === row, self.navigation == origin {
                self.select(actual)
            } else if row.selecting && self.current === row { self.pane.showState(row) }
        }
        if row.openID != nil {
            // A newly selected pane can show its progress before it has a command to cancel.
            owner(of: row.id)?.showStatus()
        } else {
            if pendingSplit?.view == row.id { pendingSplit = nil }
            if row.restarting {
                connectionFailed(row, "busy")
            } else {
                rows.removeAll { $0 === row }
                current = previous
                if let previous { select(previous) } else { connect() }
                feedback.show(hostError("launch.busy"))
            }
        }
    }

    func connectionFailed(_ row: SessionRow, _ reason: String) {
        row.restarting = false
        row.reason = reason
        row.phase = "failed"
        row.stage = "disconnected"
        row.prompt = nil
        let view = panes.first { $0.session === row }
        view?.discardObsoletePrompt(for: row)
        updateSidebar()
        if row.hostID == nil && row.retained != nil {
            row.retained = nil
            view?.rebind()
        }
        if let view, hostsPage == nil && !checking {
            view.enableInput()
            view.showState(row)
        }
    }

    func select(_ requested: SessionRow) {
        let visible = tabs.visible(requested.id)
        let row = Self.splits ? requested : (rows.first { $0.id == visible } ?? requested)
        guard !checking, !closing, rows.contains(row) else { return }
        if hostsPage?.deferLeaving(cancelled: { [weak self] in self?.updateSidebar() }, then: { [weak self, weak row] in
            if let row { self?.select(row) }
        }) == true { return }
        navigation &+= 1
        remotePopup?.close()
        remotePopup = nil
        hostsPage?.retire()
        hostsPage = nil
        withdrawConfirmation()
        feedback.dismiss()
        if Self.splits && visible != row.id {
            // Do not deliver a key to the old pane while zoom is moving.
            for view in panes { view.pause() }
            editLayout("zoom", row, ["enabled":true])
            return
        }
        current = row
        if Self.splits {
            showPanes(row, focus: true)
            updateSidebar()
            return
        }
        pane.bind(row)
        feedback.position()
        if row.deferred {
            resume(row)
            pane.showStatus()
        }
        updateSidebar()
        if pane.card == nil { pane.showState(row) }
        pane.showFallback(row)
    }

    func reconcilePanes() {
        guard Self.splits, canOperate, hostsPage == nil else { return }
        if let next = pendingSelection, tabs.tab(next.view) != nil {
            pendingSelection = nil
            if next.navigation == navigation, let row = rows.first(where: { $0.id == next.view }) {
                select(row)
                return
            }
        }
        guard let current, tabs.tab(current.id) != nil else { return }
        let id = tabs.visible(current.id)
        if id != current.id, let front = rows.first(where: { $0.id == id }) { select(front) }
        else { showPanes(current, focus: false); updateSidebar() }
    }

    private func resizePanes() {
        guard Self.splits, !closing, hostsPage == nil, let current else { return }
        let layout = layout(for: current)
        for view in panes {
            if let id = view.session?.id, let rect = layout?.frames[id], let layout {
                view.frame = layout.terminal(rect)
            } else if layout == nil { view.frame = content.view.bounds }
            view.resize()
        }
        feedback.position()
        dividers.update(layout)
        paneTitles.update(layout)
    }

    private func showPanes(_ row: SessionRow, focus: Bool) {
        let layout = layout(for: row)
        let ids = layout == nil ? [row.id] : tabs.tab(row.id)?.views ?? []
        let visible = ids.compactMap { id -> SessionRow? in
            guard layout == nil || layout?.frames[id] != nil else { return nil }
            return rows.first { $0.id == id }
        }
        guard visible.contains(row) else { return }
        let keep = panes.filter { view in visible.contains { $0 === view.session } }
        var spare = panes.filter { !keep.contains($0) }
        for view in spare { view.detach() }
        for view in keep where view.session !== row { view.makeCurrent(false) }
        var matches = [(SessionRow, PaneView)]()
        for item in visible {
            let view: PaneView
            if let existing = keep.first(where: { $0.session === item }) {
                view = existing
            } else if let reuse = spare.popLast() {
                view = reuse
            } else {
                view = PaneView(host: host)
                configure(view)
                view.applySettings(paneSettings)
                view.feedback.refresh(paper: paper)
                view.setFocus(!inactive)
                content.view.addSubview(view, positioned: .below, relativeTo: nil)
            }
            matches.append((item, view))
            if item === row { pane = view }
        }
        for view in spare { view.finish(); view.removeFromSuperview() }
        panes = matches.map { $0.1 }
        for (item, view) in matches {
            if let layout, let slot = layout.frames[item.id] { view.frame = layout.terminal(slot) }
            else { view.frame = content.view.bounds }
            view.makeCurrent(item === row)
            let bind = view.session !== item || view.paused
            if bind { view.bind(item) }
            if item.deferred { resume(item); view.showStatus() }
            if bind && view.card == nil { view.showState(item) }
            view.showFallback(item)
            view.resize()
        }
        dividers.update(layout)
        if focus {
            pane.focusTerminal()
            if window.isKeyWindow, let name = paneName(row) {
                NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                                     userInfo: [.announcement:name, .priority:NSAccessibilityPriorityLevel.medium.rawValue])
            }
        }
        feedback.position()
        updateNotices()
    }

    /// Behind the one it was opened from, until the host says where it stands.
    func newRow(host: Payload?, shell: String? = nil) -> SessionRow {
        nextView += 1
        let row = SessionRow(nextView, host: host, shell: shell)
        rows.insert(row, at: current.flatMap(rows.firstIndex(of:)).map { $0 + 1 } ?? rows.count)
        return row
    }

    func discardUnopened(_ row: SessionRow, previous: SessionRow?) {
        let next = neighbor(of: row)
        rows.removeAll { $0 === row }
        guard current === row else { return }
        if let previous, rows.contains(previous) { select(previous) }
        else if let next { select(next) }
        else { finish() }
    }

    func order(_ views: [UInt64]) {
        var rest = views.compactMap { id in rows.first { $0.id == id } }
        for (index, row) in rows.enumerated() where !rest.contains(row) {
            let before = rows[..<index].last { $0.hostID == row.hostID }
            rest.insert(row, at: before.flatMap(rest.firstIndex(of:)).map { $0 + 1 } ?? rest.count)
        }
        rows = rest
    }
    func paneName(_ row: SessionRow) -> String? {
        guard let tab = tabs.tab(row.id), tab.views.count > 1, let index = tab.views.firstIndex(of: row.id) else { return nil }
        return String(format: label("panePosition"), row.sessionTitle, row.group, index + 1, tab.views.count)
    }

    func updateSidebar() {
        if let files {
            files.select(current)
            arrangeFiles(measured:false)
        }
        let title = Self.splits ? current?.paneCaption : current?.sessionTitle
        window.title = hostsPage != nil ? label("hosts") : title ?? label("app")
        sessionTitle.stringValue = window.title
        if Self.splits {
            for view in panes {
                if let row = view.session { view.terminal.setAccessibilityLabel(paneName(row) ?? row.sessionTitle) }
            }
            paneTitles.update(current.flatMap { layout(for:$0) })
            paneDrag.changed()
            sidebar.tabs = tabs
        }
        sidebar.update(rows, sections, current: current, showingHosts: hostsPage != nil)
        showNews()
        hostsPage?.update(rows)
    }
    private func handle(_ message: Payload) {
        #if DEBUG
        defer { inspect?(message) }
        #endif
        if message.string("event") == "backupRefresh" {
            launcher.refresh()
            if !closing { hostsPage?.refreshSource() }
            return
        }
        if message.string("event") == "recentChanged" { launcher.refresh(); return }
        if message.string("event") == "configChanged" {
            launcher.refresh()
            if !inactive && !checking && !closing { hostsPage?.refreshSource() }
            return
        }
        if message.string("event") == "tabs" {
            guard !closing, let value = message["value"] as? Payload, tabs.receive(value), Self.splits else { return }
            if let restore = waitingForTabs {
                waitingForTabs = nil
                restore()
            } else if let pending = pendingSplit, tabs.tab(pending.view) != nil {
                pendingSplit = nil
                if navigation == pending.navigation, let row = rows.first(where: { $0.id == pending.view }), canOperate {
                    select(row)
                } else { reconcilePanes() }
            } else { reconcilePanes() }
            return
        }
        if message.string("event") == "sections" {
            if !closing { arrange(message["value"]) }
            return
        }
        if message.string("event") == "storage" { report("storage","layoutWrite"); return }
        let view = message.number("view")
        if message.string("event") == "upload" {
            guard !closing, let row = rows.first(where: { $0.id == view }) ?? closed.row(view) else { return }
            let data = message["value"] as? Payload ?? [:]
            row.upload = data.string("state") == "closed" ? nil : data
            owner(of: row.id)?.enableInput()
            return
        }
        if message.string("event") == "pasteConfirm" {
            guard !closing, let data = message["value"] as? Payload else { return }
            let target = owner(of: view)
            if data["closed"] as? Bool == true {
                target?.withdrawPaste(data.number("token"))
            } else {
                let answer = PasteAnswer(host, view: view, token: data.number("token"))
                if let target, target === pane, !checking { target.confirmPaste(data, answer) }
                else { answer.give(false) }
            }
            return
        }
        if message.string("event") == "exit", closed.take(view) != nil { return }
        if message.string("event") == "reopened", let (index, row) = closed.take(view) {
            rows.insert(row, at: min(index, rows.count))
            if Self.splits && hostsPage == nil {
                // The reopened event can precede the new tree. Never bind
                // the restored pane as a full-window session in between.
                pendingSelection = (row.id, navigation)
                if tabs.tab(view) != nil { reconcilePanes() }
            } else if !checking && hostsPage == nil { select(row) }
            else { updateSidebar() }
            return
        }
        guard !closing, let row = rows.first(where: { $0.id == view }) else { return }
        let value = message["value"] as? Payload ?? [:]
        let target = owner(of: row.id)
        switch message.string("event") {
        case "resolvedHost":
            row.resolve(value)
            target?.terminal.setAccessibilityLabel(row.sessionTitle)
        case "fallback":
            let key = value["remote"] as? Bool == true ? "hostMissing" : "shellMissing"
            let missing = value.string("missing")
            row.fallback = missing.isEmpty ? String(format: label(key), value.string("name")) :
                String(format: label(key + "Named"), missing, value.string("name"))
        case "session":
            guard let change = row.apply(value) else { return }
            if row.tmux, let popup = remotePopup?.contentViewController?.view as? RemotePicker, popup.source === row {
                if popup.attempt == row.attempt && row.otherSource { popup.update() }
                else { remotePopup?.close() }
            }
            target?.refresh(row, change)
            panes.first { $0.session === row }?.discardObsoletePrompt(for: row)
        case "exit", "hidden":
            if message.string("event") == "hidden", let index = rows.firstIndex(of: row) {
                row.disconnecting = false
                if row.prompt?["command"] != nil { row.prompt = nil }
                closed.hide(row, at: index)
            }
            if let picker = remotePopup?.contentViewController?.view as? RemotePicker, picker.source === row { remotePopup?.close() }
            if pendingSplit?.view == view { pendingSplit = nil }
            if pendingSelection?.view == view { pendingSelection = nil }
            panes.first { $0.session === row }?.detach()
            let next = neighbor(of: row, change: value)
            rows.removeAll { $0 === row }
            if current === row {
                current = nil
                if hostsPage != nil {
                    current = next
                } else if let next {
                    // A pending inspection and its confirmation belong to
                    // the departed row. Neither may close its replacement.
                    let interrupted = checking
                    inspection = nil
                    checking = false
                    if Self.splits && tabs.visible(next.id) == view {
                        // The removal arrived before the snapshot clearing zoom.
                        // Keep the successor but do not zoom it in the old tree.
                        current = next
                        pendingSelection = (next.id, navigation)
                    } else {
                        select(next)
                    }
                    if interrupted { cancelledQuit?() }
                } else { finish() }
            }
        case "error":
            report(terminal: message.string("code"), about: row)
        case "controlRequired", "trustNotSaved", "passwordNotSaved", "ask", "manageAsk", "dismiss", "manageDismiss":
            sessionEvent(message.string("event"), value: value, row: row, target: target)
            panes.first { $0.session === row }?.discardObsoletePrompt(for: row)
            return
        default:
            target?.receive(message)
            return
        }
        updateSidebar()
        target?.showStatus()
    }

    func rename(_ row: SessionRow, title: String) {
        guard !closing, !checking, rows.contains(row), row.attempt > 0 else { return }
        host.send(["op":"rename", "view":row.id, "attempt":row.attempt, "title":title]) { [weak self] reply in
            if !reply.ok { self?.report("terminal", reply.string("code"), about: row) }
        }
    }
    private func editTitle(_ row: SessionRow) {
        guard !checking, !closing, rows.contains(row), row.attempt > 0, window.attachedSheet == nil else { return }
        let attempt = row.attempt
        let panel = NSAlert()
        panel.messageText = label("editTitle")
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 288, height: 24))
        field.stringValue = row.userTitle
        // The name of a remote session stays in front of what is typed here.
        field.placeholderString = [row.automaticTitle, row.remoteName].first { !$0.isEmpty } ?? label("automaticTitle")
        panel.accessoryView = field
        panel.addButton(withTitle: label("save"))
        panel.addButton(withTitle: label("cancel"))
        panel.window.initialFirstResponder = field
        panel.beginSheetModal(for: window) { [weak self, weak row] answer in
            guard let self, let row, row.attempt == attempt, answer == .alertFirstButtonReturn else { return }
            self.rename(row, title: field.stringValue)
        }
    }

    @objc func nextSession() {
        guard let row = current, let index = rows.firstIndex(of: row), rows.count > 1 else { return }
        select(rows[(index + 1) % rows.count])
    }
    @objc func toggleSidebar() {
        guard !checking else { return }
        side.isCollapsed.toggle()
        if !narrow { prefersSidebar = !side.isCollapsed }
        if files?.visible == true { arrangeFiles(measured:false) }
        placement.changed()
    }
    func restoreSidebar(_ data: Payload) {
        fileSettings = data.filter { $0.key == "filesOpen" || $0.key == "filesWidth" }
        restoreFiles(data)
        sidebarWidth = min(360, max(200, (data["sidebarWidth"] as? NSNumber)?.doubleValue ?? 248))
        prefersSidebar = data["collapsed"] as? Bool != true
        split.splitView.setPosition(sidebarWidth, ofDividerAt: 0)
        side.isCollapsed = narrow || !prefersSidebar
        closed.layout()
    }

    func sidebarSettings() -> Payload {
        if !narrow { prefersSidebar = !side.isCollapsed }
        if !side.isCollapsed && !narrow { sidebarWidth = min(360,max(200,sidebar.view.bounds.width)) }
        var data: Payload = ["sidebarWidth": Int(sidebarWidth.rounded()), "collapsed": !prefersSidebar]
        if let files {
            data["filesOpen"] = files.shown
            data["filesWidth"] = Int(files.width.rounded())
        }
        return data
    }

    func window(_ window: NSWindow, willUseFullScreenPresentationOptions proposedOptions: NSApplication.PresentationOptions) -> NSApplication.PresentationOptions {
        proposedOptions.union([.fullScreen, .autoHideToolbar])
    }
    func windowDidEnterFullScreen(_ notification: Notification) {
        paneTitles.fullScreen = true
        resizePanes()
    }
    func windowDidExitFullScreen(_ notification: Notification) {
        paneTitles.fullScreen = false
        resizePanes()
    }

    func windowDidChangeBackingProperties(_ note: Notification) {
        resizePanes()
    }
    func windowDidMove(_ note: Notification) { placement.changed() }
    func windowDidResize(_ note: Notification) {
        if files == nil { updateSidebarWidth() } else { arrangeFiles() }
        for view in panes { view.resize() }
        feedback.position()
        placement.changed()
    }
    private func updateSidebarWidth() {
        if !side.isCollapsed { sidebarWidth = max(200, sidebar.view.bounds.width) }
        let width = sidebarWidth
        let panelWidth: CGFloat = files?.visible == true ? (files?.width ?? 0) + 1 : 0
        let compact = split.view.bounds.width - width - 1 - panelWidth < pane.preferredWidth
        if compact != narrow {
            narrow = compact
            side.isCollapsed = narrow || !prefersSidebar
        }
    }
    private func restoreFiles(_ data: Payload) {
        guard let files else { return }
        files.width = min(560,max(280,CGFloat((data["filesWidth"] as? NSNumber)?.doubleValue ?? 340)))
        files.setShown(data["filesOpen"] as? Bool == true)
        fileSettings = nil
    }
    @objc func toggleFiles() { files?.toggle(keyboard:false) }
    func arrangeFiles(measured: Bool = true) {
        guard let files,!placingFiles else { return }
        placingFiles = true
        defer { placingFiles = false }
        if measured || files.visible != files.arranged { updateSidebarWidth() }
        files.arranged = files.visible
        let smallest = 40 * pane.terminal.grid.width + 2 * pane.terminal.grid.inset
        if files.visible { split.splitView.layoutSubtreeIfNeeded() }
        let list = side.isCollapsed ? 0 : max(side.minimumThickness,sidebar.view.bounds.width) + split.splitView.dividerThickness
        files.layoutPanel(overlay:split.view.bounds.width - list - files.width - 1 < smallest)
        if let item = window.toolbar?.items.first(where:{ $0.itemIdentifier.rawValue == "files" }) {
            if let button = item.view as? NSButton {
                button.state = files.visible ? .on : .off
                button.contentTintColor = files.visible ? .controlAccentColor : nil
                button.isEnabled = hostsPage == nil && current != nil
            }
        }
    }
    func windowDidMiniaturize(_ note:Notification) { files?.sync() }
    func windowDidDeminiaturize(_ note:Notification) { files?.sync() }
    func windowDidResignKey(_ note: Notification) {
        dividers.cancel()
        if Self.splits { paneDrag.cancel() }
        inactive = true
        paneTitles.setActive(false)
        host.programCopy.visibility(window,host,active:false,covered:covered)
        for view in panes { view.setFocus(false) }
    }
    func windowDidBecomeKey(_ note: Notification) {
        inactive = false
        paneTitles.setActive(true)
        host.programCopy.visibility(window,host,active:true,covered:covered)
        for view in panes { view.setFocus(true) }
        if !checking && !closing { hostsPage?.refreshSource() }
    }
    func windowDidChangeOcclusionState(_ note: Notification) {
        let shown = window.occlusionState.contains(.visible)
        // One that was never shown is not covered either.
        guard !closing, shown || window.isVisible || window.isMiniaturized || NSApp.isHidden else { return }
        covered = !shown
        host.programCopy.visibility(window,host,active:window.isKeyWindow,covered:covered)
        showNews()
    }

    @objc func connect() { presentHosts(editing: nil) }

    private func presentHosts(editing source: SessionRow?) {
        guard !checking && !closing else { return }
        if hostsPage != nil { updateSidebar(); return }
        navigation &+= 1
        remotePopup?.close()
        remotePopup = nil
        feedback.leave()
        dividers.update(nil)
        for view in panes { view.pause() }
        let page = HostsView(host: host)
        page.launcher = launcher
        page.frame = content.view.bounds
        page.autoresizingMask = [.width, .height]
        page.open = { [weak self, weak page] card in
            guard let self, let page, self.hostsPage === page else { return }
            self.open(card, local: card == nil)
        }
        page.openShell = { [weak self, weak page] shell in
            guard let self, let page, self.hostsPage === page else { return }
            self.open(nil, shell: shell, local: true)
        }
        page.back = { [weak self, weak page] in
            guard let self, let page, self.hostsPage === page else { return }
            if let current = self.current { self.select(current) }
            else { self.newShell() }
        }
        hostsPage = page
        content.view.addSubview(page)
        updateSidebar()
        if let source {
            let attempt = source.attempt
            page.returnToSession = { [weak self, weak page, weak source] saved in
                guard let self, let page, self.hostsPage === page else { return }
                guard let source, self.rows.contains(source) else { page.back?(); return }
                if let saved, source.attempt == attempt, source.stage == "disconnected",
                   saved.isSavedHost, source.represents(saved) {
                    source.editedHost = saved.reference
                    self.launcher.refresh()
                }
                self.select(source)
            }
        }
        page.reload(source?.hostID.map(HostsView.Destination.edit))
    }

    @objc func showFind() { pane.openFind() }

    private func restorePageFocus() {
        if !checking && !closing && hostsPage == nil { pane.focusTerminal() }
    }

    // Closing a tab or the entire window is a window decision.
    func confirm(_ title: String, detail: String, confirm: String,
                         accept: @escaping () -> Void, reject: @escaping () -> Void) {
        guard window.attachedSheet == nil else { reject(); return }
        if !pane.paused {
            pane.dismiss()
            pane.refusePaste()
            pane.feedback.connection(nil)
        }
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        let close = alert.addButton(withTitle:confirm)
        let cancel = alert.addButton(withTitle:label("cancel"))
        close.hasDestructiveAction = true
        close.keyEquivalent = ""
        cancel.keyEquivalent = "\r"
        alert.window.initialFirstResponder = cancel
        #if DEBUG
        if !window.isVisible { alert.window.animationBehavior = .none }
        #endif
        confirmation = alert
        updateNotices()
        alert.beginSheetModal(for:window) { [weak self,weak alert] result in
            guard let self, let alert, confirmation === alert else { return }
            confirmation = nil
            updateNotices()
            if result == .alertFirstButtonReturn { accept() }
            else { reject() }
        }
        // AppKit has now installed the default button for Return.
        cancel.keyEquivalent = "\u{1b}"
    }

    // Retiring the window or losing the session invalidates the reply
    // before AppKit can deliver it to a later close request.
    private func withdrawConfirmation() {
        guard let alert = confirmation else { return }
        confirmation = nil
        if alert.window.sheetParent === window { window.endSheet(alert.window,returnCode:.cancel) }
        updateNotices()
    }

    private func dismiss() {
        withdrawConfirmation()
        updateNotices()
        if !pane.paused { pane.dismiss() }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        requestClose()
        return false
    }
    @objc func closeCurrent() {
        if let hostsPage { hostsPage.back?() }
        else if let row = current { closeSession(row) }
    }

    func closeSession(_ row: SessionRow, force: Bool = false) {
        guard canOperate, rows.contains(row), !row.disconnecting else { return }
        if row.tmux {
            if let id = row.openID {
                host.cancel(id)
                if row.control?.command != id { return }
            }
            if row.destination == "pending" || row.attempt == 0 {
                if force { requestClose(target: row, force: true) }
                else { sendClose(row, requireUndo: rows.count > 1) }
            } else { disconnect(row, force: force) }
        } else { requestClose(target: row, force: force) }
    }

    var cancelledQuit: (() -> Void)?
    /// Without a session it is about the window, and with that about the app. The question names what
    /// was asked for.
    func requestClose(target row: SessionRow? = nil, force: Bool = false, quitting: Bool = false) {
        if row == nil && endingSession { finish(); return }
        guard !closing, !checking else { return }
        if row == nil, hostsPage?.deferLeaving(cancelled: cancelledQuit, then: { [weak self] in
            self?.requestClose(force: force, quitting: quitting)
        }) == true { return }
        remotePopup?.close()
        hostsPage?.suspendRequests()
        checking = true
        let attempt = row?.attempt
        var command: Payload = ["op":"foreground"]
        if let row { command["view"] = row.id }
        let ticket = UUID()
        inspection = ticket
        let decide: (Payload) -> Void = { [weak self] reply in
            guard let self, self.inspection == ticket else { return }
            self.inspection = nil
            // A session on a host has no shell of this computer.
            let local: Payload = row?.target == nil ? ["local":reply.ok ? reply.data : NSNull()] : [:]
            let note = closeNote(row.map { [$0] } ?? self.rows, local)
            let close: (Bool,UInt64?) -> Void = { [weak self] guarded,request in
                guard let self else { return }
                if let row {
                    self.checking = false
                    self.dismiss()
                    self.hostsPage?.resumeRequests()
                    guard self.rows.contains(row), row.attempt == attempt else { return }
                    self.sendClose(row, requireUndo: guarded, fileRequest:request)
                } else { self.finish() }
            }
            let reversible = row != nil && self.rows.count > 1
            self.decideClose(row,title:label(row != nil ? "closeSession" : quitting ? "confirmQuit" : "closeWindow"),
                       note: !force && reversible && !self.confirmClose ? "" : note,
                       button:label(quitting ? "quitNow" : "close"),guarded:reversible && !force,
                       commit:close,reject:{ [weak self] in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                self.hostsPage?.resumeRequests()
                if self.hostsPage == nil, let row = self.current { self.pane.showState(row) }
                self.cancelledQuit?()
            })
        }
        if host.send(command, completion: decide) == nil { decide([:]) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { decide([:]) }
    }
    private var inspection: UUID?
    private func retire() {
        transport.stop()
        closing = true
        pendingDirectories.removeAll()
        files?.retire()
        host.fileEvent = nil
        sideWatch = nil
        sidebar.keepTime(false)
        remotePopup?.close()
        remotePopup = nil
        inspection = nil
        checking = false
        withdrawConfirmation()
        hostsPage?.retire(finishing: true)
        hostsPage = nil
        feedback.leave()
        waitingForTabs = nil
        for view in panes { view.stop() }
    }
    private func finish() {
        if Self.splits { paneDrag.cancel() }
        guard !closing else { return }
        placement.flush()
        retire()
        host.shutdown()
    }

    private var columnDivider: NSToolbarItem.Identifier {
        Self.splits ? .init("paneSeparator") : .sidebarTrackingSeparator
    }

    private func syncHostButton() {
        guard let toolbar = window.toolbar else { return }
        let hosts = NSToolbarItem.Identifier("ssh")
        if let index = toolbar.items.firstIndex(where: { $0.itemIdentifier == hosts }) {
            if !side.isCollapsed { toolbar.removeItem(at: index) }
        } else if side.isCollapsed {
            let anchor: NSToolbarItem.Identifier = Self.splits ? .init("current") : .sidebarTrackingSeparator
            let index = toolbar.items.firstIndex { $0.itemIdentifier == anchor }
            toolbar.insertItem(withItemIdentifier: hosts, at: index ?? toolbar.items.count)
        }
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.init("sidebar"), .init("new"), .init("chooseSession"), columnDivider, .init("current"), .flexibleSpace]
    }
    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar) + [.init("ssh")] + (files == nil ? [] : [.init("files")])
    }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let action: Selector
        let symbol: String
        switch identifier.rawValue {
        case "files":
            guard files != nil else { return nil }
            let title = fileLabel("title")
            let item = NSToolbarItem(itemIdentifier:identifier)
            let button = NSButton(image:NSImage(systemSymbolName:"folder",accessibilityDescription:title) ?? NSImage(),target:self,action:#selector(toggleFiles))
            button.setButtonType(.toggle)
            button.bezelStyle = .texturedRounded
            button.toolTip = title + "  ⌘⇧E"
            button.setAccessibilityLabel(title)
            item.view = button
            item.label = title
            item.visibilityPriority = .user
            return item
        case "paneSeparator":
            return NSTrackingSeparatorToolbarItem(identifier:identifier, splitView:split.splitView, dividerIndex:0)
        case "current":
            let item = NSToolbarItem(itemIdentifier: identifier)
            item.view = Self.splits ? paneTitles : sessionTitle
            if #available(macOS 26, *) { item.isBordered = false }
            item.label = label("sessions")
            return item
        case "sidebar": action = #selector(toggleSidebar); symbol = "sidebar.left"
        case "chooseSession": return launcher.toolbarItem(identifier)
        case "new": action = #selector(newShell); symbol = "plus"
        case "ssh": action = #selector(connect); symbol = "server.rack"
        default: return nil
        }
        let item = NSToolbarItem(itemIdentifier: identifier)
        if Self.splits && identifier.rawValue == "ssh" { item.visibilityPriority = .user }
        item.label = label(identifier.rawValue)
        item.toolTip = item.label
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: item.label)
        item.action = action
        item.target = self
        return item
    }
}

extension Workspace {
    private func sendClose(_ row: SessionRow, requireUndo: Bool, token: String? = nil, fileRequest:UInt64? = nil) {
        guard !row.disconnecting, rows.contains(row) else { return }
        let attempt = row.attempt
        row.disconnecting = true
        if current === row { pane.terminal.acceptsInput = false }
        var command: Payload = ["op":"close", "view":row.id, "requireUndo":requireUndo, "attempt":attempt]
        command["folded"] = sidebar.foldedHosts
        if let token { command["closeToken"] = token }
        let done: (Payload) -> Void = { [weak self, weak row] result in
            guard let self, let row else { return }
            row.disconnecting = false
            guard self.rows.contains(row), !self.closing else { return }
            if result.ok {
                if let q = result.data["files"] as? Payload {
                    self.files?.reply(["action":"reopen","request":q.number("request")],view:row.id)
                    self.pane.enableInput()
                    if row.attempt == attempt { self.closeSession(row,force:true) }
                }
                return
            }
            if let fileRequest { self.files?.reply(["action":"reopen","request":fileRequest],view:row.id) }
            self.pane.enableInput()
            if requireUndo && result.string("code") == "last" && row.attempt == attempt {
                self.closeSession(row, force: true)
            } else { self.remoteCloseError(row, result.string("code")) }
        }
        if host.send(command, completion:done) == nil { done([:]) }
    }

    private func remoteCloseError(_ row: SessionRow, _ code: String = "") {
        if current === row && hostsPage == nil { dismiss(); pane.showState(row) }
        report("disconnect", code.isEmpty ? "stale" : code)
    }

    private func disconnect(_ row: SessionRow, force: Bool) {
        guard canOperate, !row.disconnecting else { return }
        checking = true
        let attempt = row.attempt
        let guarded = !force && rows.count > 1
        let ticket = UUID()
        inspection = ticket
        let decide: (Payload) -> Void = { [weak self] reply in
            guard let self, self.inspection == ticket else { return }
            self.inspection = nil
            let token = reply.data.string("closeToken")
            let action = reply.data.string("action")
            guard reply.ok, !token.isEmpty, self.rows.contains(row), row.attempt == attempt, ["ask","close"].contains(action) else {
                self.checking = false
                self.pane.enableInput()
                self.remoteCloseError(row, reply.string("code"))
                return
            }
            let commit: (Bool,UInt64?) -> Void = { [weak self] needsUndo,request in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                guard row.attempt == attempt, self.rows.contains(row) else { self.remoteCloseError(row); return }
                self.sendClose(row, requireUndo: needsUndo, token: token, fileRequest:request)
            }
            let note = closeNote([row], ["check":reply.data])
            self.decideClose(row,title:label("askDisconnect"),note:action == "close" ? "" : note,
                       button:label("disconnect"),guarded:guarded,commit:commit,reject:{ [weak self] in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                if self.hostsPage == nil, let front = self.current { self.pane.showState(front) }
            })
        }
        let command: Payload = ["op":"remoteCloseCheck","view":row.id,"attempt":attempt,"confirmClose":confirmClose || !guarded]
        if host.send(command,completion:decide) == nil { decide([:]) }
        DispatchQueue.main.asyncAfter(deadline:.now() + 1.5) { decide([:]) }
    }
}
