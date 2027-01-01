// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import MetalKit
import CMoke

struct GridMetrics {
    let width, height, points: CGFloat
    let inset: CGFloat = 12

    init(halfPoints: Int = 21, scale: CGFloat = 1) {
        points = CGFloat(halfPoints) / 2
        width = ceil(points * 0.6 * scale) / scale
        height = ceil(points * 1.35 * scale) / scale
    }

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
    private(set) var grid = GridMetrics()
    var halfPoints = 21 {
        didSet {
            if oldValue != halfPoints {
                losePointer()
                updateSize()
                needsDisplay = true
            }
        }
    }
    var quickRightClick = false
    var telnetMenu: ((NSMenu) -> Void)?
    var sessionActions: ((NSMenu) -> Void)?
    var autoCopy = false
    var composing: ((Bool) -> Void)?
    var sendAttachment: ((TerminalOffer) -> Void)?
    var readTarget: MokeFocus?
    var sendText: ((String, Bool) -> Void)?
    weak var linkHost: Host?
    var hovering = false
    var sendPointer: ((UInt64, MokePointer) -> Void)?
    var clipboardAction: (() -> Void)?
    var copyText: (() -> Void)?
    var selectText: (() -> Void)?
    var showSearch: (() -> Void)?
    var hideSearch: (() -> Void)?
    var findQuery: UInt64 = 0 { didSet { if oldValue != findQuery { needsDisplay = true } } }
    private(set) var shown: Screen?
    private var scrolling = false
    private var wheelRemainder: CGFloat = 0
    private var drag: UInt8 = 0
    private var tracking: NSTrackingArea?
    private var retryScheduled = false
    var sendKey: ((UInt16, UInt32, UInt8) -> Void)?
    var presented: ((UInt64) -> Void)?
    var resized: ((MokeSize) -> Void)?
    /// While a server asks here, nothing that is typed may be seen, nor learned by an input method.
    var hiddenInput = false {
        didSet {
            inputContext?.allowedInputSourceLocales = hiddenInput ? [NSAllRomanInputSourcesLocaleIdentifier] : nil
        }
    }
    var acceptsFiles = false
    var canScroll = false
    var retired: Bool { !active }
    var acceptsInput = false {
        didSet {
            if !acceptsInput { losePointer(); discardComposition() }
            if oldValue != acceptsInput { needsDisplay = true }
        }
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
    private weak var activeMenu: NSMenu?
    private var rendered: UInt64?
    #if DEBUG
    /// As without a display, where nobody tells in time what was shown.
    var untold = false
    #endif
    private let preeditLayer = CATextLayer()

    init() {
        super.init(frame: .zero, device: GridPainter.shared?.device)
        framebufferOnly = false
        isPaused = true
        enableSetNeedsDisplay = true
        colorPixelFormat = .bgra8Unorm
        layer?.addSublayer(preeditLayer)
        registerForDraggedTypes([.fileURL,.png,.tiff])
    }
    required init(coder: NSCoder) { fatalError() }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { true }
    override var isFlipped: Bool { true }

    func retire() {
        acceptsInput = false
        active = false
        activeMenu?.cancelTrackingWithoutAnimation()
        activeMenu = nil
        acceptsFiles = false
        sendAttachment = nil
        shown = nil
        sendPointer = nil
        copyText = nil
        selectText = nil
        showSearch = nil
        hideSearch = nil
        sendText = nil
        sendKey = nil
        presented = nil
        resized = nil
    }

    func updateSize() {
        let scale = window?.backingScaleFactor ?? 1
        grid = GridMetrics(halfPoints: halfPoints, scale: scale)
        resized?(grid.size(bounds, scale: scale))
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
    // acceptsInput includes the active window and current pane. A field
    // in the same pane (for example Find) can still own the keyboard.
    var keyboardFocus: Bool { acceptsInput && window?.firstResponder === self }

    override func becomeFirstResponder() -> Bool {
        needsDisplay = true
        return super.becomeFirstResponder()
    }

    override func resignFirstResponder() -> Bool {
        needsDisplay = true
        losePointer()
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
        if flags.contains(.command) && !hasMarkedText() { super.keyDown(with: event); return }
        if !hasMarkedText(), event.keyCode == 53, let hideSearch { hideSearch(); return }
        if !hasMarkedText(), [116, 121].contains(event.keyCode),
           flags.intersection([.shift, .option, .control]) == .shift,
           let f = shown?.frame, f.alternate == 0 {
            let rows = max(1, Int32(f.terminal_rows) - 1)
            sendPointer?(f.serial, MokePointer(col: 0, row: 0, lines: event.keyCode == 116 ? rows : -rows,
                                             action: 3, button: 0, clicks: 0, modifiers: 2))
            return
        }
        // Keep normal layout input (including Option characters) with the
        // input method. Function keys must not become private-use text.
        if !hasMarkedText() && (flags.contains(.control) ||
            [122,120,99,118,96,97,98,100,101,109,103,111,116,121].contains(event.keyCode) ||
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
        let mods = modifiers(flags)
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
        composing?(marked.length != 0)
        let start = r.location + min(max(0, selectedRange.location), text.length)
        selection = NSRange(location: start, length: min(max(0, selectedRange.length), marked.length - start))
        needsDisplay = true
        inputContext?.invalidateCharacterCoordinates()
    }
    func unmarkText() {
        if hasMarkedText() { composing?(false) }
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
        let f = (shown ?? image)?.frame
        let x = grid.inset + CGFloat(f?.x ?? 0) * grid.width
        let y = grid.inset + CGFloat(f?.y ?? 0) * grid.height -
            CGFloat(f?.crop ?? 0) / (window?.backingScaleFactor ?? 1)
        return NSPoint(x: min(x, max(0, bounds.width - grid.width)),
                       y: min(y, max(0, bounds.height - grid.height)))
    }
    private var preedit: NSAttributedString {
        NSAttributedString(string: hiddenInput ? "" : marked.string, attributes: [
            .font: NSFont.monospacedSystemFont(ofSize: grid.points, weight: .regular),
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
    static func holdsFile(_ board: NSPasteboard) -> Bool {
        board.canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
    }
    static func pasteText(from board: NSPasteboard) -> String? {
        guard !holdsFile(board), let text = board.string(forType: .string), !text.isEmpty else { return nil }
        return text
    }
    @objc func paste(_ sender: Any?) { if writable { readClipboard() } }
    func didPresent(_ screen: Screen) {
        guard active, screen === image, shown !== screen else { return }
        shown = screen
        inputContext?.invalidateCharacterCoordinates()
        presented?(screen.frame.serial)
    }

    private func didPresent(_ serial: UInt64) {
        if let image, image.frame.serial == serial { didPresent(image) }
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
        let batch = (window as? SessionWindow)?.owner?.panePresentation
        guard let drawable = currentDrawable,
              let command = painter.encode(screen.frame, to: drawable.texture, grid: grid, scale: scale,
                                          focused: keyboardFocus, query: findQuery, into: batch?.command) else {
            if active && !retryScheduled && window?.occlusionState.contains(.visible) == true {
                retryScheduled = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
                    guard let self else { return }
                    self.retryScheduled = false
                    if self.active && self.image?.frame.serial == serial { self.needsDisplay = true }
                }
            }
            return
        }
        let receipt: PanePresentation.Receipt?
        if rendered != serial {
            rendered = serial
            receipt = { [weak self] fallback in
                #if DEBUG
                if !fallback && self?.untold == true { return }
                #endif
                self?.didPresent(serial)
            }
        } else { receipt = nil }
        if let batch {
            batch.submit(command, drawable:drawable, receipt:receipt)
            return
        }
        if let receipt {
            drawable.addPresentedHandler { @Sendable _ in
                DispatchQueue.main.async { receipt(false) }
            }
            // Without a display Metal can take seconds to report a presentation.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { receipt(true) }
        }
        command.present(drawable)
        command.commit()
    }
}

extension TerminalView {
    private func modifiers(_ flags: NSEvent.ModifierFlags) -> UInt8 {
        (flags.contains(.shift) ? 2 : 0) | (flags.contains(.control) ? 4 : 0) | (flags.contains(.option) ? 8 : 0)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: .zero, options: [.activeInKeyWindow, .mouseMoved, .mouseEnteredAndExited, .inVisibleRect],
                                  owner: self, userInfo: nil)
        tracking = area
        addTrackingArea(area)
    }

    private func losePointer() {
        hover(nil)
        if drag != 0, let f = shown?.frame {
            sendPointer?(f.serial, MokePointer(col:0,row:0,lines:0,action:4,button:drag,clicks:0,modifiers:0))
        }
        drag = 0
        scrolling = false
        wheelRemainder = 0
    }

    private func pointer(_ event: NSEvent, action: UInt8, button: UInt8, lines: Int32 = 0) {
        guard writable || (active && canScroll && (action == 3 || action == 5)), !hiddenInput, let f = shown?.frame else { return }
        if action == 0 {
            guard window?.makeFirstResponder(self) == true else { return }
            drag = button
        }
        if action == 2 {
            guard button == drag else { return }
            drag = 0
        }
        if action == 1 && button != drag { return }
        let point = convert(event.locationInWindow, from: nil)
        let (col,row) = cell(at:point,in:f)
        let count: UInt8 = action == 0 ? UInt8(clamping: event.clickCount) : 0
        let command: UInt8 = event.modifierFlags.contains(.command) ? 16 : 0
        sendPointer?(f.serial, MokePointer(col:col,row:row,lines:lines,action:action,button:button,
                                           clicks:count,modifiers:modifiers(event.modifierFlags) | command))
    }

    override func mouseDown(with event: NSEvent) { pointer(event, action:0, button:1) }
    override func mouseDragged(with event: NSEvent) { pointer(event, action:1, button:1) }
    override func mouseUp(with event: NSEvent) { pointer(event, action:2, button:1) }
    override func flagsChanged(with event: NSEvent) { hover(event); super.flagsChanged(with:event) }
    override func mouseExited(with event: NSEvent) { hover(nil) }
    override func mouseEntered(with event: NSEvent) { hover(event) }
    override func mouseMoved(with event: NSEvent) { hover(event); pointer(event, action:1, button:0) }
    override func otherMouseDown(with event: NSEvent) {
        if event.buttonNumber == 2 { pointer(event, action:0, button:2) }
    }
    override func otherMouseDragged(with event: NSEvent) {
        if event.buttonNumber == 2 { pointer(event, action:1, button:2) }
    }
    override func otherMouseUp(with event: NSEvent) {
        if event.buttonNumber == 2 { pointer(event, action:2, button:2) }
    }

    override func scrollWheel(with event: NSEvent) {
        guard active, canScroll, !hiddenInput, shown != nil else { return }
        if event.phase.contains(.cancelled) || event.momentumPhase.contains(.cancelled) {
            scrolling = false
            wheelRemainder = 0
            return
        }
        // A new input client never adopts momentum from the previous pane.
        if !event.momentumPhase.isEmpty && !scrolling { return }
        if event.momentumPhase.isEmpty {
            if event.phase.contains(.began) { wheelRemainder = 0 }
            scrolling = true
        }
        let precise = event.hasPreciseScrollingDeltas
        let value = event.scrollingDeltaY * (precise ? 120 / grid.height : 1) + wheelRemainder
        guard let lines = Int32(exactly: value.rounded(.towardZero)) else { return }
        wheelRemainder = value - CGFloat(lines)
        if event.momentumPhase.contains(.ended) { scrolling = false; wheelRemainder = 0 }
        if lines != 0 { pointer(event, action:precise ? 5 : 3, button:0, lines:lines) }
    }

    @objc func copy(_ sender: Any?) { if writable { copyText?() } }
    override func selectAll(_ sender: Any?) { if writable { selectText?() } }
    @objc private func beginFind(_ sender: Any?) { if writable { showSearch?() } }

    override func rightMouseDown(with event: NSEvent) {
        guard quickRightClick, !event.modifierFlags.contains(.shift) else {
            showMenu(event)
            return
        }
        guard writable, window?.makeFirstResponder(self) == true else { return }
        if !autoCopy && !hiddenInput && (shown?.frame.selection ?? 0) != 0 { copyText?() }
        else { paste(nil) }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard writable, window?.makeFirstResponder(self) == true else { return nil }
        let menu = NSMenu()
        activeMenu = menu
        menu.autoenablesItems = false
        let actions = [("copy", #selector(copy(_:)), "c"), ("paste", #selector(paste(_:)), "v"),
                       ("all", #selector(selectAll(_:)), "a"), ("find", #selector(beginFind(_:)), "f")]
        for (key,selector,shortcut) in actions {
            let item = menu.addItem(withTitle:label(key), action:selector, keyEquivalent:shortcut)
            item.target = self
            item.isEnabled = key == "paste" || (!hiddenInput && (key != "copy" || (shown?.frame.selection ?? 0) != 0))
        }
        if !hiddenInput {
            telnetMenu?(menu)
            sessionActions?(menu)
        }
        return menu
    }
}
