// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension PaneView {
    private func selectedGrid() -> Payload? {
        guard let row = session, row.stage == "ready", row.question == 0,
              !inactive, !checking, !closing, card == nil, terminal.acceptsInput,
              window?.firstResponder === terminal, let screen = terminal.shown else { return nil }
        let f = screen.frame
        guard f.view == row.id, f.binding == binding, f.attempt == row.attempt else { return nil }
        return ["view":row.id, "binding":binding, "attempt":row.attempt, "question":row.question,
                "serial":f.serial, "selection":f.selection, "revision":f.revision, "paneSample":row.paneSample]
    }

    func copySelection(to board: NSPasteboard, clear: Bool = true) {
        guard var request = selectedGrid(), request.number("selection") != 0,
              board.name != .general || window?.isKeyWindow == true else { return }
        if board.name == .general { host.programCopy.changed(host) }
        request["op"] = "copy"
        let ticket = UUID()
        copyTicket = ticket
        let before = board.changeCount
        host.send(request) { [weak self] result in
            guard let self, self.copyTicket == ticket else { return }
            self.copyTicket = nil
            guard result.ok, let text = result.data["text"] as? String,
                  let selected = self.selectedGrid(), board.changeCount == before,
                  board.name != .general || self.window?.isKeyWindow == true,
                  ["view","binding","attempt","question","paneSample","selection","revision"].allSatisfy({
                      selected.number($0) == request.number($0)
                  }),
                  result.data.number("selection") == request.number("selection"),
                  result.data.number("revision") == request.number("revision") else { return }
            // Blank cells alone must not replace what was copied before.
            if !text.isEmpty {
                board.clearContents()
                defer { if board.name == .general { self.host.programCopy.changed(self.host) } }
                guard board.setString(text, forType:.string) else {
                    self.report("copy", "clipboard")
                    return
                }
            }
            guard clear else { return }
            var done = request
            done["op"] = "copyDone"
            self.host.send(done)
        }
    }

    func selectAllText() {
        guard var request = selectedGrid() else { return }
        copyTicket = nil
        request["op"] = "selectAll"
        host.send(request)
    }

    func openFind() {
        guard !checking, !closing, !inactive, card == nil,
              session?.stage == "ready", terminal.acceptsInput else { return }
        if let bar = findBar { window?.makeFirstResponder(bar.field); bar.field.selectText(nil); return }
        terminal.discardComposition()
        let bar = FindBar(view: focus.view)
        let width = min(410, max(1, bounds.width - 16))
        bar.frame = NSRect(x:bounds.width - width - 8, y:bounds.height - 52,
                           width:width,height:44)
        bar.autoresizingMask = [.minXMargin,.minYMargin]
        addSubview(bar)
        findBar = bar
        let target = focus
        let sample = session?.paneSample ?? 0
        terminal.hideSearch = { [weak self] in self?.closeFind() }
        bar.dismiss = terminal.hideSearch
        bar.changed = { [weak self, weak bar] text in
            guard let self, let bar, self.findBar === bar, self.binding == target.binding,
                  self.terminal.acceptsInput else { return }
            let grid = self.terminal.grid
            let covered = max(0, Int(ceil((self.bounds.height - bar.frame.minY - grid.inset) / grid.height)))
            bar.reset()
            let request: Payload = ["op":"find", "view":target.view,"binding":target.binding,
                                    "attempt":target.attempt,"paneSample":sample,"text":text,"coveredRows":covered]
            let query = self.host.send(request) { [weak self, weak bar] reply in
                guard let self, let bar, self.findBar === bar, !reply.ok,
                      self.terminal.findQuery == reply.number("id") else { return }
                self.terminal.findQuery = 0
                bar.showError("findFailed")
            }
            self.terminal.findQuery = query ?? 0
            if query == nil { bar.showError("findFailed") }
        }
        bar.step = { [weak self, weak bar] newer in
            guard let self, let bar, self.findBar === bar, self.binding == target.binding,
                  self.terminal.acceptsInput, self.terminal.findQuery != 0, !bar.field.stringValue.isEmpty else { return }
            self.host.send(["op":"findStep","view":target.view,"query":self.terminal.findQuery,"newer":newer])
        }
        window?.makeFirstResponder(bar.field)
    }

    func closeFind(send: Bool = true, restoreFocus: Bool = true) {
        guard let bar = findBar else { return }
        let responder = window?.firstResponder as? NSView
        let held = responder?.isDescendant(of:bar) == true ||
            (responder != nil && responder === bar.field.currentEditor())
        let query = terminal.findQuery
        terminal.findQuery = 0
        terminal.hideSearch = nil
        findBar = nil
        bar.removeFromSuperview()
        if send && query != 0 {
            host.send(["op":"findClose","view":bar.viewID,"query":query])
        }
        if restoreFocus && current && held && !closing && !checking && card == nil { restorePageFocus?() }
    }
}
