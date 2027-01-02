// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import UniformTypeIdentifiers

@MainActor final class Settings: NSWindowController, NSToolbarDelegate {
    private enum Pane: String, CaseIterable {
        case appearance, terminal, backup, about

        var title: String { label("prefs." + rawValue) }
        var id: NSToolbarItem.Identifier { .init(rawValue) }
        var symbol: String {
            switch self {
            case .appearance: "circle.lefthalf.filled"
            case .terminal: "terminal"
            case .backup: "externaldrive"
            case .about: "info.circle"
            }
        }
    }

    private let updates = Updates()
    private var refreshPending = false
    private var readRevision = 0
    lazy var backups = BackupPanel(host: host) { [weak self] in self?.fit() }
    private let host: Host
    private let apply: (Payload) -> Void
    private var pane = Pane.appearance
    private var generation = 0
    private var noticeRequested = false
    private let status = NSTextField(wrappingLabelWithString: "")
    private let theme = NSPopUpButton()
    private let sample = NSBox()
    private lazy var schemes = Schemes(sample: sample, preview: preview)
    private let contrast = NSSwitch()
    private lazy var contrastNote = hint(label("prefs.systemContrast"))
    private let shell = NSPopUpButton()
    private var defaults = Payload()
    private let folder = NSPopUpButton()
    private let rightClick = NSPopUpButton()
    private let transparency = NSSwitch()
    private let ask = NSSwitch()
    private let restore = NSSwitch()
    private let autoCopy = NSSwitch()
    private let tmux = NSSwitch()
    private let size = NSStepper()
    private let reset = HostButton(label("prefs.reset"))
    private let points = NSTextField(labelWithString: "")
    private let preview = NSTextField(labelWithString: "")
    private let themes = ["system", "light", "dark"]
    private var stored: Payload = [:]
    private var inFlight: Payload = [:]
    private var queued: Payload = [:]
    private var reading = false
    private var catalog: Payload?
    private var menuRequest = 0
    private var settingsError: String?
    private var menuError = false

    init(host: Host, apply: @escaping (Payload) -> Void) {
        self.host = host
        self.apply = apply
        let panel = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 540, height: 320),
                             styleMask: [.titled, .closable], backing: .buffered, defer: true)
        super.init(window: panel)
        updates.save = { [weak self] patch in
            self?.queued.merge(patch) { _, value in value }
            self?.flush()
        }
        updates.resize = { [weak self] in self?.fit() }
        NotificationCenter.default.addObserver(self, selector: #selector(willCloseSettings),
            name: NSWindow.willCloseNotification, object: panel)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshAfterBackup),
            name: Host.backupRefresh, object: host)
        panel.isReleasedWhenClosed = false
        panel.tabbingMode = .disallowed
        panel.toolbarStyle = .preference
        let toolbar = NSToolbar(identifier: "Preferences")
        toolbar.allowsUserCustomization = false
        toolbar.displayMode = .iconAndLabel
        toolbar.delegate = self
        panel.toolbar = toolbar
        status.textColor = .systemRed
        status.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        status.isHidden = true
        theme.addItems(withTitles: themes.map { label("prefs." + $0) })
        folder.addItems(withTitles: [label("prefs.current"), label("prefs.home")])
        rightClick.addItems(withTitles: [label("prefs.openMenu"), label("prefs.copyOrPaste")])
        size.minValue = 12
        size.maxValue = 72
        size.increment = 1
        size.valueWraps = false
        reset.invoke = { [weak self] in self?.changeFont(by: 0) }
        shell.autoenablesItems = false
        shell.widthAnchor.constraint(lessThanOrEqualToConstant: 234).isActive = true
        size.setAccessibilityLabel(label("prefs.font"))
        for control: NSControl in [theme, schemes, contrast, shell, folder, rightClick, transparency, ask, restore, autoCopy, tmux, size] {
            control.target = self
            control.action = #selector(change(_:))
            control.isEnabled = false
        }
        sample.boxType = .custom
        sample.cornerRadius = 8
        sample.borderWidth = 0
        sample.contentViewMargins = .zero
        sample.heightAnchor.constraint(equalToConstant: 68).isActive = true
        sample.addSubview(preview)
        preview.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            preview.leadingAnchor.constraint(equalTo: sample.leadingAnchor, constant: 10),
            preview.trailingAnchor.constraint(equalTo: sample.trailingAnchor, constant: -10),
            preview.centerYAnchor.constraint(equalTo: sample.centerYAnchor)
        ])
        preview.stringValue = label("prefs.sample")
        preview.lineBreakMode = .byTruncatingTail
        preview.alignment = .center
        preview.textColor = .white
        preview.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        preview.setAccessibilityLabel(label("prefs.preview"))
        NSWorkspace.shared.notificationCenter.addObserver(
            self, selector: #selector(showContrast),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        render()
        switchPane(.appearance)
        panel.center()
    }

    required init?(coder: NSCoder) { fatalError() }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Pane.allCases.map(\.id)
    }
    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }
    func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        guard let page = Pane(rawValue: id.rawValue) else { return nil }
        let item = NSToolbarItem(itemIdentifier: id)
        item.label = page.title
        item.image = NSImage(systemSymbolName: page.symbol, accessibilityDescription: page.title)
        item.target = self
        item.action = #selector(choosePane(_:))
        return item
    }

    @objc private func choosePane(_ item: NSToolbarItem) {
        if let page = Pane(rawValue: item.itemIdentifier.rawValue) { switchPane(page) }
    }

    override func showWindow(_ sender: Any?) {
        switchPane(pane)
        load()
        super.showWindow(sender)
    }

    func showDefault() {
        switchPane(.terminal)
        load()
        super.showWindow(nil)
        window?.makeFirstResponder(shell)
    }

    func showAbout(reportID: String? = nil) {
        switchPane(.about)
        if let reportID { reports(selected: reportID) }
        super.showWindow(nil)
    }

    func checkCrashNotice(_ show: @escaping (String?) -> Void) {
        guard !noticeRequested else { return }
        noticeRequested = true
        let done: (Payload) -> Void = { reply in
            let id = reply.data.string("reportId")
            show(reply.ok && !id.isEmpty ? id : nil)
        }
        if host.send(["op": "crashNotice"], completion: done) == nil { done([:]) }
    }

    @objc private func willCloseSettings() {
        if pane == .backup { backups.leave() }
    }

    @objc private func refreshAfterBackup() {
        readRevision += 1
        refreshPending = true
        load()
        if pane == .terminal { refreshShells() }
    }

    func showBackups() { switchPane(.backup) }

    private func switchPane(_ page: Pane) {
        if pane == .backup && page != .backup { backups.leave() }
        pane = page
        window?.toolbar?.selectedItemIdentifier = page.id
        switch page {
        case .appearance:
            let control = NSStackView(views: [points, size, reset])
            display(page.title, [
                sample,
                row("prefs.theme", theme),
                row("prefs.scheme", schemes),
                row("prefs.contrast", contrast), contrastNote,
                row("prefs.transparency", transparency),
                row("prefs.font", control)
            ])
        case .terminal:
            let note = hint(label("prefs.tmuxNote"))
            display(page.title, [
                row("prefs.default", shell), row("prefs.start", folder),
                row("prefs.restoreWindow", restore), row("prefs.confirmClose", ask), NSBox.separator(),
                row("prefs.rightClick", rightClick), row("prefs.copyOnSelect", autoCopy),
                row("prefs.tmuxScroll", tmux), note
            ])
            refreshShells()
        case .backup:
            generation += 1
            window?.title = page.title
            if let window { backups.show(in: window) }
        case .about:
            about()
        }
        showSettingsError()
    }

    private func row(_ key: String, _ control: NSView) -> NSStackView {
        let title = NSTextField(labelWithString: label(key))
        control.setAccessibilityLabel(title.stringValue)
        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let stack = NSStackView(views: [title, spacer, control])
        stack.alignment = .centerY
        stack.heightAnchor.constraint(greaterThanOrEqualToConstant: 26).isActive = true
        return stack
    }

    private func hint(_ value: String) -> NSTextField {
        let text = NSTextField(wrappingLabelWithString: value)
        text.textColor = .secondaryLabelColor
        text.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        text.preferredMaxLayoutWidth = 488
        return text
    }

    private func display(_ title: String, _ contents: [NSView]) {
        guard let window else { return }
        generation += 1
        window.title = title
        status.isHidden = true
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 20, left: 26, bottom: 20, right: 26)
        for child in contents + [status] {
            stack.addArrangedSubview(child)
            if !(child is NSButton) {
                child.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -52).isActive = true
            }
        }
        stack.widthAnchor.constraint(equalToConstant: 540).isActive = true
        window.contentView = stack
        fit()
    }

    private func fit() {
        guard let window, let content = window.contentView else { return }
        let top = window.frame.maxY
        let desired = window.frameRect(forContentRect: NSRect(origin: .zero, size: content.fittingSize))
        let frame = NSRect(x: window.frame.minX, y: top - desired.height,
                           width: desired.width, height: desired.height)
        window.setFrame(window.constrainFrameRect(frame, to: window.screen), display: true)
        content.layoutSubtreeIfNeeded()
    }

    private func message(_ key: String?) {
        status.stringValue = key.map(label) ?? ""
        status.isHidden = key == nil
        fit()
    }

    private func showSettingsError() {
        guard pane != .about, pane != .backup else { return }
        message(settingsError ?? ((menuError && pane == .terminal) ? "prefs.shellError" : nil))
    }

    func load() {
        guard !reading, inFlight.isEmpty, queued.isEmpty else { return }
        let revision = readRevision
        let restoring = refreshPending
        refreshPending = false
        reading = true
        let done: (Payload) -> Void = { [weak self] reply in
            guard let self else { return }
            self.reading = false
            guard self.readRevision == revision else { self.flush(); return }
            self.settingsError = reply.ok ? nil : "prefs.readError"
            if reply.ok {
                self.stored = reply.data
                if restoring && self.updates.loaded { self.updates.restore(reply.data) }
                if !self.updates.loaded {
                    self.updates.load(reply.data, in: self.window)
                    if self.window?.title == Pane.about.title { self.about() }
                }
                self.apply(reply.data)
                self.window?.appearance = NSApp.appearance
            }
            self.render()
            self.showSettingsError()
            self.flush()
        }
        if host.send(["op": "settings"], completion: done) == nil { done([:]) }
    }

    private func refreshShells() {
        menuRequest += 1
        let request = menuRequest
        let done: (Payload) -> Void = { [weak self] reply in
            guard let self, self.menuRequest == request else { return }
            self.menuError = !reply.ok
            if reply.ok { self.catalog = reply.data }
            self.render()
            self.showSettingsError()
        }
        host.send(["op":"hosts"]) { [weak self, request] reply in
            guard let self, menuRequest == request else { return }
            defaults = reply.ok ? reply.data : [:]
            render()
        }
        if host.send(["op": "shells", "refresh": true], completion: done) == nil { done([:]) }
    }

    // One write is in progress. Newer edits stay visible until the worker
    // commits their patch or returns an error and restores the last snapshot.
    func chooseDefault(_ value: Any, name: String) {
        guard !stored.isEmpty else { return }
        queued["defaultHostName"] = name
        edit("defaultShell", value)
    }
    private func edit(_ key: String, _ value: Any) {
        guard !stored.isEmpty else { return }
        queued[key] = value
        render()
        flush()
    }

    private func flush() {
        if refreshPending && queued.isEmpty { load(); return }
        guard !reading, inFlight.isEmpty, !queued.isEmpty else { return }
        inFlight = queued
        queued.removeAll()
        let done: (Payload) -> Void = { [weak self] reply in
            guard let self else { return }
            let changedShell = self.inFlight["defaultShell"] != nil
            self.inFlight.removeAll()
            self.settingsError = reply.ok ? nil : "prefs.writeError"
            if reply.ok {
                self.stored = reply.data
                self.apply(reply.data)
                self.window?.appearance = NSApp.appearance
            }
            self.render()
            self.showSettingsError()
            if changedShell { self.refreshShells() }
            self.flush()
        }
        if host.send(["op": "set", "patch": inFlight], completion: done) == nil { done([:]) }
    }

    func changeFont(by delta: Int) {
        edit("font", delta == 0 ? 0 : min(72, max(12, size.integerValue + delta)))
    }

    @objc private func change(_ sender: NSControl) {
        switch sender {
        case theme where themes.indices.contains(theme.indexOfSelectedItem): edit("theme", themes[theme.indexOfSelectedItem])
        case schemes:
            guard !stored.isEmpty, let patch = schemes.patch else { return }
            for (key, value) in patch { queued[key] = value }
            render()
            flush()
        case contrast: edit("highContrast", contrast.state == .on)
        case shell: chooseDefault(shell.selectedItem?.representedObject ?? NSNull(), name: shell.titleOfSelectedItem ?? "")
        case folder: edit("newTabAtHome", folder.indexOfSelectedItem == 1)
        case size: edit("font", size.integerValue)
        case restore: edit("restoreWindow", restore.state == .on)
        case ask: edit("confirmClose", ask.state == .on)
        case transparency: edit("transparent", transparency.state == .on)
        case rightClick: edit("rightClickPaste", rightClick.indexOfSelectedItem == 1)
        case autoCopy: edit("copyOnSelect", autoCopy.state == .on)
        case tmux: edit("tmuxScroll", tmux.state == .on)
        default: break
        }
    }

    private static let typeface: CGFont? = {
        guard let url = Bundle.moke.url(forResource: "jetbrains_mono", withExtension: "ttf"),
              let data = CGDataProvider(url: url as CFURL) else { return nil }
        return CGFont(data)
    }()

    // The system turns it on by itself, whatever the switch says.
    @objc private func showContrast() {
        let hidden = contrast.state == .on || !DisplayOptions.increasedContrast()
        guard contrastNote.isHidden != hidden else { return }
        contrastNote.isHidden = hidden
        if pane == .appearance { fit() }
    }

    private func render() {
        let data = stored.merging(inFlight) { _, v in v }.merging(queued) { _, v in v }
        for control: NSControl in [theme, schemes, contrast, folder, rightClick, transparency, ask, restore, autoCopy, tmux, size] {
            control.isEnabled = !stored.isEmpty
        }
        reset.isEnabled = !stored.isEmpty
        schemes.update(data)
        theme.selectItem(at: themes.firstIndex(of: data.string("theme")) ?? 0)
        for (control, key) in [(restore, "restoreWindow"), (ask, "confirmClose"), (transparency, "transparent"),
                               (autoCopy, "copyOnSelect"), (tmux, "tmuxScroll"), (contrast, "highContrast")] {
            control.state = data[key] as? Bool == true ? .on : .off
        }
        showContrast()
        rightClick.item(at: 1)?.title = label(autoCopy.state == .on ? "paste" : "prefs.copyOrPaste")
        rightClick.selectItem(at: data["rightClickPaste"] as? Bool == true ? 1 : 0)
        folder.selectItem(at: data["newTabAtHome"] as? Bool == true ? 1 : 0)
        let halfPoints = Int(data.number("font"))
        size.integerValue = halfPoints == 0 ? 21 : halfPoints
        points.stringValue = (size.doubleValue / 2).formatted() + " pt"
        let pointSize = CGFloat(size.doubleValue / 2)
        if let font = Self.typeface {
            preview.font = CTFontCreateWithGraphicsFont(font, pointSize, nil, nil) as NSFont
        } else {
            preview.font = .monospacedSystemFont(ofSize: pointSize, weight: .regular)
        }
        shell.removeAllItems()
        let items = catalog?["items"] as? [Payload] ?? []
        let automatic = items.first { $0.string("id") == catalog?.string("automatic") }?.string("name") ?? ""
        shell.addItem(withTitle: automatic.isEmpty ? label("prefs.auto") :
                        String(format: label("prefs.automatic"), automatic))
        let selected = data.string("defaultShell")
        for item in items {
            let option = NSMenuItem(title: item.string("name"), action: nil, keyEquivalent: "")
            option.representedObject = item.string("id")
            shell.menu?.addItem(option)
        }
        let hosts = defaults.launchable
        if !hosts.isEmpty { shell.menu?.addItem(.separator()) }
        for card in hosts {
            let item = NSMenuItem(title: card.launchTitle, action: nil, keyEquivalent: "")
            item.representedObject = card.defaultTarget
            shell.menu?.addItem(item)
        }
        if let target = data["defaultShell"] as? Payload {
            if let match = shell.itemArray.first(where: { ($0.representedObject as? NSDictionary)?.isEqual(to: target) == true }) {
                shell.select(match)
            } else {
                missingDefault(target["sshConfig"] as? String ?? data.string("defaultHostName"))
            }
        } else if let i = items.firstIndex(where: { $0.string("id") == selected }) {
            shell.selectItem(at: i + 1)
        } else if !selected.isEmpty && catalog != nil {
            let name = data.string("defaultHostName")
            missingDefault(name.isEmpty && selected.hasPrefix("unix:") ? (selected as NSString).lastPathComponent : name)
        }
        shell.isEnabled = !stored.isEmpty && catalog != nil
        shell.toolTip = shell.titleOfSelectedItem
    }

    private func missingDefault(_ name: String) {
        let missing = label("prefs.missing")
        let item = NSMenuItem(title: name.isEmpty ? missing : name + " · " + missing, action:nil, keyEquivalent:"")
        item.isEnabled = false
        shell.menu?.addItem(item)
        shell.select(item)
    }

    private func about() {
        let info = Bundle.moke.infoDictionary
        let version = info?["MokeReleaseVersion"] as? String ?? info?["CFBundleShortVersionString"] as? String ?? ""
        let app = NSTextField(labelWithString: label("app") + "  " + version + "  ·  arm64")
        app.font = .systemFont(ofSize: 17, weight: .semibold)
        let links = NSStackView()
        let project = updateAnswer(["ask":"repository"]).string("url")
        for (key, path) in [("prefs.project", ""), ("prefs.changelog", "/releases")] where !project.isEmpty {
            let button = HostButton(label(key)) {
                if let url = URL(string: project + path) {
                    NSWorkspace.shared.open(url)
                }
            }
            links.addArrangedSubview(button)
        }
        let notice = NSPopUpButton()
        notice.isEnabled = false
        let open = HostButton(label("prefs.open")) { [weak self, weak notice] in
            guard let file = notice?.selectedItem?.representedObject as? String,
                  let title = notice?.titleOfSelectedItem else { return }
            self?.license(file, title: title)
        }
        open.isEnabled = false
        let reports = HostButton(label("prefs.reports")) { [weak self] in self?.reports() }
        let header = NSStackView(views: [app, links])
        header.orientation = .vertical
        header.alignment = .centerX
        display(Pane.about.title, [header, NSBox.separator()] + updates.rows() + [NSBox.separator(),
                                    row("prefs.licenses", NSStackView(views: [notice, open])),
                                    row("prefs.diagnostics", reports)])
        let ticket = generation
        Task { [weak self, weak notice, weak open] in
            let files = await Task.detached(priority: .utility) { Self.licenseFiles() }.value
            guard let self, generation == ticket, let notice, let open else { return }
            guard !files.isEmpty else { message("prefs.licenseError"); return }
            let titles = ["LICENSE": "prefs.projectLicense", "fonts.txt": "prefs.fonts",
                          "network.txt": "prefs.network", "terminal.txt": "prefs.engine",
                          "rust.txt": "prefs.rust"]
            for file in files {
                let title = titles[file].map(label) ?? file
                let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
                item.representedObject = file
                notice.menu?.addItem(item)
            }
            notice.selectItem(at: 0)
            notice.isEnabled = true
            open.isEnabled = true
        }
    }

    nonisolated private static func licenseFiles() -> [String] {
        guard let folder = Bundle.moke.resourceURL?.appendingPathComponent("licenses"),
              let files = try? FileManager.default.contentsOfDirectory(
                at: folder, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey],
                options: .skipsHiddenFiles) else { return [] }
        return files.compactMap { file -> String? in
            guard let info = try? file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]),
                  info.isRegularFile == true, info.isSymbolicLink != true else { return nil }
            return file.lastPathComponent
        }.sorted()
    }

    private func reader(_ text: String, title: String) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.heightAnchor.constraint(equalToConstant: 260).isActive = true
        if let view = scroll.documentView as? NSTextView {
            view.isEditable = false
            view.isSelectable = true
            view.isRichText = false
            view.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
            view.textContainerInset = NSSize(width: 8, height: 8)
            view.setAccessibilityLabel(title)
            view.string = text
        }
        return scroll
    }

    private func license(_ file: String, title: String) {
        guard let root = Bundle.moke.resourceURL else { message("prefs.licenseError"); return }
        let back = HostButton(label("back")) { [weak self] in self?.about() }
        let view = reader(label("loading"), title: title)
        display(title, [view, back])
        let ticket = generation
        let path = root.appendingPathComponent("licenses").appendingPathComponent(file)
        Task { [weak self] in
            let text = await Task.detached(priority: .utility) { try? String(contentsOf: path, encoding: .utf8) }.value
            guard let self, self.generation == ticket else { return }
            (view.documentView as? NSTextView)?.string = text ?? label("prefs.licenseError")
        }
    }

    private func reports(selected: String? = nil) {
        let back = HostButton(label("back")) { [weak self] in self?.about() }
        let retry = HostButton(label("retry")) { [weak self] in self?.reports(selected: selected) }
        let tools = NSStackView(views: [back, retry])
        let title = label("prefs.reports")
        display(title, [hint(label("loading")), tools])
        let ticket = generation
        let done: (Payload) -> Void = { [weak self] reply in
            guard let self, self.generation == ticket else { return }
            guard reply.ok, let entries = reply.data["reports"] as? [Payload] else {
                self.display(title, [self.hint(label("prefs.reportsError")), tools])
                return
            }
            var rows: [NSView] = [self.hint(label("prefs.localReports"))]
            if entries.isEmpty { rows.append(self.hint(label("prefs.empty"))) }
            let dates = ISO8601DateFormatter()
            dates.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            for entry in entries {
                let id = entry.string("id")
                let remove = HostButton(label("delete")) { [weak self] in self?.delete(id) }
                if let report = entry["report"] as? Payload, report.string("reportId") == id,
                   report["_capture"] == nil,
                   let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) {
                    if selected == id { self.report(id, data: data); return }
                    let raw = report.string("createdAt")
                    let time = dates.date(from: raw)?.formatted(date: .abbreviated, time: .standard) ?? raw
                    let name = time + "  ·  " + report.string("appVersion") + "  ·  " + report.string("abi")
                    let show = HostButton(name) { [weak self] in self?.report(id, data: data) }
                    rows.append(NSStackView(views: [show, NSView(), remove]))
                } else {
                    rows.append(self.row("prefs.damaged", remove))
                }
            }
            rows.append(tools)
            self.display(title, rows)
        }
        if host.send(["op": "crashes"], completion: done) == nil { done([:]) }
    }

    private func report(_ id: String, data: Data) {
        let title = label("prefs.reports")
        let text = String(decoding: data, as: UTF8.self)
        let back = HostButton(label("back")) { [weak self] in self?.reports() }
        let copy = HostButton(label("copy")) { [weak self] in
            let board = NSPasteboard.general
            board.clearContents()
            self?.message(board.setString(text, forType: .string) ? nil : "prefs.copyError")
        }
        let save = HostButton(label("prefs.saveAs")) { [weak self] in self?.save(id, data: data) }
        let remove = HostButton(label("delete")) { [weak self] in self?.delete(id) }
        display(title, [reader(text, title: title), NSStackView(views: [back, NSView(), copy, save, remove])])
    }

    private func save(_ id: String, data: Data) {
        guard let window else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "moke-crash-\(id).json"
        let ticket = generation
        panel.beginSheetModal(for: window) { [weak self] answer in
            guard answer == .OK, let url = panel.url else { return }
            Task { [weak self] in
                do {
                    try await Task.detached(priority: .utility) { try data.write(to: url, options: .atomic) }.value
                } catch {
                    if self?.generation == ticket { self?.message("prefs.saveError") }
                }
            }
        }
    }

    private func delete(_ id: String) {
        guard let window else { return }
        let confirm = NSAlert()
        confirm.messageText = label("prefs.confirmDelete")
        confirm.informativeText = label("prefs.cannotUndo")
        confirm.addButton(withTitle: label("cancel")).keyEquivalent = "\u{1b}"
        confirm.addButton(withTitle: label("delete")).hasDestructiveAction = true
        let ticket = generation
        confirm.beginSheetModal(for: window) { [weak self] choice in
            guard let self, self.generation == ticket, choice == .alertSecondButtonReturn else { return }
            let done: (Payload) -> Void = { [weak self] reply in
                guard let self, self.generation == ticket else { return }
                if reply.ok || reply.string("code") == "missing" { self.reports() }
                else { self.message("prefs.deleteError") }
            }
            if self.host.send(["op": "deleteCrash", "reportId": id], completion: done) == nil { done([:]) }
        }
    }
}

private extension NSBox {
    static func separator() -> NSBox {
        let box = NSBox()
        box.boxType = .separator
        return box
    }
}
