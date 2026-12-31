// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke
import Synchronization

private func updateAnswer(_ question: Payload) -> Payload {
    guard let bytes = try? JSONSerialization.data(withJSONObject: question) else { return [:] }
    return bytes.withUnsafeBytes { input in
        var output = [UInt8](repeating: 0, count: 4096)
        var size = 0
        func ask() -> Int32 {
            output.withUnsafeMutableBufferPointer {
                moke_update(input.bindMemory(to: UInt8.self).baseAddress, input.count, $0.baseAddress, $0.count, &size)
            }
        }
        var status = ask()
        if status == MOKE_MORE {
            output = [UInt8](repeating: 0, count: size)
            status = ask()
        }
        guard status == MOKE_OK else { return [:] }
        return (try? JSONSerialization.jsonObject(with: Data(output.prefix(size))) as? Payload) ?? [:]
    }
}

private final class Redirects: NSObject, URLSessionTaskDelegate {
    private let remaining: Mutex<UInt64>
    init(_ limit: UInt64) { remaining = Mutex(limit) }
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        let url = request.url
        let allowed = remaining.withLock { left in
            guard left > 0, url?.scheme == "https", url?.user == nil, url?.password == nil else { return false }
            left -= 1
            return true
        }
        completionHandler(allowed ? request : nil)
    }
}

// Only immutable bytes cross the boundary between the window and the network task.
private enum UpdateHTTP {
    static func ask(_ data: Data) async -> Data {
        guard var question = try? JSONSerialization.jsonObject(with: data) as? Payload else { return Data() }
        let deadline = Date().addingTimeInterval(12)
        var replies: [Payload] = []
        while !Task.isCancelled {
            question["replies"] = replies
            let result = updateAnswer(question)
            guard let request = result["request"] as? Payload else {
                return (try? JSONSerialization.data(withJSONObject: result)) ?? Data()
            }
            let timeout = question.string("ask") == "check" ? deadline.timeIntervalSinceNow : 12
            replies.append(await fetch(request, timeout: timeout))
        }
        return Data()
    }

    static func fetch(_ spec: Payload, timeout: TimeInterval) async -> Payload {
        guard timeout > 0, let url = URL(string: spec.string("url")) else { return ["missing":"timeout"] }
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.urlCache = nil
        config.timeoutIntervalForResource = timeout
        let follow = spec["follow"] as? Bool == true
        let session = URLSession(configuration: config, delegate: Redirects(spec.number("redirects")), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        var request = URLRequest(url: url)
        request.setValue(spec.string("userAgent"), forHTTPHeaderField: "User-Agent")
        request.setValue(spec["accept"] as? String, forHTTPHeaderField: "Accept")
        do {
            let (stream, response) = try await session.bytes(for: request)
            guard let http = response as? HTTPURLResponse else { return ["missing":"network"] }
            let status = http.statusCode
            if !follow, let location = http.value(forHTTPHeaderField: "Location") {
                return ["status":status, "text":URL(string: location, relativeTo: url)?.absoluteString ?? ""]
            }
            let limit = Int(spec.number("limit"))
            guard follow, (200..<300).contains(status), response.expectedContentLength <= limit
            else { return ["status":status, "text":""] }
            var body = Data()
            for try await byte in stream {
                guard body.count < limit else { return ["status":status, "text":""] }
                body.append(byte)
            }
            return ["status":status, "text":String(data: body, encoding: .utf8) ?? ""]
        } catch let error as URLError {
            switch error.code {
            case .timedOut: return ["missing":"timeout"]
            case .serverCertificateUntrusted, .serverCertificateHasUnknownRoot, .serverCertificateHasBadDate,
                 .serverCertificateNotYetValid, .secureConnectionFailed: return ["missing":"certificate"]
            default: return ["missing":"network"]
            }
        } catch { return ["missing":"network"] }
    }
}

@MainActor final class Updates: NSObject {
    private let version = Bundle.main.infoDictionary?["MokeReleaseVersion"] as? String ?? ""
    private let language = Bundle.main.preferredLocalizations.first ?? "en"
    private let automatic = NSSwitch()
    private let include = NSSwitch()
    private let button = HostButton("")
    private let note = NSTextField(wrappingLabelWithString: "")
    private var state: Payload = [:]
    private var checking: Task<Void, Never>?
    private var clock: Task<Void, Never>?
    private weak var parent: NSWindow?
    var save: ((Payload) -> Void)?
    var resize: (() -> Void)?

    func load(_ settings: Payload, in window: NSWindow?) {
        guard !loaded, !version.isEmpty else { return }
        parent = window
        automatic.target = self
        automatic.action = #selector(toggled)
        include.target = self
        include.action = #selector(toggled)
        button.invoke = { [weak self] in self?.act("press") }
        note.textColor = .secondaryLabelColor
        note.preferredMaxLayoutWidth = 300
        note.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        act("load", ["settings":settings])
        #if DEBUG
        if CommandLine.arguments.dropFirst().first == "--check" { return }
        #endif
        clock = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            while !Task.isCancelled && self != nil {
                self?.act("tick")
                try? await Task.sleep(for: .seconds(3600))
            }
        }
    }

    @objc private func toggled(_ sender: NSSwitch) {
        act(sender === automatic ? "auto" : "previews", ["value":sender.state == .on])
    }

    func rows() -> [NSView] {
        func row(_ title: String, _ control: NSControl) -> NSStackView {
            let text = NSTextField(labelWithString: title)
            text.setContentHuggingPriority(.defaultLow, for: .horizontal)
            control.setAccessibilityLabel(title)
            return NSStackView(views: [text, NSView(), control])
        }
        guard !state.isEmpty else { return [] }
        note.setContentHuggingPriority(.defaultLow, for: .horizontal)
        return [NSStackView(views: [note, NSView(), button]), row(state.string("automatic"), automatic),
                row(state.string("include"), include)]
    }

    var loaded: Bool { !state.isEmpty }

    private func act(_ event: String, _ fields: Payload = [:]) {
        var q: Payload = ["ask":"action","event":event,"language":language.hasPrefix("zh") ? "zh":"en",
                          "now":Int(Date().timeIntervalSince1970),"current":version,"model":state["model"] ?? [:]]
        q.merge(fields) { _, new in new }
        let page = updateAnswer(q)
        guard !page.isEmpty else { return }
        state = page
        if page["cancel"] as? Bool == true { checking?.cancel() }
        if let patch = page["patch"] as? Payload, !patch.isEmpty { save?(patch) }
        automatic.state = page["auto"] as? Bool == true ? .on : .off
        include.state = page["previews"] as? Bool == true ? .on : .off
        button.title = page.string("button")
        button.isEnabled = page["busy"] as? Bool != true
        let at = page.number("date")
        note.stringValue = page.string("status") + (at == 0 ? "" : Date(timeIntervalSince1970: Double(at))
            .formatted(date: .numeric, time: .shortened))
        let mark = page["mark"] as? Bool == true ? "  •" : ""
        for item in NSApp.mainMenu?.items.first?.submenu?.items ?? [] {
            for key in ["prefs.aboutApp", "prefs.settings"] where item.title.hasPrefix(label(key)) {
                item.title = label(key) + mark
            }
        }
        parent?.toolbar?.items.first { $0.itemIdentifier.rawValue == "about" }?.label = label("prefs.about") + mark
        if button.window === parent && event != "tick" { resize?() }
        if page["show"] as? Bool == true, let parent, parent.isVisible, button.window === parent,
           parent.attachedSheet == nil { show(page, in: parent) }
        if page["run"] as? Bool == true {
            let request: Payload = ["ask":"check","current":version,"previews":page["previews"] ?? false]
            checking = Task { [weak self] in
                let result = await Self.ask(request)
                guard !Task.isCancelled else { return }
                self?.act("finished", ["result":result])
            }
        }
    }

    private static func ask(_ question: Payload) async -> Payload {
        guard let data = try? JSONSerialization.data(withJSONObject: question) else { return [:] }
        let result = await UpdateHTTP.ask(data)
        return (try? JSONSerialization.jsonObject(with: result) as? Payload) ?? [:]
    }

    private func show(_ page: Payload, in parent: NSWindow) {
        guard let url = URL(string: page.string("page")) else { return }
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 482, height: 170),
                            styleMask: [.titled], backing: .buffered, defer: false)
        panel.title = page.string("title")
        panel.titleVisibility = .hidden
        let close = HostButton(label("close")) { [weak panel] in if let panel { parent.endSheet(panel) } }
        close.keyEquivalent = "\u{1b}"
        let download = HostButton(page.string("download")) { close.invoke(); NSWorkspace.shared.open(url) }
        download.keyEquivalent = "\r"
        let content = ReleasePanel(page, url: url, buttons: [close, download])
        panel.contentView = content
        content.fit()
        let task = Task { [language] in
            let result = await Self.ask(["ask":"details","tag":page.string("tag"),"language":language])
            guard !Task.isCancelled else { return }
            content.display(result)
        }
        parent.beginSheet(panel) { _ in task.cancel() }
        panel.makeFirstResponder(download)
    }
}

@MainActor private final class ReleasePanel: NSStackView {
    private final class Document: NSStackView {
        override var isFlipped: Bool { true }
    }

    private let page: Payload
    private let url: URL
    private let line: NSTextField
    private let body = NSScrollView()
    private let document = Document()
    private var bodyHeight: NSLayoutConstraint!
    private let width: CGFloat = 438

    init(_ page: Payload, url: URL, buttons: [NSButton]) {
        self.page = page
        self.url = url
        line = NSTextField(labelWithString: page.string("line"))
        super.init(frame: .zero)
        orientation = .vertical
        alignment = .leading
        spacing = 14
        edgeInsets = NSEdgeInsets(top: 18, left: 22, bottom: 20, right: 22)
        let title = NSTextField(labelWithString: page.string("title"))
        title.font = .systemFont(ofSize: 18, weight: .semibold)
        line.textColor = .secondaryLabelColor
        let header = NSStackView(views: [title, line])
        header.orientation = .vertical
        header.alignment = .leading
        header.spacing = 5
        addArrangedSubview(header)

        document.orientation = .vertical
        document.alignment = .leading
        document.spacing = 10
        document.edgeInsets = NSEdgeInsets(top: 3, left: 3, bottom: 3, right: 0)
        document.widthAnchor.constraint(equalToConstant: width - 16).isActive = true
        body.documentView = document
        body.drawsBackground = false
        body.autohidesScrollers = true
        body.hasHorizontalScroller = false
        addArrangedSubview(body)
        body.widthAnchor.constraint(equalToConstant: width).isActive = true
        bodyHeight = body.heightAnchor.constraint(equalToConstant: 24)
        bodyHeight.isActive = true
        let footer = NSStackView(views: [NSView()] + buttons)
        footer.widthAnchor.constraint(equalToConstant: width).isActive = true
        addArrangedSubview(footer)
        append(page.string("loading"))
    }

    required init?(coder: NSCoder) { fatalError() }

    private func append(_ value: String, heading: Bool = false) {
        let label = NSTextField(wrappingLabelWithString: value)
        label.preferredMaxLayoutWidth = width - 19
        label.widthAnchor.constraint(equalToConstant: width - 19).isActive = true
        label.isSelectable = true
        if heading { label.font = .boldSystemFont(ofSize: NSFont.systemFontSize) }
        document.addArrangedSubview(label)
    }

    func fit() {
        guard let panel = window else { return }
        let height = ceil(document.fittingSize.height)
        let cap = min(400, (panel.screen?.visibleFrame.height ?? 800) * 0.5)
        document.setFrameSize(NSSize(width: width - 16, height: height))
        body.hasVerticalScroller = height > cap
        bodyHeight.constant = min(cap, height)
        panel.setContentSize(NSSize(width: width + 44, height: ceil(fittingSize.height)))
        layoutSubtreeIfNeeded()
    }

    func display(_ result: Payload) {
        let size = min(result.number("bytes"), UInt64(Int64.max))
        if size > 0 { line.stringValue += " · " + ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file) }
        for child in document.arrangedSubviews { child.removeFromSuperview() }
        if result["package"] as? Bool == false { append(page.string("missing")) }
        guard let data = result["notes"] as? Payload else {
            document.addArrangedSubview(HostButton(page.string("notes")) { [url] in NSWorkspace.shared.open(url) })
            fit()
            return
        }
        for item in data["summary"] as? [String] ?? [] { append("•  " + item) }
        if let groups = data["changes"] as? [Payload], !groups.isEmpty {
            let expand = HostButton("▸ " + page.string("log"))
            expand.setButtonType(.pushOnPushOff)
            expand.invoke = { [weak self, weak expand] in
                guard let self, let expand else { return }
                let open = expand.state == .on
                expand.title = (open ? "▾ " : "▸ ") + self.page.string("log")
                if open {
                    for group in groups {
                        self.append(group.string("title"), heading: true)
                        for item in group["items"] as? [String] ?? [] { self.append("•  " + item) }
                    }
                } else {
                    while let last = self.document.arrangedSubviews.last, last !== expand {
                        last.removeFromSuperview()
                    }
                }
                self.fit()
                if open && self.body.hasVerticalScroller {
                    self.document.scroll(NSPoint(x: 0, y: expand.frame.minY))
                }
            }
            document.addArrangedSubview(expand)
        }
        fit()
    }
}
