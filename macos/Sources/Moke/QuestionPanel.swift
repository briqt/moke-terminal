// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

/// A question keeps its own response and any sensitive fields until dismissed.
@MainActor final class QuestionPanel: NSVisualEffectView {
    private var complete: (() -> Void)?
    private var cancel: (() -> Void)?
    private weak var passwordField: NSSecureTextField?
    private weak var initial: NSView?

    init(_ title: String, detail: String, keepTogether: [String] = [], fields: [NSTextField] = [], accessory: NSView? = nil, confirm: String,
         destructive: Bool = false, cancelByDefault: Bool = false, accept: @escaping () -> Void, reject: (() -> Void)? = nil) {
        super.init(frame: .zero)
        material = .contentBackground
        blendingMode = .withinWindow
        autoresizingMask = [.width, .height]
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
        addSubview(stack)
        stack.translatesAutoresizingMaskIntoConstraints = false
        // Measure with the same AppKit font and text insets. Narrow panes still wrap.
        let lineWidth = keepTogether.map { NSTextField(labelWithString: $0).fittingSize.width }.max() ?? 0
        let width = stack.widthAnchor.constraint(equalToConstant: max(372, ceil(lineWidth)))
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([width, stack.centerXAnchor.constraint(equalTo: centerXAnchor),
                                     stack.centerYAnchor.constraint(equalTo: centerYAnchor),
                                     stack.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -48)])
        if !detail.isEmpty { notes.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true }
        passwordField = fields.first { $0 is NSSecureTextField } as? NSSecureTextField
        complete = accept
        cancel = reject
        initial = (fields.first as NSView?) ?? standard
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(in area: NSView, focusInitially: Bool = true) {
        frame = area.bounds
        area.addSubview(self)
        if focusInitially { focus() }
    }

    func focus() { window?.makeFirstResponder(initial) }

    @objc private func acceptPanel() { complete?() }
    @objc private func rejectPanel() { cancel?() }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if let pane = superview as? PaneView, !pane.current { return false }
        if event.keyCode == 53, let cancel { cancel(); return true }
        return super.performKeyEquivalent(with: event)
    }

    func dismiss() {
        complete = nil
        cancel = nil
        passwordField?.discardSecret()
        removeFromSuperview()
    }

    #if DEBUG
    func respond(_ yes: Bool) { if yes { acceptPanel() } else { rejectPanel() } }
    #endif
}
