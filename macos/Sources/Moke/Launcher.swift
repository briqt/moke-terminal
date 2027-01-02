// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

extension Dictionary where Key == String, Value == Any {
    var defaultTarget: Payload {
        fromConfig ? ["sshConfig":string("name")] : ["host":string("id")]
    }

    var launchable: [Payload] {
        let saved = self["hosts"] as? [Payload] ?? []
        let aliases = self["config"] as? [Payload] ?? []
        return saved.filter(\.isSavedHost) + aliases.filter { $0.isConfigHost && $0.string("mode") == "native" }
    }

    var launchTitle: String {
        [string("name"), endpoint].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

@MainActor final class Launcher: NSObject {
    private var ticket = 0
    private var hostTicket = 0
    var shells = Payload()
    var hosts = Payload()
    weak var workspace: Workspace?
    var setDefault: ((Any, String) -> Void)?
    var changeDefault: (() -> Void)?

    func refresh() {
        guard let workspace else { return }
        ticket += 1
        let serial = ticket
        workspace.host.send(["op":"shells","refresh":true]) { [weak self, serial] reply in
            guard let self, serial == ticket else { return }
            shells = reply.ok ? reply.data : [:]
            self.updateTooltip()
        }
        hostTicket += 1
        workspace.host.send(["op":"hosts"]) { [weak self, request = hostTicket] reply in
            guard let self, request == hostTicket, reply.ok else { return }
            receiveHosts(reply.data)
        }
    }

    // The hosts page already resolved the current list after an import,
    // edit or deletion. A previous menu request must not put it back.
    func receiveHosts(_ list:Payload) {
        hostTicket += 1
        hosts = list
        updateTooltip()
    }

    var local: [Payload] {
        let items = shells["items"] as? [Payload] ?? []
        return (shells["menu"] as? [String] ?? []).compactMap { id in items.first { $0.string("id") == id } }
    }

    private func resolve(_ target: Payload) -> Payload? {
        let matches = hosts.launchable.filter { NSDictionary(dictionary: $0.defaultTarget).isEqual(to: target) }
        return matches.count == 1 ? matches.first : nil
    }

    private func updateTooltip() {
        let item = workspace?.window.toolbar?.items.first { $0.itemIdentifier.rawValue == "new" }
        let host = (hosts["default"] as? Payload).flatMap(resolve)
        let shell = local.first { $0.string("id") == shells.string("default") }
        let name = host?.hostName ?? shell?.string("name") ?? ""
        item?.toolTip = name.isEmpty ? label("new") : String(format: label("openNamed"),name)
    }

    func open(_ shell: Payload, clean: Bool = false) {
        workspace?.open(nil, shell: shell.string("id"), clean: clean)
    }

    func shellMenu(_ shell: Payload) -> NSMenu {
        let menu = NSMenu()
        menu.addItem(SessionAction(label("makeDefault")) { [weak self] in
            self?.setDefault?(shell.string("id"), shell.string("name"))
        })
        if shell["clean"] as? Bool == true {
            menu.addItem(SessionAction(label("openClean")) { [weak self] in self?.open(shell, clean: true) })
        }
        return menu
    }

    private func launch(_ shell: Payload?, _ target: Payload?) {
        guard let workspace else { return }
        if Workspace.splits, workspace.hostsPage == nil,
           NSApp.currentEvent?.type != .keyDown, NSEvent.modifierFlags.contains(.option),
           let row = workspace.current {
            guard let request = workspace.splitRequest(row, side: "right") else { return }
            workspace.open(target, shell: shell?.string("id"), split: request)
        } else { workspace.open(target, shell: shell?.string("id")) }
    }

    func menu() -> NSMenu {
        let menu = NSMenu()
        for (index, shell) in local.enumerated() {
            let title = shell.string("name")
            let action = SessionAction(title) { [weak self] in self?.launch(shell, nil) }
            if index < 9 {
                action.keyEquivalent = String(index + 1)
                action.keyEquivalentModifierMask = [.command, .option]
            }
            if shell.string("id") == shells.string("default") { action.state = .on }
            menu.addItem(action)
        }
        let recent = (hosts["menu"] as? [Payload] ?? []).compactMap(resolve)
        if !recent.isEmpty && !menu.items.isEmpty { menu.addItem(.separator()) }
        for card in recent {
            let title = card["menuShowAddress"] as? Bool == true ? card.launchTitle : card.hostName
            let action = SessionAction(title) { [weak self] in self?.launch(nil, card) }
            if let target = hosts["default"] as? Payload, NSDictionary(dictionary: card.defaultTarget).isEqual(to: target) {
                action.state = .on
            }
            menu.addItem(action)
        }
        if !menu.items.isEmpty { menu.addItem(.separator()) }
        let add = hosts["menuAdd"] as? Bool == true
        let last = SessionAction(label(add ? "menuAddHost" : "menuAllHosts")) { [weak self] in
            guard let workspace = self?.workspace, workspace.canOperate else { return }
            workspace.connect()
            workspace.hostsPage?.showList(add:add)
        }
        menu.addItem(last)
        return menu
    }

    func toolbarItem(_ id: NSToolbarItem.Identifier) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: id)
        item.label = label("chooseSession")
        item.toolTip = Workspace.splits ? item.label + "\n" + label("optionSplit") : item.label
        let button = NSButton(image: NSImage(systemSymbolName: "chevron.down", accessibilityDescription: item.label)!,
                              target: self, action: #selector(show(_:)))
        button.bezelStyle = .toolbar
        item.view = button
        return item
    }

    @objc private func show(_ sender: NSButton) {
        guard workspace?.canOperate == true else { return }
        menu().popUp(positioning: nil, at: NSPoint(x: 0,y: sender.bounds.minY), in: sender)
        refresh()
    }
}
