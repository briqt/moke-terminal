// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

// A single floating row. The terminal never participates in its layout.
@MainActor final class Notice: NSView {
    private let message = NSTextField(labelWithString: "")
    private var actions: [NSButton] = []
    private var expiry: Task<Void, Never>?
    private var hovering = false
    private var brief: String?
    private var status: String?
    private var report: (() -> Void)?
    private var end: (String, [NSButton])?
    private weak var terminal: TerminalView?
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

    func bind(_ view: TerminalView) {
        terminal = view
        status = nil
        end = nil
        dismiss()
    }

    func show(_ text: String) {
        brief = text
        render()
    }

    func connection(_ text: String?) {
        if status == text && end == nil { return }
        status = text
        end = nil
        render()
    }

    func ended(_ text: String, actions: [NSButton]) {
        status = nil
        end = (text, actions)
        render()
    }

    func crash(_ action: @escaping () -> Void) {
        report = action
        render()
    }

    func dismiss() {
        brief = nil
        render()
    }

    private func render() {
        expiry?.cancel()
        // A button that goes would take the keyboard with it.
        let held = (window?.firstResponder as? NSView)?.isDescendant(of: self) == true
        defer { if held, let terminal { terminal.window?.makeFirstResponder(terminal) } }
        let value: String
        var buttons: [NSButton] = []
        if let end {
            (value, buttons) = end
        } else if let report {
            value = label("prefs.notice")
            let clear = { [weak self] in self?.report = nil; self?.render() }
            buttons = [HostButton(label("prefs.viewReport")) { clear(); report() },
                       HostButton(label("close")) { clear() }]
        } else if let text = brief ?? status {
            value = text
        } else {
            hovering = false
            removeFromSuperview()
            return
        }
        guard let area = terminal?.superview else { return }
        let changed = superview == nil || message.stringValue != value
        message.stringValue = value
        message.toolTip = value
        for button in actions { button.removeFromSuperview() }
        actions = buttons
        for button in actions {
            button.bezelStyle = .inline
            button.controlSize = .regular
            button.sizeToFit()
            addSubview(button)
        }
        if superview == nil { area.addSubview(self) }
        position()
        if changed && area.window?.isVisible == true {
            NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                                 userInfo: [.announcement: value, .priority: NSAccessibilityPriorityLevel.medium.rawValue])
        }
        schedule()
    }

    func position() {
        guard let area = superview, let terminal else { return }
        let f = terminal.image?.frame
        let bg = f?.background ?? (area.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? 0 : 0xffffff)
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
        let width = max(0, min(area.bounds.width - 20, ceil(max(textWidth, size.width)) + buttons + 40))
        let top = !avoidTop(f, terminal.grid, height + 10)
        frame = NSRect(x: floor((area.bounds.width - width) / 2), y: top ? area.bounds.maxY - height - 10 : 10,
                       width: width, height: height)
        message.frame = NSRect(x: 14, y: floor((height - size.height) / 2),
                               width: max(0, width - buttons - 28), height: size.height)
        var x = message.frame.maxX
        for button in actions {
            button.frame.origin = NSPoint(x: x + 10, y: floor((height - button.frame.height) / 2))
            x = button.frame.maxX
        }
    }

    private func avoidTop(_ frame: MokeFrame?, _ grid: GridMetrics, _ bottom: CGFloat) -> Bool {
        guard let f = frame, let cells = f.cells, let text = f.text else { return false }
        let offset = grid.inset - CGFloat(f.crop) / (window?.backingScaleFactor ?? 1)
        func covered(_ row: Int) -> Bool {
            let y = offset + CGFloat(row) * grid.height
            return y < bottom && y + grid.height > 10
        }
        if f.visible != 0 && covered(Int(f.y)) { return true }
        for i in (0..<(Int(f.cols) * Int(f.rows))).reversed() {
            let cell = cells[i]
            if cell.length > 0 && (cell.length != 1 || text[Int(cell.offset)] != 32) {
                return covered(i / Int(f.cols))
            }
        }
        return false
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
