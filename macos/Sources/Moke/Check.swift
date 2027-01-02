// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit
import CoreServices
import CMoke
import Metal
import Network

// Exercise AppKit without ordering a window. Only the test process may
// provide a login directory and a pinned, loopback SSH fixture.
@MainActor enum Check {
    enum Failure: Error { case failed(String) }
    static func require(_ condition: Bool, _ name: String) throws {
        if !condition { throw Failure.failed(name) }
    }
    static func wait(_ label: String, until ready: () -> Bool) throws {
        let deadline = ContinuousClock.now + .seconds(12)
        while !ready() {
            try require(ContinuousClock.now < deadline, label)
            _ = RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.02))
        }
    }
    private static func log(_ line: String) { FileHandle.standardOutput.write(Data((line + "\n").utf8)) }

    static func run() {
        do { try exercise() }
        catch { log("Check failed \(error)"); exit(1) }
    }

    // The marker must come from the foreground program itself. Seeing a
    // shell's printf says nothing about whether it has executed cat yet.
    static func catCommand(_ text: String, in home: URL) throws -> String {
        let file = home.appendingPathComponent(UUID().uuidString)
        try Data(text.utf8).write(to: file, options: .withoutOverwriting)
        let path = file.path.replacingOccurrences(of: "'", with: "'\\''")
        return "/bin/cat '\(path)' -"
    }

    private static func checkKeys(_ input: TerminalView, alternate: Bool = false) throws {
        let send = input.sendKey
        let text = input.sendText
        let point = input.sendPointer
        defer { input.sendKey = send; input.sendText = text; input.sendPointer = point }
        var actual = [String]()
        input.sendKey = { actual.append("\($0)/\($2)") }
        input.sendText = { value, _ in actual.append(value) }
        input.sendPointer = { _, event in actual.append(event.lines > 0 ? "up" : "down") }
        func press(_ code: UInt16, _ scalar: Int, _ flags: NSEvent.ModifierFlags) throws {
            let chars = String(Unicode.Scalar(scalar)!)
            let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags,
                                        timestamp: 0, windowNumber: input.window?.windowNumber ?? 0, context: nil,
                                        characters: chars, charactersIgnoringModifiers: chars,
                                        isARepeat: false, keyCode: code)!
            if !input.performKeyEquivalent(with: event) { input.keyDown(with: event) }
        }
        let keys: [UInt16] = [122,120,99,118,96,97,98,100,101,109,103,111]
        for (i, key) in keys.enumerated() { try press(key, 0xf704 + i, .function) }
        try press(109, 0xf70d, [.shift, .function])
        try press(0, 97, .control)
        try press(123, 0xf702, [.option, .function])
        try press(116, 0xf72c, [.shift, .function])
        try press(121, 0xf72d, [.shift, .function])
        let expected = keys.map { "\($0)/0" } + ["109/2", "0/4", "123/8"]
        try require(actual == expected + (alternate ? ["116/2","121/2"] : ["up","down"]), "terminal keys: \(actual)")
    }

    private static func checkStorage(_ home: URL) throws {
        let profile = home.appendingPathComponent("reopen")
        try FileManager.default.createDirectory(at: profile, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        let key = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        var saved = Payload()
        for lap in 0..<3 {
            guard let host = Host(isolatedHome: profile.path, testKey: lap == 1 ? Data(repeating: 0, count: 32) : key)
            else { throw Failure.failed("profile") }
            var stopped = false
            host.stopped = { stopped = true }
            func call(_ message: Payload) throws -> Payload {
                var result: Payload?
                try require(host.send(message) { result = $0 } != nil, "admission")
                try wait("catalog reply") { result != nil }
                return result!
            }
            if lap == 0 {
                let changed = try call(["op":"set", "patch":["font":27, "rightClickPaste":true] as Payload])
                try require(changed.ok && changed.data.number("font") == 27, "save font")
                try require(try !call(["op":"set", "patch":["font":11]]).ok, "invalid font")
            } else {
                let data = try call(["op":"settings"]).data
                try require(data.number("font") == 27 && data["rightClickPaste"] as? Bool == true, "reload settings")
            }
            try require((try call(["op":"crashes"]).data["reports"] as? [Payload])?.isEmpty == true, "isolated reports")
            let request: Payload = ["op":"saveHost", "address":"fixture.invalid", "user":"tester"]
            if lap == 0 {
                let created = try call(request)
                try require(created.ok, "save")
                saved = created.data
                let generated = try call(["op":"saveKey","name":"Fixture", "method":"ed25519","remember":false])
                try require(generated.ok && !generated.data.string("publicKey").isEmpty && generated.data["pem"] == nil, "generate")
                var keyed = request
                keyed["auth"] = "key"
                keyed["address"] = "key.invalid"
                keyed["keyId"] = generated.data.string("id")
                let intermediary = try call(keyed)
                try require(intermediary.ok, "key host")
                var destination = request
                destination["address"] = "target.invalid"
                destination["jumpHostId"] = intermediary.data.string("id")
                destination["jumpRevision"] = intermediary.data.string("revision")
                let target = try call(destination)
                try require(target.ok && target.data.string("jumpHostId") == intermediary.data.string("id"), "jump host")
                var removal = generated.data
                removal["op"] = "deleteKey"
                removal["confirm"] = true
                let blocked = try call(removal)
                try require((blocked.data["users"] as? [Payload])?.count == 2 && blocked.data["deleted"] as? Bool == false, "direct and indirect key users")
                for card in [target.data, intermediary.data] {
                    var remove = card.reference
                    remove["op"] = "deleteHost"
                    try require(try call(remove).ok, "remove reference")
                }
                removal["usersRevision"] = blocked.data.string("usersRevision")
                let latest = try call(removal)
                try require(latest.data["deleted"] as? Bool == false &&
                            (latest.data["users"] as? [Payload])?.isEmpty == true, "changed users need a fresh confirmation")
                removal["usersRevision"] = latest.data.string("usersRevision")
                try require(try call(removal).data["deleted"] as? Bool == true, "remove unused key")
            } else if lap == 1 {
                try require(try !call(["op":"hosts"]).ok, "unavailable store")
                try require(try !call(request).ok, "do not overwrite")
            } else {
                let list = try call(["op":"hosts"]).data["hosts"] as? [Payload]
                try require(list?.first?.string("revision") == saved.string("revision"), "reopen")
                var edit = request.merging(saved.reference) { _, b in b }
                edit["name"] = "Edited"
                let changed = try call(edit)
                try require(changed.ok && changed.data.string("name") == "Edited", "edit")
                var delete = saved.reference
                delete["op"] = "deleteHost"
                try require(try !call(delete).ok, "stale delete")
                delete["revision"] = changed.data.string("revision")
                try require(try call(delete).ok, "delete")
                try require((try call(["op":"hosts"]).data["hosts"] as? [Payload])?.isEmpty == true, "empty after delete")
                let key = try call(["op":"saveKey", "method":"ed25519", "name":"Backup"])
                try require(key.ok, "saved key for import")
                try checkConfigImport(host, profile, key.data.string("id"))
            }
            host.shutdown()
            try wait("profile closed") { stopped }
        }
        log("Save, unavailable key, reopen, edit and delete passed")
    }

    private static func checkConfigImport(_ host: Host, _ home: URL, _ keyID: String) throws {
        let ssh = home.appendingPathComponent(".ssh")
        try FileManager.default.createDirectory(at: ssh, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let config = "Host web\n  HostName web.invalid\n  User dev\n  IdentityFile ~/.ssh/missing\n"
        try config.write(to: ssh.appendingPathComponent("config"), atomically: true, encoding: .utf8)
        let page = HostsView(host: host)
        let parent = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 380, height: 580),
                              styleMask: [.titled], backing: .buffered, defer: false)
        parent.contentView?.addSubview(page)
        page.frame = parent.contentView!.bounds
        defer { page.retire() }
        let panel = ConfigImport(host: host, only: nil, paths: [])
        parent.beginSheet(panel)
        var left = false
        panel.start { id in left = true; page.reload(id.map(HostsView.Destination.reveal)) }
        guard let view = panel.contentView else { throw Failure.failed("import view") }
        try wait("import choice") { panel.defaultButtonCell?.isEnabled == true }
        (panel.defaultButtonCell?.controlView as? HostButton)?.invoke()
        try wait("manual key choice") { find(NSSecureTextField.self, in: view) != nil }
        guard let pass = find(NSSecureTextField.self, in: view),
              let picker = find(NSPopUpButton.self, in: view),
              let done = find(HostButton.self, in: view, { $0.title == label("importFinish") }) else {
            throw Failure.failed("key controls")
        }
        try require(picker.selectedItem?.representedObject == nil, "no automatic key choice")
        pass.stringValue = "entered"
        done.invoke()
        try wait("file error") { left || done.isEnabled }
        try require(!left && find(NSTextField.self, in: view, { $0.stringValue == hostError("keyFile") }) != nil,
                    "Done tried the file and kept the sheet open")
        picker.selectItem(at: picker.indexOfItem(withRepresentedObject: keyID))
        _ = picker.sendAction(picker.action, to: picker.target)
        done.invoke()
        try wait("key attached") { left && page.cards?.first?.string("keyId") == keyID }
        guard let matches = find(HostButton.self, in: page, { $0.title == label("configMatch") }) else {
            throw Failure.failed("all SSH entries represented")
        }
        try require((parent.firstResponder as? HostButton)?.accessibilityLabel()?.contains("web") == true,
                    "the imported host has keyboard focus")
        matches.invoke()
        page.layoutSubtreeIfNeeded()
        try require(page.configured.isEmpty && find(NSTextField.self, in: page, {
            !$0.isHidden && $0.stringValue.contains("web  →  web")
        }) != nil, "expand the saved host mapping")
    }

    @MainActor private final class WindowCheck {
        var stopped = false
        var applied = false
    }

    private static func checkRestoredWindow(_ parent: URL, _ directory: URL) throws {
        let home = parent.appendingPathComponent("layout")
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        let key = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        for loading in [false,true] {
            guard let host = Host(isolatedHome: home.path, testKey: key) else { throw Failure.failed("layout profile") }
            let state = WindowCheck()
            let window = Workspace(host:host) { [state] in state.stopped = true }
            window.pane.snapshot = { [weak window] screen in window?.pane.terminal.didPresent(screen) }
            host.send(["op":"settings"]) { [state, weak window] reply in
                window?.applySettings(reply.data)
                state.applied = true
            }
            try wait("layout settings") { state.applied }
            let buttons = window.window.toolbar?.items.filter { $0.itemIdentifier.rawValue == "files" }
            try require(buttons?.count == (window.files == nil ? 0 : 1), "file button belongs to this window")
            window.startWindow()
            try wait("layout start") { window.current?.stage == "ready" && window.pane.terminal.image != nil }
            if loading {
                try wait("restored shells") { window.rows.count == 2 && window.rows.allSatisfy { $0.stage == "ready" } }
                try require(window.rows.first?.userTitle == "Build" && window.current === window.rows.last, "titles and selection")
                try capture(window, directory.appendingPathComponent("restored.png"))
                func key(_ code: UInt16, _ text: String, _ flags:NSEvent.ModifierFlags) throws -> Bool {
                    guard let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:flags,
                        timestamp:0,windowNumber:window.window.windowNumber,context:nil,characters:text,
                        charactersIgnoringModifiers:text,isARepeat:false,keyCode:code) else { throw Failure.failed("key") }
                    return window.routeShortcut(event)
                }
                let input = window.pane.terminal
                try require(window.window.makeFirstResponder(input), "terminal focus")
                input.setMarkedText("zhong", selectedRange:NSRange(location:5,length:0),
                                    replacementRange:NSRange(location:NSNotFound,length:0))
                try require(try !key(18,"&",.command) && !key(48,"\t",.control) &&
                            window.current === window.rows.last && input.hasMarkedText(), "shortcuts yield to composition")
                input.unmarkText()
                try require(try key(18,"&",.command) && window.current === window.rows.first,"number row on symbol layout")
                try require(try key(48,"\t",[.control,.shift]) && window.current === window.rows.last,"previous tab")
                try require(try !key(20,"3",[.command,.shift]),"screen capture stays with the system")
                try require(try !key(97,"\u{f709}",.function),"plain F6 reaches the shell")
                try wait("shell choices") { !window.launcher.local.isEmpty }
                try require(try key(18,"&",[.command,.option]), "numbered shell")
                try wait("third tab") { window.rows.count == 3 && window.current?.stage == "ready" && window.pane.terminal.image != nil }
                try capture(window, directory.appendingPathComponent("shortcut.png"))
                let first = window.rows[0]
                window.host.event?(["event":"fallback","view":first.id,
                    "value":["name":"sh","remote":false,"missing":"old-shell"] as Payload])
                window.select(first)
                try require(window.pane.feedback.text.contains("old-shell") && first.fallback == nil, "background shell notice")
                try wait("background shell frame") { window.pane.terminal.image != nil }
                try capture(window, directory.appendingPathComponent("missing-shell.png"))
                let manual = window.restoredRow(["view":42, "manual":true])
                try require(manual.detail == sharedText("manual"), "manual entry")
                let gone = window.restoredRow(["view":43, "host":["source":"saved", "id":"gone", "name":""] as Payload])
                try require(gone.group == label("unavailableHost") && gone.sessionTitle == gone.group, "deleted host has a name")
                // An entry of the configuration can't be added in Hosts.
                let entry = window.restoredRow(["view":44, "host":["source":"config", "id":"gone", "name":""] as Payload])
                for reason in ["missing", "conflict"] {
                    entry.reason = reason
                    entry.deferred = false
                    for phase in ["ended", "failed"] {
                        entry.phase = phase
                        try require(entry.detail == sharedText("session.config.missing") && entry.detail != sharedText("session.missing"),
                                    "entry of the configuration: \(entry.detail)")
                    }
                }
            } else {
                window.sessionWillEnd()
                window.resumeSession()
                try require(!window.endingSession, "cancelled logout")
                window.rename(window.current!,title:"Build")
                try wait("custom title") { window.current?.userTitle == "Build" }
                window.newShell()
                try wait("another shell") { window.rows.count == 2 && window.current?.stage == "ready" && window.pane.terminal.image != nil }
            }
            if loading {
                window.connect()
                try wait("host list for logout") { window.hostsPage?.cards != nil }
                window.hostsPage?.edit(nil)
                guard let page = window.hostsPage, let form = page.editorView,
                      let address = find(NSTextField.self, in:form, { $0.accessibilityLabel() == label("address") }),
                      let user = find(NSTextField.self, in:form, { $0.accessibilityLabel() == label("user") }),
                      let save = find(HostButton.self, in:page, { $0.title == label("save") })
                else { throw Failure.failed("logout form") }
                address.stringValue = "logout.invalid"
                user.stringValue = "tester"
                window.window.setFrame(NSRect(x:60,y:60,width:860,height:520), display:false)
                save.invoke()
                let event = NSAppleEventDescriptor(eventClass:kCoreEventClass, eventID:kAEQuitApplication,
                                                    targetDescriptor:nil, returnID:AEReturnID(kAutoGenerateReturnID),
                                                    transactionID:AETransactionID(kAnyTransactionID))
                event.setParam(NSAppleEventDescriptor(enumCode:kAEReallyLogOut), forKeyword:kAEQuitReason)
                try require(window.terminationReply(event, pending:false) == .terminateLater && window.endingSession &&
                            !state.stopped && !window.awaitingConfirmation && window.window.attachedSheet == nil,
                            "logout waits for the host without a prompt")
                try require(window.terminationReply(event, pending:true) == .terminateLater, "repeated logout")
            } else {
                try require(window.terminationReply(nil, pending:false) == .terminateLater, "regular quit")
                try require(window.terminationReply(nil, pending:true) == .terminateLater, "repeated quit")
            }
            try wait("close layout") { state.stopped || window.awaitingConfirmation }
            if !state.stopped { window.respond(true); try wait("layout stopped") { state.stopped } }
        }
        guard let host = Host(isolatedHome:home.path, testKey:key) else { throw Failure.failed("reopen after logout") }
        let check = WindowCheck()
        let restored = Workspace(host: host) { [check] in check.stopped = true }
        host.send(["op":"settings"]) { [check] reply in
            guard let frame = reply.data["window"] as? Payload else { return }
            check.applied = frame.number("width") == 860 && frame.number("height") == 520
        }
        try wait("size saved on logout") { check.applied }
        check.applied = false
        host.send(["op":"hosts"]) { [check] reply in
            check.applied = (reply.data["hosts"] as? [Payload])?.first?.string("address") == "logout.invalid"
        }
        try wait("host saved on logout") { check.applied }
        // The notice must be present before any restart reply can arrive.
        let remote: Payload = ["source":"saved", "id":"gone", "name":"Remote"]
        if Workspace.splits {
            restored.tabs.receive(["revision":0, "tabs":[["root":["pane":1]]]])
        }
        restored.installTabs([["view":1, "host":remote, "start":true]], active:0)
        try require(restored.current?.openID != nil && restored.pane.feedback.superview != nil &&
                    restored.pane.feedback.text == label("connecting") &&
                    find(StripButton.self, in: restored.pane.feedback, { $0.title == label("cancel") }) != nil,
                    "restored tab shows cancellable connection progress immediately")
        host.shutdown()
        try withExtendedLifetime(restored) {
            try wait("reopened host stopped") { check.stopped }
        }
        log("Window size and pending host save survived logout")
    }

    private static func exercise() throws {
        let args = CommandLine.arguments
        if args.count >= 4, args[3] == "backup" {
            try checkBackup(URL(fileURLWithPath:args[2],isDirectory:true))
            return
        }
        if args.count >= 4, args[3] == "drag" {
            try checkDrag(URL(fileURLWithPath:args[2],isDirectory:true))
            return
        }
        if args.count >= 4, args[3] == "files" {
            try checkFiles(URL(fileURLWithPath:args[2],isDirectory:true))
            return
        }
        try require([3, 6, 7].contains(args.count), "output directory, optional port, user, fingerprint and that of another key")
        let directory = URL(fileURLWithPath: args[2], isDirectory: true)
        let home = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: false,
                                                 attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: home) }
        if Workspace.splits {
            let splitHome = home.appendingPathComponent("panes")
            try FileManager.default.createDirectory(at:splitHome, withIntermediateDirectories:false,
                                                    attributes:[.posixPermissions:0o700])
            try checkSplitWindow(splitHome, directory)
            log("Split panes, keyboard routing, menu actions and restoration passed")
        }
        try checkRestoredWindow(home, directory)
        try checkIndependentPanes(home)
        try Host.checkOwnership(home: home.path)
        try checkStorage(home)
        let profileKey = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        guard let host = Host(isolatedHome: home.path, testKey: profileKey), GridPainter.shared != nil else { throw Failure.failed("startup") }
        var stopped = false
        let workspace = Workspace(host: host) { stopped = true }
        defer {
            if !stopped { host.shutdown(); try? wait("shutdown") { stopped } }
        }
        var text = ""
        var errors = [String]()
        workspace.inspect = { value in
            if value.string("event") == "error" { errors.append(value.string("code")) }
        }
        workspace.pane.snapshot = { [weak workspace] screen in
            let f = screen.frame
            if let bytes = f.text { text = String(decoding: UnsafeBufferPointer(start: bytes, count: f.bytes), as: UTF8.self) }
            workspace?.pane.terminal.didPresent(screen)
        }
        var applied: Payload?
        let settings = Settings(host: host) { [weak workspace] data in
            applied = data
            workspace?.applySettings(data)
        }
        settings.load()
        var checked = false
        settings.checkCrashNotice { id in checked = id == nil }
        try wait("startup settings and diagnostics") { applied != nil && checked }
        workspace.startWindow()
        try wait("local prompt") { workspace.current?.stage == "ready" && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard let original = workspace.current else { throw Failure.failed("initial view") }
        let input = workspace.pane.terminal
        try wait("local shell menu") { !workspace.launcher.local.isEmpty }
        try checkPaneKeys(workspace)
        let firstShell = workspace.launcher.local[0]
        try require(workspace.launcher.menu().items.first?.title == firstShell.string("name"), "shell menu order")
        try require(workspace.launcher.shellMenu(firstShell).items.count == 2, "default and clean launch")
        try checkKeys(input)
        let originalCols = input.shown?.frame.cols ?? 0
        settings.changeFont(by: 2)
        settings.changeFont(by: 2)
        try wait("font reflow") { applied?.number("font") == 25 &&
            input.shown?.frame.cols == input.grid.size(input.bounds, scale: workspace.window.backingScaleFactor).cols &&
            (input.shown?.frame.cols ?? 0) < originalCols }
        settings.changeFont(by: 0)
        try wait("font reset") { applied?.number("font") == 21 && input.shown?.frame.cols == originalCols }
        try require(settings.window?.isVisible == false, "background settings")
        log("Settings, diagnostics, font reflow and reset passed")
        func command(_ line: String) {
            workspace.pane.terminal.sendText?(line, false)
            workspace.pane.terminal.sendKey?(36, 13, 0)
        }
        command("stty -echo; export PS1='~ %% '; clear; case $0 in -*) printf 'login %s\\n' ok;; esac")
        try wait("login mode") { text.contains("login ok") }
        command("printf '\\033[?1049hfull screen'; read -r line; printf '\\033[?1049l'")
        try wait("alternate screen") { input.shown?.frame.alternate == 1 }
        try checkKeys(input, alternate: true)
        command("")
        try wait("return from alternate") { input.shown?.frame.alternate == 0 }
        log("F1–F12, Shift+F10, Control, Option and page routing passed")
        let replacement = NSRange(location: NSNotFound, length: 0)
        input.setMarkedText("zhong", selectedRange: .init(location: 5, length: 0), replacementRange: replacement)
        try require(input.hasMarkedText() && input.markedRange().length == 5 && !text.contains("zhong"), "preedit")
        let rect = input.firstRect(forCharacterRange: input.selectedRange(), actualRange: nil)
        try require(rect.height > 0 && rect.origin.x.isFinite, "candidate position")
        let start = input.firstRect(forCharacterRange: NSRange(location: 0, length: 0), actualRange: nil)
        let areaInScreen = workspace.window.convertToScreen(input.convert(input.bounds, to: nil))
        try require(rect.minX > start.minX && areaInScreen.contains(rect.origin), "candidate follows marked text in this pane")
        input.unmarkText()
        input.sendText?("token=", false)
        input.setMarkedText("zhongwen", selectedRange: .init(location: 8, length: 0), replacementRange: replacement)
        input.insertText("中文", replacementRange: replacement)
        command("; printf '本机 · %s · ' \"$token\"; stty size")
        try wait("Chinese input") { text.contains("本机 · 中文 ·") }
        command("clear; printf '登录 Shell · %s\\n' \"$token\"; stty size; printf '\\033[36m%s\\033[0m\\n' '┌──────────────────────────────┐' '│  session 01       connected  │' '└──────────────────────────────┘'; printf 'rows %s\\n' ready")
        try wait("box drawing") { text.contains("rows ready") && text.contains("connected") }
        command("printf '\\nAa 012345 MW | x x x ✔x ✓x ★x | 终端  END\\n'")
        try wait("icon samples") { text.contains("终端  END") }
        try capture(workspace, directory.appendingPathComponent("local.png"))
        guard let plain = input.shown?.frame else { throw Failure.failed("plain frame") }
        // A program chooses the cursor. It is drawn like that as long as it stands out from the paper.
        let light = plain.background & 0xff > 128
        let own: UInt32 = light ? 0xc04000 : 0xffd040
        command("printf '\\033[2 q\\033]12;#%06x\\007\\033[?5h' \(own)")
        try wait("colors of the program") { input.shown.map { $0.frame.cursor & 0xffffff == own && $0.frame.background != plain.background } == true }
        let reversed = try colors(workspace)
        try require(reversed.margin == input.shown!.frame.background & 0xffffff, "margin of a reversed screen")
        try require(reversed.cursor == (light ? 0xffffff : 0), "cursor on a reversed screen \(String(reversed.cursor, radix: 16))")
        command("printf '\\033[?5l'")
        try wait("screen as before") { input.shown?.frame.background == plain.background }
        let drawn = try colors(workspace)
        try require(drawn.cursor == own && drawn.margin == plain.background & 0xffffff,
                    "cursor of the program \(String(drawn.cursor, radix: 16))")
        workspace.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
        let idle = try colors(workspace)
        try require(idle.cursor == idle.margin && idle.edge == own, "inactive cursor is an outline")
        workspace.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
        try require(try colors(workspace).cursor == own, "active cursor returns without output")
        command("printf '\\033[?25l'; read -r line; printf '\\033[?25h'")
        try wait("hidden cursor") { input.shown?.frame.visible == 0 }
        workspace.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
        let hidden = try colors(workspace)
        try require(hidden.cursor == hidden.margin && hidden.edge == hidden.margin, "inactive cursor stays hidden")
        workspace.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
        command("")
        try wait("visible cursor") { input.shown?.frame.visible == 1 }
        command("printf '\\033]112\\007\\033[0 q'")
        try wait("cursor as before") { input.shown?.frame.cursor == plain.cursor }
        let cols = input.shown?.frame.cols
        workspace.showFind()
        guard let bar = workspace.pane.findBar else { throw Failure.failed("find bar") }
        bar.field.stringValue = "中文"
        bar.changed?("中文")
        try wait("find result") { bar.count.stringValue == "1/1" && input.shown?.frame.find_query == input.findQuery }
        try require(input.shown?.frame.cols == cols, "stable grid")
        try checkFindFocus(bar,workspace.window)
        workspace.pane.closeFind()
        try firstInput(workspace, after:"closing search")
        try wait("remove matches") { input.shown?.frame.find_query == 0 }
        guard let frame = input.shown?.frame else { throw Failure.failed("shown frame") }
        let focus = MokeFocus(view: frame.view, binding: frame.binding, attempt: frame.attempt, question: 0)
        for action: UInt8 in [0,2] {
            host.pointer(focus, frame.serial, MokePointer(col: 0, row: 0, lines: 0, action: action,
                                                         button: 1, clicks: 3, modifiers: 2))
        }
        try wait("line selection") { (input.shown?.frame.selection ?? 0) > 0 }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        workspace.pane.copySelection(to: board)
        try wait("copy receipt") { input.shown?.frame.selection == 0 }
        try require(board.string(forType: .string)?.contains("中文") == true, "copied Chinese line")
        guard let below = input.shown?.frame else { throw Failure.failed("frame below") }
        board.clearContents()
        board.setString("kept", forType: .string)
        for action: UInt8 in [0,2] {
            host.pointer(focus, below.serial, MokePointer(col: Int32(below.cols) - 1, row: Int32(below.rows) - 1, lines: 0,
                                                          action: action, button: 1, clicks: 2, modifiers: 2))
        }
        try wait("blank selection") { (input.shown?.frame.selection ?? 0) > 0 }
        workspace.pane.copySelection(to: board)
        try wait("blank receipt") { input.shown?.frame.selection == 0 }
        try require(board.string(forType: .string) == "kept", "blank cells keep the clipboard")
        board.clearContents()
        try require(TerminalView.pasteText(from: board) == nil, "empty clipboard")
        board.setString("", forType: .string)
        try require(TerminalView.pasteText(from: board) == nil, "empty string")
        board.clearContents()
        board.setData(Data([1, 2]), forType: .png)
        guard case .picture = TerminalOffer.read(board) else { throw Failure.failed("picture") }
        // As the Finder writes a copied file, and a browser a link.
        let file = NSPasteboardItem()
        file.setString(home.appendingPathComponent("notes.txt").absoluteString, forType: .fileURL)
        file.setString("notes.txt", forType: .string)
        board.clearContents()
        board.writeObjects([file])
        guard case .files(let paths) = TerminalOffer.read(board),
              paths == [home.appendingPathComponent("notes.txt").path] else { throw Failure.failed("file list") }
        try require(TerminalView.holdsFile(board), "a file is not a key")
        let dragFile = home.appendingPathComponent("notes.txt")
        try Data("drop".utf8).write(to: dragFile)
        input.sendText?("test -s ",false)
        workspace.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
        try require(!input.acceptsInput && input.drop(board,operations:.copy), "drop into an inactive window")
        workspace.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
        try require(workspace.pane.terminal === input, "activation keeps the paste binding")
        try firstInput(workspace, after:"reactivation")
        // This window is deliberately never ordered on screen.
        host.activity(2,0)
        command("&& echo drag''ok")
        try wait("dropped path still delivered") { text.contains("dragok") }
        try capture(workspace, directory.appendingPathComponent("drop.png"))
        let link = NSPasteboardItem()
        link.setString("https://example.com/", forType: .URL)
        link.setString("https://example.com/", forType: .string)
        board.clearContents()
        board.writeObjects([link])
        guard case .text("https://example.com/") = TerminalOffer.read(board),
              !TerminalView.holdsFile(board) else { throw Failure.failed("link as text") }
        command("clear; printf 'https://example.org/a\\nhttp://localhost:8000/\\n'")
        try wait("two links") { text.hasPrefix("https://example.org/a") && text.contains("localhost:8000/") }
        func hover(_ modifiers: UInt8) {
            guard let shown = input.shown else { return }
            host.pointer(focus, shown.frame.serial, MokePointer(col: 3, row: 0, lines: 0, action: 6,
                                                               button: 0, clicks: 0, modifiers: modifiers))
        }
        hover(16)
        try wait("link underline") { input.shown.map { ($0.frame.cells?[3].flags ?? 0) & 0x700 != 0 } == true }
        try capture(workspace, directory.appendingPathComponent("links.png"))
        hover(0)
        try wait("release modifier") { input.shown.map { ($0.frame.cells?[3].flags ?? 0) & 0x700 == 0 } == true }
        command("clear; printf 'local %s\\n' paste")
        try wait("input for a picture") { text.contains("local paste") }
        input.sendText?("test -s ",false)
        input.receive(.picture(try Data(contentsOf: directory.appendingPathComponent("local.png"))))
        try wait("picture path") { text.contains(".png") }
        try capture(workspace, directory.appendingPathComponent("picture.png"))
        command("&& echo image''accepted")
        try wait("saved picture") { text.contains("imageaccepted") }
        let area = input.frame
        let before = input.shown?.frame
        let inspect = workspace.inspect
        workspace.inspect = nil
        for code in ["busy", "stale", "changed"] {
            host.event?(["event":"error", "view":original.id, "code":code])
            try require(workspace.pane.feedback.superview == nil && input.acceptsInput, "quiet transient")
        }
        for _ in 0..<2 { host.event?(["event":"error", "view":original.id, "code":"too_large"]) }
        workspace.inspect = inspect
        try require(workspace.pane.subviews.filter { $0 is Notice }.count == 1 &&
                    workspace.window.firstResponder === input && area == input.frame &&
                    before?.rows == input.shown?.frame.rows && before?.cols == input.shown?.frame.cols,
                    "notification preserves terminal and focus")
        try capture(workspace, directory.appendingPathComponent("notice.png"))
        try require(abs(workspace.pane.feedback.frame.midX - input.frame.midX) < 1, "center notice")
        workspace.pane.feedback.dismiss()
        command("clear; printf 'top %s' ready")
        try wait("top row") { text.contains("top ready") && (input.shown?.frame.y ?? 4) < 2 }
        let states = ["first", "server", "ack", "offline", "unreachable"].map { SessionRow.waiting($0, seconds: 12) }
        try require(Set(states).count == 5 && !states.contains("") && SessionRow.waiting("", seconds: 0).isEmpty &&
                    states.map { $0.contains("12") } == [false, true, true, false, false], "mosh states")
        workspace.pane.feedback.connection(states[1])
        try require(workspace.pane.feedback.frame.minY == 10 && area == input.frame, "notice avoids input")
        try capture(workspace, directory.appendingPathComponent("waiting.png"))
        workspace.pane.feedback.connection(nil)
        log("Empty clipboard, silent transient states and stable notification geometry passed")
        log("Find, confirmed selection and isolated copy passed")
        input.setMarkedText("pending", selectedRange: .init(location: 7, length: 0), replacementRange: replacement)
        try require(input.attributedSubstring(forProposedRange: .init(location: 0, length: 7), actualRange: nil)?.string == "pending",
                    "marked text")
        input.hiddenInput = true
        try require(input.attributedSubstring(forProposedRange: .init(location: 0, length: 7), actualRange: nil) == nil &&
                    input.inputContext?.allowedInputSourceLocales == [NSAllRomanInputSourcesLocaleIdentifier],
                    "nothing seen or learned while a server asks")
        input.hiddenInput = false
        try require(input.inputContext != nil && input.inputContext?.allowedInputSourceLocales == nil, "input methods return")
        log("Login, marked text, commit and geometry passed")
        let ssh = home.appendingPathComponent(".ssh")
        try FileManager.default.createDirectory(at: ssh, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let source = ssh.appendingPathComponent("config")
        let body = "Host sample\n  IdentityFile none\nHost via\n  ProxyJump sample\nHost far\n  ProxyJump via\n"
        try body.write(to: source, atomically: true, encoding: .utf8)
        workspace.connect()
        try wait("read SSH configuration") { workspace.hostsPage?.configured.count == 3 }
        guard let rows = workspace.hostsPage?.configured, rows.map({ $0.string("mode") }) == ["native", "native", "local"],
              (rows[1]["jump"] as? Payload)?.hostName == "sample" else { throw Failure.failed("configuration modes") }
        try require(rows[2].string("reason") == "JumpChain" && rows[2].configReason == sharedText("config.JumpChain"),
                    "reason in words")
        try checkLocalClient(workspace, home, rows[2])
        let renamed = body.replacingOccurrences(of: "sample", with: "another")
        try renamed.write(to: source, atomically: true, encoding: .utf8)
        try wait("configuration notification") { workspace.hostsPage?.configured.first?.string("name") == "another" }
        try require(try String(contentsOf: source, encoding: .utf8) == renamed, "read-only source")
        // Another process that holds the store, or a keychain that waits for its password, holds up
        // the hosts and nothing else.
        var stored = false
        let first: Payload = ["op":"saveHost", "group":"Lab", "address":"127.0.0.1", "port":22, "user":"check", "tmux":false]
        host.send(first) { stored = $0.ok }
        try wait("first host") { stored }
        let lock = Darwin.open(home.appendingPathComponent("profile/store.lock").path, O_RDWR)
        try require(lock >= 0 && flock(lock, LOCK_EX) == 0, "take the store")
        defer { close(lock) }
        stored = false
        var listed = false
        host.send(["op":"saveHost", "address":"127.0.0.2", "port":22, "user":"check", "tmux":false]) { stored = $0.ok }
        host.send(["op":"hosts"]) { listed = $0.ok }
        workspace.select(original)
        try wait("back while the store is held") { workspace.pane.terminal.shown?.frame.view == original.id }
        let begun = ContinuousClock.now
        command("clear; printf 'typed %s\\n' meanwhile")
        try wait("typing while the store is held") { text.contains("typed meanwhile") }
        let took = ContinuousClock.now - begun
        try require(took < .seconds(1) && !stored && !listed, "nothing waits for the store: \(took)")
        try capture(workspace, directory.appendingPathComponent("held.png"))
        flock(lock, LOCK_UN)
        try wait("the store in the end") { stored && listed }
        log("Typing went on in \(took) while the store was held")
        try checkHostsAndEditor(workspace, directory)
        try checkControlOffer(workspace, original)
        workspace.select(original)
        try checkKeyComparison(workspace, original, directory)
        log("Isolated SSH cards, unavailable routes and replacement notification passed")
        var fixturePassword = ""
        if args.count > 3 {
            guard let port = UInt16(args[3]), isatty(STDIN_FILENO) == 0, let password = readLine() else {
                throw Failure.failed("fixture")
            }
            fixturePassword = password
            var saved: Payload?
            host.send(["op":"saveHost", "address":IPv4Address.loopback.debugDescription, "port":Int(port), "user":args[4]]) { saved = $0 }
            try wait("create host") { saved != nil }
            guard let saved, saved.ok else { throw Failure.failed("host") }
            workspace.connect()
            try wait("saved cards") { workspace.hostsPage?.cards?.contains(where: { $0.string("id") == saved.data.string("id") }) == true }
            workspace.open(saved.data)
            for kind in ["trust","password"] {
                try wait(kind) { workspace.current?.prompt?.string("kind") == kind }
                guard let target = workspace.current, let prompt = target.prompt else { throw Failure.failed(kind) }
                if kind == "trust" {
                    try require(prompt.string("fingerprint") == args[5], "unexpected fingerprint")
                    let focus = workspace.window.firstResponder as? NSButton
                    try require(focus?.title == label("cancel") && focus?.keyEquivalent == "\r",
                                "Return must not trust a host")
                    let trust = find(NSButton.self, in: workspace.content.view) { $0.title == label("trust") }
                    try require(trust?.keyEquivalent == "" && trust?.bezelColor == nil, "ordinary trust button")
                } else {
                    let field = find(NSSecureTextField.self, in: workspace.pane)
                    try require(field?.accessibilityLabel() == label("password") && field?.currentEditor() != nil &&
                                field?.currentEditor() === workspace.window.firstResponder, "login field name and focus")
                }
                var answer: Payload = ["op":"answer","view":target.id,"attempt":prompt.number("attempt"),"ask":prompt.number("ask")]
                if kind == "trust" { answer["accept"] = true } else { answer["value"] = password }
                host.send(answer)
            }
        } else { workspace.newShell() }
        try wait("second ready") { workspace.current?.stage == "ready" && workspace.pane.terminal.image != nil }
        try require(!input.hasMarkedText(), "switch must discard composition")
        input.insertText("leak", replacementRange: replacement)
        command("stty -echo; export PS1='$ '; clear; printf 'session %s\\n' 02; printf '远端 · %s\\n' ok")
        try wait("second output") { text.contains("session 02") && text.contains("远端 · ok") }
        try require(!text.contains("leak"), "late commit")
        try capture(workspace, directory.appendingPathComponent("second.png"))
        var remoteCard: Payload?
        if args.count > 3, let row = workspace.current {
            let sample = home.appendingPathComponent("中文 file.txt")
            try Data("contents".utf8).write(to:sample)
            // If Return overtakes the path, the shell sees an incomplete
            // test command and the following "&&" cannot succeed.
            func deferred(_ offer: TerminalOffer) throws {
                guard let target = workspace.pane.terminal.readTarget, let ticket = host.beginRead(target)
                else { throw Failure.failed("begin remote paste") }
                workspace.pane.terminal.sendKey?(36,13,0)
                host.finishRead(target,ticket,offer)
            }
            func action(_ name: String) throws {
                guard let panel = workspace.pane.uploadPanel, let upload = row.upload,
                      let button = panel.subviews.compactMap({$0 as? HostButton}).first(where: { $0.title == upload.string(name) })
                else { throw Failure.failed("upload action") }
                button.invoke()
            }
            let shape = workspace.pane.terminal.frame
            let batch = try (1...7).map { index in
                let file = home.appendingPathComponent("sample \(index).txt")
                try Data("sample".utf8).write(to:file)
                return file.path
            }
            workspace.windowDidResignKey(Notification(name:NSWindow.didResignKeyNotification))
            workspace.pane.terminal.receive(.files(batch))
            try wait("file preview") { row.upload?.string("state") == "asking" }
            try require(!workspace.pane.terminal.acceptsInput && workspace.pane.uploadPanel != nil, "inactive file preview")
            try require((row.upload?["files"] as? [Payload])?.count == 5 && row.upload?.number("count") == 7 &&
                        row.upload?.string("more").contains("2") == true, "bounded file preview")
            try require(shape == workspace.pane.terminal.frame && workspace.window.firstResponder === workspace.pane.terminal, "stable grid and responder")
            try capture(workspace,directory.appendingPathComponent("upload.png"))
            workspace.windowDidBecomeKey(Notification(name:NSWindow.didBecomeKeyNotification))
            host.activity(2,0)
            try action("dismiss")
            try wait("cancel preview") { row.upload == nil }
            workspace.pane.terminal.sendText?("test -s ",false)
            try deferred(.files([sample.path]))
            try wait("confirm file") { row.upload?.string("state") == "asking" }
            try action("button")
            try wait("uploaded file") { row.upload == nil }
            command("&& echo file''ok")
            try wait("inserted remote file") { text.contains("fileok") }
            workspace.pane.terminal.sendText?("test -s ",false)
            workspace.pane.terminal.composing?(true)
            try deferred(.picture(try Data(contentsOf:directory.appendingPathComponent("local.png"))))
            try wait("manual insertion") { row.upload?.string("state") == "sent" }
            try capture(workspace,directory.appendingPathComponent("sent.png"))
            workspace.pane.terminal.composing?(false)
            try action("button")
            try wait("manual insertion complete") { row.upload == nil }
            command("&& echo picture''ok")
            try wait("inserted remote picture") { text.contains("pictureok") }
            try require(!text.contains(home.path), "local path sent")
            log("Confirmed remote file and manual picture insertion passed")
            let old = row.attempt
            let bounds = workspace.pane.terminal.frame
            host.event?(["event":"trustNotSaved","view":row.id,"value":["attempt":old+1,"jump":false] as Payload])
            try require(workspace.pane.feedback.superview == nil, "ignore unrelated trust warning")
            host.event?(["event":"trustNotSaved","view":row.id,"value":["attempt":old,"jump":false] as Payload])
            try require(workspace.pane.feedback.text.contains(row.hopName) && workspace.window.firstResponder === workspace.pane.terminal,
                        "addressed trust notice without another question")
            try capture(workspace, directory.appendingPathComponent("unsaved.png"))
            workspace.pane.feedback.dismiss()
            command("exit")
            try wait("disconnected") { row.stage == "disconnected" }
            try require(workspace.pane.terminal.frame == bounds, "end actions leave grid in place")
            try capture(workspace, directory.appendingPathComponent("ended.png"))
            // Deliver a failed upload after the terminal has already disconnected.
            let failed: Payload = ["token":101,"state":"failed","code":"disconnected",
                                   "title":hostError("upload.disconnected"),"button":"Retry","action":"confirm","dismiss":label("close")]
            host.event?(["event":"upload","view":row.id,"value":failed])
            func uploadButtons() -> [String] {
                workspace.pane.uploadPanel?.subviews.compactMap { ($0 as? HostButton)?.title } ?? []
            }
            try require(uploadButtons() == [label("close")], "disconnected upload has no retry")
            try capture(workspace, directory.appendingPathComponent("interrupted.png"))
            workspace.reconnect()
            try wait("new prompt") { row.attempt > old && row.prompt?.string("kind") == "password" }
            guard let prompt = row.prompt else { throw Failure.failed("restart prompt") }
            var stale: Payload?
            host.send(["op":"answer", "view":row.id, "attempt":old, "ask":prompt.number("ask"), "value":""]) { stale = $0 }
            try wait("late credential") { stale != nil }
            try require(stale?.string("code") == "stale", "old attempt rejected")
            host.send(["op":"answer","view":row.id,"attempt":row.attempt,"ask":prompt.number("ask"),"value":fixturePassword,"save":true])
            try wait("restart") { row.stage == "ready" && workspace.pane.terminal.image != nil }
            try require(uploadButtons() == [label("close"),"Retry"], "retry after reconnect")
            host.event?(["event":"upload","view":row.id,"value":["state":"closed"] as Payload])
            command("printf 'restarted %s\\n' ok")
            try wait("new connection") { text.contains("restarted ok") }
            var card: Payload?
            host.send(["op":"hosts"]) { reply in
                card = (reply.data["hosts"] as? [Payload])?.first { $0.string("id") == row.hostID }
            }
            try wait("saved credential") { card?["passwordSaved"] as? Bool == true }
            try require(card?["password"] == nil, "never return password")
            let previous = row.attempt
            command("exit")
            try wait("second disconnect") { row.stage == "disconnected" }
            workspace.reconnect()
            try wait("saved credential reopens") { row.attempt > previous && row.stage == "ready" }
            var clear = card!.reference
            for key in ["address","port","name","user","auth","tmux"] { clear[key] = card?[key] }
            clear["op"] = "saveHost"
            clear["password"] = ""
            var cleared: Payload?
            host.send(clear) { cleared = $0 }
            try wait("clear saved password") { cleared != nil }
            try require(cleared?.ok == true && cleared?.data["passwordSaved"] as? Bool != true,
                        "clear password " + (cleared?.string("code") ?? ""))
            log("Same pane, stale answer rejection, encrypted password reuse and clear passed")
            guard let card else { throw Failure.failed("saved host") }
            remoteCard = try checkRemote(workspace, card, fixturePassword, directory)
            if args.count == 7, let port = UInt16(args[3]) {
                workspace.select(original)
                try checkChangedKey(workspace, port, args[4], fixturePassword, Array(args[5...6]), directory)
            }
        }
        workspace.select(original)
        try wait("return to original") { workspace.pane.terminal.image != nil }
        try firstInput(workspace, after:"switching tabs")
        command("printf 'return %s\\n' \"$token\"")
        try wait("same process") { text.contains("return 中文") }
        try require(!text.contains("pending") && !text.contains("leak"), "abandoned composition")
        try capture(workspace, directory.appendingPathComponent("return.png"))
        workspace.window.setContentSize(NSSize(width: 504, height: 432))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        workspace.split.view.layoutSubtreeIfNeeded()
        workspace.pane.terminal.updateSize()
        try wait("compact") { workspace.side.isCollapsed && (workspace.pane.terminal.image?.frame.cols ?? 120) < 80 }
        func navigationItems() -> [String] {
            (workspace.window.toolbar?.items ?? []).map { $0.itemIdentifier.rawValue }
                .filter { ["chooseSession", "ssh", "current"].contains($0) }
        }
        try require(navigationItems() == ["chooseSession", "ssh", "current"], "compact host button order")
        try capture(workspace, directory.appendingPathComponent("compact.png"))
        workspace.window.setContentSize(NSSize(width: 1233, height: 564))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        workspace.split.view.layoutSubtreeIfNeeded()
        workspace.pane.terminal.updateSize()
        try wait("wide") { !workspace.side.isCollapsed && (workspace.pane.terminal.image?.frame.cols ?? 0) >= 80 }
        try require(navigationItems() == ["chooseSession", "current"], "hosts in the sidebar only")
        log("Switch, late commit and return passed")
        try checkBackgroundEvents(workspace, original)
        try checkPasswordDismissal(workspace, original)
        for _ in workspace.rows.count..<6 {
            workspace.newShell()
            try wait("ready for rename") { workspace.current?.stage == "ready" && workspace.pane.terminal.image != nil }
        }
        command("clear; printf 'session %s\\n' six; stty size; printf 'tabs %s\\n' ready")
        try wait("last prompt") { text.contains("tabs ready") }
        let six = workspace.rows
        try wait("distinct rows") { Set(six.map(\.sessionTitle)).count == 6 }
        try capture(workspace, directory.appendingPathComponent("six.png"))
        // A session of the test server stands behind those of this computer.
        let local = six.filter { $0.hostID == nil }, last = local[local.count - 1]
        let savedTitle = last.sessionTitle
        workspace.rename(last, title: "Notes")
        try wait("renamed") { last.sessionTitle == "Notes" }
        try capture(workspace, directory.appendingPathComponent("renamed.png"))
        workspace.rename(last, title: "")
        try wait("automatic title") { last.sessionTitle == savedTitle }
        try checkUnconfirmed(workspace)
        try checkReports(workspace)
        try checkMarks(workspace, six, directory)
        try checkFollowing(workspace, six)
        try checkOthers(workspace, directory)
        try checkFailures(workspace, directory)
        try checkSections(workspace, directory)
        for row in local[1...] where workspace.rows.count > 2 {
            workspace.select(row)
            workspace.closeCurrent()
            try wait("close extra session") { !workspace.rows.contains(row) }
            if workspace.rows.count > 2 { try require(last.sessionTitle == savedTitle, "stable copy number") }
        }
        workspace.select(original)
        try wait("original ready") { workspace.pane.terminal.image != nil }
        log("Six distinct rows, rename, restore and stable copy numbers passed")
        command(try catCommand("foreground running\n", in: home))
        try wait("foreground") { text.contains("foreground running") }
        workspace.closeCurrent()
        try wait("running asks") { workspace.awaitingConfirmation }
        let ends = workspace.card.flatMap { find(NSTextField.self, in: $0) { $0.stringValue.contains("cat") } }
        try require(ends != nil, "names what ends")
        try capture(workspace, directory.appendingPathComponent("close-running.png"))
        workspace.respond(false)
        try require(workspace.rows.count == 2, "cancel close")
        // Each question is called like what was asked for.
        for (question, answer) in [("confirmQuit", "quitNow"), ("closeWindow", "close")] {
            if answer == "close" { _ = workspace.windowShouldClose(workspace.window) }
            else { try require(workspace.terminationReply(nil, pending: false) == .terminateLater, "quit asks") }
            try wait(question) { workspace.awaitingConfirmation }
            guard let card = workspace.card else { throw Failure.failed(question) }
            try require(find(NSTextField.self, in: card) { $0.stringValue == label(question) } != nil &&
                        find(NSButton.self, in: card) { $0.title == label(answer) } != nil, "asks to \(question)")
            try capture(workspace, directory.appendingPathComponent("\(question).png"))
            workspace.respond(false)
        }
        workspace.pane.terminal.sendKey?(8, 99, 4)
        command("printf 'interrupt %s\\n' ok")
        try wait("interrupt") { text.contains("interrupt ok") }
        log("Running asks, cancellation and Control-C passed")
        command("mkdir -p test-cwd && cd test-cwd && printf 'changed %s\\n' directory")
        try wait("new directory") { text.contains("changed directory") && original.sessionTitle == "test-cwd" }
        let menu = workspace.sessionMenu(original, anchor: workspace.sidebar.view)
        guard let copy = menu.items.first(where: { $0.title == label("duplicateSession") }) else {
            throw Failure.failed("duplicate command")
        }
        menu.performActionForItem(at: menu.index(of: copy))
        try wait("duplicate directory") { workspace.current !== original && workspace.current?.sessionTitle.hasPrefix("test-cwd") == true && workspace.current?.openID == nil }
        let duplicate = workspace.current
        let firstAttempt = duplicate?.attempt
        workspace.closeCurrent()
        try wait("closed duplicate") { workspace.current !== duplicate && !workspace.closed.button.isHidden && workspace.pane.terminal.image != nil }
        workspace.window.contentView?.superview?.layoutSubtreeIfNeeded()
        let undo = workspace.closed.button
        let visible = undo.superview?.convert(undo.alignmentRect(forFrame:undo.frame),to:nil)
        try require(undo.convert(undo.bounds,to:nil).minY >= 0 && (visible?.minY ?? 0) >= 9,"undo stays inside the sidebar")
        try capture(workspace, directory.appendingPathComponent("undo.png"))
        workspace.closed.button.performClick(nil)
        try wait("undo restores session") { workspace.current === duplicate && workspace.current?.attempt == firstAttempt }
        workspace.select(original)
        workspace.connect()
        let page = workspace.hostsPage
        if let duplicate { workspace.closeSession(duplicate) }
        try wait("close background copy") { !workspace.rows.contains { $0 === duplicate } }
        try require(workspace.current === original && page != nil && page === workspace.hostsPage, "keep the host editor")
        workspace.select(original)
        try checkExitDuringClose(workspace, home) { text.contains("closing running") }
        workspace.select(original)
        try checkPasteQuestion(workspace, directory, home) { text }
        try checkRestart(workspace, directory, home) { text }
        workspace.closeCurrent()
        try wait("idle closes") { workspace.rows.count == 1 }
        if let remoteCard {
            workspace.open(remoteCard)
            try wait("leave a pending selection") { workspace.current?.selecting == true && workspace.current?.remote.state == "known" }
            guard let pending = workspace.current else { throw Failure.failed("pending session") }
            // The selection is not the last tab, so closing a transient tab cannot select it by accident.
            workspace.open(nil, local:true)
            try wait("intervening shell") { workspace.current?.stage == "ready" && workspace.pane.terminal.image != nil }
            let state = WindowCheck()
            let patch: Payload = ["defaultShell":remoteCard.defaultTarget, "defaultHostName":remoteCard.hostName]
            host.send(["op":"set","patch":patch]) { [state] in state.applied = $0.ok }
            try wait("default saved") { state.applied }
            let count = workspace.rows.count
            workspace.newShell()
            try wait("default reuses picker") {
                workspace.rows.count == count && workspace.current === pending && workspace.card is RemotePicker
            }
            workspace.requestClose()
            try wait("unknown asks") { workspace.awaitingConfirmation }
            workspace.respond(true)
        } else {
            let (field, editor) = try editPassword(workspace)
            workspace.requestClose()
            host.event?(["event":"exit", "view":workspace.current?.id ?? 0])
            try require(workspace.rows.isEmpty && field.stringValue.isEmpty && editor.string.isEmpty,
                        "last exit clears login")
        }
        try wait("stopped") { stopped }
        try require(!workspace.window.isVisible && !NSApp.isActive && errors.isEmpty, "invisible drain")
        log("Idle close, drain and destroy passed")
        if remoteCard != nil { try checkRestoredRemote(home, profileKey) }
    }

    static func find<T: NSView>(_ type: T.Type, in view: NSView, _ fits: (T) -> Bool = { _ in true }) -> T? {
        if let view = view as? T, !view.isHiddenOrHasHiddenAncestor, fits(view) { return view }
        for child in view.subviews { if let found = find(type, in: child, fits) { return found } }
        return nil
    }

    /// Sessions of a host with remote sessions on.
    private static func checkRemote(_ workspace: Workspace, _ card: Payload, _ password: String, _ directory: URL) throws -> Payload {
        let host = workspace.host
        var change = card.reference
        for key in ["address","port","name","user","auth"] { change[key] = card[key] }
        change["op"] = "saveHost"
        change["tmux"] = true
        change["password"] = password
        var saved: Payload?
        host.send(change) { saved = $0 }
        try wait("remote sessions on") { saved != nil }
        guard let saved, saved.ok else { throw Failure.failed("remote sessions on") }
        workspace.connect()
        try wait("changed card") {
            workspace.hostsPage?.cards?.contains { $0.string("id") == card.string("id") && $0["tmux"] as? Bool == true } == true
        }
        workspace.open(saved.data)
        guard let row = workspace.current else { throw Failure.failed("remote row") }
        func picker() -> RemotePicker? { workspace.card as? RemotePicker }
        func editor() -> NSTextField? {
            picker().flatMap { find(NSTextField.self, in: $0) { $0.isEditable && !($0 is NSSearchField) } }
        }
        func create() { picker().flatMap { find(HostButton.self, in: $0) { $0.title == label("createRemote") } }?.performClick(nil) }
        var last = Payload()
        let inspect = workspace.inspect
        workspace.inspect = { value in
            if value.string("event") == "session", value.number("view") == row.id { last = value }
            inspect?(value)
        }
        defer { workspace.inspect = inspect }
        try wait("no remote session yet") { row.selecting && row.remote.state == "known" && editor() != nil }
        // The list has changed since it was shown, so the name is not sent.
        let current = last
        var value = last["value"] as? Payload ?? [:], list = value["remoteList"] as? Payload ?? [:]
        list["generation"] = NSNumber(value: list.number("generation") + 7)
        value["remoteList"] = list
        host.event?(["event":"session", "view":row.id, "value":value])
        editor()?.stringValue = "work"
        create()
        try wait("name to check") { picker().flatMap { find(NSTextField.self, in: $0) { $0.stringValue == hostError("manage.review") } } != nil }
        try require(editor()?.stringValue == "work" && row.remoteName.isEmpty, "name kept")
        try capture(workspace, directory.appendingPathComponent("remote-review.png"))
        host.event?(current)
        create()
        try wait("first remote session") { row.stage == "ready" && row.remoteName == "work" && row.remote.items.count == 1 }
        // What runs on a host says nothing about the shells of this computer.
        _ = workspace.terminationReply(nil, pending: false)
        try wait("quit with a remote session") { workspace.awaitingConfirmation }
        let note = workspace.card.flatMap { find(NSTextField.self, in: $0) { $0.stringValue.contains(row.group) } }?.stringValue ?? ""
        try require(note == closeNote(workspace.rows, ["local":["running":0, "unknown":0]]), "only connections end: \(note)")
        try capture(workspace, directory.appendingPathComponent("remote-quit.png"))
        workspace.respond(false)
        workspace.closeCurrent()
        try wait("question before it is disconnected") { workspace.awaitingConfirmation }
        let keeps = workspace.card.flatMap { find(NSTextField.self, in: $0) { $0.stringValue.contains("work") && $0.stringValue.contains(row.group) } }
        try require(keeps != nil, "names what goes on")
        try capture(workspace, directory.appendingPathComponent("remote-close.png"))
        workspace.respond(true)
        try wait("disconnected session leaves") { !workspace.rows.contains(row) }
        let attempt = row.attempt
        try wait("session behind it") { workspace.pane.terminal.image != nil }
        try capture(workspace, directory.appendingPathComponent("remote-undo.png"))
        workspace.closed.button.performClick(nil)
        try wait("restored remote session") { workspace.current === row && row.stage == "ready" }
        try require(!row.disconnecting && row.attempt == attempt, "same remote tab remains closable")
        workspace.closeCurrent()
        try wait("second disconnect") { workspace.awaitingConfirmation }
        workspace.respond(true)
        try wait("second close succeeds") { !workspace.rows.contains(row) }
        // Chosen again right away, its session comes back in the tab that was just closed.
        workspace.open(saved.data)
        try wait("session in the list") { picker() != nil && workspace.current?.remote.items.count == 1 }
        guard let list = picker(), let table = find(NSTableView.self, in: list) else { throw Failure.failed("list") }
        try require(table.accessibilityLabel() == label("remoteSessions"), "remote list name")
        table.selectRowIndexes([0], byExtendingSelection: false)
        find(HostButton.self, in: list) { $0.title == label("openRemote") }?.performClick(nil)
        try wait("same tab again") { workspace.current === row && row.stage == "ready" && !workspace.rows.contains { $0.selecting } }
        try require(row.attempt == attempt && workspace.closed.button.isHidden, "nothing left to undo")
        workspace.closeCurrent()
        try wait("last disconnect") { workspace.awaitingConfirmation }
        workspace.respond(true)
        try wait("last close succeeds") { !workspace.rows.contains(row) }
        log("Remote close, undo, second close and return passed")
        return saved.data
    }

    /// The server takes its other key as soon as a file with that name is there, and then removes it.
    private static func checkChangedKey(_ workspace: Workspace, _ port: UInt16, _ user: String, _ password: String,
                                        _ keys: [String], _ directory: URL) throws {
        guard let before = workspace.current else { throw Failure.failed("session before") }
        let fingerprint = "SHA256:" + String(repeating: "W", count: 43)
        let question = QuestionPanel(label("verify"), detail: fingerprint, keepTogether: [fingerprint],
                                     confirm: label("trust"), accept: {})
        let area = NSView(frame: NSRect(x: 0, y: 0, width: 920, height: 400))
        question.show(in: area, focusInitially: false)
        area.layoutSubtreeIfNeeded()
        guard let text = find(NSTextField.self, in: question, { $0.stringValue == fingerprint }) else {
            throw Failure.failed("fingerprint")
        }
        let line = NSTextField(labelWithString: fingerprint).fittingSize
        try require(text.frame.width >= line.width && text.frame.height <= line.height + 1, "one-line fingerprint")
        area.frame.size.width = 350
        area.layoutSubtreeIfNeeded()
        try require(text.frame.width <= 302 && text.frame.height > line.height, "wrap without truncating")
        let host = workspace.host
        func saved(_ body: Payload) throws -> Payload {
            var reply: Payload?
            host.send(body) { reply = $0 }
            try wait("saved") { reply != nil }
            guard let reply, reply.ok else { throw Failure.failed("host with two keys") }
            return reply.data
        }
        var card = try saved(["op":"saveHost", "address":"localhost", "port":Int(port), "user":user, "tmux":false, "password":password])
        workspace.open(card)
        guard let row = workspace.current else { throw Failure.failed("session with two keys") }
        func signIn(_ key: String) throws {
            try wait("question about \(key)") { row.prompt?.string("kind") == "trust" }
            guard let prompt = row.prompt, prompt.string("fingerprint") == key else { throw Failure.failed("another key than \(key)") }
            host.send(["op":"answer", "view":row.id, "attempt":prompt.number("attempt"), "ask":prompt.number("ask"), "accept":true])
            try wait("signed in") { row.stage == "ready" && workspace.pane.terminal.image != nil }
        }
        /// Another key from the next connection on, which is refused.
        func change(from old: String, to new: String) throws {
            workspace.pane.terminal.sendText?("touch other-key; while [ -e other-key ]; do sleep 0.1; done; exit", false)
            workspace.pane.terminal.sendKey?(36, 13, 0)
            try wait("signed out") { row.stage == "disconnected" }
            workspace.reconnect()
            try wait("refused") { row.stage == "disconnected" && row.openID == nil }
            try require(row.reason == "changed" && (row.oldFingerprint, row.newFingerprint) == (old, new) &&
                        workspace.pane.feedback.text == hostError("session.changed"), "\(row.reason): \(workspace.pane.feedback.text)")
        }
        func press(_ key: String, in view: NSView?) throws {
            guard let view, let button = find(NSButton.self, in: view, { $0.title == label(key) && $0.isEnabled }) else { throw Failure.failed(key) }
            button.performClick(nil)
        }
        try signIn(keys[0])
        try change(from: keys[0], to: keys[1])
        try capture(workspace, directory.appendingPathComponent("key-changed.png"))
        workspace.open(card)
        guard let sibling = workspace.current, sibling !== row else { throw Failure.failed("second tab") }
        try wait("second refusal") { sibling.stage == "disconnected" && sibling.openID == nil }
        try require(sibling.oldFingerprint == keys[0] && sibling.newFingerprint == keys[1], "same rejected key")
        workspace.select(row)
        try press("clearPin", in: workspace.pane.feedback)
        try require(find(NSTextField.self, in: workspace.card ?? NSView()) { $0.stringValue.contains(keys[0]) && $0.stringValue.contains(keys[1]) } != nil,
                    "both keys to compare")
        try capture(workspace, directory.appendingPathComponent("key-compare.png"))
        try press("clear", in: workspace.card)
        try wait("cleared") { row.reason == "clearedPin" && workspace.card == nil }
        workspace.reconnect()
        try signIn(keys[1])
        workspace.select(sibling)
        try wait("comparison retired") {
            sibling.oldFingerprint.isEmpty && sibling.newFingerprint.isEmpty &&
                workspace.pane.feedback.text == sharedText("disconnected")
        }
        try capture(workspace, directory.appendingPathComponent("key-trusted-elsewhere.png"))
        workspace.closeCurrent()
        try wait("second tab closed") { !workspace.rows.contains(sibling) }
        workspace.select(row)
        try wait("original tab") { workspace.pane.terminal.image?.frame.view == row.id }
        try change(from: keys[1], to: keys[0])
        // Removal retires the comparison without another connection attempt.
        card["op"] = "deleteHost"
        _ = try saved(card)
        try wait("only that it is gone") {
            workspace.pane.feedback.text == sharedText("session.missing") && row.oldFingerprint.isEmpty &&
                find(NSButton.self, in: workspace.pane.feedback) { $0.title == label("clearPin") } == nil
        }
        try capture(workspace, directory.appendingPathComponent("key-changed-gone.png"))
        workspace.closeCurrent()
        try wait("closed") { !workspace.rows.contains(row) }
        workspace.select(before)
        try wait("session as before") { workspace.pane.terminal.image != nil }
        log("A changed host key is refused, compared, cleared and trusted again")
    }

    private static func checkRestoredRemote(_ home: URL, _ key: Data) throws {
        guard let host = Host(isolatedHome: home.path, testKey:key) else { throw Failure.failed("reopen profile") }
        let state = WindowCheck()
        let window = Workspace(host:host) { [state] in state.stopped = true }
        window.pane.snapshot = { [weak window] screen in window?.pane.terminal.didPresent(screen) }
        window.startWindow()
        try wait("restored picker") { window.card is RemotePicker && window.current?.remote.items.count == 1 }
        guard let row = window.current, let picker = window.card as? RemotePicker,
              let table = find(NSTableView.self, in:picker) else { throw Failure.failed("restored picker") }
        table.selectRowIndexes([0], byExtendingSelection:false)
        find(HostButton.self, in:picker) { $0.title == label("openRemote") }?.performClick(nil)
        try wait("selected after restore") { row.stage == "ready" && row.remoteName == "work" && window.pane.terminal.image != nil }
        let attempt = row.attempt
        window.pane.terminal.sendText?("tmux detach-client", false)
        window.pane.terminal.sendKey?(36, 13, 0)
        try wait("detached") { row.stage == "disconnected" }
        window.reconnect()
        try wait("reconnect to the chosen session") {
            row.attempt > attempt && row.stage == "ready" && !row.selecting && row.remoteName == "work"
        }
        host.shutdown()
        try wait("close remote") { state.stopped }
        guard let next = Host(isolatedHome: home.path, testKey:key) else { throw Failure.failed("third profile") }
        let end = WindowCheck()
        let reopened = Workspace(host:next) { [end] in end.stopped = true }
        reopened.startWindow()
        try wait("reopened window") { reopened.current != nil }
        // Connected or not, the number of the session is nothing to show.
        try require(reopened.current?.sessionTitle == "work", "titled by the remote session")
        next.shutdown()
        try wait("close again") { end.stopped }
        log("Restored selection survives disconnect and reconnect")
    }

    /// What the list tells of sessions that nobody looks at.
    private static func checkMarks(_ workspace: Workspace, _ rows: [SessionRow], _ directory: URL) throws {
        // An offscreen window never becomes key.
        workspace.host.activity(5, 0)
        func run(_ row: SessionRow, _ command: String) throws {
            workspace.select(row)
            try wait("ready for a command") { workspace.pane.terminal.image != nil && workspace.pane.terminal.acceptsInput }
            workspace.pane.terminal.sendText?(command, false)
            workspace.pane.terminal.sendKey?(36, 13, 0)
            // What the terminal shows of the command itself is no news.
            let start = ContinuousClock.now
            try wait("echo") { ContinuousClock.now - start > .milliseconds(300) }
        }
        func report(_ state: String) -> String { "printf '\\033]7501;state=\(state):app=build:msg=TmV4dA\\007'; read -r reply" }
        try run(rows[0], "sleep 2; printf '\\007'")
        try run(rows[1], report("working"))
        try run(rows[2], "sleep 1; " + report("error"))
        try run(rows[3], "sleep 1")
        try run(rows[4], "sleep 90")
        workspace.select(rows[5])
        try wait("bell") { rows[0].mark == .attention && !rows[0].line.isEmpty }
        try wait("in progress") { rows[1].mark == .progress && rows[1].line == "Next" }
        try wait("failed") { rows[2].mark == .failed }
        try wait("command ended") { rows[3].mark == .unread }
        try wait("running") { rows[4].mark == .none && rows[4].line.hasPrefix("sleep · ") }
        let before = rows[4].line
        try wait("time goes on") { rows[4].line != before }
        try capture(workspace, directory.appendingPathComponent("marks.png"))
        let appearance = workspace.window.appearance
        workspace.window.appearance = NSAppearance(named: .darkAqua)
        try capture(workspace, directory.appendingPathComponent("marks-dark.png"))
        workspace.window.appearance = appearance
        let button = workspace.window.toolbar?.items.first { $0.itemIdentifier.rawValue == "sidebar" }
        // The divider hides the list without the button.
        try require(workspace.sidebar.tellsTime, "somebody reads the time")
        workspace.side.isCollapsed = true
        try require(button?.toolTip == label("oneWaits") && !workspace.sidebar.tellsTime, "hidden by the divider")
        workspace.side.isCollapsed = false
        try require(button?.toolTip == label("sidebar") && workspace.sidebar.tellsTime, "shown by the divider")
        workspace.toggleSidebar()
        try require(button?.toolTip == label("oneWaits"), "told while the list is hidden")
        try capture(workspace, directory.appendingPathComponent("marks-hidden.png"))
        workspace.nextWaiting()
        try require(workspace.current === rows[0], "goes to the one that waits")
        try wait("seen") { rows[0].mark == .none && button?.toolTip == label("sidebar") }
        workspace.toggleSidebar()
        // The window is still there to see, but the user is somewhere else.
        try run(rows[3], "sleep 1")
        workspace.host.activity(0, 0)
        try wait("ended while away") { rows[3].mark == .unread }
        workspace.host.activity(6, 0)
        try wait("back") { rows[3].mark == .none }
        for row in [rows[1], rows[2]] {
            try run(row, "")
            try wait("at the prompt") { row.mark == .none && row.state.string("program").isEmpty }
        }
        workspace.select(rows[4])
        try wait("ready to stop it") { workspace.pane.terminal.image != nil && workspace.pane.terminal.acceptsInput }
        workspace.pane.terminal.sendKey?(8, 99, 4)
        try wait("stopped") { rows[4].state.string("program").isEmpty }
        log("Marks of sessions, hidden list, next one that waits and a window behind passed")
    }

    /// The list goes along with the session on show until the user scrolls it.
    private static func checkFollowing(_ workspace: Workspace, _ rows: [SessionRow]) throws {
        let size = workspace.window.contentLayoutRect.size
        workspace.window.setContentSize(NSSize(width: size.width, height: 200))
        defer { workspace.window.setContentSize(size) }
        workspace.window.layoutIfNeeded()
        guard let list = find(NSOutlineView.self, in: workspace.sidebar.view), let scroll = list.enclosingScrollView else {
            throw Failure.failed("session list")
        }
        func shows(_ row: SessionRow) -> Bool { scroll.documentVisibleRect.contains(list.rect(ofRow: list.row(forItem: row))) }
        workspace.select(rows[0])
        try wait("first in view") { shows(rows[0]) && !shows(rows[5]) }
        workspace.select(rows[5])
        try wait("last in view") { shows(rows[5]) && !shows(rows[0]) }
        // Another list, not the user, moves it.
        let height = list.frame.height
        workspace.sidebar.update(workspace.rows.filter { $0 !== rows[1] }, workspace.sections, current: rows[5], showingHosts: false)
        try wait("a shorter list") { workspace.window.layoutIfNeeded(); return list.frame.height < height }
        workspace.sidebar.update(workspace.rows, workspace.sections, current: rows[5], showingHosts: false)
        try wait("the whole list") { workspace.window.layoutIfNeeded(); return list.frame.height == height }
        try require(shows(rows[5]), "still in view in a longer list")
        // A list that gets shorter takes the view at its end along.
        let gap = list.intercellSpacing.height
        for wide in [true, false, true, false] {
            list.intercellSpacing.height = wide ? gap + 10 : gap
            workspace.window.layoutIfNeeded()
            if wide {
                workspace.sidebar.update(workspace.rows, workspace.sections, current: rows[5], showingHosts: false)
                try require(shows(rows[5]), "still in view after a list that got shorter")
            }
        }
        // The wheel of a mouse.
        for _ in 0..<60 where !shows(rows[0]) {
            guard let turn = CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: 3, wheel2: 0, wheel3: 0).flatMap(NSEvent.init(cgEvent:)) else { break }
            scroll.scrollWheel(with: turn)
            _ = RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.02))
        }
        // News of a session is no reason to take the list away from the user.
        workspace.rename(rows[1], title: "News")
        try wait("told") { rows[1].sessionTitle == "News" }
        try require(shows(rows[0]) && !shows(rows[5]), "stays where the user scrolled")
        workspace.rename(rows[1], title: "")
        try wait("automatic again") { rows[1].userTitle.isEmpty }
        workspace.select(rows[4])
        try wait("next in view") { shows(rows[4]) }
        // A click beside the knob of the scroll bar only moves the view.
        scroll.contentView.scroll(to: .zero)
        workspace.rename(rows[1], title: "News")
        try wait("told again") { rows[1].sessionTitle == "News" }
        try require(!shows(rows[4]), "stays after a jump")
        workspace.rename(rows[1], title: "")
        try wait("automatic at last") { rows[1].userTitle.isEmpty }
        workspace.toggleSidebar()
        workspace.toggleSidebar()
        try wait("in view when the list is shown again") { shows(rows[4]) }
        log("The list follows the session on show, not the news")
    }

    /// The next frame comes even if nothing tells that the last one reached a display.
    private static func checkUnconfirmed(_ workspace: Workspace) throws {
        let snapshot = workspace.pane.snapshot
        workspace.pane.snapshot = nil
        workspace.pane.terminal.untold = true
        defer {
            workspace.pane.terminal.untold = false
            workspace.pane.snapshot = snapshot
            if let image = workspace.pane.terminal.image { workspace.pane.terminal.didPresent(image) }
        }
        let start = ContinuousClock.now
        for _ in 0..<5 {
            guard let serial = workspace.pane.terminal.image?.frame.serial else { throw Failure.failed("frame") }
            workspace.pane.terminal.sendText?(" ", false)
            workspace.pane.terminal.draw()
            try wait("the next frame") { workspace.pane.terminal.image?.frame.serial != serial }
        }
        try require(ContinuousClock.now - start < .seconds(3), "frames without a display")
        log("Frames follow each other without a display")
    }

    /// What nobody needs to hear of is not told, and what costs something is told on every page.
    private static func checkReports(_ workspace: Workspace) throws {
        guard let row = workspace.current else { throw Failure.failed("session") }
        for code in ["busy", "stale", "changed", "cancelled", "paste.no_text"] { workspace.report(terminal: code, about: row) }
        workspace.report("copy", "changed")
        try require(workspace.pane.feedback.superview == nil, "nothing to tell")
        workspace.report(terminal: "input", about: row)
        try require(workspace.pane.feedback.text == sharedText("terminal.input"), "in its own words")
        workspace.pane.feedback.dismiss()
        workspace.connect()
        workspace.report(terminal: "input", about: row)
        workspace.report(terminal: "paste.clipboard", about: row)
        workspace.report("manage", "closed", about: row)
        try require(workspace.pane.feedback.superview == nil, "not beside another page")
        workspace.report("manage", "exists", about: row)
        try require(workspace.feedback.superview === workspace.content.view &&
                    workspace.feedback.text == sharedText("manage.exists"), "a remote session")
        workspace.feedback.dismiss()
        workspace.report("copy", "clipboard")
        try require(workspace.feedback.superview === workspace.content.view &&
                    workspace.feedback.text == sharedText("copy.clipboard"), "told there as well")
        workspace.select(row)
        try require(workspace.feedback.superview == nil, "gone with the page")
        try wait("terminal again") { workspace.pane.terminal.image != nil }
    }

    /// What an attempt found out is told before the answer that it failed, and stays. One that
    /// never began has only its reason to tell.
    private static func checkFailures(_ workspace: Workspace, _ directory: URL) throws {
        guard let shell = workspace.current else { throw Failure.failed("shell") }
        let host = workspace.host
        func saved(_ body: Payload) throws -> Payload {
            var reply: Payload?
            host.send(body) { reply = $0 }
            try wait("saved") { reply != nil }
            guard let reply, reply.ok else { throw Failure.failed("host to connect to") }
            return reply.data
        }
        func ways() -> [String] { workspace.pane.feedback.subviews.compactMap { ($0 as? NSButton)?.title } }
        func address(_ name: String) -> Payload {
            ["op":"saveHost", "address":"127.0.0.1", "port":1, "user":"u", "name":name, "tmux":false]
        }
        let hop = try saved(address("hop"))
        let card = try saved(address("here").merging(["jumpHostId":hop.string("id")]) { $1 })
        workspace.open(card)
        guard let row = workspace.current else { throw Failure.failed("session of a host") }
        try wait("no server") { row.stage == "disconnected" && row.openID == nil }
        func told(_ reason: String) -> Bool {
            workspace.pane.feedback.text == row.hopName + " · " + hostError("session." + reason) && row.hopName.contains("u@127.0.0.1")
        }
        try require(told("jumpRefused") && !row.failureDetail.isEmpty && ways() == [label("failureDetails"), label("editHost"), label("reconnect")],
                    "refused by the jump host: \(workspace.pane.feedback.text) \(ways())")
        try capture(workspace, directory.appendingPathComponent("failed-jump.png"))
        let state = row.state
        var updated = address("new name").merging(card.reference) { $1 }
        updated["jumpHostId"] = hop.string("id")
        _ = try saved(updated)
        find(StripButton.self, in: workspace.pane.feedback, { $0.title == label("editHost") })?.invoke()
        try wait("edit the latest saved host") {
            guard let editor = workspace.hostsPage?.editorView else { return false }
            return find(NSTextField.self, in: editor, { $0.accessibilityLabel() == label("hostName") })?.stringValue == "new name"
        }
        workspace.hostsPage?.cancelOperation(nil)
        try require(workspace.hostsPage == nil && workspace.current === row && row.editedHost == nil,
                    "cancel returns to the failed session")
        find(StripButton.self, in: workspace.pane.feedback, { $0.title == label("editHost") })?.invoke()
        try wait("edit again") { workspace.hostsPage?.editorView != nil }
        guard let editor = workspace.hostsPage,
              let name = find(NSTextField.self, in: editor, { $0.accessibilityLabel() == label("hostName") }),
              let save = find(HostButton.self, in: editor, { $0.title == label("save") }) else {
            throw Failure.failed("edited host")
        }
        name.stringValue = "corrected"
        name.currentEditor()?.string = "corrected"
        try wait("save available") { save.isEnabled }
        save.invoke()
        try wait("save returns to the failed session") {
            workspace.hostsPage == nil && workspace.current === row && row.editedHost != nil
        }
        try require(workspace.pane.feedback.text == label("hostUpdated") &&
                    row.sessionTitle == row.title && ways().last == label("reconnect"),
                    "the edited tab keeps its title and offers the saved settings")
        guard let latest = row.editedHost, latest["id"] as? String == row.hostID else {
            throw Failure.failed("saved reference")
        }
        for var gone in [latest, hop] {
            gone["op"] = "deleteHost"
            _ = try saved(gone)
        }
        row.state["oldFingerprint"] = "old"
        row.state["newFingerprint"] = "new"
        workspace.reconnect()
        try wait("only why") {
            workspace.pane.feedback.text == sharedText("session.missing") && ways() == [label("close"), label("hosts")]
        }
        try require(row.editedHost == nil && row.failureDetail.isEmpty && !row.jump && row.oldFingerprint.isEmpty,
                    "nothing of the attempt before")
        // No server changes its key here, so what is told of that is made up, in the order it comes in.
        workspace.reconnect()
        guard let id = row.openID else { throw Failure.failed("another attempt") }
        let changed: Payload = ["attempt":row.attempt + 1, "reason":"changed", "oldFingerprint":"old", "newFingerprint":"new"]
        host.deliver(["event":"session", "view":row.id, "value":state.merging(changed) { $1 }])
        host.deliver(["id":id, "status":"error", "code":"changed"])
        try require(row.openID == nil && told("changed") && !row.failureDetail.isEmpty &&
                    ways() == ["close", "clearPin", "reconnect"].map { label($0) }, "changed key: \(workspace.pane.feedback.text) \(ways())")
        try capture(workspace, directory.appendingPathComponent("failed-changed.png"))
        workspace.closeCurrent()
        try wait("closed") { !workspace.rows.contains(row) }
        workspace.select(shell)
        try wait("terminal again") { workspace.pane.terminal.image != nil }
        log("What a failed attempt found out is told, and nothing about one that never began")
    }

    /// Sessions stand with their host, whatever its address, and can be folded away.
    private static func checkSections(_ workspace: Workspace, _ directory: URL) throws {
        let local = workspace.rows.filter { $0.hostID == nil }
        let others = workspace.rows.filter { $0.hostID != nil }, hosts = workspace.sections.map(\.host)
        func rows() -> [UInt64] { workspace.rows.filter { !others.contains($0) }.map(\.id) }
        let first = local.map(\.id)
        var opened = [SessionRow]()
        for (id, name) in [("one", "web"), ("two", "")] {
            workspace.select(local[0])
            workspace.open(["source":"saved", "id":id, "revision":"r", "address":"127.0.0.1", "port":1, "user":"u", "name":name])
            guard let row = workspace.current else { throw Failure.failed("row of a host") }
            try wait("no such host") { row.stage == "disconnected" && row.openID == nil }
            opened.append(row)
        }
        // The host is not there, so the way on is to the hosts.
        try require(workspace.pane.feedback.text == sharedText("session.missing"), "why it can't be opened: \(workspace.pane.feedback.text)")
        let ways = workspace.pane.feedback.subviews.compactMap { $0 as? NSButton }
        try require(ways.map(\.title) == [label("close"), label("hosts")], "ways on without a host")
        try capture(workspace, directory.appendingPathComponent("missing-host.png"))
        for button in ways {
            let clear = try contrast(button, in: workspace.pane.feedback)
            try require(clear >= 4.5, "\(button.title) can be read, \(clear)")
        }
        try checkStrip(workspace, ways[1], directory)
        ways[1].performClick(nil)
        try require(workspace.hostsPage != nil, "hosts from there")
        try wait("a section each") {
            workspace.sections.map(\.host).suffix(2) == ["one", "two"] && rows() == first + opened.map(\.id)
        }
        workspace.select(local[1])
        workspace.newShell()
        guard let added = workspace.current else { throw Failure.failed("next shell") }
        try wait("behind the one before") { added.stage == "ready" && rows() == first[..<2] + [added.id] + first[2...] + opened.map(\.id) }
        guard let outline = find(NSOutlineView.self, in: workspace.sidebar.view), let group = outline.item(atRow: 0) else {
            throw Failure.failed("outline")
        }
        let before = outline.numberOfRows
        workspace.select(opened[0])
        outline.collapseItem(group)
        try require(outline.numberOfRows == before - first.count - 1 && workspace.current === opened[0], "folded away")
        workspace.host.event?(["event":"session", "view":local[2].id, "value":local[2].state.merging(["mark":"attention"]) { $1 }])
        try capture(workspace, directory.appendingPathComponent("sections-folded.png"))
        try require(!outline.isItemExpanded(group), "news leave it folded")
        workspace.nextWaiting()
        try wait("shown again") { workspace.pane.terminal.image != nil }
        try require(outline.isItemExpanded(group) && workspace.current === local[2], "going there shows it")
        try capture(workspace, directory.appendingPathComponent("sections.png"))
        workspace.select(local[local.count - 1])
        workspace.newShell()
        guard let tail = workspace.current else { throw Failure.failed("last shell") }
        try wait("last of this computer") { tail.stage == "ready" && rows() == first[..<2] + [added.id] + first[2...] + [tail.id] + opened.map(\.id) }
        // Whoever types on after closing one stays on the same computer while another session is open there.
        outline.collapseItem(outline.parent(forItem: opened[0]))
        let last = local[local.count - 1]
        for (row, next) in [(added, local[2]), (tail, last), (opened[1], others.last ?? last), (opened[0], others.last ?? last)] {
            workspace.select(row)
            workspace.closeCurrent()
            try wait("close it again") { !workspace.rows.contains(row) }
            try require(workspace.current === next, "\(next.sessionTitle) after \(row.sessionTitle), not \(workspace.current?.sessionTitle ?? "none")")
        }
        try wait("only this computer") { workspace.sections.map(\.host) == hosts && rows() == first }
        // The list uses whole tabs for placement, but remote actions still
        // refer to a row of their own host, even across headings.
        let firstView = local[0].id, remote = opened[0].id
        let parts: [Payload] = [firstView, remote].map { ["weight":1 << 51, "node":["pane":$0]] }
        let tree: Payload = ["root":["split":["axis":"row", "parts":parts]], "zoom":remote]
        var tabs = TabList()
        tabs.receive(["revision":1, "tabs":[tree]])
        for old in [0, 1] { tabs.receive(["revision":old, "tabs":[]]) }
        try require(tabs.first(remote) == firstView && tabs.visible(firstView) == remote, "tab membership")
        let mixed = Section(["host":"", "views":[firstView, remote]])
        let action = Section(["host":"one", "views":[], "remote":["view":remote, "state":"idle"]])
        workspace.sidebar.update([local[0], opened[0]], [mixed, action], current:local[0], showingHosts:false)
        try require(outline.numberOfRows == 5 && outline.parent(forItem: local[0]) as? NSObject === outline.parent(forItem: opened[0]) as? NSObject, "mixed tab and remote action")
        workspace.updateSidebar()
        log("Sections by host, order of sessions and folding passed")
    }

    /// A popover is as large as its views ask to be, so each of them has to ask for enough.
    private static func checkOthers(_ workspace: Workspace, _ directory: URL) throws {
        let row = SessionRow(900, host: ["source":"saved", "id":"box", "name":"this-mac", "address":"127.0.0.1", "tmux":true])
        row.phase = "ready"
        row.stage = "ready"
        func draw(_ picker: RemotePicker, _ name: String, size: NSSize? = nil) throws {
            picker.setFrameSize(size ?? picker.fittingSize)
            picker.layoutSubtreeIfNeeded()
            guard let picture = picker.bitmapImageRepForCachingDisplay(in: picker.bounds) else { throw Failure.failed("popover") }
            picker.cacheDisplay(in: picker.bounds, to: picture)
            try picture.representation(using: .png, properties: [:])?.write(to: directory.appendingPathComponent("others\(name).png"))
        }
        func shown(_ list: Payload, _ name: String) throws -> RemotePicker {
            row.remote = RemoteList(list)
            let picker = workspace.remoteMenu(row)
            try draw(picker, name)
            return picker
        }
        // Without a session there is one line to read and no empty place for a list.
        for (state, name) in [("known", "-none"), ("unreadable", "-unreadable")] {
            let picker = try shown(["state":state, "generation":1, "canCreate":true, "landing":0, "items":[Payload]()], name)
            guard let line = find(NSTextField.self, in: picker, { $0.stringValue == row.remote.subtitle }) else { throw Failure.failed("why there are none") }
            try require(!line.isHiddenOrHasHiddenAncestor && picker.bounds.height < 130 && picker.bounds.width == 430,
                        "\(state) without sessions takes \(picker.bounds.size)")
        }
        func sessions(_ count: Int) -> Payload {
            ["state":"known", "generation":1, "canCreate":true, "landing":0, "items":(1...count).map {
                ["token":"t\($0)", "name":$0 == 2 ? "staging backend" : "session \($0)", "doing":"zsh", "canManage":true, "landing":0] as Payload
            }]
        }
        /// What stands around the list is never cut for it.
        func whole(_ picker: RemotePicker, _ what: String) throws {
            let around = picker.subviews.flatMap(\.subviews).filter { !($0 is NSScrollView) && !$0.isHidden }
            for view in around {
                let parts = (view as? NSStackView)?.arrangedSubviews.filter { !$0.isHidden } ?? [view]
                for part in parts {
                    let least = part.intrinsicContentSize.height
                    try require(part.frame.height >= least && picker.bounds.contains(part.convert(part.bounds, to: picker)),
                                "\(what): \(type(of: part)) is \(part.frame.height) of \(least) high")
                }
            }
        }
        for count in [1, 3, 5, 6, 30] {
            let items = sessions(count)["items"] as? [Payload] ?? []
            let picker = try shown(sessions(count), count == 3 ? "" : "-\(count)")
            try whole(picker, "\(count) sessions")
            guard let table = find(NSTableView.self, in: picker), let scroll = table.enclosingScrollView,
                  let title = find(NSTextField.self, in: picker) else { throw Failure.failed("other sessions") }
            let seen = scroll.convert(scroll.documentVisibleRect, from: table).intersection(scroll.bounds)
            for index in 0..<min(count, 3) {
                let line = scroll.convert(table.rect(ofRow: index), from: table)
                try require(seen.contains(line) && picker.bounds.contains(picker.convert(line, from: scroll)),
                            "session \(index + 1) of \(count) in sight, \(picker.fittingSize), \(scroll.frame)")
                guard let cell = table.view(atColumn: 0, row: index, makeIfNecessary: true),
                      let name = find(NSTextField.self, in: cell, { $0.stringValue == items[index].string("name") }),
                      let rename = find(HostButton.self, in: cell) else { throw Failure.failed("line of a session") }
                let button = rename.convert(rename.bounds, to: cell)
                try require(name.frame.width >= name.intrinsicContentSize.width && cell.bounds.contains(button),
                            "name \(name.frame) and button \(button) in \(cell.bounds)")
                let trailing = cell.bounds.maxX - button.maxX
                try require(trailing <= 12, "Rename is \(trailing) points from the end of the row")
            }
            try require(title.stringValue.contains("this-mac") && title.frame.width >= title.intrinsicContentSize.width, "whole title")
            // It is as high as its lines, up to where they scroll.
            let last = scroll.convert(table.rect(ofRow: count - 1), from: table), left = scroll.contentView.frame.maxY - last.maxY
            try require(picker.bounds.height == 380 ? count > 3 && left <= 12 : count < 30 && (0...12).contains(left),
                        "\(count) sessions leave \(left) in \(picker.bounds.height)")
            for (item, name) in [(nil, "create"), (items[0], "rename")] as [(Payload?, String)] {
                picker.beginEditing(item)
                guard let editor = find(NSTextField.self, in: picker, { $0.isEditable && !($0 is NSSearchField) }) else {
                    throw Failure.failed("name to \(name)")
                }
                try draw(picker, "-\(count)-\(name)")
                try require(!editor.isHiddenOrHasHiddenAncestor && editor.stringValue == item?.string("name") ?? "", "name to \(name)")
                try whole(picker, "\(name) among \(count)")
                picker.showError(hostError("manage.exists"))
                try draw(picker, "-\(count)-\(name)-again")
                try whole(picker, "\(name) again among \(count)")
                picker.cancelOperation(nil)
            }
        }
        // A long title yields to both the current-session label and the action.
        let longName = String(repeating: "project-", count: 16)
        let longItem: Payload = ["name":longName, "token":"long", "here":true, "front":true,
                                 "canManage":true, "landing":0]
        row.remote = RemoteList(["state":"known", "generation":1, "items":[longItem]])
        for inline in [false, true] {
            let view = inline ? workspace.pane.remotePicker(row) : workspace.remoteMenu(row)
            try draw(view, inline ? "-narrow" : "-long", size: inline ? NSSize(width: 440, height: 360) : nil)
            guard let list = find(NSTableView.self, in: view),
                  let cell = list.view(atColumn: 0, row: 0, makeIfNecessary: true),
                  let name = find(NSTextField.self, in: cell, { $0.stringValue == longName }),
                  let mark = find(NSTextField.self, in: cell, { $0.stringValue == label("remoteHere") }),
                  let rename = find(HostButton.self, in: cell) else { throw Failure.failed("long session name") }
            let action = rename.convert(rename.bounds, to: cell)
            let bezel = cell.convert(rename.alignmentRect(forFrame: rename.frame), from: rename.superview)
            let status = mark.convert(mark.bounds, to: cell)
            try require(name.frame.width > 0 && name.frame.width < name.intrinsicContentSize.width &&
                        name.lineBreakMode == .byTruncatingTail && status.width >= mark.intrinsicContentSize.width &&
                        cell.bounds.contains(status) && status.maxX <= bezel.minX &&
                        cell.bounds.contains(action) && cell.bounds.maxX - action.maxX <= 12,
                        "long session name, inline \(inline): \(name.frame), \(status), \(action) in \(cell.bounds)")
        }
        // The list can come in while it is open.
        let picker = try shown(["state":"unreadable", "generation":1, "items":[Payload]()], "-before")
        let low = picker.bounds.height
        row.remote = RemoteList(sessions(3))
        picker.update()
        try draw(picker, "-after")
        guard let table = find(NSTableView.self, in: picker), let scroll = table.enclosingScrollView else { throw Failure.failed("list that came in") }
        try require(picker.bounds.height > low && !scroll.isHidden && scroll.bounds.height >= table.rect(ofRow: 2).maxY, "three sessions in \(scroll.bounds.height)")
        try whole(picker, "a list that came in")
        log("The other sessions of a host are in sight in a popover")
        // The line below the sessions of a host may cut its own name but not what is known.
        let width = workspace.sidebar.view.frame.width
        workspace.split.splitView.setPosition(workspace.side.minimumThickness, ofDividerAt: 0)
        defer {
            workspace.split.splitView.setPosition(width, ofDividerAt: 0)
            workspace.updateSidebar()
        }
        let second = SessionRow(901, host: row.target)
        for state in ["notInstalled", "unreadable", "known"] {
            let section = Section(["host":"box", "name":"this-mac", "views":[row.id, second.id],
                                   "remote":["view":row.id, "state":state, "count":12] as Payload])
            workspace.sidebar.update([row, second], [section], current: row, showingHosts: false)
            workspace.window.layoutIfNeeded()
            guard let line = workspace.sidebar.others(of: row) else { throw Failure.failed("line of other sessions") }
            try require(workspace.sidebar.others(of: second) === line, "same host, different source")
            line.layoutSubtreeIfNeeded()
            let stops = line.subviews.compactMap { $0 as? NSButton }.filter { !$0.refusesFirstResponder }
            try require(stops.count == 1, "one stop for the keyboard, not \(stops.count)")
            guard let known = line as? NSButton ?? find(NSButton.self, in: line, { $0.title == section.others }) else {
                throw Failure.failed("what is known of other sessions")
            }
            try require(known.title.hasSuffix(section.others) && known.frame.width >= known.intrinsicContentSize.width,
                        "all of \(section.others) in \(line.frame.width)")
            if state == "notInstalled" { try capture(workspace, directory.appendingPathComponent("others-line.png")) }
        }
    }

    private static func editPassword(_ workspace: Workspace) throws -> (NSSecureTextField, NSText) {
        guard let row = workspace.current else { throw Failure.failed("login session") }
        let question: Payload = ["attempt":row.attempt, "ask":1, "kind":"password"]
        workspace.host.event?(["event":"ask", "view":row.id, "value":question])
        guard let editor = workspace.window.firstResponder as? NSText,
              let field = editor.delegate as? NSSecureTextField else { throw Failure.failed("password editor") }
        field.stringValue = "saved"
        editor.string = "editing"
        return (field, editor)
    }

    private static func checkBackgroundEvents(_ workspace: Workspace, _ row: SessionRow) throws {
        guard let other = workspace.rows.first(where: { $0 !== row }) else { throw Failure.failed("background row") }
        let upload: Payload = ["state":"failed", "token":42, "title":"File", "dismiss":label("close")]
        workspace.host.event?(["event":"upload", "view":other.id, "value":upload])
        try require(other.upload?.number("token") == 42 && row.upload == nil &&
                    workspace.pane.uploadPanel == nil, "background upload stays on its row")
        workspace.host.event?(["event":"upload", "view":other.id, "value":["state":"closed"]])
        try require(other.upload == nil, "background upload closed")
        workspace.report("storage", "layoutWrite")
        try require(workspace.feedback.superview === workspace.content.view &&
                    workspace.pane.feedback.superview == nil, "storage notice belongs to the window")
        workspace.feedback.dismiss()
    }

    private static func checkPasswordDismissal(_ workspace: Workspace, _ row: SessionRow) throws {
        let (draft, _) = try editPassword(workspace)
        let prompt = workspace.card
        workspace.connect()
        try require(workspace.hostsPage?.superview === workspace.content.view &&
                    workspace.content.view !== workspace.pane, "page belongs to the window")
        workspace.select(row)
        try require(workspace.card === prompt && draft.stringValue == "editing", "resume the same login")
        workspace.nextSession()
        try require(draft.stringValue.isEmpty, "switching discards the suspended draft")
        workspace.select(row)
        let (withdrawn, _) = try editPassword(workspace)
        workspace.connect()
        workspace.host.event?(["event":"dismiss", "view":row.id, "value":["attempt":row.attempt,"ask":1]])
        try require(withdrawn.stringValue.isEmpty && workspace.pane.card == nil, "withdraw a covered password")
        workspace.select(row)
        for switching in [true, false] {
            let (field, editor) = try editPassword(workspace)
            if switching { workspace.nextSession() }
            else { workspace.host.event?(["event":"dismiss", "view":row.id, "value":["attempt":row.attempt,"ask":1]]) }
            try require(field.stringValue.isEmpty && editor.string.isEmpty, "discard password")
            if switching { workspace.select(row) }
        }
        try require(workspace.pane.terminal.acceptsInput, "return from login")
    }

    private static func checkExitDuringClose(_ workspace: Workspace, _ home: URL, running: () -> Bool) throws {
        let host = workspace.host
        guard let previous = workspace.rows.last(where: { $0.hostID == nil }) else { throw Failure.failed("remaining session") }
        defer { workspace.cancelledQuit = nil }
        for confirming in [true, false] {
            workspace.newShell()
            try wait("extra shell") { workspace.current?.stage == "ready" && workspace.pane.terminal.image != nil }
            guard let row = workspace.current, row !== previous else { throw Failure.failed("close target") }
            var cancelled = false
            workspace.cancelledQuit = { cancelled = true }
            if confirming {
                let cat = try catCommand("closing running\n", in: home)
                workspace.pane.terminal.sendText?("test \"${PWD##*/}\" = test-cwd && " + cat, false)
                workspace.pane.terminal.sendKey?(36, 13, 0)
                try wait("busy shell", until: running)
                workspace.requestClose()
                try wait("confirm window close") { workspace.awaitingConfirmation }
            } else {
                // Deliver the exit on this UI turn, before the queued inspection result.
                workspace.requestClose()
                host.event?(["event":"exit","view":row.id])
            }
            var closed = false
            host.send(["op":"close","view":row.id]) { closed = $0.ok }
            try wait("exit during close") { closed }
            try require(cancelled && workspace.current === previous && workspace.pane.terminal.acceptsInput &&
                        !workspace.awaitingConfirmation, "exit releases confirmation")
        }
    }

    /// Whatever takes the question about a paste away, the terminal takes keys again.
    private static func checkPasteQuestion(_ workspace: Workspace, _ directory: URL, _ home: URL, text: () -> String) throws {
        guard let row = workspace.current else { throw Failure.failed("paste target") }
        workspace.pane.terminal.sendText?(try catCommand("reads lines\n", in: home), false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("reads lines") { text().contains("reads lines") }
        func key(_ code: UInt16, _ character: String) throws {
            let target = workspace.card?.window ?? workspace.window
            guard let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                               windowNumber: target.windowNumber, context: nil,
                                               characters: character, charactersIgnoringModifiers: character,
                                               isARepeat: false, keyCode: code) else { throw Failure.failed("key") }
            if target !== workspace.window && code == 36 {
                // An offscreen window never becomes key. Exercise AppKit's
                // actual default cell rather than dispatch to the key window.
                guard let cell = target.defaultButtonCell else { throw Failure.failed("default close button") }
                try require(cell.title == label("cancel"),"Return cancels")
                cell.performClick(nil)
            } else {
                try require(target.performKeyEquivalent(with:event),"key equivalent")
            }
            if target !== workspace.window {
                try wait("dismiss close sheet") { !workspace.awaitingConfirmation && workspace.window.attachedSheet == nil }
            }
        }
        func paste() { workspace.pane.terminal.sendText?("pasted one\npasted two\n", true) }
        func types(_ word: String) throws {
            workspace.pane.terminal.sendText?(word, false)
            workspace.pane.terminal.sendKey?(36, 13, 0)
            try wait(word) { text().contains(word) }
            try require(!text().contains("pasted"), "nothing pasted")
        }
        paste()
        try wait("paste asks") { workspace.asking }
        let confirmation = workspace.card
        workspace.host.activity(0, 0, covered:true)
        workspace.host.activity(4, 0)
        try require(workspace.asking && workspace.card === confirmation, "same paste question after uncovering")
        try capture(workspace, directory.appendingPathComponent("paste.png"))
        workspace.requestClose()
        try wait("close asks instead") { workspace.awaitingConfirmation }
        try require(workspace.card?.window?.sheetParent === workspace.window &&
                    workspace.pane.card == nil, "the close question belongs to the window")
        try capture(workspace, directory.appendingPathComponent("close.png"))
        // Return stays with Cancel where something would be lost.
        try key(36, "\r")
        try require(!workspace.asking && workspace.rows.contains(row), "return keeps the window")
        try firstInput(workspace, after:"closing the confirmation")
        try types("replaced")
        paste()
        workspace.requestClose()
        try wait("close asks first") { workspace.awaitingConfirmation }
        try key(53, "\u{1b}")
        try require(!workspace.asking && workspace.rows.contains(row), "escape keeps the window")
        try types("refused")
        // Hold the clipboard reply until after Escape and the next keystrokes.
        let terminal = workspace.pane.terminal
        guard let target = terminal.readTarget, let ticket = workspace.host.beginRead(target) else {
            throw Failure.failed("pending clipboard read")
        }
        workspace.requestClose()
        try wait("close while reading") { workspace.awaitingConfirmation }
        try key(53, "\u{1b}")
        try firstInput(workspace, after:"cancelling close during a paste")
        terminal.insertText("resumed", replacementRange:NSRange(location:NSNotFound, length:0))
        terminal.sendKey?(36, 13, 0)
        workspace.host.finishRead(target, ticket, .text("pasted one\npasted two\n"))
        try wait("typing after close cancellation") { text().contains("resumed") }
        try require(!workspace.asking && !text().contains("pasted"), "late paste question")
        paste()
        try wait("paste asks again") { workspace.asking }
        workspace.connect()
        workspace.select(row)
        try types("left")
        paste()
        try wait("paste asks at last") { workspace.asking }
        // The host takes a question back that nobody seems to see.
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("question taken back") { !workspace.asking }
        try firstInput(workspace, after:"withdrawing the paste question")
        paste()
        try wait("paste asks for good") { workspace.asking }
        workspace.respond(true)
        try wait("pasted") { text().contains("pasted one") && text().contains("pasted two") }
        workspace.pane.terminal.sendKey?(8, 99, 4)
        workspace.pane.terminal.sendText?("printf 'left %s\\n' cat", false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("shell again") { text().contains("left cat") }
        log("Paste question replaced, refused, taken back and answered")
    }

    /// A shell of this computer that ended can be started again in its place.
    private static func checkRestart(_ workspace: Workspace, _ directory: URL, _ home: URL, text: () -> String) throws {
        guard let row = workspace.current, row.hostID == nil else { throw Failure.failed("restart target") }
        let attempt = row.attempt
        workspace.pane.terminal.sendText?("printf 'last %s\\n' words; exit", false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("shell ended") { row.stage == "disconnected" && text().contains("last words") }
        func buttons(_ view: NSView) -> [NSButton] {
            (view as? NSButton).map { [$0] } ?? view.subviews.flatMap(buttons)
        }
        func restart() -> NSButton? {
            buttons(workspace.pane.feedback).first { $0.title == label("restart") && $0.isEnabled }
        }
        try require(!workspace.pane.terminal.acceptsInput && restart() != nil, "restart offered")
        try capture(workspace, directory.appendingPathComponent("restart.png"))
        restart()?.performClick(nil)
        try require(workspace.pane.terminal.image != nil, "last picture while it starts")
        try wait("started again") { row.stage == "ready" && row.attempt > attempt && workspace.pane.terminal.acceptsInput }
        try require(workspace.current === row && workspace.pane.feedback.superview == nil, "same session")
        workspace.pane.terminal.sendText?("printf 'next %s\\n' shell", false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("next shell") { text().contains("next shell") }
        try checkFailedRestart(workspace, home, text: text)
        log("Local shell ended and started again in its place")
    }

    /// Whatever became of it, the picture is that of the shell that is there.
    private static func checkFailedRestart(_ workspace: Workspace, _ folder: URL, text: () -> String) throws {
        guard let row = workspace.current else { throw Failure.failed("restart target") }
        func end() throws {
            workspace.pane.terminal.sendText?("exit", false)
            workspace.pane.terminal.sendKey?(36, 13, 0)
            try wait("ended again") { row.stage == "disconnected" }
        }
        func live(_ step: String) throws {
            try require(row.retained == nil && workspace.pane.terminal.presented != nil && !workspace.pane.terminal.acceptsInput, step)
        }
        try end()

        // One is on its way already, so the next is refused, and nothing but the answer tells.
        let host = workspace.host, deliver = host.event
        var held = [Payload]()
        host.event = { if $0.string("event") == "session" { held.append($0) } else { deliver?($0) } }
        host.send(["op":"restart", "view":row.id])
        workspace.reconnect()
        try require(row.retained != nil, "picture kept while it starts")
        try wait("refused") { row.openID == nil }
        try live("ended shell after a refused start")
        try require(row.detail == hostError("busy"), "why it was refused")
        host.event = deliver
        held.forEach { deliver?($0) }
        try wait("the one on its way") { row.stage == "ready" && workspace.pane.terminal.acceptsInput && workspace.pane.terminal.image != nil }
        workspace.pane.terminal.sendText?("printf 'other %s\\n' shell", false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("other shell") { text().contains("other shell") }
        try end()

        let home = folder.path, moved = home + ".moved"
        for switching in [false, true] {
            // It has no folder to start in.
            try FileManager.default.moveItem(atPath: home, toPath: moved)
            workspace.reconnect()
            let kept = row.retained != nil
            if switching { workspace.nextSession(); workspace.select(row) }
            let failed = Result { try wait("restart fails") { row.stage == "disconnected" && row.openID == nil } }
            try FileManager.default.moveItem(atPath: moved, toPath: home)
            try failed.get()
            try require(kept, "picture kept while it starts")
            try live("ended shell after a failed start")
            try require(row.detail == hostError("launch.start") && row.detail != hostError("connect"), "words of a local shell")
            try require(row.line == label("ended"), "its row")
            try wait("last picture") { workspace.pane.terminal.image != nil && text().contains("other shell") }
        }

        // The next one ends before it could be used.
        let attempt = row.attempt
        workspace.reconnect()
        try require(row.retained != nil, "picture kept")
        workspace.host.event?(["event":"session", "view":row.id,
                               "value":["attempt":attempt + 1, "stage":"disconnected", "phase":"ended"] as Payload])
        try require(row.attempt == attempt + 1, "next attempt")
        try live("shell that ended at once")
        try wait("usable after all") { row.stage == "ready" && workspace.pane.terminal.acceptsInput }
    }

    /// What a button of the strip shows of its state, and that the strip follows the theme by itself.
    private static func checkStrip(_ workspace: Workspace, _ button: NSButton, _ directory: URL) throws {
        let strip = workspace.pane.feedback, window = workspace.window, theme = window.appearance
        /// The light at a place in the button, from 0 to 1.
        func light(_ x: CGFloat, _ y: CGFloat) throws -> CGFloat {
            guard let picture = strip.bitmapImageRepForCachingDisplay(in: strip.bounds) else { throw Failure.failed("strip") }
            strip.cacheDisplay(in: strip.bounds, to: picture)
            let scale = CGFloat(picture.pixelsWide) / strip.bounds.width, area = button.frame
            guard let color = picture.colorAt(x: Int((area.minX + x) * scale), y: Int((strip.bounds.height - area.minY - y) * scale))?
                .usingColorSpace(.sRGB) else { throw Failure.failed("color") }
            return (color.redComponent + color.greenComponent + color.blueComponent) / 3
        }
        let middle = button.bounds.midX, face = try light(middle, 3)
        button.highlight(true)
        let pressed = try light(middle, 3)
        button.highlight(false)
        button.isEnabled = false
        let disabled = try light(middle, 3), faint = try contrast(button, in: strip)
        try capture(workspace, directory.appendingPathComponent("strip-disabled.png"))
        button.isEnabled = true
        try require(abs(pressed - face) > 0.05 && abs(disabled - face) > 0.03, "states of a button: \(face), \(pressed), \(disabled)")
        try require(try faint < contrast(button, in: strip) * 0.7, "words of a button that can't be pressed")
        // The ring of the keyboard focus goes around the shape, not around a box.
        guard let ring = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(button.bounds.width), pixelsHigh: Int(button.bounds.height),
                                          bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                          colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { throw Failure.failed("ring") }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: ring)
        button.drawFocusRingMask()
        NSGraphicsContext.restoreGraphicsState()
        try require(button.focusRingMaskBounds == button.bounds && ring.colorAt(x: 0, y: 0)?.alphaComponent == 0 &&
                    ring.colorAt(x: ring.pixelsWide / 2, y: ring.pixelsHigh / 2)?.alphaComponent == 1, "shape of the focus ring")
        let plain = try light(middle, 0.5), outlined = DisplayOptions.increasedContrast
        DisplayOptions.increasedContrast = { true }
        NSWorkspace.shared.notificationCenter.post(name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        let edge = try light(middle, 0.5)
        try capture(workspace, directory.appendingPathComponent("strip-outlined.png"))
        DisplayOptions.increasedContrast = outlined
        NSWorkspace.shared.notificationCenter.post(name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        try require(abs(edge - plain) > 0.3, "edge with more contrast: \(plain), \(edge)")
        // No picture comes that could tell of another theme.
        try require(workspace.pane.terminal.image == nil, "nothing drawn")
        for name in [NSAppearance.Name.darkAqua, .aqua] {
            window.appearance = NSAppearance(named: name)
            let dark = name == .darkAqua
            let pane = workspace.content.view.layer?.backgroundColor.flatMap(NSColor.init(cgColor:))?.usingColorSpace(.sRGB)?.greenComponent ?? 0.5
            try require(dark ? pane < 0.2 : pane > 0.8, "empty terminal in \(name.rawValue): \(pane)")
            let words = try contrast(button, in: strip)
            try require(try (light(2, 10) > 0.5) == dark && words >= 4.5, "strip in \(name.rawValue)")
            if dark { try capture(workspace, directory.appendingPathComponent("missing-host-dark.png")) }
        }
        window.appearance = theme
    }

    /// How well the words on a button stand out from it, from 1 to 21.
    private static func contrast(_ button: NSButton, in view: NSView) throws -> CGFloat {
        guard let picture = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { throw Failure.failed("button") }
        view.cacheDisplay(in: view.bounds, to: picture)
        let scale = CGFloat(picture.pixelsWide) / view.bounds.width, area = button.frame.insetBy(dx: 6, dy: 4)
        var low: CGFloat = 1, high: CGFloat = 0
        for x in Int(area.minX * scale)..<Int(area.maxX * scale) {
            for y in Int((view.bounds.height - area.maxY) * scale)..<Int((view.bounds.height - area.minY) * scale) {
                guard let color = picture.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                func linear(_ c: CGFloat) -> CGFloat { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
                let light = 0.2126 * linear(color.redComponent) + 0.7152 * linear(color.greenComponent) + 0.0722 * linear(color.blueComponent)
                low = min(low, light)
                high = max(high, light)
            }
        }
        return (high + 0.05) / (low + 0.05)
    }

    private static func checkKeyComparison(_ workspace: Workspace, _ row: SessionRow, _ directory: URL) throws {
        // A local shell has no record to clear. Hold its own snapshots until
        // the simulated notice has been dismissed, then deliver them in order.
        let host = workspace.host, deliver = host.event
        var held = [Payload]()
        host.event = { if $0.string("event") == "session" { held.append($0) } else { deliver?($0) } }
        let original = row.state
        func show(_ state: Payload) { deliver?(["event":"session", "view":row.id, "value":state]) }
        var changed = original
        changed["oldFingerprint"] = "old"
        changed["newFingerprint"] = "new"
        show(changed)
        defer {
            host.event = deliver
            show(original)
            held.forEach { deliver?($0) }
            workspace.select(row)
        }
        func button(_ key: String, in view: NSView?) throws -> NSButton {
            guard let view, let button = find(NSButton.self, in: view, { $0.title == label(key) && $0.isEnabled })
            else { throw Failure.failed(key) }
            return button
        }
        for action in ["cancel", "escape", "clear"] {
            try button("clearPin", in: workspace.pane.feedback).performClick(nil)
            guard let card = workspace.card else { throw Failure.failed("verify fingerprint") }
            let reason = find(NSTextField.self, in: card) { $0.stringValue.contains(hostError("changed")) }
            try require(!workspace.pane.terminal.acceptsInput && reason != nil, "fingerprint changed on a live terminal")
            if action == "escape" {
                guard let key = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                                windowNumber: workspace.window.windowNumber, context: nil,
                                                characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}",
                                                isARepeat: false, keyCode: 53) else { throw Failure.failed("escape") }
                _ = workspace.window.performKeyEquivalent(with: key)
            } else {
                try button(action, in: card).performClick(nil)
                if action == "clear" {
                    try wait("failed to clear") { !row.clearing && workspace.card != nil }
                    try button("ok", in: workspace.card).performClick(nil)
                }
            }
            try require(workspace.card == nil && workspace.pane.terminal.acceptsInput &&
                        workspace.window.firstResponder === workspace.pane.terminal, "terminal after \(action)")
            _ = try button("clearPin", in: workspace.pane.feedback)
        }
        // The picker can refresh with the same comparison before a clear reply.
        row.tmux = true
        var choosing = changed
        choosing["stage"] = "selecting"
        show(choosing)
        try button("clearPin", in: workspace.pane.feedback).performClick(nil)
        workspace.respond(true)
        guard let clearID = row.clearID else { throw Failure.failed("clear request") }
        choosing["remoteList"] = ["state":"known", "generation":2, "items":[Payload]()] as Payload
        show(choosing)
        try require(workspace.card is RemotePicker && row.clearing, "picker while clearing")
        host.deliver(["id":clearID, "status":"ok"])
        try require(!row.clearing && row.oldFingerprint == "old", "release clear without losing the current comparison")
        _ = try button("clearPin", in: workspace.pane.feedback)
        show(changed)
        row.tmux = false
        try button("clearPin", in: workspace.pane.feedback).performClick(nil)
        try capture(workspace, directory.appendingPathComponent("key-live.png"))
        changed["newFingerprint"] = "replacement"
        show(changed)
        try require(workspace.card == nil && row.newFingerprint == "replacement", "comparison replaced")
        try button("clearPin", in: workspace.pane.feedback).performClick(nil)
        show(original)
        try capture(workspace, directory.appendingPathComponent("key-retired.png"))
        try require(row.oldFingerprint.isEmpty && workspace.card == nil && workspace.pane.terminal.acceptsInput &&
                    workspace.pane.feedback.superview == nil, "retired comparison on a live terminal")
    }

    /// Hosts page local shells, protocol/Telnet/forward/login form fields, and save conflict comparison.
    /// The offer to sign in again waits behind the hosts page. Once it is gone, the terminal has the keyboard.
    private static func checkControlOffer(_ workspace: Workspace, _ row: SessionRow) throws {
        let notice = workspace.pane.feedback
        func offer() {
            workspace.host.event?(["event":"controlRequired", "view":row.id,
                                   "value":["attempt":row.attempt, "challenge":false] as Payload])
        }
        func button(_ key: String) throws -> HostButton {
            guard let found = find(HostButton.self, in: notice, { $0.title == label(key) }) else { throw Failure.failed(key) }
            return found
        }
        workspace.connect()
        offer()
        try require(row.control != nil && notice.superview == nil, "no offer over the hosts page")
        workspace.select(row)
        try require(notice.text == label("controlLogin") && workspace.window.firstResponder === workspace.pane.terminal,
                    "offer on return, keyboard in the terminal")
        try button("close").performClick(nil)
        try require(notice.superview == nil && workspace.window.firstResponder === workspace.pane.terminal, "offer closed")
        // The keyboard can also have been on the button.
        offer()
        let close = try button("close")
        try require(workspace.window.makeFirstResponder(close), "button reached")
        close.performClick(nil)
        try require(notice.superview == nil && workspace.window.firstResponder === workspace.pane.terminal,
                    "terminal after a button that is gone")
        row.resetControl()
    }

    private static func checkLocalClient(_ workspace: Workspace, _ home: URL, _ card: Payload) throws {
        try require(card["localSsh"] == nil && !card.string("localSshNotice").isEmpty &&
                    !workspace.launcher.hosts.launchable.contains(where: { $0.hostName == "far" }),
                    "a missing local client leaves only the explanation")
        let bin = home.appendingPathComponent("bin")
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        let client = bin.appendingPathComponent("ssh")
        let script = """
        #!/bin/sh
        printf 'client %s <%s> <%s>\\n' "$#" "$1" "$2"
        read -r line
        """
        try script.write(to: client, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: client.path)
        workspace.hostsPage?.reload()
        try wait("client found") { workspace.hostsPage?.configured.last?["localSsh"] as? Bool == true }
        let menu = workspace.launcher.menu()
        guard let index = menu.items.firstIndex(where: { $0.title == "far" }) else {
            throw Failure.failed("configured local ssh in the menu")
        }
        menu.performActionForItem(at: index)
        try wait("client login") {
            guard workspace.current?.state["localSsh"] as? Bool == true,
                  let frame = workspace.pane.terminal.shown?.frame, let raw = frame.text else { return false }
            return String(decoding: UnsafeBufferPointer(start: raw, count: frame.bytes), as: UTF8.self)
                .contains("client 2 <--> <far>")
        }
        guard let clientRow = workspace.current else { throw Failure.failed("client row") }
        try require(clientRow.fromConfig && clientRow.group == "far" && clientRow.title == "far",
                    "the client belongs to its host")
        if let files = workspace.files {
            files.setShown(true)
            try wait("local client file status") { files.list.status?.code == "files.localSsh" }
            files.body.layoutSubtreeIfNeeded()
            try require(files.list.location?.source == "localSsh" && files.list.rows.isEmpty &&
                        files.list.location?.path == nil && !files.search.isEnabled && !files.reload.isEnabled &&
                        find(HostButton.self, in: files.crumbs, { $0.title == "far" }) != nil,
                        "the local client does not offer local files")
            files.setShown(false)
        }
        workspace.pane.terminal.sendText?("exit", false)
        workspace.pane.terminal.sendKey?(36, 13, 0)
        try wait("client exits") { clientRow.stage == "disconnected" }
        try require(find(StripButton.self, in: workspace.pane.feedback, { $0.title == label("reconnect") }) != nil,
                    "offer to reconnect instead of launching a shell")
        workspace.closeCurrent()
        try wait("client tab closed") { !workspace.rows.contains(clientRow) }
        workspace.connect()
        try wait("configuration after local client") { workspace.hostsPage?.configured.count == 3 }
    }

    private static func checkHostsAndEditor(_ workspace: Workspace, _ directory: URL) throws {
        let host = workspace.host
        func call(_ body: Payload) throws -> Payload {
            var reply: Payload?
            try require(host.send(body) { reply = $0 } != nil, "host command")
            try wait("host command reply") { reply != nil }
            return reply!
        }
        func all<T: NSView>(_ root: NSView, as type: T.Type) -> [T] {
            var found = [T]()
            if let match = root as? T { found.append(match) }
            for child in root.subviews { found.append(contentsOf: all(child, as: type)) }
            return found
        }

        // Seed grouped SSH, mosh (with jump & forwards), and Telnet hosts to inspect cards & forms.
        let prod = try call([
            "op": "saveHost", "name": "Prod Bastion", "group": "Production",
            "address": "bastion.invalid", "user": "ops", "port": 22, "protocol": "ssh", "tmux": false,
            "password": "first"
        ])
        try require(prod.ok && prod.data["passwordSaved"] as? Bool == true, "seed prod host")
        let hop = try call(["op":"saveHost", "name":"Hop", "address":"hop.invalid", "port":22, "user":"ops", "tmux":false])
        try require(hop.ok, "seed jump host")
        let app = try call([
            "op": "saveHost", "name": "App Node", "group": "Production",
            "address": "app.invalid", "user": "deploy", "port": 2222, "protocol": "mosh",
            "jumpHostId": prod.data.string("id"), "jumpRevision": prod.data.string("revision"),
            "forwardPorts": "5173, 8080", "loginCommand": "cd /srv/app\nls -la", "tmux": false
        ])
        try require(app.ok, "seed mosh host")
        let router = try call([
            "op": "saveHost", "name": "Core Switch", "group": "Lab",
            "address": "switch.invalid", "port": 23, "protocol": "telnet",
            "telnetCharset": "GB18030", "telnetBackspace": "CTRL_H",
            "loginCommand": "show version", "tmux": false
        ])
        try require(router.ok && router.data.string("protocol") == "telnet" && router.data.string("auth") == "none",
                    "seed telnet host")

        workspace.window.setContentSize(NSSize(width: 1233, height: 680))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        workspace.connect()
        func hosts() throws -> HostsView {
            try wait("hosts page shells and cards") {
                guard let page = workspace.hostsPage else { return false }
                return !page.shells.isEmpty && (page.cards?.count ?? 0) >= 3
            }
            guard let page = workspace.hostsPage else { throw Failure.failed("hosts page") }
            return page
        }
        let firstPage = try hosts()
        let hostMenu = workspace.launcher.menu()
        try require(hostMenu.items.contains { $0.title == "Prod Bastion" } &&
                    hostMenu.items.last?.title == label("menuAllHosts"), "the first menu includes unvisited hosts")
        guard let back = find(NSButton.self,in:firstPage,{ $0.toolTip == label("back") }),
              let search = find(NSSearchField.self,in:firstPage),
              let escape = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:[],timestamp:0,
                  windowNumber:workspace.window.windowNumber,context:nil,characters:"\u{1b}",
                  charactersIgnoringModifiers:"\u{1b}",isARepeat:false,keyCode:53) else {
            throw Failure.failed("hosts navigation")
        }
        firstPage.layoutSubtreeIfNeeded()
        try require(back.image != nil && back.title.isEmpty && back.frame.maxX <= search.frame.minX,
                    "back arrow precedes search")
        try require(back.performKeyEquivalent(with:escape) && workspace.hostsPage == nil,"Escape returns from hosts")
        hostMenu.performActionForItem(at:hostMenu.items.count-1)
        let page = try hosts()
        guard let query = find(NSSearchField.self,in:page) else { throw Failure.failed("host search") }
        try require(query.currentEditor() != nil && query.currentEditor() === workspace.window.firstResponder,
                    "All Hosts focuses search")
        try require(page.shells.first?.isDefault == true && !(page.shells.first?.command.isEmpty ?? true),
                    "discovered local shell card")
        let lists = page.cards ?? []
        try require(lists.first?.string("group") == "Lab" && lists.contains { $0.string("group").isEmpty },
                    "a named group comes before the ungrouped hosts")
        try require(find(NSTextField.self,in:page,{ !$0.isHidden && $0.stringValue == label("ungrouped") }) != nil,
                    "ungrouped hosts have their own visible heading")
        try captureWindow(workspace, directory.appendingPathComponent("hosts-wide.png"))

        workspace.window.setContentSize(NSSize(width: 480, height: 680))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        try captureWindow(workspace, directory.appendingPathComponent("hosts-narrow.png"))
        guard let clip = query.enclosingScrollView?.contentView,
              let navigation = find(NSButton.self,in:page,{ $0.toolTip == label("back") }) else {
            throw Failure.failed("live host list")
        }
        query.stringValue = "i"
        page.controlTextDidChange(Notification(name:NSControl.textDidChangeNotification,object:query))
        try require(workspace.window.makeFirstResponder(navigation),"focus outside search")
        clip.scroll(to:NSPoint(x:0,y:60))
        let position = clip.bounds.origin
        let count = all(page, as:NSBox.self).count
        try require(count > 0 && position.y > 0,"scrolled host list")
        // No new reply can be delivered on this UI turn.
        page.refreshSource()
        try require(all(page, as:NSBox.self).count == count && page.statusText.isEmpty &&
                    workspace.window.firstResponder === navigation && clip.bounds.origin == position,
                    "a reload keeps the old list, focus and position")
        try wait("new list received") { !page.readingList }
        try require(query.stringValue == "i" && workspace.window.firstResponder === navigation &&
                    clip.bounds.origin == position,"host refresh preserves search, focus and scroll")
        hostMenu.performActionForItem(at:hostMenu.items.count-1)
        try require(query.stringValue.isEmpty && clip.bounds.origin == .zero &&
                    query.currentEditor() === workspace.window.firstResponder,
                    "All Hosts resets the filter and scroll position")
        workspace.window.setContentSize(NSSize(width: 1233, height: 740))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))

        // Stop the pending read so the previous snapshot is the only list on screen.
        page.edit(nil)
        page.reload()
        page.suspendRequests()
        let preview = all(page, as: NSBox.self)
        try require(!preview.isEmpty && preview.allSatisfy { all($0, as: NSButton.self).isEmpty },
                    "no actions on preview cards")
        try require(!all(page, as: HostButton.self).contains { $0.title == label("importHosts") },
                    "no import from a preview")
        page.resumeRequests()
        try wait("live host actions") {
            page.cards != nil && all(page, as: HostButton.self).contains { $0.menu != nil }
        }

        // Protocol switching & port linkage via shared moke_switched_port.
        page.edit(nil)
        guard let editor = page.editorView else { throw Failure.failed("editor view") }
        // Even the shortest menu must fill the same column as the other fields.
        let menus = all(editor, as: NSPopUpButton.self)
        guard let network = menus.first(where: { $0.accessibilityLabel() == label("networks") }),
              let auth = menus.first(where: { $0.accessibilityLabel() == label("authMethod") }) else {
            throw Failure.failed("host menus")
        }
        try wait("network and authentication columns") {
            workspace.window.contentView?.layoutSubtreeIfNeeded()
            let a = network.convert(network.bounds, to: editor)
            let b = auth.convert(auth.bounds, to: editor)
            return a.width > 0 && a.minX == b.minX && a.maxX == b.maxX
        }
        guard let connect = find(HostButton.self, in: page, { $0.title == label("saveConnect") }),
              let list = editor.enclosingScrollView else { throw Failure.failed("host editor footer") }
        let fixed = connect.convert(connect.bounds, to: page)
        try require(fixed.height > 0 && page.bounds.contains(fixed) && !fixed.intersects(list.frame),
                    "save and connect is visible before scrolling")
        let clipView = list.contentView
        clipView.scroll(to: NSPoint(x: 0, y: 120))
        try require(clipView.bounds.minY > 0 && connect.convert(connect.bounds, to: page) == fixed,
                    "the host actions stay put when fields scroll")
        clipView.scroll(to: .zero)
        let fields = all(editor, as: NSTextField.self)
        func field(_ key: String) throws -> NSTextField {
            guard let match = fields.first(where: { $0.accessibilityLabel() == label(key) }) else {
                throw Failure.failed("field \(key)")
            }
            return match
        }
        guard let proto = all(editor, as: NSSegmentedControl.self).first else { throw Failure.failed("protocol control") }
        let input = try field("address")
        guard let caption = fields.first(where: { !$0.isEditable && $0.stringValue == label("address") }) else {
            throw Failure.failed("address label")
        }
        func baseline(_ view: NSView) -> CGFloat {
            view.convert(view.bounds, to: nil).maxY - view.firstBaselineOffsetFromTop
        }
        try require(abs(baseline(input) - baseline(caption)) <= 1 &&
                    input.placeholderString != caption.stringValue, "host field alignment")
        let portField = try field("port")
        let userField = try field("user")
        try require(portField.stringValue == "22", "default ssh port")
        proto.selectedSegment = 2
        _ = proto.sendAction(proto.action, to: proto.target)
        try require(portField.stringValue == "23", "ssh to telnet port switch")
        try require(userField.superview?.isHidden == true || userField.isHiddenOrHasHiddenAncestor, "telnet hides username")
        try require(all(editor, as: NSTextField.self).contains { $0.stringValue == label("hostRoute") },
                    "Telnet shows only route controls")
        try captureWindow(workspace, directory.appendingPathComponent("editor-telnet.png"))
        proto.selectedSegment = 0
        _ = proto.sendAction(proto.action, to: proto.target)
        try require(portField.stringValue == "22", "telnet to ssh port switch")
        portField.stringValue = "2200"
        proto.selectedSegment = 2
        _ = proto.sendAction(proto.action, to: proto.target)
        try require(portField.stringValue == "2200", "custom port preserved")

        // An error goes when the field it is about changes, and stays while another one does.
        func enter(_ text: String, in field: NSTextField) {
            field.stringValue = text
            field.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: field))
        }
        func told(_ code: String) -> Bool {
            all(editor, as: NSTextField.self).contains { $0.stringValue == hostError(code) && !$0.isHiddenOrHasHiddenAncestor }
        }
        guard let submit = all(page, as: HostButton.self).first(where: { $0.title == label("save") }) else {
            throw Failure.failed("save button")
        }
        proto.selectedSegment = 0
        _ = proto.sendAction(proto.action, to: proto.target)
        for (code, wrong, right, other) in [("address", "", "node.invalid", userField), ("user", "", "ops", input),
                                            ("port", "0", "2222", input)] {
            let wanted = try field(code)
            for (field, text) in [(input, "node.invalid"), (userField, "ops"), (portField, "22"), (wanted, wrong)] { enter(text, in: field) }
            submit.performClick(nil)
            try require(told(code), "\(code) refused")
            if code == "port" { try captureWindow(workspace, directory.appendingPathComponent("editor-port.png")) }
            enter(other.stringValue + "x", in: other)
            try require(told(code), "\(code) still wrong")
            enter(right, in: wanted)
            try require(!told(code), "\(code) put right")
        }
        // It also goes with its field, but not while that is still there.
        func use(_ segment: Int) {
            proto.selectedSegment = segment
            _ = proto.sendAction(proto.action, to: proto.target)
        }
        enter("", in: userField)
        submit.performClick(nil)
        use(1)
        try require(told("user"), "user of a mosh host")
        use(2)
        try require(!told("user") && userField.isHiddenOrHasHiddenAncestor, "no user of a Telnet host")
        use(0)
        enter("ops", in: userField)

        // Verify Telnet hosts are excluded from jump candidates and mosh + jump shows hint.
        let popups = all(editor, as: NSPopUpButton.self)
        guard let jumpPopup = popups.first(where: { $0.accessibilityLabel() == label("jumpHost") }) else {
            throw Failure.failed("jump popup")
        }
        let jumpTitles = jumpPopup.itemTitles
        try require(!jumpTitles.contains(where: { $0.contains("Core Switch") }), "telnet excluded from jump hosts")
        proto.selectedSegment = 1
        _ = proto.sendAction(proto.action, to: proto.target)
        if let prodIdx = jumpTitles.firstIndex(where: { $0.contains("Prod Bastion") }) {
            jumpPopup.selectItem(at: prodIdx)
            _ = jumpPopup.sendAction(jumpPopup.action, to: jumpPopup.target)
        }
        let labels = all(editor, as: NSTextField.self)
        try require(labels.contains(where: { $0.stringValue == label("moshJump") && !$0.isHiddenOrHasHiddenAncestor }),
                    "mosh jump hint visible")
        try captureWindow(workspace, directory.appendingPathComponent("editor-mosh.png"))

        // What the host refuses stands below the form and stays by the same rule.
        func pick(_ menu: NSPopUpButton, _ index: Int) {
            menu.selectItem(at: index)
            _ = menu.sendAction(menu.action, to: menu.target)
        }
        guard let deleted = jumpPopup.itemTitles.firstIndex(where: { $0.contains("Hop") }) else { throw Failure.failed("jump host") }
        pick(jumpPopup, deleted)
        var removal = hop.data.reference
        removal["op"] = "deleteHost"
        try require(try call(removal).ok, "delete the jump host")
        submit.performClick(nil)
        try wait("jump host refused") { page.statusText == hostError("jumpMissing") }
        pick(auth, 2)
        pick(auth, 0)
        enter("2223", in: portField)
        try require(page.statusText == hostError("jumpMissing"), "jump host still wrong: \(page.statusText)")
        pick(jumpPopup, 0)
        try require(page.statusText.isEmpty, "jump host put right")

        // Verify editing a saved Telnet host succeeds (previously blocked as unsupported).
        guard let savedTelnet = page.cards?.first(where: { $0.string("id") == router.data.string("id") }) else {
            throw Failure.failed("saved telnet card")
        }
        page.edit(savedTelnet)
        guard let telnetEditor = page.editorView else { throw Failure.failed("telnet editor") }
        let telnetText = all(telnetEditor, as: NSTextView.self).first(where: { $0.accessibilityLabel() == label("loginCommand") })
        try require(telnetText?.string == "show version", "telnet loginCommand loaded")
        telnetText?.string = "show version\nshow interfaces"
        guard let saveBtn = all(page, as: HostButton.self).first(where: { $0.title == label("save") }) else {
            throw Failure.failed("save button")
        }
        saveBtn.performClick(nil)
        try wait("saved telnet edit") {
            page.editorView == nil &&
                page.cards?.first(where: { $0.string("id") == router.data.string("id") })?.string("loginCommand") == "show version\nshow interfaces"
        }

        // Verify save conflict comparison UI ("Refresh" -> "Keep Current Changes" and "Use Saved Details").
        guard let prodCard = page.cards?.first(where: { $0.string("id") == prod.data.string("id") }) else {
            throw Failure.failed("prod card")
        }
        page.edit(prodCard)
        guard let conflictEditor = page.editorView else { throw Failure.failed("conflict editor") }
        let conflictFields = all(conflictEditor, as: NSTextField.self)
        guard let nameField = conflictFields.first(where: { $0.accessibilityLabel() == label("hostName") }),
              let forwards = conflictFields.first(where: { $0.accessibilityLabel() == label("forwardPorts") }),
              let password = conflictFields.first(where: { $0 is NSSecureTextField }),
              let conflictSave = all(page, as: HostButton.self).first(where: { $0.title == label("save") }) else {
            throw Failure.failed("conflict controls")
        }
        // What was typed stays for the next attempt when a host is not saved.
        try require(password.placeholderString == label("passwordSaved"), "saved password")
        password.stringValue = "second"
        forwards.stringValue = "web"
        conflictSave.performClick(nil)
        try wait("ports refused") {
            conflictSave.isEnabled && all(page, as: NSTextField.self).contains { $0.stringValue == hostError("forwardPorts") }
        }
        try require(forwards.currentEditor() != nil, "focus refused port forwarding")
        try require(password.stringValue == "second" && password.isEnabled, "password kept after a refusal")
        enter("", in: forwards)
        try require(!all(page, as: NSTextField.self).contains { $0.stringValue == hostError("forwardPorts") }, "ports put right")
        // Edit the same host elsewhere to advance its revision, and clear its password there.
        var remoteEdit = prodCard.reference
        remoteEdit["op"] = "saveHost"
        remoteEdit["name"] = "Prod Bastion Remote"
        remoteEdit["group"] = "Core"
        remoteEdit["address"] = "bastion.invalid"
        remoteEdit["user"] = "ops"
        remoteEdit["port"] = 22
        remoteEdit["protocol"] = "ssh"
        remoteEdit["auth"] = "password"
        remoteEdit["tmux"] = false
        remoteEdit["password"] = ""
        let bumped = try call(remoteEdit)
        try require(bumped.ok, "bump revision")

        nameField.stringValue = "Prod Bastion Draft"
        conflictSave.performClick(nil)
        try wait("conflict warning and refresh") {
            !conflictSave.isEnabled &&
                all(conflictEditor, as: HostButton.self).contains(where: { $0.title == label("retry") })
        }
        guard let refreshBtn = all(conflictEditor, as: HostButton.self).first(where: { $0.title == label("retry") }) else {
            throw Failure.failed("conflict refresh button")
        }
        refreshBtn.performClick(nil)
        try wait("conflict comparison shown") {
            all(conflictEditor, as: HostButton.self).contains(where: { $0.title == label("keepDraft") }) &&
                all(conflictEditor, as: NSTextField.self).contains(where: { $0.stringValue.contains("Prod Bastion Remote") })
        }
        try require(!all(conflictEditor, as: NSTextField.self).contains { $0.stringValue.contains("ops@bastion.invalid") },
                    "omit unchanged address")
        try captureWindow(workspace, directory.appendingPathComponent("editor-conflict.png"))
        guard let keepBtn = all(conflictEditor, as: HostButton.self).first(where: { $0.title == label("keepDraft") }) else {
            throw Failure.failed("keep draft button")
        }
        keepBtn.performClick(nil)
        try require(conflictSave.isEnabled && nameField.stringValue == "Prod Bastion Draft" && password.stringValue == "second",
                    "keep draft preserves edits")
        try require(conflictFields.first(where: { $0.accessibilityLabel() == label("group") })?.stringValue == "Core",
                    "inherit latest group")
        try require(password.placeholderString == label("passwordOnConnect"), "password state of the latest record")
        conflictSave.performClick(nil)
        try wait("saved rebased draft") {
            page.editorView == nil &&
                page.cards?.first(where: { $0.string("id") == prod.data.string("id") })?.string("name") == "Prod Bastion Draft"
        }
        try require(page.cards?.first(where: { $0.string("id") == prod.data.string("id") })?["passwordSaved"] as? Bool == true &&
                    password.stringValue.isEmpty, "password saved with the draft")

        // Clean up seeded hosts so downstream checks see their original host list.
        for id in [app.data.string("id"), router.data.string("id"), prod.data.string("id")] {
            if let card = page.cards?.first(where: { $0.string("id") == id }) {
                var del = card.reference
                del["op"] = "deleteHost"
                _ = try call(del)
            }
        }
        workspace.window.setContentSize(NSSize(width: 1233, height: 564))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        log("Hosts local shells, protocol/Telnet/forward/login form and conflict comparison passed")
    }

    private static func captureWindow(_ workspace: Workspace, _ url: URL) throws {
        guard let view = workspace.window.contentView?.superview else { throw Failure.failed("window view") }
        view.layoutSubtreeIfNeeded()
        guard let picture = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { throw Failure.failed("window rep") }
        view.cacheDisplay(in: view.bounds, to: picture)
        guard let png = picture.representation(using: .png, properties: [:]) else { throw Failure.failed("png") }
        try png.write(to: url)
    }

    private static func draw(_ workspace: Workspace, pane: PaneView? = nil) throws -> NSBitmapImageRep {
        let terminal = (pane ?? workspace.pane).terminal
        guard let painter = GridPainter.shared, let f = terminal.image?.frame else { throw Failure.failed("frame") }
        let scale = workspace.window.backingScaleFactor
        let width = Int(terminal.bounds.width * scale)
        let height = Int(terminal.bounds.height * scale)
        let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: width, height: height, mipmapped: false)
        desc.usage = .shaderWrite
        desc.storageMode = .shared
        guard let texture = painter.device.makeTexture(descriptor: desc),
              let buffer = painter.encode(f, to: texture, grid: terminal.grid, scale: scale,
                                          focused: terminal.keyboardFocus, query: terminal.findQuery),
              let grid = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                                          bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                          colorSpaceName: .deviceRGB, bytesPerRow: 4 * width, bitsPerPixel: 32),
              let pixels = grid.bitmapData else { throw Failure.failed("offscreen") }
        buffer.commit()
        buffer.waitUntilCompleted()
        try require(buffer.status == .completed, "GPU")
        texture.getBytes(pixels, bytesPerRow: width * 4, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
        return grid
    }

    /// The color of the cursor and of the margin, as 0xRRGGBB.
    private static func colors(_ workspace: Workspace) throws -> (cursor: UInt32, edge: UInt32, margin: UInt32) {
        let grid = try draw(workspace)
        let terminal = workspace.pane.terminal
        guard let f = terminal.image?.frame, let pixels = grid.bitmapData else { throw Failure.failed("frame") }
        let scale = workspace.window.backingScaleFactor
        func pixel(_ x: CGFloat, _ y: CGFloat) -> UInt32 {
            let at = pixels + Int(y * scale) * grid.bytesPerRow + Int(x * scale) * 4
            return UInt32(at[0]) << 16 | UInt32(at[1]) << 8 | UInt32(at[2])
        }
        let metrics = terminal.grid
        let left = metrics.inset + CGFloat(f.x) * metrics.width
        let middle = metrics.inset + (CGFloat(f.y) + 0.5) * metrics.height
        return (pixel(left + metrics.width / 2, middle), pixel(left, middle), pixel(1, 1))
    }

    static func capture(_ workspace: Workspace, _ url: URL) throws {
        guard let view = workspace.window.contentView?.superview else { throw Failure.failed("frame") }
        view.layoutSubtreeIfNeeded()
        guard let picture = view.bitmapImageRepForCachingDisplay(in: view.bounds),
              let ctx = NSGraphicsContext(bitmapImageRep: picture) else { throw Failure.failed("offscreen") }
        let drag = workspace.paneDrag.overlay
        let tracking = drag.superview != nil
        if tracking { drag.isHidden = true }
        view.cacheDisplay(in: view.bounds, to: picture)
        if tracking { drag.isHidden = false }
        var local = [NSView]()
        for pane in workspace.panes where !pane.isHidden {
            let terminal = pane.terminal
            if terminal.image != nil {
                let grid = try draw(workspace, pane:pane)
                let area = terminal.convert(terminal.bounds, to: view)
                NSGraphicsContext.saveGraphicsState()
                NSGraphicsContext.current = ctx
                grid.draw(in:NSRect(x: area.minX, y: view.isFlipped ? view.bounds.height - area.maxY : area.minY,
                                    width: area.width, height: area.height))
                NSGraphicsContext.restoreGraphicsState()
            }
            local.append(contentsOf:pane.subviews.filter { $0 !== terminal })
        }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        let global = workspace.content.view.subviews.filter { !($0 is PaneView) }
        for overlay in local + global + (tracking ? [drag] : []) where !overlay.isHidden {
            if overlay is PaneTitle { continue }
            // A transparent button is backed by a separate compositing
            // layer. Its cached display would include the empty Metal view.
            if let button = overlay as? HostButton, let layer = button.layer {
                let box = button.convert(button.bounds, to:view)
                NSGraphicsContext.saveGraphicsState()
                ctx.cgContext.translateBy(x:box.minX, y:view.isFlipped ? view.bounds.height - box.maxY : box.minY)
                if button.isFlipped {
                    ctx.cgContext.translateBy(x:0,y:box.height)
                    ctx.cgContext.scaleBy(x:1,y:-1)
                }
                layer.render(in:ctx.cgContext)
                NSGraphicsContext.restoreGraphicsState()
                continue
            }
            if overlay is PaneDividers || overlay === drag {
                let box = overlay.convert(overlay.bounds, to:view)
                NSGraphicsContext.saveGraphicsState()
                ctx.cgContext.translateBy(x:box.minX,y:view.isFlipped ? view.bounds.height - box.maxY : box.minY)
                NSBezierPath(rect:overlay.bounds).addClip()
                overlay.effectiveAppearance.performAsCurrentDrawingAppearance {
                    overlay.draw(overlay.bounds)
                    if overlay === drag { drag.drawCheckPointer() }
                }
                NSGraphicsContext.restoreGraphicsState()
                continue
            }
            guard let layer = overlay.bitmapImageRepForCachingDisplay(in: overlay.bounds) else { continue }
            overlay.cacheDisplay(in: overlay.bounds, to: layer)
            let area = overlay.convert(overlay.bounds, to: view), round = overlay.layer?.cornerRadius ?? 0
            let place = NSRect(x: area.minX, y: view.isFlipped ? view.bounds.height - area.maxY : area.minY,
                               width: area.width, height: area.height)
            // The picture of a view has something behind its round corners. The window has not.
            NSGraphicsContext.saveGraphicsState()
            NSBezierPath(roundedRect: place, xRadius: round, yRadius: round).addClip()
            layer.draw(in: place)
            NSGraphicsContext.restoreGraphicsState()
        }
        if let sheet = workspace.card?.window, sheet.sheetParent === workspace.window,
           let root = sheet.contentView {
            root.layoutSubtreeIfNeeded()
            if let image = root.bitmapImageRepForCachingDisplay(in:root.bounds) {
                if let background = NSGraphicsContext(bitmapImageRep:image) {
                    NSGraphicsContext.saveGraphicsState()
                    NSGraphicsContext.current = background
                    root.effectiveAppearance.performAsCurrentDrawingAppearance {
                        NSColor.windowBackgroundColor.setFill()
                        root.bounds.fill()
                        root.displayIgnoringOpacity(root.bounds,in:background)
                    }
                    NSGraphicsContext.restoreGraphicsState()
                }
                var box = workspace.window.convertFromScreen(sheet.convertToScreen(root.convert(root.bounds,to:nil)))
                if !workspace.window.isVisible {
                    box.origin = NSPoint(x:view.bounds.midX-box.width/2,y:view.bounds.midY-box.height/2)
                }
                NSGraphicsContext.saveGraphicsState()
                NSBezierPath(roundedRect:box,xRadius:16,yRadius:16).addClip()
                image.draw(in:box)
                NSGraphicsContext.restoreGraphicsState()
            }
        }
        if let (area,image) = viewerImage {
            let box = area.convert(area.bounds,to:view)
            image.draw(in:NSRect(x:box.minX,y:view.isFlipped ? view.bounds.height-box.maxY : box.minY,
                                 width:box.width,height:box.height))
        }
        NSGraphicsContext.restoreGraphicsState()
        guard let png = picture.representation(using: .png, properties: [:]) else { throw Failure.failed("png") }
        try png.write(to: url)
    }
}
#endif
