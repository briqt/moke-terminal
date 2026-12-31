// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor enum HostFormLayout {
    static let width: CGFloat = 548
    private static let padding: CGFloat = 16
    private static let gap: CGFloat = 6
    static let labelWidth = [
        "authMethod", "startupCommand", "jumpHost", "address", "hostName", "user",
        "keyLabel", "keyMethod", "passphrase", "protocol", "telnetCharset",
        "telnetBackspace", "loginCommand", "forwardPorts", "multiplexer", "networks"
    ].map { NSTextField(labelWithString: label($0)).fittingSize.width }.max() ?? 0
    static var inputInset: CGFloat { labelWidth + gap }

    static func align(_ grid: NSGridView) {
        grid.column(at: 0).width = labelWidth
        grid.column(at: 0).xPlacement = .trailing
        grid.column(at: 1).xPlacement = .fill
        grid.columnSpacing = gap
        grid.rowSpacing = 8
        grid.rowAlignment = .firstBaseline
    }

    static func section(_ title: String, _ items: [NSView]) -> NSStackView {
        section(NSTextField(labelWithString: label(title)), items)
    }

    static func section(_ heading: NSTextField, _ items: [NSView]) -> NSStackView {
        heading.font = .systemFont(ofSize: 13, weight: .semibold)
        let box = NSBox()
        box.boxType = .custom
        box.titlePosition = .noTitle
        box.contentViewMargins = .zero
        box.fillColor = .controlBackgroundColor
        box.borderColor = .separatorColor
        box.borderWidth = 1
        box.cornerRadius = 10
        let body = NSStackView(views: items)
        body.orientation = .vertical
        body.alignment = .trailing
        body.spacing = 8
        body.translatesAutoresizingMaskIntoConstraints = false
        let content = box.contentView!
        content.addSubview(body)
        let inset = padding - box.borderWidth
        NSLayoutConstraint.activate([
            body.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: inset),
            body.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -inset),
            body.topAnchor.constraint(equalTo: content.topAnchor, constant: 11),
            body.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -11)
        ])
        for view in items {
            let offset = view is NSTextField ? inputInset : 0
            view.widthAnchor.constraint(equalTo: body.widthAnchor, constant: -offset).isActive = true
        }
        let group = NSStackView(views: [heading, box])
        group.orientation = .vertical
        group.alignment = .leading
        group.spacing = 6
        box.widthAnchor.constraint(equalTo: group.widthAnchor).isActive = true
        return group
    }

    // Accessory rows outside a box share the same right edge. Actions may
    // use the label column as well when a narrow window needs the space.
    static func accessory(_ view: NSView, actions: Bool = false) -> NSStackView {
        let row = NSStackView(views: [view])
        let left = padding + (actions ? 0 : inputInset)
        row.edgeInsets = NSEdgeInsets(top: 0, left: left, bottom: 0, right: padding)
        view.widthAnchor.constraint(equalTo: row.widthAnchor, constant: -left - padding).isActive = true
        return row
    }

    static func inputFrame(in width: CGFloat) -> (CGFloat, CGFloat) {
        let x = padding + inputInset
        return (x, max(0, width - x - padding))
    }
}
