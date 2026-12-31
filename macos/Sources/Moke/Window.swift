// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

@MainActor private final class PaneArea: NSView {
    var changed: (() -> Void)?
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        changed?()
    }
}

@MainActor final class Workspace: NSObject, NSWindowDelegate, NSToolbarDelegate {
    let window: NSWindow
    let host: Host
    private let transport: TransportWatch
    let sidebar = Sidebar()
    let closed = ClosedTabs()
    let launcher = Launcher()
    let placement = Placement()
    var loadingWindow = false
    var pendingDirectories = [String]()
    var canOperate: Bool { !closing && !checking }
    let split = NSSplitViewController()
    let content = NSViewController()
    let side: NSSplitViewItem
    private(set) var terminal = TerminalView()
    private(set) var rows = [SessionRow]()
    private(set) var current: SessionRow?
    var sections = [Section]()
    /// The window is minimized, hidden, on another desktop or behind others.
    private(set) var covered = false
    private var sideWatch: NSKeyValueObservation?
    private(set) var hostsPage: HostsView?
    private(set) var findBar: FindBar?
    private var copyOnSelection = false
    private var quickRightClick = false
    private var confirmClose = true
    private var halfPoints = 21
    private var transparent = true
    var uploadPanel: UploadPanel?
    private let programCopy = ProgramCopy()
    private var copyTicket: UUID?
    private var nextView: UInt64 = 0
    private var binding: UInt64 = 0
    private var navigation: UInt64 = 0
    private(set) var remotePopup: NSPopover?
    private var prefersSidebar = true
    private var narrow = false
    private var sidebarWidth: CGFloat = 248
    private let sessionTitle = NSTextField(labelWithString: "")
    private(set) var closing = false
    private(set) var checking = false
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

    let feedback = Notice()
    private(set) var card: NSView?
    private weak var fingerprintPanel: NSView?
    private weak var passwordField: NSSecureTextField?
    private var inactive = false
    private weak var paste: PasteAnswer?
    private var complete: (() -> Void)?
    private var cancel: (() -> Void)?
    private var stopped: () -> Void
    #if DEBUG
    var awaitingConfirmation: Bool { checking && card != nil && inspection == nil }
    var asking: Bool { card != nil }
    func respond(_ yes: Bool) { if yes { acceptPanel() } else { rejectPanel() } }
    var inspect: ((Payload) -> Void)?
    var snapshot: ((Screen) -> Void)?
    #endif

    init(host: Host, stopped: @escaping () -> Void) {
        self.host = host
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
        let area = PaneArea()
        content.view = area
        content.view.wantsLayer = true
        split.splitView.isVertical = true
        side.minimumThickness = 200
        side.maximumThickness = 360
        side.canCollapse = true
        side.allowsFullHeightLayout = true
        split.addSplitViewItem(side)
        split.addSplitViewItem(NSSplitViewItem(viewController: content))
        window.contentViewController = split
        window.titleVisibility = .hidden
        sessionTitle.font = .systemFont(ofSize: 13, weight: .semibold)
        sessionTitle.lineBreakMode = .byTruncatingTail
        window.toolbarStyle = .unified
        launcher.workspace = self
        let toolbar = NSToolbar(identifier: "sessions")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window.toolbar = toolbar
        window.setContentSize(NSSize(width: 1233, height: 564))
        split.view.layoutSubtreeIfNeeded()
        split.splitView.setPosition(248, ofDividerAt: 0)
        window.center()
        window.delegate = self
        area.changed = { [weak self] in self?.refreshAppearance() }
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(refreshAppearance),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        refreshAppearance()
        closed.install(self)
        sidebar.sessionMenu = { [weak self] row, anchor in self?.sessionMenu(row, anchor: anchor) }
        programCopy.visibility(window,host,active:window.isKeyWindow,covered:covered)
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
        sidebar.choose = { [weak self] row in self?.select(row) }
        host.event = { [weak self] in self?.handle($0) }
        host.receive = { [weak self] in self?.display($0) }
        host.failed = { [weak self] in self?.report("window", "host") }
        host.stopped = { [weak self] in
            guard let self else { return }
            self.retire()
            window.delegate = nil
            window.close()
            self.stopped()
        }
    }

    private var defaultShell: NSObject?
    private var schemes = (dark: "default", light: "default_light")

    func applySettings(_ data: Payload) {
        placement.restore(self, data)
        let theme = data.string("theme")
        NSApp.appearance = theme == "light" ? NSAppearance(named: .aqua) :
                           theme == "dark" ? NSAppearance(named: .darkAqua) : nil
        window.appearance = NSApp.appearance
        copyOnSelection = data["copyOnSelect"] as? Bool == true
        quickRightClick = data["rightClickPaste"] as? Bool == true
        confirmClose = data["confirmClose"] as? Bool != false
        transparent = data["transparent"] as? Bool != false
        halfPoints = Int(data.number("font"))
        schemes = (data.string("schemeDark"), data.string("schemeLight"))
        launcher.refresh()
        let selected = data["defaultShell"] as? NSObject
        if selected != defaultShell {
            defaultShell = selected
            hostsPage?.refreshSource()
        }
        updateInput()
        refreshAppearance()
        updateSidebarWidth()
    }

    @objc private func refreshAppearance() {
        guard !closing else { return }
        let dark = window.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let system = NSWorkspace.shared
        host.appearance(dark: dark, high: system.accessibilityDisplayShouldIncreaseContrast)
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
    }

    private func updateInput() {
        terminal.halfPoints = halfPoints
        terminal.autoCopy = copyOnSelection
        terminal.quickRightClick = quickRightClick
    }

    private var focus: MokeFocus {
        MokeFocus(view: current?.id ?? 0, binding: binding, attempt: current?.attempt ?? 0,
                  question: current?.question ?? 0)
    }

    func installTabs(_ entries: [Payload], active: Int) {
        rows = entries.map { restoredRow($0) }
        nextView = rows.map(\.id).max() ?? 0
        let selected = rows[rows.indices.contains(active) ? active : 0]
        for (entry,row) in zip(entries,rows) where entry["start"] as? Bool == true {
            if row === selected { row.deferred = true; continue }
            // A restored shell starts even if its tab is not selected.
            binding += 1
            let target = MokeFocus(view: row.id, binding: binding, attempt: 0, question: 0)
            let scale = window.backingScaleFactor
            let size = GridMetrics(halfPoints: halfPoints, scale: scale).size(content.view.bounds, scale: scale)
            _ = host.surface(target, size)
            resume(row)
            host.withdraw(target)
        }
        select(selected)
    }

    private func resume(_ row: SessionRow) {
        row.deferred = false
        row.restarting = true
        row.phase = "starting"
        row.stage = "connecting"
        submit(["op":"restart","view":row.id],row:row)
    }

    @objc func newShell() { open(nil) }
    func open(_ target: Payload?, duplicate: SessionRow? = nil, shell: String? = nil, clean: Bool = false, local: Bool = false, directory: String? = nil) {
        guard !closing, !checking, !loadingWindow else { return }
        if hostsPage?.deferLeaving(then: { [weak self] in
            self?.open(target, duplicate: duplicate, shell: shell, clean: clean, local: local, directory: directory)
        }) == true { return }
        if let target, target.fromConfig && (!target.isConfigHost || target.string("mode") != "native") { return }
        nextView += 1
        let previous = current
        let row = SessionRow(nextView, host: target, shell: shell ?? duplicate?.shellID)
        place(row)
        select(row)
        var command: Payload = ["op":"open", "view":row.id]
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
        if row.retained == nil && terminal.image?.frame.view == row.id { row.retained = terminal.image }
        row.restarting = true
        row.phase = "starting"
        row.stage = "connecting"
        row.prompt = nil
        dismiss()
        updateSidebar()
        var command: Payload = ["op":"restart", "view":row.id]
        if let alternative {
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
            if !result.ok { self.connectionFailed(row, result.string("code")) }
            else if let actual = self.rows.first(where: { $0.id == result.data.number("view") && $0.hostID == row.hostID }),
                    actual !== row, self.current === row, self.navigation == origin {
                self.select(actual)
            } else if row.selecting && self.current === row { self.showState(row) }
        }
        if row.openID == nil {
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

    private func connectionFailed(_ row: SessionRow, _ reason: String) {
        row.restarting = false
        row.reason = reason
        row.phase = "failed"
        row.stage = "disconnected"
        row.prompt = nil
        updateSidebar()
        if row.hostID == nil && row.retained != nil {
            row.retained = nil
            if current === row && hostsPage == nil { bind() }
        }
        if current === row && hostsPage == nil && !checking {
            enableInput()
            showState(row)
        }
    }

    func select(_ row: SessionRow) {
        guard !checking, !closing, rows.contains(row) else { return }
        if hostsPage?.deferLeaving(cancelled: { [weak self] in self?.updateSidebar() }, then: { [weak self, weak row] in
            if let row { self?.select(row) }
        }) == true { return }
        navigation &+= 1
        remotePopup?.close()
        remotePopup = nil
        hostsPage?.retire()
        hostsPage = nil
        dismiss()
        row.control?.dismissed = false
        current = row
        bind()
        if row.deferred {
            resume(row)
            showStatus()
        }
        updateSidebar()
        showState(row)
        showFallback(row)
    }

    private func showFallback(_ row: SessionRow) {
        guard row.stage == "ready", let text = row.fallback else { return }
        row.fallback = nil
        feedback.show(text, action: StripButton(label("changeDefault")) { [weak self] in self?.launcher.changeDefault?() })
    }

    private func withdraw() {
        guard !terminal.retired else { return }
        terminal.retire()
        if let target = terminal.readTarget { host.withdraw(target) }
    }

    private func bind() {
        hideFind()
        copyTicket = nil
        withdraw()
        terminal.removeFromSuperview()
        binding += 1
        let next = TerminalView()
        terminal = next
        updateInput()
        next.telnetMenu = { [weak self] menu in self?.addTelnetMenu(menu) }
        next.sessionActions = { [weak self, weak next] menu in
            guard let self, let next, terminal === next, let row = current else { return }
            menu.addItem(.separator())
            addSessionActions(to: menu, row: row, anchor: next)
        }
        next.frame = content.view.bounds
        next.autoresizingMask = [.width, .height]
        content.view.addSubview(next, positioned: .below, relativeTo: nil)
        feedback.bind(next)
        showStatus()
        let target = focus
        next.sendAttachment = { [weak self] offer in
            guard let self, binding == target.binding else { return }
            switch offer {
            case .files(let paths):
                host.send(["op":"dropFiles","view":target.view,"attempt":target.attempt,
                           "binding":target.binding,"paths":paths]) { [weak self] reply in
                    guard let self, let row = current, binding == target.binding, !reply.ok else { return }
                    report("drop", reply.string("code"), about: row)
                }
            case .picture(let data): host.picture(target,data)
            case .text: break
            }
        }
        next.sendKey = { [weak host] in host?.key(target, $0, $1, $2) }
        next.composing = { [weak host] in host?.composing(target,$0) }
        next.sendText = { [weak host] in host?.text(target, $0, paste: $1) }
        next.linkHost = host
        next.readTarget = target
        next.clipboardAction = { [weak self] in
            if let self { self.programCopy.changed(self.host) }
        }
        next.sendPointer = { [weak self] serial, event in
            guard let self, self.binding == target.binding else { return }
            if event.action == 0 { self.copyTicket = nil }
            self.host.pointer(target, serial, event)
        }
        next.copyText = { [weak self] in self?.copySelection(to: .general) }
        next.selectText = { [weak self] in self?.selectAllText() }
        next.showSearch = { [weak self] in self?.showFind() }
        if let retained = current?.retained {
            // The frozen frame belongs to the previous binding. Its display
            // must not acknowledge a new candidate with the same serial.
            next.image = retained
        } else {
            next.presented = { [weak host] in host?.presented(target.binding, $0) }
        }
        var selected = false
        next.resized = { [weak host, weak feedback, weak next] size in
            guard let result = host?.surface(target, size, select: !selected) else { return }
            if result == MOKE_OK {
                selected = true
            } else if result == MOKE_BUSY {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.016) { [weak next] in
                    if next?.retired == false { next?.updateSize() }
                }
            }
            feedback?.position()
        }
        next.hiddenInput = target.question != 0
        next.updateSize()
        enableInput()
        if card == nil { window.makeFirstResponder(next) }
    }

    private func enableInput() {
        let stage = current?.stage
        let available = current?.control?.command == nil && hostsPage == nil && !closing && !checking && card == nil
        terminal.acceptsFiles = available && stage == "ready"
        terminal.acceptsInput = available && !inactive && (stage == "ready" || stage == "asking")
        updateUpload(focus, disconnected: available && stage == "disconnected")
    }
    /// Behind the one it was opened from, until the host says where it stands.
    private func place(_ row: SessionRow) {
        rows.insert(row, at: current.flatMap(rows.firstIndex(of:)).map { $0 + 1 } ?? rows.count)
    }
    func order(_ views: [UInt64]) {
        var rest = views.compactMap { id in rows.first { $0.id == id } }
        for (index, row) in rows.enumerated() where !rest.contains(row) {
            let before = rows[..<index].last { $0.hostID == row.hostID }
            rest.insert(row, at: before.flatMap(rest.firstIndex(of:)).map { $0 + 1 } ?? rest.count)
        }
        rows = rest
    }
    func updateSidebar() {
        window.title = hostsPage != nil ? label("hosts") : current?.sessionTitle ?? label("app")
        sessionTitle.stringValue = window.title
        sidebar.update(rows, sections, current: current, showingHosts: hostsPage != nil)
        showNews()
        hostsPage?.update(rows)
    }
    private func display(_ screen: Screen) {
        guard !closing, hostsPage == nil, let row = current, screen.frame.view == row.id,
              screen.frame.binding == binding, screen.frame.attempt == row.attempt,
              row.retained == nil, !row.restarting else { return }
        terminal.image = screen
        feedback.position()
        if row.stage == "disconnected" && row.hostID != nil { row.retained = screen }
        #if DEBUG
        snapshot?(screen)
        #endif
    }

    private func handle(_ message: Payload) {
        #if DEBUG
        defer { inspect?(message) }
        #endif
        if message.string("event") == "recentChanged" { launcher.refresh(); return }
        if message.string("event") == "configChanged" {
            launcher.refresh()
            if !inactive && !checking && !closing { hostsPage?.refreshSource() }
            return
        }
        if message.string("event") == "sections" {
            if !closing { arrange(message["value"]) }
            return
        }
        if message.string("event") == "storage" { report("storage","layoutWrite"); return }
        let view = message.number("view")
        if message.string("event") == "exit", closed.take(view) != nil { return }
        if message.string("event") == "reopened", let (index, row) = closed.take(view) {
            rows.insert(row, at: min(index, rows.count))
            if !checking && hostsPage == nil { select(row) } else { updateSidebar() }
            return
        }
        guard !closing, let row = rows.first(where: { $0.id == view }) else { return }
        let value = message["value"] as? Payload ?? [:]
        switch message.string("event") {
        case "resolvedHost":
            row.resolve(value)
        case "fallback":
            let key = value["remote"] as? Bool == true ? "hostMissing" : "shellMissing"
            let missing = value.string("missing")
            row.fallback = missing.isEmpty ? String(format: label(key), value.string("name")) :
                String(format: label(key + "Named"), missing, value.string("name"))
        case "find":
            guard current === row, let bar = findBar, terminal.findQuery != 0,
                  value.number("query") == terminal.findQuery else { return }
            if value["closed"] as? Bool == true { hideFind(send:false) }
            else { bar.update(value) }
            return
        case "upload":
            row.upload = value.string("state") == "closed" ? nil : value
            if current === row { enableInput() }
            return
        case "programCopy":
            if current === row && copyTicket == nil {
                programCopy.received(value, host:host, window:window, terminal:terminal)
            }
            return
        case "openLink":
            if current === row { terminal.openLink(value) }
            return
        case "selectionReady":
            if copyOnSelection, current === row, let f = terminal.shown?.frame,
               value.number("attempt") == row.attempt, value.number("question") == row.question,
               value.number("binding") == binding, value.number("serial") == f.serial,
               value.number("selection") == f.selection, value.number("revision") == f.revision {
                copySelection(to:.general, clear:false)
            }
            return
        case "session":
            let attempt = value.number("attempt")
            let rollback = value.number("rollbackFrom") == row.attempt && row.attempt > 0 &&
                attempt == row.previousAttempt && value.string("stage") == "disconnected"
            guard attempt != 0, rollback || (attempt >= row.attempt && attempt != row.retiredAttempt &&
                  (!row.restarting || attempt > row.attempt)) else { return }
            let changed = row.attempt != attempt
            let selecting = row.selecting
            if changed {
                if rollback { row.retiredAttempt = row.attempt }
                row.resetControl()
                row.previousAttempt = row.attempt
                row.attempt = attempt
                row.managing = false
                row.remoteError = ""
                row.warnings.removeAll()
                row.restarting = false
                row.reason = ""
                if row.prompt?.number("attempt") != attempt { row.prompt = nil }
            }
            if !value.string("title").isEmpty { row.title = value.string("title") }
            if row.hostID == nil && !value.string("shell").isEmpty { row.shellID = value.string("shell") }
            row.userTitle = value.string("userTitle")
            row.automaticTitle = value.string("automaticTitle")
            let comparison = row.comparison
            row.state = value
            let pinChanged = comparison != row.comparison
            if changed || pinChanged { row.clearID = nil }
            var rebind = changed || row.question != value.number("question") ||
                row.paneSample != value.number("paneSample")
            row.failureDetail = value.string("failureDetail")
            row.phase = value.string("phase")
            row.stage = value.string("stage")
            row.telnet = TelnetMenu(value)
            row.question = value.number("question")
            row.waiting = SessionRow.waiting(value.string("moshWait"), seconds: value.number("moshSeconds"))
            if row.tmux {
                row.destination = value.string("destination")
                row.remoteName = value.string("remoteName")
                row.paneSample = value.number("paneSample")
                row.remote = RemoteList(row.otherSource ? value["remoteList"] as? Payload ?? [:] : [:])
                if let popup = remotePopup?.contentViewController?.view as? RemotePicker, popup.source === row {
                    if popup.attempt == row.attempt && row.otherSource { popup.update() }
                    else { remotePopup?.close() }
                }
            }
            if row.phase == "ended" || !value.string("reason").isEmpty {
                row.reason = value.string("reason")
                if ["missing","conflict","clearedPin"].contains(row.reason) { row.remoteError = "" }
            }
            if row.stage == "disconnected" {
                row.resetControl()
                row.prompt = nil
                if row.hostID != nil && current === row && terminal.image?.frame.view == row.id {
                    row.retained = terminal.image
                }
            }
            // A shell of this computer can still be looked at when it has ended.
            if row.retained != nil && (row.stage == "ready" || row.stage == "asking" ||
                                       row.hostID == nil && row.stage == "disconnected") {
                row.retained = nil
                rebind = true
            }
            if current === row && hostsPage == nil {
                if row.stage != "ready" { hideFind() }
                let comparing = fingerprintPanel.map { card === $0 } ?? false
                if comparing && pinChanged { dismiss() }
                if (changed || (selecting && !row.selecting && card is RemotePicker)) && !checking { dismiss() }
                if rebind { bind() }
                showFallback(row)
                enableInput()
                if !checking && (!comparing || pinChanged || changed) &&
                    (row.stage == "disconnected" || (changed && row.prompt != nil) ||
                    (row.selecting && row.prompt == nil && (card == nil || card is RemotePicker))) {
                    showState(row)
                } else if pinChanged {
                    showStatus()
                }
            }
        case "controlRequired":
            guard value.number("attempt") == row.attempt, row.stage != "disconnected" else { return }
            row.requireControl(challenge: value["challenge"] as? Bool == true)
        case "trustNotSaved", "passwordNotSaved":
            guard let source = row.warningSource(value) else { return }
            let note = source + " · " + hostError(message.string("event"))
            if !row.warnings.contains(note) { row.warnings.append(note) }
            if current === row, card == nil, hostsPage == nil { showStatus() }
            return
        case "ask", "manageAsk":
            let attempt = value.number("attempt")
            guard attempt != 0 else { return }
            if message.string("event") == "manageAsk" {
                guard value["command"] != nil, row.acceptsPrompt(value),
                      row.managementAttempt == 0 || row.managementAttempt == attempt else { return }
                row.managementAttempt = attempt
            } else if value["command"] != nil {
                guard row.acceptsPrompt(value), row.control?.command == value.number("command") else { return }
            } else {
                guard attempt >= row.attempt, attempt != row.retiredAttempt,
                      !row.restarting || attempt > row.attempt else { return }
            }
            guard row.matches(value) else {
                if let id = row.openID { host.cancel(id) }
                report("login", "conflict", about: row)
                return
            }
            row.prompt = value
            if row === current && row.acceptsPrompt(value) && !checking && hostsPage == nil { showState(row) }
        case "dismiss", "manageDismiss":
            if row.samePrompt(value) {
                row.prompt = nil
                if row === current && !checking && hostsPage == nil {
                    dismiss()
                    if row.selecting { showState(row) }
                }
            }
        case "pasteConfirm":
            let token = value.number("token")
            if value["closed"] as? Bool == true {
                if let paste, paste.view == row.id, paste.token == token { dismiss() }
                return
            }
            let answer = PasteAnswer(host, view: row.id, token: token)
            guard current === row && !checking && hostsPage == nil else { return }
            let preview = (value["first"] as? [String] ?? []).joined(separator: "\n")
            let lines = value.number("lines")
            panel(lines == 1 ? label("pasteLine") : String(format: label("pasteTitle"), lines),
                  detail: label("pasteNote") + "\n\n" + preview, confirm: label("paste"),
                  accept: { [weak self] in answer.give(true); self?.dismiss() },
                  reject: { [weak self] in self?.dismiss() })
            paste = answer
        case "exit", "hidden":
            if message.string("event") == "hidden", let index = rows.firstIndex(of: row) {
                row.disconnecting = false
                if row.prompt?["command"] != nil { row.prompt = nil }
                closed.hide(row, at: index)
            }
            if let picker = remotePopup?.contentViewController?.view as? RemotePicker, picker.source === row { remotePopup?.close() }
            let next = neighbor(of: row)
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
                    select(next)
                    if interrupted { cancelledQuit?() }
                } else { finish() }
            }
        case "error":
            report(terminal: message.string("code"), about: row)
        default: break
        }
        updateSidebar()
        showStatus()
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
        placement.changed()
    }
    func restoreSidebar(_ data: Payload) {
        sidebarWidth = min(360, max(200, (data["sidebarWidth"] as? NSNumber)?.doubleValue ?? 248))
        prefersSidebar = data["collapsed"] as? Bool != true
        split.splitView.setPosition(sidebarWidth, ofDividerAt: 0)
        side.isCollapsed = narrow || !prefersSidebar
        closed.layout()
    }

    func sidebarSettings() -> Payload {
        if !narrow { prefersSidebar = !side.isCollapsed }
        if !side.isCollapsed && !narrow { sidebarWidth = min(360,max(200,sidebar.view.bounds.width)) }
        return ["sidebarWidth": Int(sidebarWidth.rounded()), "collapsed": !prefersSidebar]
    }

    func windowDidMove(_ note: Notification) { placement.changed() }
    func windowDidResize(_ note: Notification) { updateSidebarWidth(); feedback.position(); uploadPanel?.position(); placement.changed() }
    private func updateSidebarWidth() {
        if !side.isCollapsed { sidebarWidth = max(200, sidebar.view.bounds.width) }
        let width = sidebarWidth
        let compact = split.view.bounds.width - width - 1 < 80 * terminal.grid.width + 2 * terminal.grid.inset
        if compact != narrow {
            narrow = compact
            side.isCollapsed = narrow || !prefersSidebar
        }
    }
    func windowDidResignKey(_ note: Notification) {
        inactive = true
        programCopy.visibility(window,host,active:false,covered:covered)
        copyTicket = nil
        terminal.acceptsInput = false
    }
    func windowDidBecomeKey(_ note: Notification) {
        inactive = false
        programCopy.visibility(window,host,active:true,covered:covered)
        if !checking && !closing { hostsPage?.refreshSource() }
        if current != nil && hostsPage == nil && card == nil && !closing {
            if terminal.retired { bind() } else { enableInput() }
        }
    }
    func windowDidChangeOcclusionState(_ note: Notification) {
        let shown = window.occlusionState.contains(.visible)
        // One that was never shown is not covered either.
        guard !closing, shown || window.isVisible || window.isMiniaturized || NSApp.isHidden else { return }
        covered = !shown
        programCopy.visibility(window,host,active:window.isKeyWindow,covered:covered)
        showNews()
    }

    // All questions live in the originating pane. Changing selection replaces
    // that pane's input client, never the connection or the underlying prompt.
    private func showState(_ row: SessionRow) {
        guard hostsPage == nil, !checking, !closing, row === current else { return }
        if let prompt = row.prompt, row.acceptsPrompt(prompt) {
            let trust = prompt.string("kind") == "trust"
            let passphrase = prompt.string("kind") == "passphrase"
            let password = NSSecureTextField()
            let save = NSButton(checkboxWithTitle: label("savePassword"), target: nil, action: nil)
            let canSave = !trust && !passphrase && !row.fromConfig
            let retry = prompt["again"] as? Bool == true ? "\n" + hostError("passwordRejected") : ""
            password.placeholderString = label(passphrase ? "passphrase" : "password")
            let network = prompt.string("networkName")
            let detail = (prompt["jump"] as? Bool == true ? label("jumpHost") + " · " : "") + prompt.endpointWithPort
                + (network.isEmpty ? "" : " · " + network)
            panel(trust ? label("verify") : label(passphrase ? "passphrase" : "login"),
                  detail: trust ? detail + "\n" + prompt.string("algorithm") + "\n" + prompt.string("fingerprint") + "\n" + label("verifyNote") : detail + retry,
                  fields: trust ? [] : [password], accessory: canSave ? save : nil, confirm: label(trust ? "trust" : "connect"),
                  cancelByDefault: trust,
                  accept: { [weak self, weak row] in
                guard let self, let row, self.current === row,
                      row.samePrompt(prompt) else { return }
                var command: Payload = ["op":"answer","view":row.id,"attempt":prompt.number("attempt"),"ask":prompt.number("ask")]
                if trust { command["accept"] = true }
                else {
                    command["value"] = password.stringValue
                    if canSave && save.state == .on { command["save"] = true }
                }
                self.dismiss()
                let result: (Payload) -> Void = { [weak self, weak row] reply in
                    guard let self, let row, !reply.ok, self.current === row,
                          row.samePrompt(prompt), !self.closing, !self.checking else { return }
                    self.showState(row)
                }
                if self.host.send(command, completion: result) == nil { result([:]) }
            }, reject: { [weak self, weak row] in
                guard let self, let row, self.current === row, let id = row.openID,
                      row.samePrompt(prompt) else { return }
                self.dismiss()
                self.host.cancel(id)
            })
        } else if row.stage == "disconnected" {
            showDisconnect(row)
        } else if row.selecting {
            if let picker = card as? RemotePicker, picker.source === row, picker.attempt == row.attempt {
                picker.update()
            } else {
                clearPanel()
                let picker = remotePicker(row, inline:true)
                picker.frame = content.view.bounds
                picker.autoresizingMask = [.width, .height]
                content.view.addSubview(picker)
                card = picker
                enableInput()
                picker.showFocus()
            }
        }

    }

    private func showStatus() {
        guard !closing, !checking, hostsPage == nil, let row = current,
              card == nil || card is RemotePicker else { return }
        if row.stage == "disconnected" { return }
        if !row.oldFingerprint.isEmpty && !row.newFingerprint.isEmpty {
            let verify = StripButton(label("clearPin")) { [weak self] in self?.confirmClear() }
            verify.isEnabled = !row.clearing
            feedback.ended(hostError("changed"), actions: [verify])
            return
        }
        if controlNotice(row, refresh: { [weak self, weak row] in
            guard let self, let row, self.current === row else { return }
            self.enableInput()
            self.showStatus()
        }) { return }
        let status = !row.waiting.isEmpty ? row.waiting :
            (row.hostID != nil && row.phase == "starting" && row.prompt == nil && row.question == 0 ? label("connecting") : nil)
        feedback.connection(status)
        if row.phase == "ready", !row.warnings.isEmpty {
            feedback.show(row.warnings.joined(separator: "  ·  "))
            row.warnings.removeAll()
        }
    }

    private func showDisconnect(_ row: SessionRow) {
        clearPanel()
        terminal.acceptsInput = false
        let changed = !row.oldFingerprint.isEmpty && !row.newFingerprint.isEmpty
        var actions = [StripButton(label("close")) { [weak self] in self?.closeCurrent() }]
        if !row.failureDetail.isEmpty && !changed {
            actions = [StripButton(label("failureDetails")) { [weak self, weak row] in
                guard let self, let row, self.current === row, row.stage == "disconnected" else { return }
                self.panel(row.detail, detail: row.failureDetail, confirm: label("ok"), accept: { [weak self] in
                    self?.dismiss()
                    self?.showState(row)
                })
            }]
        }
        if changed {
            let clear = StripButton(label("clearPin")) { [weak self] in self?.confirmClear() }
            clear.isEnabled = !row.clearing
            actions.append(clear)
            let retry = StripButton(label("reconnect")) { [weak self] in self?.reconnect() }
            retry.isEnabled = row.openID == nil && !row.clearing
            actions.append(retry)
        } else if row.reason != "manual" {
            // Trying again can't help. Its host was deleted or leads elsewhere by now.
            let stale = row.hostID != nil && ["missing", "conflict"].contains(row.reason)
            let again = row.hostID == nil ? "restart" : "reconnect"
            let retry = StripButton(label(stale ? "hosts" : again)) { [weak self] in
                if stale { self?.connect() } else { self?.reconnect() }
            }
            let alternate = row.state.string("alternative")
            if !stale && (alternate == "ssh" || alternate == "shell") {
                let attempt = row.attempt
                let action = StripButton(label(alternate == "shell" ? "plainShell" : "useSSH")) { [weak self, weak row] in
                    guard let self, let row, self.current === row, row.attempt == attempt else { return }
                    self.restart(alternative: alternate)
                }
                action.isEnabled = row.openID == nil && !row.clearing
                actions.append(action)
            }
            retry.isEnabled = row.openID == nil && !row.clearing
            actions.append(retry)
        }
        feedback.ended((row.jump ? row.hopName + " · " : "") + row.detail, actions: actions, preferBottom: true)
    }

    private func fingerprintDetails(_ row: SessionRow) -> String {
        [row.hopName, hostError("changed"), label("previousFingerprint") + " " + row.oldFingerprint,
         label("presentedFingerprint") + " " + row.newFingerprint].joined(separator: "\n")
    }

    private func finishFingerprintPanel(_ row: SessionRow) {
        guard current === row else { return }
        dismiss()
        showState(row)
    }

    private func confirmClear() {
        guard let row = current, !row.clearing,
              !row.oldFingerprint.isEmpty, !row.newFingerprint.isEmpty, hostsPage == nil,
              !checking, !closing else { return }
        let attempt = row.attempt
        let comparison = row.comparison
        let currentPin = { [weak row] in
            guard let row else { return false }
            return row.attempt == attempt && row.comparison == comparison
        }
        panel(label("confirmClearPin"), detail: fingerprintDetails(row) + "\n\n" + label("clearNote"),
              confirm: label("clear"), destructive: true, accept: { [weak self, weak row] in
            guard let self, let row, self.current === row, currentPin(), !row.clearing else { return }
            let result: (Payload) -> Void = { [weak self, weak row] reply in
                guard let self, let row, currentPin(), row.clearID == (reply["id"] as? NSNumber)?.uint64Value else { return }
                row.clearID = nil
                guard self.current === row, self.hostsPage == nil, !self.checking, !self.closing else { return }
                if reply.ok {
                    // Keep an open picker and refresh its actions even if the pair is unchanged.
                    if self.card == nil { self.showState(row) }
                    self.showStatus()
                    return
                }
                self.panel(hostError("clearFailed"), detail: hostError(reply.string("code"), defaultKey: "conflict"),
                           confirm: label("ok"), accept: { [weak self, weak row] in
                    if let row { self?.finishFingerprintPanel(row) }
                })
            }
            let command: Payload = ["op":"clearFingerprint","view":row.id,"attempt":attempt,"jump":row.jump,"saved":row.oldFingerprint]
            row.clearID = self.host.send(command, completion: result)
            if !row.clearing { result(["code":"busy"]) }
            else if row.stage == "disconnected" { self.showDisconnect(row) }
            else { self.dismiss(); self.showStatus() }
        }, reject: { [weak self, weak row] in
            if let row { self?.finishFingerprintPanel(row) }
        })
        fingerprintPanel = card
    }

    @objc func connect() {
        guard !checking && !closing else { return }
        if hostsPage != nil { updateSidebar(); return }
        navigation &+= 1
        remotePopup?.close()
        remotePopup = nil
        hideFind()
        clearPanel()
        feedback.leave()
        withdraw()
        terminal.isHidden = true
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
        page.reload()
    }

    /// Keep Return on Cancel when confirming would grant trust or discard work.
    private func panel(_ title: String, detail: String, fields: [NSTextField] = [], accessory: NSView? = nil, confirm: String,
                       destructive: Bool = false, cancelByDefault: Bool = false, accept: @escaping () -> Void, reject: (() -> Void)? = nil) {
        dismiss()
        terminal.acceptsInput = false
        let pane = PanelView()
        pane.escape = reject
        pane.material = .contentBackground
        pane.blendingMode = .withinWindow
        pane.frame = content.view.bounds
        pane.autoresizingMask = [.width, .height]
        let heading = NSTextField(labelWithString: title)
        heading.font = .systemFont(ofSize: 19, weight: .semibold)
        let notes = NSTextField(wrappingLabelWithString: detail)
        notes.lineBreakMode = .byCharWrapping
        notes.isSelectable = true
        notes.textColor = .secondaryLabelColor
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        stack.addArrangedSubview(heading)
        if !detail.isEmpty { stack.addArrangedSubview(notes) }
        for field in fields {
            field.target = self
            field.action = #selector(acceptPanel)
            stack.addArrangedSubview(field)
            field.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        if let accessory { stack.addArrangedSubview(accessory) }
        let actions = NSStackView()
        let yes = NSButton(title: confirm, target: self, action: #selector(acceptPanel))
        yes.hasDestructiveAction = destructive
        var standard = yes
        if reject != nil {
            let no = NSButton(title: label("cancel"), target: self, action: #selector(rejectPanel))
            if destructive || cancelByDefault { standard = no }
            actions.addArrangedSubview(no)
        }
        standard.keyEquivalent = "\r"
        actions.addArrangedSubview(yes)
        stack.addArrangedSubview(actions)
        pane.addSubview(stack)
        stack.translatesAutoresizingMaskIntoConstraints = false
        let width = stack.widthAnchor.constraint(equalToConstant: 372)
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([width, stack.centerXAnchor.constraint(equalTo: pane.centerXAnchor),
                                     stack.centerYAnchor.constraint(equalTo: pane.centerYAnchor),
                                     stack.widthAnchor.constraint(lessThanOrEqualTo: pane.widthAnchor, constant: -48)])
        if !detail.isEmpty { notes.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true }
        content.view.addSubview(pane)
        card = pane
        feedback.connection(nil)
        passwordField = fields.first { $0 is NSSecureTextField } as? NSSecureTextField
        complete = accept
        cancel = reject
        window.makeFirstResponder((fields.first as NSView?) ?? standard)
    }
    @objc private func acceptPanel() { complete?() }
    @objc private func rejectPanel() { cancel?() }
    private func clearPanel() {
        complete = nil
        cancel = nil
        if let passwordField {
            passwordField.discardSecret()
            self.passwordField = nil
        }
        card?.removeFromSuperview()
        card = nil
    }
    private func dismiss() {
        clearPanel()
        enableInput()
        if hostsPage == nil { window.makeFirstResponder(terminal); showStatus() }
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
        terminal.acceptsInput = false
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
            let close: (Bool) -> Void = { [weak self] guarded in
                guard let self else { return }
                if let row {
                    self.checking = false
                    self.dismiss()
                    self.hostsPage?.resumeRequests()
                    guard self.rows.contains(row), row.attempt == attempt else { return }
                    self.sendClose(row, requireUndo: guarded)
                } else { self.finish() }
            }
            let reversible = row != nil && self.rows.count > 1
            if (!force && reversible && !self.confirmClose) || note.isEmpty {
                close(reversible && !force)
                return
            }
            self.panel(label(row != nil ? "closeSession" : quitting ? "confirmQuit" : "closeWindow"),
                       detail: note, confirm: label(quitting ? "quitNow" : "close"),
                       destructive: true, accept: { close(false) }, reject: { [weak self] in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                self.hostsPage?.resumeRequests()
                if self.hostsPage == nil, let row = self.current { self.showState(row) }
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
        sideWatch = nil
        sidebar.keepTime(false)
        feedback.removeFromSuperview()
        remotePopup?.close()
        remotePopup = nil
        inspection = nil
        checking = false
        clearPanel()
        hideFind(send:false)
        hostsPage?.retire(finishing: true)
        hostsPage = nil
        terminal.retire()
    }
    private func finish() {
        guard !closing else { return }
        placement.flush()
        retire()
        host.shutdown()
    }

    private func syncHostButton() {
        guard let toolbar = window.toolbar else { return }
        let hosts = NSToolbarItem.Identifier("ssh")
        if let index = toolbar.items.firstIndex(where: { $0.itemIdentifier == hosts }) {
            if !side.isCollapsed { toolbar.removeItem(at: index) }
        } else if side.isCollapsed {
            let divider = toolbar.items.firstIndex { $0.itemIdentifier == .sidebarTrackingSeparator }
            toolbar.insertItem(withItemIdentifier: hosts, at: divider ?? toolbar.items.count)
        }
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.init("sidebar"), .init("new"), .init("chooseSession"), .sidebarTrackingSeparator, .init("current"), .flexibleSpace]
    }
    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar) + [.init("ssh")]
    }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let action: Selector
        let symbol: String
        switch identifier.rawValue {
        case "current":
            let item = NSToolbarItem(itemIdentifier: identifier)
            item.view = sessionTitle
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
        item.label = label(identifier.rawValue)
        item.toolTip = item.label
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: item.label)
        item.action = action
        item.target = self
        return item
    }
}

/// The answer to one question about a paste. The terminal waits for it, so whatever drops it
/// unanswered has refused: another panel, another session, or a window that can't ask now.
@MainActor private final class PasteAnswer {
    let view: UInt64
    let token: UInt64
    private let host: Host
    private var given = false

    init(_ host: Host, view: UInt64, token: UInt64) {
        self.host = host
        self.view = view
        self.token = token
    }
    // Only this window holds it, on the main thread.
    deinit { MainActor.assumeIsolated { give(false) } }

    func give(_ yes: Bool) {
        guard !given else { return }
        given = true
        host.send(["op":"pasteDecision", "view":view, "token":token, "accept":yes])
    }
}

/// Escape cancels whichever button Return belongs to.
private final class PanelView: NSVisualEffectView {
    var escape: (() -> Void)?

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.keyCode == 53, let escape { escape(); return true }
        return super.performKeyEquivalent(with: event)
    }
}

extension Workspace {
    func remotePicker(_ source: SessionRow, inline: Bool) -> RemotePicker {
        let picker = RemotePicker(source, inline: inline)
        picker.close = { [weak self, weak picker] in
            guard let self, let picker else { return }
            if inline {
                if self.card === picker && self.current === source { self.closeCurrent() }
            } else { self.remotePopup?.close() }
        }
        picker.action = { [weak self, weak picker] operation, generation in
            guard let self, let picker else { return }
            self.chooseRemote(picker, operation, generation)
        }
        return picker
    }

    func showOthers(_ row: SessionRow, _ anchor: NSView, rename: Payload? = nil) {
        guard !checking, !closing, rows.contains(row), row.otherSource else { return }
        if hostsPage?.deferLeaving(then: { [weak self, weak row] in
            if let self, let row { self.showOthers(row, anchor, rename: rename) }
        }) == true { return }
        if hostsPage != nil { select(row) }
        remotePopup?.close()
        let picker = remotePicker(row, inline: false)
        let controller = NSViewController()
        controller.view = picker
        let popup = NSPopover()
        popup.behavior = .transient
        popup.contentViewController = controller
        remotePopup = popup
        let source = anchor.window == nil || anchor.isHiddenOrHasHiddenAncestor || anchor.visibleRect.isEmpty ? terminal : anchor
        popup.show(relativeTo: source.bounds, of: source, preferredEdge: .maxX)
        if let rename { picker.beginEditing(rename) }
        else {
            picker.showFocus()
            if row.destination == "shell" && row.openID == nil && !row.remote.busy &&
                ["idle", "known", "unreadable"].contains(row.remote.state) {
                chooseRemote(picker, .refresh, row.remote.generation)
            }
        }
    }

    private func chooseRemote(_ picker: RemotePicker, _ operation: RemoteAction, _ generation: UInt64) {
        let source = picker.source
        let list = source.remote
        guard !checking, !closing, rows.contains(source), source.otherSource,
              source.attempt == picker.attempt, source.openID == nil, !list.busy,
              list.generation == generation,
              picker.inline ? card === picker : (remotePopup?.isShown == true &&
                                                 remotePopup?.contentViewController?.view === picker)
        else { picker.showError(hostError("manage.stale")); return }
        var command: Payload = ["attempt":source.attempt,"generation":generation]
        var landing = source.id
        var management = false
        var follow = false
        var draft: (name: String, token: String?, was: String)?
        switch operation {
        case .refresh:
            command["op"] = "remoteRefresh"
        case .shell:
            guard picker.inline, list.shell, source.selecting else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteShell"
        case .select(let token):
            guard let item = list.item(token) else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteSelect"
            command["token"] = token
            landing = item.number("landing")
            follow = true
        case .create(let name):
            guard list.canCreate else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteCreate"
            command["name"] = name
            draft = (name, nil, "")
            landing = list.landing
            management = true
            follow = true
        case .rename(let token, let name):
            guard list.item(token)?["canManage"] as? Bool == true else { picker.showError(hostError("manage.stale")); return }
            command["op"] = "remoteRename"
            command["token"] = token
            command["name"] = name
            draft = (name, token, list.item(token)?.string("name") ?? "")
            management = true
        }
        let fresh = landing == 0
        let target: SessionRow
        let original = current
        if fresh {
            nextView += 1
            target = SessionRow(nextView, host: source.target)
            place(target)
        } else if let row = rows.first(where: { $0.id == landing && $0.hostID == source.hostID }),
                  row.tmux, row.openID == nil, !row.disconnecting {
            target = row
        } else { picker.showError(hostError("manage.stale")); return }
        command["view"] = target.id
        let before = target.attempt
        let reuse = !fresh && target.destination != "pending" && target.stage != "disconnected"
        if follow {
            command["sourceView"] = source.id
            command["targetAttempt"] = before
            if !management { command["reuseOnly"] = reuse }
        }
        if fresh || ((management || (follow && !reuse)) && (current !== target || hostsPage != nil)) {
            select(target)
        }
        let origin = navigation
        target.managementAttempt = 0
        target.managing = management
        target.remoteError = ""
        let complete: (Payload) -> Void = { [weak self, weak target, weak source, weak picker, draft] result in
            guard let self, let target, !self.closing, self.rows.contains(target),
                  target.openID == result.number("id") || (target.openID == nil && result["id"] == nil) else { return }
            target.openID = nil
            target.managing = false
            if target.prompt?["command"] != nil {
                target.prompt = nil
                if self.current === target && !self.checking { self.dismiss() }
            }
            let active = self.navigation == origin && !self.checking && self.hostsPage == nil
            let refused = result["notApplied"] as? Bool == true && target.attempt == before
            let actual = self.rows.first { $0.id == result.data.number("view") && $0.hostID == target.hostID }
            if fresh && target.attempt == 0 && (!result.ok || actual !== target) {
                let next = self.neighbor(of: target)
                self.rows.removeAll { $0 === target }
                if self.current === target {
                    if let original, self.rows.contains(original) { self.select(original) }
                    else if let next { self.select(next) }
                    else { self.finish() }
                }
            }
            if refused && active, let draft, let source,
               self.review(draft.name, for: draft.token, was: draft.was, in: source, result.string("code")) {
                return
            }
            if result.ok {
                if active && follow, let actual { self.select(actual) }
                else if active && self.current === target && target.selecting && management {
                    self.clearPanel()
                    self.showState(target)
                }
            } else if target.attempt != before && target.stage == "disconnected" {
                self.connectionFailed(target,result.string("code"))
            } else if let source, self.rows.contains(source) {
                let cancelled = result.string("status") == "cancelled"
                let unknown = management && result["notApplied"] as? Bool != true
                let code = cancelled ? "cancelled" : result.string("code")
                if moke_notice("manage", code, 1) != 0 {
                    let text = unknown ? hostError("manage.unknown") : hostError("manage." + code, defaultKey: "manage.stale")
                    source.remoteError = text
                    let here = active && self.current === source
                    if here, let picker, self.card === picker { picker.showError(text) }
                    else if here, source.selecting { self.showState(source); (self.card as? RemotePicker)?.showError(text) }
                    else { self.report("manage", code, about: source, text) }
                }
            }
            if self.current === target && !self.checking && target.selecting && self.card == nil { self.showState(target) }
            (self.card as? RemotePicker)?.update()
            (self.remotePopup?.contentViewController?.view as? RemotePicker)?.update()
            self.updateSidebar()
        }
        target.openID = host.send(command,completion:complete)
        if target.openID == nil { complete(["code":"busy","notApplied":true]); return }
        if !picker.inline && (follow || management) { remotePopup?.close() }
        picker.update()
        updateSidebar()
    }

    private func review(_ name: String, for token: String?, was: String, in source: SessionRow, _ code: String) -> Bool {
        guard rows.contains(source), source.otherSource else { return false }
        updateSidebar()
        if source.selecting {
            guard current === source else { return false }
            if card == nil { showState(source) }
        } else if remotePopup?.isShown != true {
            guard !side.isCollapsed, let anchor = sidebar.others(of: source) else { return false }
            showOthers(source, anchor)
        }
        let picker = card as? RemotePicker ?? remotePopup?.contentViewController?.view as? RemotePicker
        guard let picker, picker.source === source else { return false }
        picker.update()
        return picker.review(name, for: token, was: was, hostError("manage." + (code == "stale" ? "review" : code)))
    }

    private func sendClose(_ row: SessionRow, requireUndo: Bool, token: String? = nil) {
        guard !row.disconnecting, rows.contains(row) else { return }
        let attempt = row.attempt
        row.disconnecting = true
        if current === row { terminal.acceptsInput = false }
        var command: Payload = ["op":"close", "view":row.id, "requireUndo":requireUndo, "attempt":attempt]
        if let token { command["closeToken"] = token }
        let done: (Payload) -> Void = { [weak self, weak row] result in
            guard let self, let row else { return }
            row.disconnecting = false
            guard !result.ok, self.rows.contains(row), !self.closing else { return }
            self.enableInput()
            if requireUndo && result.string("code") == "last" && row.attempt == attempt {
                self.closeSession(row, force: true)
            } else { self.remoteCloseError(row, result.string("code")) }
        }
        if host.send(command, completion:done) == nil { done([:]) }
    }

    private func remoteCloseError(_ row: SessionRow, _ code: String = "") {
        if current === row && hostsPage == nil { dismiss(); showState(row) }
        report("disconnect", code.isEmpty ? "stale" : code)
    }

    private func disconnect(_ row: SessionRow, force: Bool) {
        guard canOperate, !row.disconnecting else { return }
        checking = true
        terminal.acceptsInput = false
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
                self.enableInput()
                self.remoteCloseError(row, reply.string("code"))
                return
            }
            let commit: (Bool) -> Void = { [weak self] needsUndo in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                guard row.attempt == attempt, self.rows.contains(row) else { self.remoteCloseError(row); return }
                self.sendClose(row, requireUndo: needsUndo, token: token)
            }
            let note = closeNote([row], ["check":reply.data])
            if action == "close" || note.isEmpty { commit(guarded); return }
            self.panel(label("askDisconnect"),detail:note,confirm:label("disconnect"),
                       destructive:true,accept:{ commit(false) },reject:{ [weak self] in
                guard let self else { return }
                self.checking = false
                self.dismiss()
                if self.hostsPage == nil, let front = self.current { self.showState(front) }
            })
        }
        let command: Payload = ["op":"remoteCloseCheck","view":row.id,"attempt":attempt,"confirmClose":confirmClose || !guarded]
        if host.send(command,completion:decide) == nil { decide([:]) }
        DispatchQueue.main.asyncAfter(deadline:.now() + 1.5) { decide([:]) }
    }
}

extension Workspace {
    private func selectedGrid() -> Payload? {
        guard let row = current, row.stage == "ready", row.question == 0, hostsPage == nil,
              !inactive, !checking, !closing, card == nil, terminal.acceptsInput,
              window.firstResponder === terminal, let screen = terminal.shown else { return nil }
        let f = screen.frame
        guard f.view == row.id, f.binding == binding, f.attempt == row.attempt else { return nil }
        return ["view":row.id, "binding":binding, "attempt":row.attempt, "question":row.question,
                "serial":f.serial, "selection":f.selection, "revision":f.revision, "paneSample":row.paneSample]
    }

    func copySelection(to board: NSPasteboard, clear: Bool = true) {
        guard var request = selectedGrid(), request.number("selection") != 0,
              board.name != .general || window.isKeyWindow else { return }
        if board.name == .general { programCopy.changed(host) }
        request["op"] = "copy"
        let ticket = UUID()
        copyTicket = ticket
        let before = board.changeCount
        host.send(request) { [weak self] result in
            guard let self, self.copyTicket == ticket else { return }
            self.copyTicket = nil
            guard result.ok, let text = result.data["text"] as? String,
                  let current = self.selectedGrid(), board.changeCount == before,
                  board.name != .general || self.window.isKeyWindow,
                  ["view","binding","attempt","question","paneSample","selection","revision"].allSatisfy({
                      current.number($0) == request.number($0)
                  }),
                  result.data.number("selection") == request.number("selection"),
                  result.data.number("revision") == request.number("revision") else { return }
            // Blank cells alone must not replace what was copied before.
            if !text.isEmpty {
                board.clearContents()
                defer { if board.name == .general { self.programCopy.changed(self.host) } }
                guard board.setString(text, forType:.string) else {
                    self.report("copy", "clipboard")
                    return
                }
            }
            guard clear else { return }
            var done = request
            done["op"] = "copyDone"
            self.host.send(done)
        }
    }

    private func selectAllText() {
        guard var request = selectedGrid() else { return }
        copyTicket = nil
        request["op"] = "selectAll"
        host.send(request)
    }

    @objc func showFind() {
        guard !checking, !closing, !inactive, card == nil, hostsPage == nil,
              current?.stage == "ready", terminal.acceptsInput else { return }
        if let bar = findBar { window.makeFirstResponder(bar.field); bar.field.selectText(nil); return }
        terminal.discardComposition()
        let bar = FindBar(view: focus.view)
        let width = min(410, max(1, content.view.bounds.width - 16))
        bar.frame = NSRect(x:content.view.bounds.width - width - 8, y:content.view.bounds.height - 52,
                           width:width,height:44)
        bar.autoresizingMask = [.minXMargin,.minYMargin]
        content.view.addSubview(bar)
        findBar = bar
        let target = focus
        let sample = current?.paneSample ?? 0
        terminal.hideSearch = { [weak self] in self?.hideFind() }
        bar.dismiss = terminal.hideSearch
        bar.changed = { [weak self, weak bar] text in
            guard let self, let bar, self.findBar === bar, self.binding == target.binding,
                  self.terminal.acceptsInput else { return }
            let grid = self.terminal.grid
            let covered = max(0, Int(ceil((self.content.view.bounds.height - bar.frame.minY - grid.inset) / grid.height)))
            bar.reset()
            let request: Payload = ["op":"find", "view":target.view,"binding":target.binding,
                                    "attempt":target.attempt,"paneSample":sample,"text":text,"coveredRows":covered]
            let query = self.host.send(request) { [weak self, weak bar] reply in
                guard let self, let bar, self.findBar === bar, !reply.ok,
                      self.terminal.findQuery == reply.number("id") else { return }
                self.terminal.findQuery = 0
                bar.showError("findFailed")
            }
            self.terminal.findQuery = query ?? 0
            if query == nil { bar.showError("findFailed") }
        }
        bar.step = { [weak self, weak bar] newer in
            guard let self, let bar, self.findBar === bar, self.binding == target.binding,
                  self.terminal.acceptsInput, self.terminal.findQuery != 0, !bar.field.stringValue.isEmpty else { return }
            self.host.send(["op":"findStep","view":target.view,"query":self.terminal.findQuery,"newer":newer])
        }
        window.makeFirstResponder(bar.field)
    }

    func hideFind(send: Bool = true) {
        guard let bar = findBar else { return }
        let query = terminal.findQuery
        terminal.findQuery = 0
        terminal.hideSearch = nil
        findBar = nil
        bar.removeFromSuperview()
        if send && query != 0 {
            host.send(["op":"findClose","view":bar.viewID,"query":query])
        }
        if !closing && !checking && card == nil && hostsPage == nil { window.makeFirstResponder(terminal) }
    }
}
