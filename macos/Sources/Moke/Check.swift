// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit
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

    private static func exercise() throws {
        let args = CommandLine.arguments
        try require(args.count == 3 || args.count == 6, "output directory, optional port, user and fingerprint")
        let directory = URL(fileURLWithPath: args[2], isDirectory: true)
        let home = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: false,
                                                 attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: home) }
        guard let host = Host(isolatedHome: home.path), GridPainter.shared != nil else { throw Failure.failed("startup") }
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
        workspace.snapshot = { [weak host] screen in
            let f = screen.frame
            if let bytes = f.text { text = String(decoding: UnsafeBufferPointer(start: bytes, count: f.bytes), as: UTF8.self) }
            host?.presented(f.binding, f.serial)
        }
        workspace.newShell()
        try wait("local prompt") { workspace.current?.stage == "ready" && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard let original = workspace.current else { throw Failure.failed("initial view") }
        let input = workspace.terminal
        func command(_ line: String) {
            workspace.terminal.sendText?(line, false)
            workspace.terminal.sendKey?(36, 13, 0)
        }
        command("stty -echo; export PS1='~ %% '; clear; case $0 in -*) printf 'login %s\\n' ok;; esac")
        try wait("login mode") { text.contains("login ok") }
        let replacement = NSRange(location: NSNotFound, length: 0)
        input.setMarkedText("zhong", selectedRange: .init(location: 5, length: 0), replacementRange: replacement)
        try require(input.hasMarkedText() && input.markedRange().length == 5 && !text.contains("zhong"), "preedit")
        let rect = input.firstRect(forCharacterRange: input.selectedRange(), actualRange: nil)
        try require(rect.height > 0 && rect.origin.x.isFinite, "candidate position")
        input.unmarkText()
        input.sendText?("token=", false)
        input.setMarkedText("zhongwen", selectedRange: .init(location: 8, length: 0), replacementRange: replacement)
        input.insertText("中文", replacementRange: replacement)
        command("; printf '本机 · %s · ' \"$token\"; stty size")
        try wait("Chinese input") { text.contains("本机 · 中文 ·") }
        command("clear; printf '登录 Shell · %s\\n' \"$token\"; stty size; printf '\\033[36m%s\\033[0m\\n' '┌──────────────────────────────┐' '│  session 01       connected  │' '└──────────────────────────────┘'; printf 'rows %s\\n' ready")
        try wait("box drawing") { text.contains("rows ready") && text.contains("connected") }
        try capture(workspace, directory.appendingPathComponent("local.png"))
        input.setMarkedText("pending", selectedRange: .init(location: 7, length: 0), replacementRange: replacement)
        log("Login, marked text, commit and geometry passed")
        if args.count == 6 {
            guard let port = UInt16(args[3]), isatty(STDIN_FILENO) == 0, let password = readLine() else {
                throw Failure.failed("fixture")
            }
            var saved: Payload?
            host.send(["op":"saveHost", "address":IPv4Address.loopback.debugDescription, "port":Int(port), "user":args[4]]) { saved = $0 }
            try wait("create host") { saved != nil }
            guard let saved, saved.ok else { throw Failure.failed("host") }
            workspace.open(saved.data)
            for kind in ["trust","password"] {
                try wait(kind) { workspace.current?.prompt?.string("kind") == kind }
                guard let target = workspace.current, let prompt = target.prompt else { throw Failure.failed(kind) }
                if kind == "trust" { try require(prompt.string("fingerprint") == args[5], "unexpected fingerprint") }
                var answer: Payload = ["op":"answer","view":target.id,"attempt":prompt.number("attempt"),"ask":prompt.number("ask")]
                if kind == "trust" { answer["accept"] = true } else { answer["value"] = password }
                host.send(answer)
            }
        } else { workspace.newShell() }
        try wait("second ready") { workspace.current?.stage == "ready" && workspace.terminal.image != nil }
        try require(!input.hasMarkedText(), "switch must discard composition")
        input.insertText("leak", replacementRange: replacement)
        command("stty -echo; export PS1='$ '; clear; printf 'session %s\\n' 02; printf '远端 · %s\\n' ok")
        try wait("second output") { text.contains("session 02") && text.contains("远端 · ok") }
        try require(!text.contains("leak"), "late commit")
        try capture(workspace, directory.appendingPathComponent("second.png"))
        workspace.select(original)
        try wait("return to original") { workspace.terminal.image != nil }
        command("printf 'return %s\\n' \"$token\"")
        try wait("same process") { text.contains("return 中文") }
        try require(!text.contains("pending") && !text.contains("leak"), "abandoned composition")
        try capture(workspace, directory.appendingPathComponent("return.png"))
        workspace.window.setContentSize(NSSize(width: 640, height: 432))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        workspace.split.view.layoutSubtreeIfNeeded()
        workspace.terminal.updateSize()
        try wait("compact") { workspace.side.isCollapsed && (workspace.terminal.image?.frame.cols ?? 120) < 80 }
        try capture(workspace, directory.appendingPathComponent("compact.png"))
        workspace.window.setContentSize(NSSize(width: 1233, height: 564))
        workspace.windowDidResize(Notification(name: NSWindow.didResizeNotification))
        workspace.split.view.layoutSubtreeIfNeeded()
        workspace.terminal.updateSize()
        try wait("wide") { !workspace.side.isCollapsed && (workspace.terminal.image?.frame.cols ?? 0) >= 80 }
        log("Switch, late commit and return passed")
        command("sh -c 'printf \"foreground %s\\n\" running; exec cat'")
        try wait("foreground") { text.contains("foreground running") }
        workspace.closeCurrent()
        try wait("running asks") { workspace.awaitingConfirmation }
        workspace.respond(false)
        try require(workspace.rows.count == 2, "cancel close")
        workspace.terminal.sendKey?(8, 99, 4)
        command("printf 'interrupt %s\\n' ok")
        try wait("interrupt") { text.contains("interrupt ok") }
        log("Running asks, cancellation and Control-C passed")
        workspace.closeCurrent()
        try wait("idle closes") { workspace.rows.count == 1 }
        workspace.requestClose()
        if args.count == 6 {
            try wait("unknown asks") { workspace.awaitingConfirmation }
            workspace.respond(true)
        }
        try wait("stopped") { stopped }
        try require(!workspace.window.isVisible && !NSApp.isActive && errors.isEmpty, "invisible drain")
        log("Idle close, drain and destroy passed")
    }

    private static func capture(_ workspace: Workspace, _ url: URL) throws {
        guard let painter = GridPainter.shared, let f = workspace.terminal.image?.frame,
              let view = workspace.window.contentView?.superview else { throw Failure.failed("frame") }
        view.layoutSubtreeIfNeeded()
        let terminal = workspace.terminal
        let scale = workspace.window.backingScaleFactor
        let width = Int(terminal.bounds.width * scale)
        let height = Int(terminal.bounds.height * scale)
        let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: width, height: height, mipmapped: false)
        desc.usage = .shaderWrite
        desc.storageMode = .shared
        guard let texture = painter.device.makeTexture(descriptor: desc),
              let buffer = painter.encode(f, to: texture, grid: terminal.grid, scale: scale),
              let grid = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                                          bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                          colorSpaceName: .deviceRGB, bytesPerRow: 4 * width, bitsPerPixel: 32),
              let pixels = grid.bitmapData, let picture = view.bitmapImageRepForCachingDisplay(in: view.bounds),
              let ctx = NSGraphicsContext(bitmapImageRep: picture) else { throw Failure.failed("offscreen") }
        buffer.commit()
        buffer.waitUntilCompleted()
        try require(buffer.status == .completed, "GPU")
        texture.getBytes(pixels, bytesPerRow: width * 4, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
        view.cacheDisplay(in: view.bounds, to: picture)
        let area = terminal.convert(terminal.bounds, to: view)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        let dest = NSRect(x: area.minX, y: view.isFlipped ? view.bounds.height - area.maxY : area.minY,
                          width: area.width, height: area.height)
        grid.draw(in: dest)
        NSGraphicsContext.restoreGraphicsState()
        guard let png = picture.representation(using: .png, properties: [:]) else { throw Failure.failed("png") }
        try png.write(to: url)
    }
}
#endif
