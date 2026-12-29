// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import MetalKit
import CMoke

struct GridMetrics {
    let width: CGFloat = 8
    let height: CGFloat = 18
    let inset: CGFloat = 12

    func size(_ bounds: NSRect, scale: CGFloat) -> MokeSize {
        let cols = min(1024, max(2, (bounds.width - 2 * inset) / width))
        let rows = min(1024, max(2, (bounds.height - 2 * inset) / height))
        return MokeSize(cols: UInt16(cols), rows: UInt16(rows),
                        width: UInt16((width * scale).rounded()), height: UInt16((height * scale).rounded()))
    }
}

// A new input client belongs to each binding. Delayed callbacks from an
// abandoned input context can never acquire the identity of the next client.
@MainActor final class TerminalView: MTKView, @preconcurrency NSTextInputClient {
    let grid = GridMetrics()
    var sendText: ((String, Bool) -> Void)?
    var sendKey: ((UInt16, UInt32, UInt8) -> Void)?
    var presented: ((UInt64) -> Void)?
    var resized: ((MokeSize) -> Void)?
    var hiddenInput = false
    var acceptsInput = false {
        didSet { if !acceptsInput { discardComposition() } }
    }
    var image: Screen? {
        didSet {
            needsDisplay = true
            inputContext?.invalidateCharacterCoordinates()
        }
    }
    private var marked = NSAttributedString(string: "")
    private var selection = NSRange(location: 0, length: 0)
    private var interpreting: NSEvent?
    private var discarding = false
    private var active = true
    private var rendered: UInt64?
    private let preeditLayer = CATextLayer()

    init() {
        super.init(frame: .zero, device: GridPainter.shared?.device)
        framebufferOnly = false
        isPaused = true
        enableSetNeedsDisplay = true
        colorPixelFormat = .bgra8Unorm
        layer?.addSublayer(preeditLayer)
    }
    required init(coder: NSCoder) { fatalError() }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { true }
    override var isFlipped: Bool { true }

    func retire() {
        active = false
        acceptsInput = false
        sendText = nil
        sendKey = nil
        presented = nil
        resized = nil
    }

    func updateSize() {
        resized?(grid.size(bounds, scale: window?.backingScaleFactor ?? 1))
        inputContext?.invalidateCharacterCoordinates()
    }
    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        updateSize()
    }
    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updateSize()
        needsDisplay = true
    }
    override func mouseDown(with event: NSEvent) { window?.makeFirstResponder(self) }
    override func resignFirstResponder() -> Bool {
        discardComposition()
        return super.resignFirstResponder()
    }
    func discardComposition() {
        guard !discarding else { return }
        discarding = true
        unmarkText()
        inputContext?.discardMarkedText()
        discarding = false
    }
    private var writable: Bool { active && acceptsInput && !discarding }

    override func keyDown(with event: NSEvent) {
        guard writable else { return }
        let flags = event.modifierFlags
        if flags.contains(.command) { super.keyDown(with: event); return }
        if !hasMarkedText() && (flags.contains(.control) ||
            (flags.contains(.option) && [36, 51, 76, 123, 124, 125, 126].contains(event.keyCode))) {
            forward(event)
            return
        }
        interpreting = event
        defer { interpreting = nil }
        // The input manager calls insertText or doCommand. Never replay raw
        // keystrokes after this call, including a space used to select a word.
        interpretKeyEvents([event])
    }

    private func forward(_ event: NSEvent) {
        let flags = event.modifierFlags
        let mods: UInt8 = (flags.contains(.shift) ? 2 : 0) | (flags.contains(.control) ? 4 : 0)
            | (flags.contains(.option) ? 8 : 0)
        let scalar = event.charactersIgnoringModifiers?.unicodeScalars.first?.value ?? 0
        sendKey?(event.keyCode, scalar, mods)
    }
    override func doCommand(by selector: Selector) {
        guard writable else { return }
        if hasMarkedText() {
            if selector == #selector(cancelOperation(_:)) { discardComposition() }
            return
        }
        if let event = interpreting { forward(event) }
        else { super.doCommand(by: selector) }
    }
    private func attributed(_ object: Any) -> NSAttributedString? {
        if let value = object as? NSAttributedString { return value }
        return (object as? String).map { NSAttributedString(string: $0) }
    }
    private func range(_ requested: NSRange) -> NSRange? {
        if requested.location == NSNotFound { return NSRange(location: 0, length: marked.length) }
        guard requested.location >= 0, requested.location <= marked.length, requested.length >= 0,
              requested.length <= marked.length - requested.location else { return nil }
        return requested
    }
    func insertText(_ string: Any, replacementRange: NSRange) {
        guard writable, let draft = attributed(string), let r = range(replacementRange) else { return }
        let commit = (marked.string as NSString).replacingCharacters(in: r, with: draft.string)
        unmarkText()
        if !commit.isEmpty { sendText?(commit, false) }
    }
    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        guard writable, let text = attributed(string), let r = range(replacementRange) else { return }
        let value = NSMutableAttributedString(attributedString: marked)
        value.replaceCharacters(in: r, with: text)
        marked = value
        let start = r.location + min(max(0, selectedRange.location), text.length)
        selection = NSRange(location: start, length: min(max(0, selectedRange.length), marked.length - start))
        needsDisplay = true
        inputContext?.invalidateCharacterCoordinates()
    }
    func unmarkText() {
        marked = NSAttributedString(string: "")
        selection = NSRange(location: 0, length: 0)
        needsDisplay = true
    }
    func hasMarkedText() -> Bool { marked.length != 0 }
    func markedRange() -> NSRange {
        NSRange(location: hasMarkedText() ? 0 : NSNotFound, length: marked.length)
    }
    func selectedRange() -> NSRange { selection }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] {
        [.underlineStyle, .markedClauseSegment, .foregroundColor, .backgroundColor]
    }
    func attributedSubstring(forProposedRange proposed: NSRange,
                             actualRange actual: NSRangePointer?) -> NSAttributedString? {
        guard !hiddenInput, proposed.location >= 0, proposed.location < marked.length,
              proposed.length > 0 else { return nil }
        let available = NSRange(location: proposed.location, length: min(proposed.length, marked.length - proposed.location))
        let r = (marked.string as NSString).rangeOfComposedCharacterSequences(for: available)
        actual?.pointee = r
        return marked.attributedSubstring(from: r)
    }

    private var cursor: NSPoint {
        let x = grid.inset + CGFloat(image?.frame.x ?? 0) * grid.width
        let y = grid.inset + CGFloat(image?.frame.y ?? 0) * grid.height
        return NSPoint(x: min(x, max(0, bounds.width - grid.width)),
                       y: min(y, max(0, bounds.height - grid.height)))
    }
    private var preedit: NSAttributedString {
        NSAttributedString(string: hiddenInput ? "" : marked.string, attributes: [
            .font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular),
            .foregroundColor: NSColor.textColor, .backgroundColor: NSColor.textBackgroundColor,
            .underlineStyle: NSUnderlineStyle.single.rawValue
        ])
    }
    private var preeditOrigin: NSPoint {
        let offset = max(0, preedit.size().width + cursor.x + grid.inset - bounds.width)
        return NSPoint(x: max(grid.inset, cursor.x - offset), y: cursor.y)
    }
    func firstRect(forCharacterRange requested: NSRange, actualRange actual: NSRangePointer?) -> NSRect {
        let r = range(requested) ?? selection
        actual?.pointee = r
        var area = NSRect(origin: preeditOrigin, size: NSSize(width: 0, height: grid.height))
        if hasMarkedText() && !hiddenInput {
            let line = CTLineCreateWithAttributedString(preedit)
            let offset = CTLineGetOffsetForStringIndex(line, r.location, nil)
            area.origin.x += offset
            area.size.width = CTLineGetOffsetForStringIndex(line, NSMaxRange(r), nil) - offset
        }
        return window?.convertToScreen(convert(area, to: nil)) ?? .zero
    }
    func characterIndex(for point: NSPoint) -> Int {
        guard let window, hasMarkedText(), !hiddenInput else { return NSNotFound }
        let p = convert(window.convertPoint(fromScreen: point), from: nil)
        let index = CTLineGetStringIndexForPosition(CTLineCreateWithAttributedString(preedit),
                                                    CGPoint(x: p.x - preeditOrigin.x, y: 0))
        return index == kCFNotFound ? NSNotFound : index
    }
    @objc func paste(_ sender: Any?) {
        guard writable, let text = NSPasteboard.general.string(forType: .string) else { return }
        discardComposition()
        sendText?(text, true)
    }
    override func draw(_ dirtyRect: NSRect) {
        guard let screen = image, let painter = GridPainter.shared else { return }
        let scale = window?.backingScaleFactor ?? 1
        let serial = screen.frame.serial
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        preeditLayer.contentsScale = scale
        preeditLayer.string = preedit
        preeditLayer.isHidden = hiddenInput || !hasMarkedText()
        preeditLayer.frame = CGRect(origin: preeditOrigin, size: CGSize(width: ceil(preedit.size().width), height: grid.height))
        CATransaction.commit()
        guard let drawable = currentDrawable,
              let command = painter.encode(screen.frame, to: drawable.texture, grid: grid, scale: scale) else { return }
        if rendered != serial {
            rendered = serial
            drawable.addPresentedHandler { [weak self] _ in
                DispatchQueue.main.async { self?.presented?(serial) }
            }
        }
        command.present(drawable)
        command.commit()
    }
}
