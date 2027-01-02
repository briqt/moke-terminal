// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// What closing them ends, empty if nothing is lost. `answer` is what the host said of it.
@MainActor func closeNote(_ rows: [SessionRow], _ answer: Payload) -> String {
    var question = answer
    question["hosts"] = rows.filter { $0.target != nil }.map { row -> Payload in
        ["name":row.group, "stage":row.stage, "destination":row.destination, "moshWait":row.state.string("moshWait")]
    }
    return sharedWords(for: question) { moke_close_note($0, $1, $2, $3, $4) }
}

@MainActor final class SessionAction: NSMenuItem {
    private let run: () -> Void
    init(_ title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(invoke), keyEquivalent: "")
        target = self
    }
    required init(coder: NSCoder) { fatalError() }
    @objc private func invoke() { run() }
}

/// Only the host decides when the live session expires. Keep its row until then.
@MainActor final class ClosedTabs {
    var last: UInt64? { saved.last?.1.id }
    private var saved: [(Int, SessionRow)] = []
    let button = HostButton(label("undoClose"))
    private let compact = HostButton(label("undoClose"))
    private weak var side: NSSplitViewItem?

    func layout() {
        if let (_, row) = saved.last {
            let text = String(format: label("undoNamed"), row.sessionTitle)
            for control in [button, compact] {
                control.title = text
                control.toolTip = text
                control.cell?.lineBreakMode = .byTruncatingMiddle
            }
        }
        button.isHidden = saved.isEmpty
        if let column = side?.viewController.view as? NSStackView {
            column.edgeInsets.bottom = saved.isEmpty ? 0 : 10
        }
        compact.isHidden = saved.isEmpty || side?.isCollapsed != true
    }

    func install(_ workspace: Workspace) {
        side = workspace.side
        (workspace.sidebar.view as? NSStackView)?.addArrangedSubview(button)
        button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        button.widthAnchor.constraint(lessThanOrEqualTo: workspace.sidebar.view.widthAnchor, constant: -20).isActive = true
        compact.translatesAutoresizingMaskIntoConstraints = false
        let view = workspace.content.view
        view.addSubview(compact)
        NSLayoutConstraint.activate([
            compact.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -12),
            compact.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 12),
            compact.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -12)
        ])
        layout()
        button.invoke = { [weak self, weak workspace] in
            guard let self, let workspace, let (_, row) = self.saved.last else { return }
            workspace.host.send(["op":"undo", "view":row.id])
        }
        compact.invoke = button.invoke
    }

    func hide(_ row: SessionRow, at index: Int) {
        saved.append((index, row))
        layout()
    }

    func row(_ id: UInt64) -> SessionRow? {
        saved.first { $0.1.id == id }?.1
    }

    func take(_ id: UInt64) -> (Int, SessionRow)? {
        guard let index = saved.firstIndex(where: { $0.1.id == id }) else { return nil }
        let entry = saved.remove(at: index)
        layout()
        return entry
    }
}

extension Workspace {
    func sessionMenu(_ row: SessionRow, anchor: NSView) -> NSMenu {
        let menu = NSMenu()
        addSessionActions(to: menu, row: row, anchor: anchor)
        return menu
    }

    func addSessionActions(to menu: NSMenu, row: SessionRow, anchor: NSView) {
        let attempt = row.attempt
        func item(_ text: String, _ action: @escaping (Workspace, SessionRow) -> Void) {
            menu.addItem(SessionAction(label(text)) { [weak self, weak row] in
                guard let self, let row, self.rows.contains(row), row.attempt == attempt,
                      self.canOperate else { return }
                action(self, row)
            })
        }
        addPaneActions(to: menu, row: row)
        if !row.selecting { item("editTitle") { $0.sidebar.rename?($1) } }
        if row.target == nil {
            item("duplicateSession") { $0.open(nil, duplicate: $1) }
        } else if row.otherSource {
            menu.addItem(.separator())
            item("hostSessions") { $0.showOthers($1, anchor) }
            if let own = row.remote.item(row.remote.ownToken), own["canManage"] as? Bool == true {
                item("renameRemote") { workspace, source in
                    guard let current = source.remote.item(source.remote.ownToken),
                          current.string("token") == own.string("token"),
                          current.string("name") == own.string("name") else { return }
                    workspace.showOthers(source, anchor, rename: current)
                }
            }
        }
        menu.addItem(.separator())
        item(Self.splits && (tabs.tab(row.id)?.views.count ?? 0) > 1 ? "closePane" : "closeTab") { $0.closeSession($1) }
    }
}
