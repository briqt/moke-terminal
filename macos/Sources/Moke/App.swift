// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CoreServices

extension Bundle {
    // When launched through a link to the executable, Foundation may treat
    // the link's directory as the bundle. Keep resources and profile identity
    // with the app that actually contains the executable.
    static let moke: Bundle = {
        let main = Bundle.main
        guard let entry = main.executableURL else { return main }
        let executable = entry.resolvingSymlinksInPath()
        guard executable.path != entry.path else { return main }
        let folder = executable.deletingLastPathComponent()
        let contents = folder.deletingLastPathComponent()
        let root = contents.deletingLastPathComponent()
        guard folder.lastPathComponent == "MacOS", contents.lastPathComponent == "Contents",
              root.pathExtension == "app", let app = Bundle(url: root),
              app.executableURL?.resolvingSymlinksInPath().path == executable.path else { return main }
        return app
    }()
}

@main @MainActor final class App: NSObject, NSApplicationDelegate {
    private var workspace: Workspace?
    private var settings: Settings?
    private var terminating = false
    private var finished = false
    private var ready = false
    private var directories = [String]()

    static func main() {
        // A closed socket must surface as a write error, including while
        // the last pane drains. The PTY restores defaults before exec.
        signal(SIGPIPE, SIG_IGN)
        let application = NSApplication.shared
        if CommandLine.arguments.dropFirst().first == "--check" {
            #if DEBUG
            application.setActivationPolicy(.prohibited)
            Check.run()
            return
            #else
            exit(2)
            #endif
        }
        let paths = CommandLine.arguments.dropFirst().filter { !$0.hasPrefix("-psn_") }
        guard !paths.contains("") else {
            FileHandle.standardError.write(Data("Usage: Moke [directory ...]\n".utf8))
            exit(2)
        }
        let delegate = App()
        if !paths.isEmpty {
            let folders = paths.map { URL(fileURLWithPath: $0, isDirectory: true).absoluteURL }
            let bundle = Bundle.moke
            if let identifier = bundle.bundleIdentifier,
               NSRunningApplication.runningApplications(withBundleIdentifier: identifier).contains(where: {
                   $0.processIdentifier != getpid() && $0.bundleURL == bundle.bundleURL
               }) {
                // A direct executable launch bypassed Launch Services. Hand off once.
                let configuration = NSWorkspace.OpenConfiguration()
                configuration.createsNewApplicationInstance = false
                NSWorkspace.shared.open(folders, withApplicationAt: bundle.bundleURL, configuration: configuration) { _, error in
                    if error != nil { FileHandle.standardError.write(Data((label("openUnconfirmed") + "\n").utf8)) }
                    exit(error == nil ? 0 : 1)
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
                    FileHandle.standardError.write(Data((label("openUnconfirmed") + "\n").utf8))
                    exit(1)
                }
                dispatchMain()
            }
            delegate.directories = folders.map(\.path)
        }
        application.setActivationPolicy(.regular)
        application.delegate = delegate
        withExtendedLifetime(delegate) { application.run() }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.servicesProvider = self
        guard GridPainter.shared != nil, let host = Host() else { NSApp.terminate(nil); return }
        let controller = Workspace(host: host) { [weak self] in
            guard let self, !self.finished else { return }
            self.finished = true
            if self.terminating {
                self.terminating = false
                NSApp.reply(toApplicationShouldTerminate: true)
            } else { NSApp.terminate(nil) }
        }
        workspace = controller
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(powerOff),
            name: NSWorkspace.willPowerOffNotification, object: nil)
        controller.cancelledQuit = { [weak self, weak controller] in
            guard let self, self.terminating, controller?.closing != true else { return }
            controller?.resumeSession()
            self.terminating = false
            NSApp.reply(toApplicationShouldTerminate: false)
        }
        let settings = Settings(host: host) { [weak controller] in controller?.applySettings($0) }
        self.settings = settings
        controller.launcher.changeDefault = { [weak settings] in settings?.showDefault() }
        controller.launcher.setDefault = { [weak settings] in settings?.chooseDefault($0, name: $1) }
        NSApp.mainMenu = menu(controller)
        settings.load()
        settings.checkCrashNotice { [weak self, weak controller] id in
            guard let self, let controller, !self.terminating, !self.finished else { return }
            controller.window.makeKeyAndOrderFront(nil)
            self.ready = true
            controller.startWindow(directories: self.directories)
            self.directories.removeAll()
            guard let id else { return }
            controller.feedback.crash { [weak self] in
                self?.settings?.showAbout(reportID: id)
            }
        }
    }
    private func receive(_ urls: [URL]) -> Bool {
        guard !finished, !urls.isEmpty, urls.allSatisfy({ url in
            url.isFileURL && (url.host == nil || url.host == "" || url.host == "localhost") &&
                !url.path.utf8.contains(0) && url.path.hasPrefix("/")
        }) else { return false }
        let paths = urls.map(\.path)
        guard ready, let workspace else { directories.append(contentsOf: paths); return true }
        guard !workspace.closing else { return false }
        workspace.openDirectories(paths)
        workspace.window.makeKeyAndOrderFront(nil)
        NSApp.activate()
        return true
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        application.reply(toOpenOrPrint: receive(urls) ? .success : .failure)
    }

    @objc func openDirectory(_ board: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        guard let urls = board.readObjects(forClasses: [NSURL.self], options: options) as? [URL],
              receive(urls) else {
            error.pointee = label("openUnconfirmed") as NSString
            return
        }
    }

    @objc private func powerOff() {
        workspace?.sessionWillEnd()
        if terminating { workspace?.requestClose() }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !finished, let workspace else { return .terminateNow }
        let reply = workspace.terminationReply(NSAppleEventManager.shared().currentAppleEvent, pending: terminating)
        terminating = reply == .terminateLater
        return reply
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        workspace?.window.makeKeyAndOrderFront(nil)
        return false
    }

    @objc private func preferences() { settings?.showWindow(nil) }
    @objc private func about() { settings?.showAbout() }
    @objc func enlarge() { settings?.changeFont(by: 2) }
    @objc private func reduce() { settings?.changeFont(by: -2) }
    @objc private func restoreFont() { settings?.changeFont(by: 0) }
    @objc private func closeCurrent() {
        guard let key = NSApp.keyWindow else { return }
        if key === workspace?.window { workspace?.closeCurrent() }
        else { key.performClose(nil) }
    }

    private func menu(_ owner: Workspace) -> NSMenu {
        let main = NSMenu()
        func section(_ key: String) -> NSMenu {
            let item = NSMenuItem()
            main.addItem(item)
            let m = NSMenu(title: label(key))
            item.submenu = m
            return m
        }
        func add(_ menu: NSMenu, _ key: String, _ action: Selector, _ shortcut: String,
                 _ target: AnyObject? = nil, _ modifiers: NSEvent.ModifierFlags = .command) {
            let item = menu.addItem(withTitle: label(key), action: action, keyEquivalent: shortcut)
            item.keyEquivalentModifierMask = modifiers
            item.target = target
        }
        let app = section("app")
        add(app,"prefs.aboutApp",#selector(about),"",self)
        app.addItem(.separator())
        add(app,"prefs.settings",#selector(preferences),",",self)
        app.addItem(.separator())
        add(app,"hide",#selector(NSApplication.hide(_:)),"h",NSApp)
        add(app,"quit",#selector(NSApplication.terminate(_:)),"q",NSApp)
        let file = section("file")
        add(file,"new",#selector(Workspace.newShell),"t",owner,[.command,.shift])
        add(file,"hosts",#selector(Workspace.connect),"h",owner,[.command,.shift])
        file.addItem(.separator())
        add(file,"close",#selector(closeCurrent),"w",self)
        let edit = section("edit")
        add(edit,"cut",#selector(NSText.cut(_:)),"x")
        add(edit,"copy",#selector(NSText.copy(_:)),"c")
        add(edit,"paste",#selector(NSText.paste(_:)),"v")
        add(edit,"all",#selector(NSText.selectAll(_:)),"a")
        edit.addItem(.separator())
        add(edit,"find",#selector(Workspace.showFind),"f",owner)
        let view = section("view")
        add(view,"prefs.larger",#selector(enlarge),"+",self)
        add(view,"prefs.smaller",#selector(reduce),"-",self)
        add(view,"prefs.actual",#selector(restoreFont),"0",self)
        view.addItem(.separator())
        add(view,"sidebar",#selector(Workspace.toggleSidebar),"b",owner,[.command,.shift])
        add(view,"full",#selector(NSWindow.toggleFullScreen(_:)),"f",owner.window,[.command,.control])
        if Workspace.splits {
            let item = NSMenuItem()
            main.addItem(item)
            item.submenu = owner.paneMenu()
        }
        let windows = section("window")
        add(windows,"minimize",#selector(NSWindow.performMiniaturize(_:)),"m")
        add(windows,"next",#selector(Workspace.nextSession),"\t",owner,.control)
        add(windows,"nextWaiting",#selector(Workspace.nextWaiting),"j",owner,[.command,.shift])
        add(windows,"previous",#selector(Workspace.previousSession),"\t",owner,[.control,.shift])
        add(windows,"focusSessions",#selector(Workspace.focusSessions),"\u{f709}",owner,.command)
        NSApp.windowsMenu = windows
        return main
    }
}

extension Workspace {
    // The workspace notification and the reason on a quit event are independent signals.
    func terminationReply(_ event: NSAppleEventDescriptor?, pending: Bool) -> NSApplication.TerminateReply {
        if let event, event.eventID == kAEQuitApplication,
           let reason = event.paramDescriptor(forKeyword: kAEQuitReason) {
            let code = reason.descriptorType == typeEnumerated ? reason.enumCodeValue : reason.typeCodeValue
            if [kAEShutDown, kAERestart, kAEReallyLogOut, kAELogOut].contains(code) {
                sessionWillEnd()
            }
        }
        if endingSession {
            requestClose()
        } else if !pending {
            guard canRequestQuit else { return .terminateCancel }
            requestClose(quitting: true)
        }
        // Repeated requests share the single reply sent when the host stops.
        return .terminateLater
    }
}
