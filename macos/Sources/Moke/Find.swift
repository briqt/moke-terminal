// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

// This view overlays the grid. Editing a search must never resize the PTY.
@MainActor final class FindBar: NSVisualEffectView, NSSearchFieldDelegate {
    let viewID: UInt64
    let field = NSSearchField()
    let count = NSTextField(labelWithString: "")
    private let scope = NSTextField(labelWithString: label("screenOnly"))
    private let older = NSButton()
    private let newer = NSButton()
    private let close = NSButton()
    var changed: ((String) -> Void)?
    var step: ((Bool) -> Void)?
    var dismiss: (() -> Void)?

    init(view: UInt64) {
        viewID = view
        super.init(frame: .zero)
        material = .popover
        blendingMode = .withinWindow
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.masksToBounds = true
        field.placeholderString = label("find")
        field.setAccessibilityLabel(label("find"))
        field.delegate = self
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        count.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        scope.font = .systemFont(ofSize: 10)
        scope.textColor = .secondaryLabelColor
        let labels = NSStackView(views: [count,scope])
        labels.orientation = .vertical
        labels.alignment = .trailing
        labels.spacing = 1
        for (button,symbol,key,action) in [(older,"chevron.up","older",#selector(previous)),
                                           (newer,"chevron.down","newer",#selector(next)),
                                           (close,"xmark","close",#selector(hide))] {
            button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label(key))
            button.toolTip = label(key)
            button.setAccessibilityLabel(label(key))
            button.isBordered = false
            button.target = self
            button.action = action
            button.widthAnchor.constraint(equalToConstant: 22).isActive = true
            button.heightAnchor.constraint(equalToConstant: 24).isActive = true
        }
        let strip = NSStackView(views: [field,labels,older,newer,close])
        strip.spacing = 6
        strip.translatesAutoresizingMaskIntoConstraints = false
        addSubview(strip)
        NSLayoutConstraint.activate([
            strip.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            strip.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            strip.centerYAnchor.constraint(equalTo: centerYAnchor)
        ])
        reset()
    }
    required init?(coder: NSCoder) { fatalError() }

    func reset() {
        scope.isHidden = true
        count.stringValue = ""
        count.setAccessibilityLabel("")
        older.isEnabled = false
        newer.isEnabled = false
    }
    func showError(_ key: String) {
        reset()
        count.stringValue = label(key)
        count.setAccessibilityLabel(count.stringValue)
    }
    func update(_ data: Payload) {
        scope.isHidden = data["screenOnly"] as? Bool != true
        if !data.string("error").isEmpty {
            showError(data.string("error") == "limit" ? "findLimit" : "findFailed")
        } else if data["pending"] as? Bool != true && data["total"] != nil {
            let total = data.number("total")
            count.stringValue = "\(data.number("current"))/\(total)"
            count.setAccessibilityLabel(total == 0 ? label("findNoMatch") : count.stringValue)
            older.isEnabled = total > 0
            newer.isEnabled = total > 0
        }
    }

    func controlTextDidChange(_ notification: Notification) {
        changed?(field.stringValue)
    }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        switch command {
        case #selector(insertNewline(_:)), #selector(insertLineBreak(_:)):
            step?(NSApp.currentEvent?.modifierFlags.contains(.shift) == true)
            return true
        case #selector(cancelOperation(_:)): hide(); return true
        default: return false
        }
    }
    @objc private func previous() { step?(false) }
    @objc private func next() { step?(true) }
    @objc private func hide() { dismiss?() }
    override func cancelOperation(_ sender: Any?) { hide() }
}
