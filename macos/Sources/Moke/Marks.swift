// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// What a session has to say without words, at the end of its row. Each mark has a shape of its
/// own, so none of them depends on its color.
enum Mark: String {
    case none, progress, attention, unread, failed, disconnected, ended

    @MainActor var color: NSColor {
        if NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast { return .labelColor }
        switch self {
        case .attention: return Self.pair(dark: 0xD9532C, light: 0xBC3D17)
        case .failed, .disconnected: return Self.pair(dark: 0xEB7697, light: 0xA6244A)
        case .ended: return .secondaryLabelColor
        default: return .labelColor
        }
    }
    private static func pair(dark: Int, light: Int) -> NSColor {
        NSColor(name: nil) { appearance in
            let rgb = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light
            func part(_ shift: Int) -> CGFloat { CGFloat(rgb >> shift & 255) / 255 }
            return NSColor(srgbRed: part(16), green: part(8), blue: part(0), alpha: 1)
        }
    }

    @MainActor func draw(at center: NSPoint) {
        func square(_ size: CGFloat) -> NSRect {
            NSRect(x: center.x - size / 2, y: center.y - size / 2, width: size, height: size)
        }
        color.set()
        switch self {
        case .none, .progress: break
        case .attention: NSBezierPath(roundedRect: square(8), xRadius: 2, yRadius: 2).fill()
        case .unread: NSBezierPath(ovalIn: square(6)).fill()
        case .failed: NSBezierPath(ovalIn: square(7)).fill()
        case .disconnected, .ended:
            let ring = NSBezierPath(ovalIn: square(6.5))
            ring.lineWidth = 1.5
            ring.stroke()
        }
    }

    /// The picture of a button, with a mark in its corner.
    @MainActor static func badge(_ symbol: String, _ text: String) -> NSImage? {
        // A toolbar shows its symbols in this size.
        guard let plain = NSImage(systemSymbolName: symbol, accessibilityDescription: text)?
            .withSymbolConfiguration(.init(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)) else { return nil }
        let size = NSSize(width: plain.size.width + 4, height: plain.size.height + 4)
        let image = NSImage(size: size, flipped: false) { _ in
            let area = NSRect(origin: NSPoint(x: 2, y: 2), size: plain.size)
            plain.draw(in: area)
            NSColor.labelColor.set()
            area.fill(using: .sourceAtop)
            Mark.attention.draw(at: NSPoint(x: size.width - 4, y: size.height - 4))
            return true
        }
        image.accessibilityDescription = text
        return image
    }
}

/// It keeps its place while there is none, so that a title never gets shorter by one.
@MainActor final class MarkView: NSView {
    private var busy: NSProgressIndicator?
    var mark = Mark.none {
        didSet {
            guard mark != oldValue else { return }
            busy?.removeFromSuperview()
            busy = nil
            if mark == .progress {
                let ring = NSProgressIndicator(frame: bounds)
                ring.style = .spinning
                ring.controlSize = .small
                ring.isIndeterminate = true
                ring.autoresizingMask = [.width, .height]
                addSubview(ring)
                ring.startAnimation(nil)
                busy = ring
            }
            needsDisplay = true
        }
    }
    override var intrinsicContentSize: NSSize { NSSize(width: 16, height: 16) }
    override func draw(_ dirtyRect: NSRect) { mark.draw(at: NSPoint(x: bounds.midX, y: bounds.midY)) }
    // The words of the row tell the same.
    override func isAccessibilityElement() -> Bool { false }
}

extension SessionRow {
    var mark: Mark {
        // One that never got to be a session has no mark of its own.
        guard ["ready", "selecting", "disconnected"].contains(stage) else { return .none }
        if let mark = Mark(rawValue: state.string("mark")) { return mark }
        return stage != "disconnected" ? .none : hostID == nil ? .ended : .disconnected
    }
    var wantsUser: Bool { state.string("mark") == "attention" && stage != "disconnected" }
    /// Whether its second line changes with the time.
    var ticks: Bool { stage == "ready" && ["running", "done"].contains(state.string("detail")) }

    /// What goes on in it, in the words that every desktop app has for that.
    var news: String {
        let parts = state.filter { ["message","seconds","program","detail","percent","idle","directory"].contains($0.key) }
        let elapsed = UInt64(max(0, (ContinuousClock.now - told).components.seconds))
        return sharedWords(for: parts) { moke_detail($0, $1, elapsed, $2, $3, $4) }
    }
}

/// Words that every desktop app has in common, for what is told in JSON.
@MainActor func sharedWords(for payload: Payload, _ find: (UnsafePointer<UInt8>?, Int, Int32, UnsafeMutablePointer<UInt16>, Int) -> Int) -> String {
    guard let data = try? JSONSerialization.data(withJSONObject: payload) else { return "" }
    let chinese: Int32 = Bundle.main.preferredLocalizations.first?.hasPrefix("zh") == true ? 1 : 0
    var text = [UInt16](repeating: 0, count: 512)
    while true {
        let count = data.withUnsafeBytes { find($0.bindMemory(to: UInt8.self).baseAddress, data.count, chinese, &text, text.count) }
        if count <= text.count { return String(decoding: text[..<count], as: UTF16.self) }
        text = [UInt16](repeating: 0, count: count)
    }
}

extension Workspace {
    /// Tells how many sessions need the user while the list of them is out of sight.
    func showNews() {
        sidebar.keepTime(!side.isCollapsed && !covered && !closing)
        guard let item = window.toolbar?.items.first(where: { $0.itemIdentifier.rawValue == "sidebar" }) else { return }
        let count = side.isCollapsed ? rows.count(where: \.wantsUser) : 0
        let text = count == 0 ? label("sidebar") : count == 1 ? label("oneWaits") : String(format: label("someWait"), count)
        guard item.toolTip != text || item.image == nil else { return }
        item.toolTip = text
        item.image = count == 0 ? NSImage(systemSymbolName: "sidebar.left", accessibilityDescription: text)
            : Mark.badge("sidebar.left", text)
    }

    /// Goes to the next session that needs the user, in the order of the list.
    @objc func nextWaiting() {
        let start = current.flatMap(rows.firstIndex(of:)).map { $0 + 1 } ?? 0
        if let row = (rows[start...] + rows[..<start]).first(where: \.wantsUser) { select(row) }
    }

}
