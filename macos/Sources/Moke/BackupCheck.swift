// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit

extension Check {
    static func checkBackup(_ directory: URL) throws {
        let home = directory.appendingPathComponent("profile")
        try FileManager.default.createDirectory(at:home,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        guard let host = Host(isolatedHome: home.path) else { throw Failure.failed("host") }
        var applied = 0
        if ProcessInfo.processInfo.environment["MOKE_CHECK_DARK"] == "1" {
            NSApp.appearance = NSAppearance(named:.darkAqua)
        }
        let settings = Settings(host:host) { _ in applied += 1 }
        let panel = settings.backups
        settings.showBackups()
        try wait("backup loaded") { panel.action.isEmpty && !panel.status.isEmpty }
        guard let window = settings.window else { throw Failure.failed("settings window") }
        window.appearance = NSApp.appearance
        func focused(_ field: String) throws {
            guard let input = panel.fields[field] else { throw Failure.failed("input field") }
            try require(window.firstResponder === input || (input.currentEditor() != nil && window.firstResponder === input.currentEditor()),"first focus " + field)
        }
        func key(_ value: String, code: UInt16) throws {
            let event = NSEvent.keyEvent(with:.keyDown,location:.zero,modifierFlags:[],timestamp:0,
                                         windowNumber:window.windowNumber,context:nil,
                                         characters:value,charactersIgnoringModifiers:value,isARepeat:false,keyCode:code)!
            try require(window.performKeyEquivalent(with:event), "keyboard action \(code)")
        }
        func capture(_ name: String, end: Bool = false) throws {
            guard let view = settings.window?.contentView?.superview else { throw Failure.failed("view") }
            panel.fit()
            view.layoutSubtreeIfNeeded()
            if end, let doc = panel.body.scroll.documentView {
                doc.scrollToVisible(NSRect(x:0,y:doc.isFlipped ? doc.bounds.maxY-1 : 0,width:1,height:1))
            }
            view.layoutSubtreeIfNeeded()
            guard let picture = view.bitmapImageRepForCachingDisplay(in:view.bounds) else { throw Failure.failed("bitmap") }
            view.cacheDisplay(in:view.bounds,to:picture)
            guard let png = picture.representation(using:.png,properties:[:]) else { throw Failure.failed("png") }
            try png.write(to:directory.appendingPathComponent(name + ".png"))
        }
        func settled(_ name: String) throws {
            try wait(name) { panel.action.isEmpty }
        }
        func fill(_ key: String, _ text: String) throws {
            guard let input = panel.fields[key] else { throw Failure.failed(key) }
            input.stringValue = text
        }
        func restore(_ url: URL, _ pass: String, replace: Bool) throws {
            panel.read(url)
            try settled("file read")
            if !replace {
                try focused("passphrase")
                try fill("passphrase","incorrect")
                try key("\r",code:36)
                try settled("wrong password")
                try require(panel.current.string("error") == "WRONG_PASSWORD","unlock error")
                try focused("passphrase")
                let input = panel.fields["passphrase"]
                try require(input?.stringValue == "incorrect" && input?.currentEditor()?.selectedRange == NSRange(location:0,length:9),
                            "wrong password retained and selected")
                try capture("04-wrong")
            }
            try fill("passphrase",pass)
            try key("\r",code:36)
            try settled("unlock")
            try require(panel.plan["canApply"] as? Bool == true && panel.choices.count == 5,"initial plan")
            if replace {
                panel.mode.selectedSegment = 1
                _ = panel.mode.sendAction(panel.mode.action, to:panel.mode.target)
            } else {
                let row = panel.choices[1]
                if let parent = row.superview {
                    let point = NSPoint(x:row.frame.maxX - 18,y:row.frame.midY)
                    try require(row.hitTest(point) === row && row.focusRingMaskBounds.width > parent.bounds.width - 10,"whole-row choice")
                }
                row.performClick(nil)
                try require(row.state == .off,"unselected")
                row.performClick(nil)
            }
            try settled("latest selection")
            try require(panel.plan["categories"] as? [String] == ["hosts","keys","networks","fingerprints","settings"],"all selected")
            try capture(replace ? "07-replace" : "05-merge")
            if !replace { try capture("06-changes",end:true) }
            let before = applied
            panel.apply(panel.plan.number("preview"))
            try settled("apply")
            try wait("settings reloaded after restore") { applied > before }
            try require(panel.body.message.stringValue.isEmpty && panel.body.back.isHidden,"restore result")
            try capture(replace ? "08-result" : "06-result")
            panel.home()
            try settled("close document")
            try require(panel.token == 0,"released document")
        }
        try capture("01-empty")
        panel.form(connection:true)
        try focused("url")
        try capture("02-connect")
        try key("\r",code:36)
        try require(!panel.fields.isEmpty && panel.action.isEmpty,"invalid connection stays in place")
        try capture("02-required")
        let credentials = ["url":"invalid", "username":"sample","password":"secret",
                           "passphrase":"test password","confirm":"test password"]
        for (name,value) in credentials { try fill(name,value) }
        try key("\r",code:36)
        try settled("invalid URL")
        for (name,value) in credentials {
            try require(panel.fields[name]?.stringValue == value,"connection details retained")
        }
        let secrets = panel.fields.values.compactMap { $0 as? NSSecureTextField }
        try key("\u{1b}",code:53)
        try require(secrets.count == 3 && secrets.allSatisfy { $0.stringValue.isEmpty },"clear credentials on exit")
        try settled("leave connection")
        panel.form(connection:false)
        try focused("passphrase")
        try capture("03-export")
        try fill("passphrase","aaaaaaaa")
        try fill("confirm","bbbbbbbb")
        try key("\r",code:36)
        try require(panel.action.isEmpty && panel.token == 0,"password confirmation")
        try capture("03-mismatch")
        try key("\u{1b}",code:53)
        try settled("leave export")
        let source = directory.appendingPathComponent("input.mokesync")
        if FileManager.default.fileExists(atPath:source.path) {
            let password = try String(contentsOf:directory.appendingPathComponent("password.txt"),encoding:.utf8)
                .trimmingCharacters(in:.newlines)
            try restore(source,password,replace:false)
            try restore(source,password,replace:true)
            panel.form(connection:false)
            let output = directory.appendingPathComponent("export.mokesync")
            panel.testTarget = output
            try fill("passphrase","desktop-backup")
            try fill("confirm","desktop-backup")
            try key("\r",code:36)
            try settled("export completed")
            try require(FileManager.default.fileExists(atPath:output.path),"backup output")
            try require(panel.token == 0, "export released")
            try capture("09-saved")
        }
        var stopped = false
        host.stopped = { stopped = true }
        panel.leave()
        host.shutdown()
        try wait("stop") { stopped }
    }
}
#endif
