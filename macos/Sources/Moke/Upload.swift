// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// Overlays the terminal without changing its content size or first responder.
@MainActor final class UploadPanel: NSVisualEffectView {
    private let title = NSTextField(wrappingLabelWithString:"")
    private let scroll = NSScrollView()
    private let files = NSStackView()
    private var buttons = [HostButton]()

    private let disconnected: Bool

    init(_ data: Payload, disconnected: Bool, decide: @escaping (String) -> Void) {
        self.disconnected = disconnected
        super.init(frame:.zero)
        wantsLayer = true
        layer?.cornerRadius = 10
        layer?.masksToBounds = true
        material = .popover
        blendingMode = .withinWindow
        state = .active
        title.stringValue = data.string("title")
        title.font = .systemFont(ofSize:13, weight:.medium)
        title.lineBreakMode = .byCharWrapping
        title.setAccessibilityRole(.staticText)
        addSubview(title)
        if data.string("state") == "asking", let items = data["files"] as? [Payload] {
            files.orientation = .vertical
            files.alignment = .leading
            files.spacing = 4
            for item in items {
                let name = item.string("name")
                let size = ByteCountFormatter.string(fromByteCount:Int64(clamping:item.number("size")), countStyle:.file)
                let row = NSTextField(labelWithString:"\(name)   \(size)")
                row.lineBreakMode = .byTruncatingMiddle
                row.toolTip = row.stringValue
                row.setContentCompressionResistancePriority(.defaultLow, for:.horizontal)
                files.addArrangedSubview(row)
            }
            let more = data.string("more")
            if !more.isEmpty {
                files.addArrangedSubview(NSTextField(labelWithString:more))
            }
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.documentView = files
            addSubview(scroll)
        }
        let primary = disconnected ? "" : data.string("action")
        for (text,action) in [("dismiss","close"), ("button",primary)] where !action.isEmpty {
            let button = HostButton(data.string(text)) { decide(action) }
            buttons.append(button)
            addSubview(button)
        }
    }
    required init?(coder: NSCoder) { fatalError() }

    func position() {
        guard let area = superview else { return }
        let width = max(1, min(400, area.bounds.width - 24))
        let inside = max(1, width - 28)
        title.preferredMaxLayoutWidth = inside
        let height = min(72, max(18, title.fittingSize.height))
        title.toolTip = title.stringValue
        let list = files.arrangedSubviews.isEmpty ? 0 : min(146, min(area.bounds.height / 3, files.fittingSize.height + 4))
        let total = height + list + 62
        // Leave both edges available for the session's reconnect controls.
        let y = disconnected ? floor((area.bounds.height-total)/2) : 12
        frame = NSRect(x:floor((area.bounds.width-width)/2), y:y, width:width, height:total)
        title.frame = NSRect(x:14, y:total-height-12, width:inside, height:height)
        if list > 0 {
            scroll.frame = NSRect(x:14,y:44,width:inside,height:list)
            files.frame = NSRect(x:0,y:0,width:inside,height:files.fittingSize.height)
        }
        var x = width - 12
        for button in buttons.reversed() {
            x -= button.frame.width
            button.setFrameOrigin(NSPoint(x:x,y:9))
            x -= 6
        }
    }
}

extension Workspace {
    func updateUpload(_ target: MokeFocus, disconnected: Bool) {
        uploadPanel?.removeFromSuperview()
        uploadPanel = nil
        guard let row = current, let data = row.upload, let area = terminal.superview,
              (terminal.acceptsFiles && !terminal.hiddenInput) ||
              (disconnected && data.string("state") == "failed") else { return }
        let panel = UploadPanel(data, disconnected: disconnected) { [weak self, weak row, weak terminal] action in
            guard let self, let row, current === row, self.terminal === terminal,
                  row.upload?.number("token") == data.number("token") else { return }
            host.send(["op":"upload", "view":row.id, "binding":target.binding, "attempt":target.attempt,
                       "token":data.number("token"), "action":action]) { [weak self] reply in
                if !reply.ok && reply.string("code") != "stale" {
                    self?.feedback.show(hostError(reply.string("code"), defaultKey:"operation"))
                }
            }
        }
        area.addSubview(panel)
        panel.position()
        uploadPanel = panel
    }
}
