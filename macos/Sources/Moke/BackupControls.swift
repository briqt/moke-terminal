// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

func backupLabel(_ key: String) -> String { label("backup." + key) }

@MainActor private final class TopClip: NSClipView {
    override var isFlipped: Bool { true }
}

@MainActor final class BackupBody: NSStackView {
    let scroll = NSScrollView()
    private let column = NSStackView()
    let message = NSTextField(wrappingLabelWithString: "")
    let back = HostButton(label("back"))
    let stop = HostButton(label("cancel"))
    private let heading = NSTextField(labelWithString: "")
    private let header = NSStackView()
    private var height: NSLayoutConstraint!
    private let width: CGFloat = 540

    init() {
        super.init(frame: .zero)
        orientation = .vertical
        alignment = .leading
        spacing = 10
        edgeInsets = .init(top: 16, left: 0, bottom: 18, right: 0)
        widthAnchor.constraint(equalToConstant: width).isActive = true
        back.image = NSImage(systemSymbolName: "chevron.backward", accessibilityDescription: nil)
        back.imagePosition = .imageLeading
        back.keyEquivalent = "\u{1b}"
        heading.font = .systemFont(ofSize: 14, weight: .semibold)
        header.alignment = .centerY
        [back,heading,NSView(),stop].forEach { header.addArrangedSubview($0) }
        header.edgeInsets = .init(top: 0, left: 22, bottom: 0, right: 22)
        scroll.contentView = TopClip()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        column.orientation = .vertical
        column.alignment = .leading
        column.spacing = 12
        column.edgeInsets = .init(top: 4, left: 26, bottom: 4, right: 26)
        column.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = column
        let clip = scroll.contentView
        NSLayoutConstraint.activate([
            column.widthAnchor.constraint(equalTo: clip.widthAnchor),
            column.leadingAnchor.constraint(equalTo: clip.leadingAnchor),
            column.topAnchor.constraint(equalTo: clip.topAnchor)
        ])
        height = scroll.heightAnchor.constraint(equalToConstant: 200)
        height.isActive = true
        message.font = .systemFont(ofSize: 12)
        message.preferredMaxLayoutWidth = width - 52
        message.maximumNumberOfLines = 3
        message.lineBreakMode = .byTruncatingTail
        message.isSelectable = true
        let footer = NSStackView(views: [message])
        footer.edgeInsets = .init(top: 0, left: 26, bottom: 0, right: 26)
        for child in [header,scroll,footer] {
            addArrangedSubview(child)
            child.widthAnchor.constraint(equalTo: widthAnchor).isActive = true
        }
    }
    required init?(coder: NSCoder) { fatalError() }

    func reset(_ title: String?, canBack: Bool) {
        for child in column.arrangedSubviews { child.removeFromSuperview() }
        heading.stringValue = title ?? ""
        header.isHidden = title == nil
        back.isHidden = !canBack
        stop.isHidden = true
        note("")
        scroll.contentView.scroll(to: .zero)
    }

    func showStop(_ show: Bool) {
        stop.isHidden = !show
        header.isHidden = heading.stringValue.isEmpty && !show
    }
    func note(_ text: String, error: Bool = true) {
        message.textColor = error ? .systemRed : .secondaryLabelColor
        message.stringValue = text
        message.toolTip = text
        arrangedSubviews.last?.isHidden = text.isEmpty
        if !text.isEmpty && window?.isVisible == true {
            NSAccessibility.post(element: message, notification: .valueChanged)
        }
    }

    func measure() {
        layoutSubtreeIfNeeded()
        let room = (window?.screen ?? NSScreen.main)?.visibleFrame.height ?? 750
        let available = min(560, max(185, room - (header.isHidden ? 215 : 250)))
        height.constant = min(available, max(48, ceil(column.fittingSize.height)))
        window?.recalculateKeyViewLoop()
    }

    func add(_ view: NSView) {
        column.addArrangedSubview(view)
        view.widthAnchor.constraint(equalTo: column.widthAnchor, constant: -52).isActive = true
    }
    func section(_ title: String, action: NSButton? = nil) {
        let text = NSTextField(labelWithString: title)
        text.font = .systemFont(ofSize: 13, weight: .semibold)
        let row = NSStackView(views: [text,NSView()] + (action.map { [$0] } ?? []))
        row.alignment = .centerY
        if !column.arrangedSubviews.isEmpty { row.edgeInsets.top = 5 }
        add(row)
        column.setCustomSpacing(6, after: row)
    }
    func actions(_ items: NSView...) {
        let row = NSStackView(views: [NSView()] + items)
        row.alignment = .centerY
        add(row)
    }
    func group(_ views: [NSView]) {
        let card = NSBox()
        card.boxType = .custom
        card.cornerRadius = 10
        card.borderWidth = 1
        card.borderColor = .separatorColor
        card.fillColor = .controlBackgroundColor.withAlphaComponent(0.55)
        card.contentViewMargins = .zero
        let rows = NSStackView()
        rows.orientation = .vertical
        rows.alignment = .leading
        rows.spacing = 0
        rows.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(rows)
        guard let parent = rows.superview else { return }
        NSLayoutConstraint.activate([
            rows.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
            rows.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
            rows.topAnchor.constraint(equalTo: parent.topAnchor),
            rows.bottomAnchor.constraint(equalTo: parent.bottomAnchor),
            card.heightAnchor.constraint(equalTo: rows.heightAnchor, constant: 2)
        ])
        for (i, child) in views.enumerated() {
            if i != 0 {
                let separator = NSBox(); separator.boxType = .separator
                rows.addArrangedSubview(separator)
                separator.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
            }
            rows.addArrangedSubview(child)
            child.widthAnchor.constraint(equalTo: rows.widthAnchor).isActive = true
        }
        add(card)
    }
}

@MainActor final class BackupRow: HostButton {
    let text = NSTextField(labelWithString: "")
    let detail = NSTextField(labelWithString: "")
    private let indicator = NSProgressIndicator()
    private let arrow = NSImageView()
    private var previous = ""

    init(_ symbol: String, _ title: String, _ subtitle: String = "", opens: Bool = false,
         action: @escaping () -> Void) {
        super.init("", action: action)
        isBordered = false
        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: 16, weight: .regular)
        icon.contentTintColor = .controlAccentColor
        icon.widthAnchor.constraint(equalToConstant: 24).isActive = true
        text.stringValue = title
        detail.stringValue = subtitle
        detail.isHidden = subtitle.isEmpty
        detail.font = .systemFont(ofSize: 11)
        detail.textColor = .secondaryLabelColor
        let labels = NSStackView(views: [text,detail])
        labels.orientation = .vertical
        labels.alignment = .leading
        labels.spacing = 1
        for field in [text,detail] {
            field.lineBreakMode = .byTruncatingMiddle
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.widthAnchor.constraint(lessThanOrEqualTo: labels.widthAnchor).isActive = true
        }
        labels.setContentHuggingPriority(.defaultLow, for: .horizontal)
        if opens { arrow.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil) }
        arrow.contentTintColor = .tertiaryLabelColor
        indicator.style = .spinning
        indicator.controlSize = .small
        indicator.isHidden = true
        let row = NSStackView(views: [icon,labels,NSView(),arrow,indicator])
        row.alignment = .centerY
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
            heightAnchor.constraint(equalToConstant: subtitle.isEmpty ? 38 : 48)
        ])
        setAccessibilityLabel([title,subtitle].filter { !$0.isEmpty }.joined(separator: ", "))
        toolTip = [title,subtitle].filter { !$0.isEmpty }.joined(separator: "\n")
    }
    required init?(coder: NSCoder) { fatalError() }
    override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }
    override var focusRingMaskBounds: NSRect { bounds.insetBy(dx: 3, dy: 3) }
    override func drawFocusRingMask() { NSBezierPath(roundedRect: focusRingMaskBounds, xRadius: 7, yRadius: 7).fill() }
    func progress(_ value: String?) {
        if let value {
            previous = text.stringValue
            text.stringValue = value
            indicator.startAnimation(nil)
        } else {
            text.stringValue = previous
            indicator.stopAnimation(nil)
        }
        isEnabled = value == nil
        indicator.isHidden = value == nil
        arrow.isHidden = value != nil
    }
}

@MainActor final class BackupChoice: HostButton {
    init(_ title: String, count: String, selected: Bool, change: @escaping () -> Void) {
        super.init(title, action: change)
        setButtonType(.switch)
        state = selected ? .on : .off
        isBordered = false
        alignment = .left
        let note = NSTextField(labelWithString: count)
        note.textColor = .secondaryLabelColor
        note.translatesAutoresizingMaskIntoConstraints = false
        addSubview(note)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 32),
            note.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            note.centerYAnchor.constraint(equalTo: centerYAnchor)
        ])
        setAccessibilityLabel(title + ", " + count)
    }
    required init?(coder: NSCoder) { fatalError() }
    override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }
    override var focusRingMaskBounds: NSRect { bounds.insetBy(dx: 2, dy: 2) }
    override func drawFocusRingMask() { NSBezierPath(roundedRect: focusRingMaskBounds, xRadius: 6, yRadius: 6).fill() }
    override func draw(_ dirtyRect: NSRect) {
        cell?.draw(withFrame: bounds.insetBy(dx: 12, dy: 0), in: self)
    }
}
