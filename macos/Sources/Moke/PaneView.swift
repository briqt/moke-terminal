// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// One displayed session. Each binding gets a new input client, so a
/// delayed callback cannot acquire the next terminal's identity.
@MainActor final class PaneView: NSView {
    let host: Host
    private(set) var session: SessionRow?
    private(set) var terminal = TerminalView()
    let feedback = Notice()
    var findBar: FindBar?
    var uploadPanel: UploadPanel?
    var card: NSView?
    weak var fingerprintPanel: NSView?
    private weak var paste: PasteAnswer?
    private var copyOnSelection = false
    private var quickRightClick = false
    private var halfPoints = 21
    var copyTicket: UUID?
    private(set) var binding: UInt64 = 0
    private var selected = false
    private(set) var inactive = false
    private(set) var closing = false
    var checking = false { didSet { if checking { terminal.acceptsInput = false } } }
    var preferredWidth: CGFloat { 80 * terminal.grid.width + 2 * terminal.grid.inset }

    var changed: (() -> Void)?
    var requestClose: ((SessionRow) -> Void)?
    var showHosts: (() -> Void)?
    var updateHeader: (() -> Void)?
    var restorePageFocus: (() -> Void)?
    var changeDefault: (() -> Void)?
    var retry: ((SessionRow, String?) -> Void)?
    var sessionMenu: ((NSMenu, SessionRow, NSView) -> Void)?
    var remoteAction: ((RemotePicker, RemoteAction, UInt64) -> Void)?
    var reportIssue: ((String, String, SessionRow?) -> Void)?
    #if DEBUG
    var snapshot: ((Screen) -> Void)?
    #endif

    init(host: Host) {
        self.host = host
        super.init(frame: .zero)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        changed?()
    }

    func report(_ place: String, _ code: String, about row: SessionRow? = nil) {
        reportIssue?(place, code, row ?? session)
    }

    func applySettings(_ data: Payload) {
        copyOnSelection = data["copyOnSelect"] as? Bool == true
        quickRightClick = data["rightClickPaste"] as? Bool == true
        halfPoints = Int(data.number("font"))
        updateInput()
    }

    func prepare(_ row: SessionRow, start: () -> Void) {
        let target = MokeFocus(view: row.id, binding: host.nextBinding(), attempt: 0, question: 0)
        let scale = window?.backingScaleFactor ?? 1
        let size = GridMetrics(halfPoints: halfPoints, scale: scale).size(bounds, scale: scale)
        _ = host.surface(target, size)
        start()
        host.withdraw(target)
    }

    private func updateInput() {
        terminal.halfPoints = halfPoints
        terminal.autoCopy = copyOnSelection
        terminal.quickRightClick = quickRightClick
    }

    var focus: MokeFocus {
        MokeFocus(view: session?.id ?? 0, binding: binding, attempt: session?.attempt ?? 0,
                  question: session?.question ?? 0)
    }

    func showFallback(_ row: SessionRow) {
        guard row.stage == "ready", let text = row.fallback else { return }
        row.fallback = nil
        feedback.show(text, action: StripButton(label("changeDefault")) { [weak self] in self?.changeDefault?() })
    }

    private func withdraw() {
        guard !terminal.retired else { return }
        terminal.retire()
        if let target = terminal.readTarget { host.withdraw(target) }
        selected = false
    }

    func bind(_ row: SessionRow) {
        guard !closing else { return }
        clearPanel()
        row.control?.dismissed = false
        session = row
        rebind()
    }

    func rebind() {
        guard let row = session, !closing else { return }
        closeFind()
        copyTicket = nil
        withdraw()
        terminal.removeFromSuperview()
        binding = host.nextBinding()
        let next = TerminalView()
        next.setAccessibilityElement(true)
        next.setAccessibilityRole(.group)
        next.setAccessibilityLabel(row.sessionTitle)
        terminal = next
        updateInput()
        next.telnetMenu = { [weak self] menu in self?.addTelnetMenu(menu) }
        next.sessionActions = { [weak self, weak next] menu in
            guard let self, let next, terminal === next, let row = session else { return }
            menu.addItem(.separator())
            sessionMenu?(menu, row, next)
        }
        next.frame = bounds
        next.autoresizingMask = [.width, .height]
        addSubview(next, positioned: .below, relativeTo: nil)
        feedback.bind(next)
        showStatus()
        let target = focus
        next.sendAttachment = { [weak self] offer in
            guard let self, binding == target.binding else { return }
            switch offer {
            case .files(let paths):
                host.send(["op":"dropFiles","view":target.view,"attempt":target.attempt,
                           "binding":target.binding,"paths":paths]) { [weak self] reply in
                    guard let self, let row = session, binding == target.binding, !reply.ok else { return }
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
            if let self { self.host.programCopy.changed(self.host) }
        }
        next.sendPointer = { [weak self] serial, event in
            guard let self, self.binding == target.binding else { return }
            if event.action == 0 { self.copyTicket = nil }
            self.host.pointer(target, serial, event)
        }
        next.copyText = { [weak self] in self?.copySelection(to: .general) }
        next.selectText = { [weak self] in self?.selectAllText() }
        next.showSearch = { [weak self] in self?.openFind() }
        if let retained = session?.retained {
            // The frozen frame belongs to the previous binding. Its display
            // must not acknowledge a new candidate with the same serial.
            next.image = retained
        } else {
            next.presented = { [weak host] in host?.presented(target.binding, $0) }
        }
        selected = false
        next.resized = { [weak self, weak next] size in
            guard let self, let next, terminal === next else { return }
            resize(target, size)
        }
        next.hiddenInput = target.question != 0
        next.updateSize()
        enableInput()
        if card == nil && !checking { focusTerminal() }
    }

    func enableInput() {
        let stage = session?.stage
        let available = session?.control?.command == nil && !closing && !checking && card == nil
        terminal.acceptsFiles = available && stage == "ready"
        terminal.acceptsInput = available && !inactive && (stage == "ready" || stage == "asking")
        updateUpload(focus, disconnected: available && stage == "disconnected")
    }

    private func resize(_ target: MokeFocus, _ size: MokeSize) {
        guard let result = host.surface(target, size, select: !selected) else { return }
        if result == MOKE_OK {
            selected = true
        } else if result == MOKE_BUSY {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.016) { [weak terminal] in
                if terminal?.retired == false { terminal?.updateSize() }
            }
        }
        feedback.position()
    }

    func resize() {
        feedback.position()
        uploadPanel?.position()
    }

    func focusTerminal() {
        guard session != nil, !closing, !checking else { return }
        if let question = card as? QuestionPanel { question.focus() }
        else if let picker = card as? RemotePicker { picker.showFocus() }
        else { window?.makeFirstResponder(terminal) }
    }

    func setFocus(_ active: Bool) {
        inactive = !active
        if !active {
            copyTicket = nil
            terminal.acceptsInput = false
        } else if session != nil && card == nil && !closing {
            if terminal.retired { rebind() } else { enableInput() }
        }
    }

    func detach() {
        closeFind()
        clearPanel()
        copyTicket = nil
        feedback.leave()
        uploadPanel?.removeFromSuperview()
        uploadPanel = nil
        withdraw()
        terminal.isHidden = true
        session = nil
    }

    func stop() {
        guard !closing else { return }
        closing = true
        closeFind(send: false)
        detach()
        feedback.removeFromSuperview()
    }

    func finish() {
        stop()
        terminal.removeFromSuperview()
    }

    func retainFrame(for row: SessionRow) {
        if session === row, row.retained == nil, terminal.image?.frame.view == row.id { row.retained = terminal.image }
    }

    func receive(_ screen: Screen) {
        guard !closing, let row = session, screen.frame.view == row.id,
              screen.frame.binding == binding, screen.frame.attempt == row.attempt,
              row.retained == nil, !row.restarting else { return }
        terminal.image = screen
        feedback.position()
        if row.stage == "disconnected" && row.hostID != nil { row.retained = screen }
        #if DEBUG
        snapshot?(screen)
        #endif
    }

    func refresh(_ row: SessionRow, _ change: SessionRow.Change) {
        guard session === row else { return }
        if row.stage == "disconnected" && row.hostID != nil { retainFrame(for: row) }
        if row.stage != "ready" { closeFind() }
        let comparing = fingerprintPanel.map { card === $0 } ?? false
        if comparing && change.pin { dismiss() }
        if (change.connection || (change.wasSelecting && !row.selecting && card is RemotePicker)) && !checking { dismiss() }
        if change.rebind { rebind() }
        else if terminal.accessibilityLabel() != row.sessionTitle { terminal.setAccessibilityLabel(row.sessionTitle) }
        showFallback(row)
        enableInput()
        if !checking && (!comparing || change.pin || change.connection) &&
            (row.stage == "disconnected" || (change.connection && row.prompt != nil) ||
             (row.selecting && row.prompt == nil && (card == nil || card is RemotePicker))) {
            showState(row)
        } else if change.pin {
            showStatus()
        }
    }

    func receive(_ message: Payload, for row: SessionRow) {
        guard !closing, message.number("view") == row.id else { return }
        let value = message["value"] as? Payload ?? [:]
        switch message.string("event") {
        case "find":
            guard session === row, let bar = findBar, terminal.findQuery != 0,
                  value.number("query") == terminal.findQuery else { return }
            if value["closed"] as? Bool == true { closeFind(send:false) }
            else { bar.update(value) }
            return
        case "upload":
            row.upload = value.string("state") == "closed" ? nil : value
            if session === row { enableInput() }
            return
        case "programCopy":
            if session === row && copyTicket == nil, let window {
                host.programCopy.received(value, host:host, window:window, terminal:terminal)
            }
            return
        case "openLink":
            if session === row { terminal.openLink(value) }
            return
        case "selectionReady":
            if copyOnSelection, session === row, let f = terminal.shown?.frame,
               value.number("attempt") == row.attempt, value.number("question") == row.question,
               value.number("binding") == binding, value.number("serial") == f.serial,
               value.number("selection") == f.selection, value.number("revision") == f.revision {
                copySelection(to:.general, clear:false)
            }
            return
        case "controlRequired":
            guard value.number("attempt") == row.attempt, row.stage != "disconnected" else { return }
            row.requireControl(challenge: value["challenge"] as? Bool == true)
        case "trustNotSaved", "passwordNotSaved":
            guard let source = row.warningSource(value) else { return }
            let note = source + " · " + hostError(message.string("event"))
            if !row.warnings.contains(note) { row.warnings.append(note) }
            if session === row, card == nil { showStatus() }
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
            if row === session && row.acceptsPrompt(value) && !checking { showState(row) }
        case "dismiss", "manageDismiss":
            if row.samePrompt(value) {
                row.prompt = nil
                if row === session && !checking {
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
            guard session === row && !checking else { return }
            let preview = (value["first"] as? [String] ?? []).joined(separator: "\n")
            let lines = value.number("lines")
            panel(lines == 1 ? label("pasteLine") : String(format: label("pasteTitle"), lines),
                  detail: label("pasteNote") + "\n\n" + preview, confirm: label("paste"),
                  accept: { [weak self] in answer.give(true); self?.dismiss() },
                  reject: { [weak self] in self?.dismiss() })
            paste = answer
        default: return
        }
        updateHeader?()
        showStatus()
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
    // The panel holds it, on the main thread.
    deinit { MainActor.assumeIsolated { give(false) } }

    func give(_ yes: Bool) {
        guard !given else { return }
        given = true
        host.send(["op":"pasteDecision", "view":view, "token":token, "accept":yes])
    }
}
