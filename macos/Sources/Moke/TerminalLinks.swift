// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension TerminalView {
    func cell(at point: NSPoint, in frame: MokeFrame) -> (Int32, Int32) {
        let scale = window?.backingScaleFactor ?? 1
        let x = floor((point.x - grid.inset) / grid.width)
        let y = point.y - grid.inset
        let row: Int32
        if y < 0 { row = -1 }
        else if y >= CGFloat(frame.terminal_rows) * grid.height { row = Int32(frame.rows) }
        else { row = Int32(floor((y + CGFloat(frame.crop) / scale) / grid.height)) }
        return (Int32(min(CGFloat(frame.cols), max(-1, x))), row)
    }

    func hover(_ event: NSEvent?) {
        guard let f = shown?.frame, let window else { return }
        let at = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        let on = event?.modifierFlags.contains(.command) == true && bounds.contains(at)
        guard on || hovering else { return }
        hovering = on
        let (x, y) = cell(at: at, in: f)
        sendPointer?(f.serial, MokePointer(col:x, row:y, lines:0, action:6, button:0, clicks:0, modifiers:on ? 16 : 0))
    }

    func openLink(_ data: Payload) {
        guard acceptsInput, !hiddenInput, window?.isKeyWindow == true,
              let frame = shown?.frame, frame.binding == data.number("binding"),
              frame.attempt == data.number("attempt"), let url = URL(string:data.string("url")) else { return }
        NSWorkspace.shared.open(url)
    }

    private func query(_ point: NSPoint, copying: String? = nil, reply: @escaping (Payload) -> Void) {
        guard acceptsInput, !hiddenInput, let f = shown?.frame, let linkHost else { reply([:]); return }
        let (x, y) = cell(at:point, in:f)
        var args: Payload = ["op":"link", "view":f.view, "attempt":f.attempt,
                             "binding":f.binding, "serial":f.serial, "x":x, "y":y]
        if let copying { args["op"] = "copyLink"; args["url"] = copying }
        let binding = f.binding
        if linkHost.send(args, completion: { [weak self] result in
            guard let self, self.acceptsInput, !self.hiddenInput,
                  self.window?.isKeyWindow == true, self.shown?.frame.binding == binding else { return }
            reply(result.data)
        }) == nil { reply([:]) }
    }

    func showMenu(_ event: NSEvent) {
        guard let menu = menu(for:event) else { return }
        let point = convert(event.locationInWindow, from:nil)
        query(point) { [weak self] data in
            guard let self else { return }
            if let link = data["link"] as? Payload, let url = link["url"] as? String {
                menu.insertItem(.separator(), at:0)
                for copy in [true, false] where copy || link["opens"] as? Bool == true {
                    let item = NSMenuItem(title:label(copy ? "copyLink" : "openLink"), action:#selector(self.linkAction(_:)), keyEquivalent:"")
                    item.target = self
                    item.tag = copy ? 1 : 0
                    item.representedObject = (point, url)
                    menu.insertItem(item, at:0)
                }
            }
            menu.popUp(positioning:nil, at:point, in:self)
        }
    }

    @objc private func linkAction(_ item: NSMenuItem) {
        guard let (point, url) = item.representedObject as? (NSPoint, String) else { return }
        let copy = item.tag == 1
        if copy { clipboardAction?() }
        let before = NSPasteboard.general.changeCount
        query(point, copying:copy ? url : nil) { [weak self] data in
            if copy {
                guard data.string("text") == url, NSPasteboard.general.changeCount == before else { return }
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(url, forType:.string)
                self?.clipboardAction?()
            } else if let link = data["link"] as? Payload, link["opens"] as? Bool == true,
                      link.string("url") == url, let target = URL(string:url), self != nil {
                NSWorkspace.shared.open(target)
            }
        }
    }
}
