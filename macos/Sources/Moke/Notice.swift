// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// A button in the strip. An inline button of the system looks as if it couldn't be pressed. Its words
/// are gray, and in a window behind others macOS 26 draws nothing around them.
@MainActor final class StripButton: HostButton {
    private var ink: NSColor { isEnabled ? .textColor : .disabledControlTextColor }
    private var words: NSAttributedString {
        NSAttributedString(string: title, attributes: [.font: NSFont.systemFont(ofSize: 11, weight: .bold), .foregroundColor: ink])
    }
    private var shape: NSBezierPath {
        let area = bounds.insetBy(dx: 0.5, dy: 0.5)
        return NSBezierPath(roundedRect: area, xRadius: area.height / 2, yRadius: area.height / 2)
    }
    override func sizeToFit() {
        setFrameSize(NSSize(width: ceil(words.size().width) + 20, height: 20))
    }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.labelColor.withAlphaComponent(!isEnabled ? 0.08 : isHighlighted ? 0.36 : 0.18).setFill()
        shape.fill()
        if DisplayOptions.increasedContrast() {
            ink.setStroke()
            shape.stroke()
        }
        let size = words.size()
        words.draw(at: NSPoint(x: (bounds.width - size.width) / 2, y: (bounds.height - size.height) / 2))
    }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() { shape.fill() }
}

// A single floating row. The terminal never participates in its layout.
@MainActor final class Notice: NSView {
    private let message = NSTextField(labelWithString: "")
    private var actions: [StripButton] = []
    /// The background of a terminal that has not drawn anything, as 0xRRGGBB.
    private var paper: UInt32 = 0
    private var expiry: Task<Void, Never>?
    private var hovering = false
    private var brief: String?
    private var briefAction: StripButton?
    private var status: (text: String, command: UInt64?, cancel: StripButton?)?
    private var report: (() -> Void)?
    private var end: (text: String, actions: [StripButton], preferBottom: Bool)?
    private weak var area: NSView?
    private var anchor: (() -> TerminalView?)?
    var changed: (() -> Void)?
    var hasAction: Bool { end != nil || !actions.isEmpty }
    /// Whether it is at the bottom, once that is known.
    private var side: Bool?
    var text: String { message.stringValue }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 10
        layer?.masksToBounds = true
        message.font = .systemFont(ofSize: 13, weight: .medium)
        message.lineBreakMode = .byTruncatingMiddle
        addSubview(message)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .inVisibleRect, .activeAlways],
                                      owner: self, userInfo: nil))
    }
    required init?(coder: NSCoder) { fatalError() }

    func install(in area: NSView, anchor: @escaping () -> TerminalView?) {
        self.area = area
        self.anchor = anchor
    }

    func bind(_ view: TerminalView) {
        area = view.superview
        anchor = { [weak view] in view }
        side = nil
        status = nil
        end = nil
        dismiss()
    }

    func show(_ text: String, action: StripButton? = nil) {
        briefAction = action
        brief = text
        render()
    }

    func connection(_ text: String?, cancel: (command: UInt64, perform: () -> Void)? = nil) {
        if status?.text == text && status?.command == cancel?.command && end == nil { return }
        status = text.map { ($0, cancel?.command, cancel.map { StripButton(label("cancel"), action: $0.perform) }) }
        end = nil
        render()
    }

    func ended(_ text: String, actions: [StripButton], preferBottom: Bool = false) {
        status = nil
        end = (text, actions, preferBottom)
        render()
    }

    func crash(_ action: @escaping () -> Void) {
        report = action
        render()
    }

    /// Another page comes in front. Nothing of the session is told there.
    func leave() {
        status = nil
        end = nil
        brief = nil
        briefAction = nil
        side = nil
        hovering = false
        expiry?.cancel()
        actions.forEach { $0.removeFromSuperview() }
        actions.removeAll()
        removeFromSuperview()
        changed?()
    }

    func dismiss() {
        brief = nil
        briefAction = nil
        render()
    }

    private func render() {
        expiry?.cancel()
        // A button that goes would take the keyboard with it.
        let terminal = anchor?()
        defer { self.changed?() }
        let held = (window?.firstResponder as? NSView)?.isDescendant(of: self) == true
        defer { if held, let terminal { terminal.window?.makeFirstResponder(terminal) } }
        let value: String
        var buttons: [StripButton] = []
        if let end {
            (value, buttons) = (end.text, end.actions)
        } else if let report {
            value = label("prefs.notice")
            let clear = { [weak self] in self?.report = nil; self?.render() }
            buttons = [StripButton(label("prefs.viewReport")) { clear(); report() },
                       StripButton(label("close")) { clear() }]
        } else if let brief {
            value = brief
            if let briefAction { buttons = [briefAction] }
        } else if let status {
            value = status.text
            if let cancel = status.cancel { buttons = [cancel] }
        } else {
            hovering = false
            side = nil
            removeFromSuperview()
            return
        }
        guard let area else { return }
        let changed = superview == nil || message.stringValue != value
        message.stringValue = value
        message.toolTip = value
        for button in actions { button.removeFromSuperview() }
        actions = buttons
        actions.forEach(addSubview)
        if superview == nil { area.addSubview(self) }
        position()
        if changed && area.window?.isVisible == true {
            NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                                 userInfo: [.announcement: value, .priority: NSAccessibilityPriorityLevel.medium.rawValue])
        }
        schedule()
    }

    /// The theme changed, or how much contrast the user wants.
    func refresh(paper: UInt32) {
        self.paper = paper
        for button in actions { button.needsDisplay = true }
        position()
    }

    func position() {
        guard let area = superview else { return }
        let terminal = anchor?()
        let bounds = terminal.map { $0.convert($0.bounds, to: area) } ?? area.bounds
        let f = terminal?.image?.frame
        let bg = f?.background ?? paper
        let dark = 299 * ((bg >> 16) & 255) + 587 * ((bg >> 8) & 255) + 114 * (bg & 255) < 128000
        let name: NSAppearance.Name = dark ? .aqua : .darkAqua
        if appearance?.name != name { appearance = NSAppearance(named: name) }
        layer?.backgroundColor = NSColor(white: dark ? 0.95 : 0.13, alpha: 0.92).cgColor
        let detail = message.stringValue.contains("\n")
        message.maximumNumberOfLines = detail ? 2 : 1
        let height: CGFloat = detail ? 54 : 36
        let buttons = actions.reduce(CGFloat.zero) { $0 + 10 + $1.frame.width }
        let size = message.intrinsicContentSize
        let textWidth = (message.stringValue as NSString).size(withAttributes: [.font: message.font!]).width
        let width = max(0, min(bounds.width - 20, ceil(max(textWidth, size.width)) + buttons + 40))
        let low = terminal.map { atBottom(f, $0.grid, bounds.height, height + 10) } ?? false
        if end?.preferBottom == true { side = nil } else if f != nil { side = low }
        frame = NSRect(x: floor(bounds.midX - width / 2), y: low ? bounds.minY + 10 : bounds.maxY - height - 10,
                       width: width, height: height)
        message.frame = NSRect(x: 14, y: floor((height - size.height) / 2),
                               width: max(0, width - buttons - 28), height: size.height)
        var x = message.frame.maxX
        for button in actions {
            button.frame.origin = NSPoint(x: x + 10, y: floor((height - button.frame.height) / 2))
            x = button.frame.maxX
        }
    }

    /// Out of the way of the line that somebody follows. Once shown it stays, as far as it can.
    private func atBottom(_ frame: MokeFrame?, _ grid: GridMetrics, _ height: CGFloat, _ reach: CGFloat) -> Bool {
        let preferBottom = end?.preferBottom == true
        guard frame != nil || preferBottom else { return false }
        let scale = window?.backingScaleFactor ?? 1
        func pixels(_ points: CGFloat) -> Int32 { Int32((points * scale).rounded()) }
        let top = pixels(grid.inset) - Int32(frame?.crop ?? 0), was: Int32 = side.map { $0 ? 1 : 0 } ?? -1
        return moke_below(frame?.cursor_row ?? -1, frame?.last_row ?? -1, pixels(height), top,
                          pixels(grid.height), pixels(reach), was, preferBottom ? 1 : 0) != 0
    }

    private func schedule() {
        expiry?.cancel()
        guard !hovering, brief != nil, end == nil, report == nil else { return }
        expiry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(5)) } catch { return }
            self?.dismiss()
        }
    }
    override func mouseEntered(with event: NSEvent) { hovering = true; expiry?.cancel() }
    override func mouseExited(with event: NSEvent) { hovering = false; schedule() }
}

extension Workspace {
    /// The shared layer decides whether a failure is worth telling, and where. `row` is the session
    /// that it belongs to, or nil for one that concerns the whole window.
    func report(_ place: String, _ code: String, about row: SessionRow? = nil, _ text: String? = nil) {
        let local = row.flatMap { owner(of: $0.id) }?.feedback
        let looking = !checking && hostsPage == nil && (row == nil || local != nil)
        // Nobody waits for a paste into a terminal they have left. What became of a remote session
        // is told wherever they are.
        let there = looking || !["paste", "drop", "manage"].contains(place) && (row.map(rows.contains) ?? true)
        let route = moke_notice(place, code, there ? 1 : 0)
        guard !closing, route == 2 || route == 1 && looking else { return }
        let strip = route == 1 ? (local ?? feedback) : feedback
        strip.show(text ?? sharedText(place + "." + code) ?? hostError("operation"))
    }
    /// The same for a code that can name its place itself, as in `upload.folder`.
    func report(terminal code: String, about row: SessionRow) {
        let parts = code.split(separator: ".", maxSplits: 1).map(String.init)
        if parts.count == 2 { report(parts[0], parts[1], about: row) } else { report("terminal", code, about: row) }
    }
}
