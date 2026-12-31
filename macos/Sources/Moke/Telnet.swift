// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

struct TelnetMenu: Equatable {
    let charset: String
    let erase: String

    init?(_ event: Payload) {
        guard event.string("protocol") == "telnet" else { return nil }
        charset = event.string("telnetCharset")
        erase = event.string("telnetBackspace")
    }
}

@MainActor private final class CodingItem: NSMenuItem {
    let pick: () -> Void
    init(_ title: String, selected: Bool, pick: @escaping () -> Void) {
        self.pick = pick
        super.init(title: title, action: #selector(choose), keyEquivalent: "")
        target = self
        state = selected ? .on : .off
    }
    required init(coder: NSCoder) { fatalError() }
    @objc private func choose() { pick() }
}

extension Workspace {
    func addTelnetMenu(_ menu: NSMenu) {
        guard let row = current, let coding = row.telnet, row.stage == "ready" else { return }
        let attempt = row.attempt
        func group(_ key: String, _ selected: String, _ options: [(String, String)]) {
            let submenu = NSMenu(title: label(key))
            menu.addItem(withTitle: label(key), action: nil, keyEquivalent: "").submenu = submenu
            for (title, value) in options {
                submenu.addItem(CodingItem(title, selected: value == selected) { [weak self, weak row] in
                    guard let self, let row, self.current === row, row.attempt == attempt,
                          let latest = row.telnet, row.stage == "ready", self.terminal.acceptsInput else { return }
                    self.host.send(["op":"telnetCoding", "view":row.id, "attempt":attempt,
                                    "telnetCharset":key == "telnetCharset" ? value : latest.charset,
                                    "telnetBackspace":key == "telnetBackspace" ? value : latest.erase])
                })
            }
        }
        menu.addItem(.separator())
        group("telnetCharset", coding.charset, [("UTF-8","UTF_8"), ("GB18030 / GBK","GB18030")])
        group("telnetBackspace", coding.erase, [(label("telnetDel"),"DEL"), (label("telnetCtrlH"),"CTRL_H")])
    }
}
