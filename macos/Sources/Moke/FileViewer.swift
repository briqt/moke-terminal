// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import WebKit

// No request URL is ever turned into a local path.
@MainActor final class ViewerSource: NSObject, WKURLSchemeHandler {
    let sandbox: Bool
    let scheme: String
    let home: URL
    private var routes: [URL:(Data,String)] = [:]
    private var document: URL?
    var blocked: (() -> Void)?

    init(html: String? = nil) throws {
        sandbox = html != nil
        scheme = sandbox ? "moke-sandbox" : "moke-viewer"
        home = URL(string:"\(scheme)://offline/\(sandbox ? UUID().uuidString + "/index.html" : "viewer.html")")!
        super.init()
        if let html {
            routes[home] = (Data(html.utf8),"text/html")
            return
        }
        guard let resources = Bundle.moke.resourceURL else { throw URLError(.fileDoesNotExist) }
        let source = resources.appendingPathComponent("viewer")
        func asset(_ file:String) throws -> Data { try Data(contentsOf:source.appendingPathComponent(file)) }
        let css = String(decoding:try asset("viewer.css"),as:UTF8.self)
            .replacingOccurrences(of:"https://viewer.moke.invalid/fonts/mono.ttf",with:"/mono.ttf")
        let style = """
        .markdown-body { padding:12px 16px 36px; font-size:14px; line-height:1.58 }
        .markdown-body h1:first-child { margin-top:0 }
        #editor-root .cm-editor { font-size:var(--point-size,13px) }
        """
        routes[home] = (try asset("viewer.html"),"text/html")
        let base = home.deletingLastPathComponent()
        routes[base.appendingPathComponent("viewer.css")] = (Data((css+"\n"+style).utf8),"text/css")
        routes[base.appendingPathComponent("viewer.js")] = (try asset("viewer.js"),"text/javascript")
        routes[base.appendingPathComponent("mono.ttf")] = (try Data(contentsOf:resources.appendingPathComponent("jetbrains_mono.ttf")),"font/ttf")
    }

    func prepare(_ text:String) -> URL {
        precondition(!sandbox)
        clear()
        let url = home.deletingLastPathComponent().appendingPathComponent("doc/\(UUID().uuidString)")
        routes[url] = (Data(text.utf8),"text/plain")
        document = url
        return url
    }
    func clear() {
        if sandbox { routes.removeAll() }
        if let document { routes.removeValue(forKey:document) }
        document = nil
    }

    func webView(_ view:WKWebView, start task:WKURLSchemeTask) {
        guard task.request.httpMethod == "GET", let url = task.request.url, let (data,type) = routes[url] else {
            if sandbox { blocked?() }
            task.didFailWithError(URLError(.noPermissionsToReadFile))
            return
        }
        var headers = ["Content-Type":type + (type == "font/ttf" ? "" : "; charset=utf-8"),
                       "X-Content-Type-Options":"nosniff","Cache-Control":"no-store"]
        if sandbox {
            headers["Content-Security-Policy"] = "default-src 'none'; base-uri 'none'; form-action 'none'; script-src 'unsafe-inline' data: blob:; style-src 'unsafe-inline' data:; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'"
            headers["Permissions-Policy"] = "geolocation=(), camera=(), microphone=(), fullscreen=(), payment=()"
            headers["X-DNS-Prefetch-Control"] = "off"
        }
        guard let response = HTTPURLResponse(url:url,statusCode:200,httpVersion:nil,headerFields:headers) else {
            task.didFailWithError(URLError(.badServerResponse))
            return
        }
        task.didReceive(response)
        task.didReceive(data)
        task.didFinish()
    }
    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

// WebKit builds a different menu for a link, image or selection. Preserve
// the system actions and their targets, never the navigation commands.
@MainActor final class PreviewWebView: WKWebView {
    override func willOpenMenu(_ menu:NSMenu, with event:NSEvent) {
        super.willOpenMenu(menu,with:event)
        Self.filter(menu)
    }

    static func filter(_ menu:NSMenu) {
        let keep = ["Copy","CopyImage","CopyLink","CopyMediaLink","LookUp","Translate","ShareMenu"]
        var divider: NSMenuItem?
        for item in menu.items {
            if item.isSeparatorItem {
                if menu.items.first === item || divider != nil { menu.removeItem(item) }
                else { divider = item }
            } else if keep.contains(where:{ item.identifier?.rawValue == "WKMenuItemIdentifier" + $0 }) {
                divider = nil
            } else { menu.removeItem(item) }
        }
        if let divider { menu.removeItem(divider) }
    }
}

// There are no native message handlers in either page. This isolated
// world records only user clicks and resource policy violations.
@MainActor final class FileViewer: NSObject, WKNavigationDelegate {
    private static let observation = WKContentWorld.world(name:"FilePreview")
    private static let observe = """
    window.missing = new Promise(resolve => {
        addEventListener('securitypolicyviolation',e => {
            if (e.isTrusted && e.blockedURI !== 'inline' && e.blockedURI !== 'eval') resolve(true);
        },true);
    });
    window.clicked = null;
    addEventListener('click',e => {
        const a = e.composedPath().find(n => n instanceof HTMLAnchorElement);
        if (!e.isTrusted || !a || !['http:','https:'].includes(a.protocol) || a.hasAttribute('download')) return;
        window.clicked = a.href;
        e.preventDefault();
        location.assign(a.href);
    },true);
    """
    let source: ViewerSource
    let web: WKWebView
    private var opening = true
    private(set) var loaded = false
    private var serial = 0
    private(set) var ready = false
    private(set) var failed = false
    private var next: Payload?
    private var deadline: Task<Void,Never>?
    private var dialog: NSAlert?
    private var remaining = 3
    var finished: ((Bool)->Void)?
    var missing: (() -> Void)?

    init(html:String? = nil) throws {
        source = try ViewerSource(html:html)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.allowsAirPlayForMediaPlayback = false
        config.setURLSchemeHandler(source,forURLScheme:source.scheme)
        config.userContentController.addUserScript(WKUserScript(source:Self.observe,
            injectionTime:.atDocumentStart,forMainFrameOnly:true,in:Self.observation))
        #if DEBUG
        if html == nil && CommandLine.arguments.dropFirst().first == "--check" {
            // The offscreen layout check has no display refresh.
            let clock = """
            window.requestAnimationFrame = callback => setTimeout(() => callback(performance.now()), 16);
            window.cancelAnimationFrame = clearTimeout;
            """
            config.userContentController.addUserScript(WKUserScript(source:clock,injectionTime:.atDocumentStart,forMainFrameOnly:true))
        }
        #endif
        if source.sandbox {
            // CSP does not prevent connection hints or ICE negotiation.
            // Install this before the page, including in empty subframes.
            let disable = """
            for (const key of ['RTCPeerConnection','webkitRTCPeerConnection','RTCIceTransport','WebTransport']) {
                Object.defineProperty(window,key,{value:undefined,writable:false,configurable:false});
            }
            """
            config.userContentController.addUserScript(WKUserScript(source:disable,
                injectionTime:.atDocumentStart,forMainFrameOnly:false))
        }
        web = PreviewWebView(frame:.zero, configuration:config)
        super.init()
        web.navigationDelegate = self
        web.uiDelegate = self
        web.underPageBackgroundColor = .windowBackgroundColor
        web.allowsLinkPreview = false
        web.setAccessibilityLabel(fileLabel("preview"))
        source.blocked = { [weak self] in self?.missing?() }
        arm()
        if source.sandbox {
            Task { [weak self] in
                let rules = await Self.offlineRules()
                guard let self, serial == 0, !failed else { return }
                guard let rules else { fail(); return }
                web.configuration.userContentController.add(rules)
                web.load(URLRequest(url:source.home))
            }
        } else {
            web.load(URLRequest(url:source.home))
        }
    }

    private static var compiled: WKContentRuleList?
    private static func offlineRules() async -> WKContentRuleList? {
        if let compiled { return compiled }
        let rules = """
        [
          {"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}},
          {"trigger":{"url-filter":"^wss?://"},"action":{"type":"block"}}
        ]
        """
        // The compiler writes a database. Keep only the loaded rules.
        let files = FileManager.default
        let path = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        do {
            try files.createDirectory(at:path,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
            defer { try? files.removeItem(at:path) }
            guard let store = WKContentRuleListStore(url:path) else { return nil }
            let list = try await store.compileContentRuleList(forIdentifier:"offline",encodedContentRuleList:rules)
            compiled = list
            return list
        } catch {
            return nil
        }
    }

    private func arm() {
        deadline?.cancel()
        deadline = Task { [weak self] in
            do { try await Task.sleep(for:.seconds(8)) } catch { return }
            self?.fail()
        }
    }

    func webView(_ webView:WKWebView, decidePolicyFor action:WKNavigationAction) async -> WKNavigationActionPolicy {
        if opening, action.targetFrame?.isMainFrame == true,
           action.request.url == source.home, action.request.httpMethod == "GET" {
            opening = false
            return .allow
        }
        guard action.sourceFrame.isMainFrame, action.targetFrame?.isMainFrame != false,
              !action.shouldPerformDownload, let url = action.request.url, url.scheme == "https" || url.scheme == "http",
              url.host?.isEmpty == false, url.user == nil, url.password == nil else { return .cancel }
        let version = serial
        let script = "const value = window.clicked; window.clicked = null; return value"
        let clicked = try? await web.callAsyncJavaScript(script,arguments:[:],in:nil,contentWorld:Self.observation)
        if version == serial, (clicked as? String) == url.absoluteString,
           web.window?.isKeyWindow == true, !web.isHiddenOrHasHiddenAncestor {
            NSWorkspace.shared.open(url)
        }
        return .cancel
    }
    func webView(_ webView:WKWebView, didFinish navigation:WKNavigation!) {
        guard !failed else { return }
        loaded = true
        deadline?.cancel()
        if source.sandbox {
            complete()
            observeResources()
        } else { render() }
    }
    func webView(_ webView:WKWebView, didFailProvisionalNavigation navigation:WKNavigation!, withError error:Error) {
        fail()
    }
    func webView(_ webView:WKWebView, didFail navigation:WKNavigation!, withError error:Error) {
        fail()
    }
    func webViewWebContentProcessDidTerminate(_ webView:WKWebView) { fail() }

    private func complete() {
        deadline?.cancel()
        ready = true
        finished?(true)
    }
    private func fail() {
        guard !failed else { return }
        failed = true
        ready = false
        deadline?.cancel()
        finished?(false)
    }
    private func observeResources() {
        // One observation per page, including requests created after load.
        // The page cannot reach this isolated world or call a host method.
        let version = serial
        web.callAsyncJavaScript("return window.missing",arguments:[:],in:nil,in:Self.observation) { [weak self] reply in
            guard let self, version == serial, !failed else { return }
            if case .success(let blocked) = reply, blocked as? Bool == true { missing?() }
        }
    }

    func load(_ text:String, name:String, markdown:Bool, dark:Bool, size:CGFloat, paper:UInt32, wrap:Bool) {
        serial += 1
        ready = false
        let url = source.prepare(text)
        next = ["filename":name,"mode":markdown ? "markdown" : "code","editable":false,
                "wrap":wrap,"theme":dark ? "dark" : "light","docUrl":url.absoluteString,
                "background":String(format:"#%06x",paper & 0xffffff),"pointSize":Double(size),"token":url.lastPathComponent]
        if loaded { render() }
    }

    private func render() {
        guard !source.sandbox, let options = next else { return }
        next = nil
        let version = serial
        arm()
        // The viewer already has a completion callback for the mobile
        // host. Resolve this call locally, with no script message handler.
        let script = """
        const root = document.documentElement.style;
        root.setProperty('--point-size', options.pointSize+'px');
        for (const key of ['--moke-bg','--moke-code-bg']) root.setProperty(key,options.background);
        let finish;
        const done = new Promise(resolve => { finish = resolve });
        window.MokeBridge?.cancel();
        window.MokeBridge = {
            cancel() { finish(false) },
            onEditorState(token) { if (token===options.token) finish(true) },
            onDocumentLoadFailed(token) { if (token===options.token) finish(false) },
            onSearchState(token,current,total) { if (token===options.token) this.matches = {current,total} },
            readDocument() { return '' },
            onLinkClicked() {}
        };
        window.MokeViewer.setSearch('');
        window.MokeViewer.init(options.token,options);
        return done;
        """
        web.callAsyncJavaScript(script,arguments:["options":options],in:nil,in:.page) { [weak self] result in
            guard let self, serial == version, !failed else { return }
            if case .success(let value) = result, value as? Bool == true { complete() }
            else { fail() }
        }
    }

    func appearance(dark:Bool, paper:UInt32, size:CGFloat) {
        guard !source.sandbox else { return }
        let theme = dark ? "dark" : "light"
        let background = String(format:"#%06x",paper & 0xffffff)
        if next != nil {
            next?["theme"] = theme
            next?["background"] = background
            next?["pointSize"] = Double(size)
            return
        }
        let script = """
        window.MokeViewer.setTheme(theme);
        const root = document.documentElement.style;
        root.setProperty('--point-size', size+'px');
        for (const key of ['--moke-bg','--moke-code-bg']) root.setProperty(key,background);
        """
        web.callAsyncJavaScript(script,arguments:["theme":theme,"background":background,"size":Double(size)],
                                in:nil,in:.page,completionHandler:nil)
    }

    func wrap(_ value:Bool) {
        guard !source.sandbox && ready else { return }
        web.callAsyncJavaScript("window.MokeViewer.setWrap(wrap)",arguments:["wrap":value],in:nil,in:.page,completionHandler:nil)
    }

    func search(_ query:String, step:Bool? = nil, result:@escaping (Payload)->Void) {
        guard !source.sandbox && ready else { return }
        let script = """
        if (action==='next') window.MokeViewer.findNext();
        else if (action==='previous') window.MokeViewer.findPrev();
        else window.MokeViewer.setSearch(query);
        return window.MokeBridge.matches;
        """
        let version = serial
        let action = step.map { $0 ? "next" : "previous" } ?? "search"
        web.callAsyncJavaScript(script,arguments:["action":action,"query":query],in:nil,in:.page) { [weak self] reply in
            if self?.serial == version, case .success(let value) = reply, let counts = value as? Payload {
                result(counts)
            }
        }
    }

    func hide() {
        serial += 1
        finished = nil
        missing = nil
        if let sheet = dialog?.window, let parent = sheet.sheetParent {
            parent.endSheet(sheet,returnCode:.cancel)
        }
        web.removeFromSuperview()
        ready = false
        source.clear()
        next = nil
        if source.sandbox {
            deadline?.cancel()
            web.stopLoading()
            web.configuration.websiteDataStore.removeData(ofTypes:WKWebsiteDataStore.allWebsiteDataTypes(),
                modifiedSince:.distantPast,completionHandler:{})
        } else if loaded && !failed {
            deadline?.cancel()
            web.evaluateJavaScript("""
                window.MokeBridge?.cancel();
                window.MokeBridge = undefined;
                window.MokeViewer.setSearch('');
                window.MokeViewer.reloadDocument({mode:'code',editable:false});
                document.getElementById('markdown-root').replaceChildren();
                """,completionHandler:nil)
        }
    }
}

extension FileViewer: WKUIDelegate {
    private func ask(_ message:String, cancel:Bool, input:NSTextField? = nil) async -> Bool {
        guard source.sandbox, remaining > 0, let window = web.window,
              window.isKeyWindow, window.attachedSheet == nil, !web.isHiddenOrHasHiddenAncestor else { return false }
        remaining -= 1
        deadline?.cancel()
        let alert = NSAlert()
        alert.messageText = String(message.prefix(2048))
        alert.addButton(withTitle:label("ok"))
        if cancel { alert.addButton(withTitle:label("cancel")) }
        alert.accessoryView = input
        dialog = alert
        let result = await alert.beginSheetModal(for:window)
        dialog = nil
        if !loaded && !failed && web.window === window { arm() }
        return result == .alertFirstButtonReturn && web.window === window
    }
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo) async {
        _ = await ask(message,cancel:false)
    }
    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo) async -> Bool {
        await ask(message,cancel:true)
    }
    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
                 defaultText: String?, initiatedByFrame frame: WKFrameInfo) async -> String? {
        let field = NSTextField(frame:NSRect(x:0,y:0,width:280,height:24))
        field.stringValue = defaultText ?? ""
        return await ask(prompt,cancel:true,input:field) ? field.stringValue : nil
    }
    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters,
                 initiatedByFrame frame: WKFrameInfo) async -> [URL]? { nil }
    func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                 initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision { .deny }
}
