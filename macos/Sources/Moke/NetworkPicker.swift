// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit

@MainActor final class NetworkPicker: NSGridView {
    private let host: Host
    private let select = NSPopUpButton()
    private let devices = HostButton(label("netChoose"))
    private let manage = HostButton(label("netManage"))
    private let via = NSTextField(wrappingLabelWithString: label("netVia"))
    private weak var address: NSTextField?
    private var read = UUID()
    private var records = [Payload]()
    private var saving = false
    private var loaded = false
    var viaJump = false { didSet { refreshControls() } }
    private(set) var presenting = false
    private(set) var id: String
    var changed: (() -> Void)?

    init(host: Host, draft: Payload?, address: NSTextField) {
        self.host = host
        id = draft?.string("networkId") ?? ""
        self.address = address
        super.init(frame: .zero)
        NotificationCenter.default.addObserver(self, selector: #selector(reload),
            name: Host.backupRefresh, object: host)
        via.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        via.textColor = .secondaryLabelColor
        select.setAccessibilityLabel(label("networks"))
        select.setContentHuggingPriority(.defaultLow, for: .horizontal)
        select.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        select.cell?.lineBreakMode = .byTruncatingMiddle
        select.target = self
        select.action = #selector(change)
        devices.invoke = { [weak self] in self?.open(devices: true) }
        manage.invoke = { [weak self] in self?.open(devices: false) }
        let actions = NSStackView(views: [devices, manage])
        addRow(with: [NSTextField(labelWithString: label("networks")), select])
        addRow(with: [NSGridCell.emptyContentView, actions])
        HostFormLayout.align(self)
        cell(atColumnIndex: 1, rowIndex: 1).xPlacement = .leading
        reload()
    }
    required init?(coder: NSCoder) { fatalError() }

    func rebase(_ network: String) {
        id = network
        reload()
    }

    func setSaving(_ value: Bool) {
        saving = value
        refreshControls()
    }

    private func refreshControls() {
        select.isEnabled = !saving && !viaJump && loaded && (!records.isEmpty || !id.isEmpty)
        manage.isEnabled = !saving
        devices.isHidden = viaJump || !records.contains { $0.string("id") == id && $0.string("kind") == "TAILSCALE" }
        devices.isEnabled = !saving
        let value = cell(atColumnIndex: 1, rowIndex: 0)
        let field: NSView = viaJump ? via : select
        if value.contentView !== field {
            value.contentView?.removeFromSuperview()
            value.contentView = field
        }
    }

    @objc private func change() {
        guard !viaJump, !saving, let value = select.selectedItem?.representedObject as? String else { return }
        id = value
        refreshControls()
        changed?()
    }

    @objc private func reload() {
        read = UUID()
        let ticket = read
        loaded = false
        records.removeAll()
        select.removeAllItems()
        select.addItem(withTitle: label("loading"))
        refreshControls()
        let accept: (Payload) -> Void = { [weak self] reply in
            guard let self, read == ticket else { return }
            select.removeAllItems()
            guard reply.ok, let rows = reply.data["items"] as? [Payload] else {
                select.addItem(withTitle: label("netUnreadable"))
                refreshControls()
                return
            }
            loaded = true
            records = rows
            select.addItem(withTitle: label("direct"))
            select.lastItem?.representedObject = ""
            for row in rows {
                let item = NSMenuItem(title: row.string("name"), action: nil, keyEquivalent: "")
                item.representedObject = row.string("id")
                select.menu?.addItem(item)
            }
            let index = select.indexOfItem(withRepresentedObject: id)
            if index < 0 {
                select.addItem(withTitle: label("netMissing"))
                select.select(select.lastItem)
            } else { select.selectItem(at: index) }
            refreshControls()
        }
        if host.send(["op":"networkList"],completion:accept) == nil { accept([:]) }
    }

    private func open(devices: Bool) {
        guard !saving, !presenting, let window, window.attachedSheet == nil else { return }
        let item = devices ? records.first(where: { $0.string("id") == id }) : nil
        guard !devices || (!viaJump && item != nil) else { return }
        let ticket = read
        presenting = true
        NetworkSheet(host).present(on: window, devices: item, picked: { [weak self] value in
            guard let self, self.window != nil, !viaJump, !saving, ticket == read, id == item?.string("id") else { return }
            address?.stringValue = value
            changed?()
        }, finished: { [weak self] in
            self?.presenting = false
            self?.reload()
        })
    }
}
