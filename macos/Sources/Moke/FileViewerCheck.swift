// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#if DEBUG
import AppKit
import WebKit

extension Check {
    static var viewerImage: (NSView,NSImage)?
    static func previewSamples(_ project:URL) throws {
        let markdown = """
        # Atlas

        用一份配置生成项目目录。支持按名称筛选，也可以只列出最近改动的文件。

        ## 快速开始

        ```sh
        atlas init
        atlas list --sort time
        ```

        ## 发布前检查

        - [x] 运行单元测试
        - [x] 更新使用说明
        - [ ] 验证离线安装

        | 选项 | 用途 |
        | --- | --- |
        | `--all` | 显示隐藏文件 |
        | `--sort` | 指定排序方式 |

        配置文件位于 `project.json`。
        """
        let code = """
        import { readFile } from "node:fs/promises";

        type Entry = {
          name: string;
          modified: number;
          hidden?: boolean;
        };

        // List the most recent visible files first.
        export function recent(
          entries: Entry[],
          limit = 12,
        ): Entry[] {
          return entries
            .filter(item => !item.hidden)
            .sort((a, b) => b.modified - a.modified)
            .slice(0, limit);
        }

        async function main() {
          const file = await readFile("project.json", "utf8");
          const entries: Entry[] = JSON.parse(file);
          for (const item of recent(entries)) {
            console.log(item.name);
          }
        }

        await main();
        """
        let html = """
        <!doctype html>
        <html lang="zh">
        <meta charset="utf-8">
        <title>Atlas</title>
        <style>
        body { color:#173942; background:#f9f8f2; margin:0; font:15px/1.65 system-ui }
        header { display:flex; padding:18px 22px; justify-content:space-between; align-items:center; border-bottom:1px solid #dadfd7 }
        b {font:700 21px Georgia;letter-spacing:1px}
        h1 {font-size:27px;line-height:1.18; margin:9px 0 15px}
        main {padding:24px 22px}
        small {color:#507269;letter-spacing:1px}
        svg { display:block;width:100%;height:auto;margin:24px 0 16px }
        footer { display:flex; justify-content:space-between }
        </style>
        <header><b>Atlas</b><small>沿岸手记　03</small></header>
        <main>
        <small>步行路线 · 初夏</small>
        <h1>从海湾走到灯塔</h1>
        海风从东边吹来。沿着石阶向上，转过最后一排松树，就能看见白色的灯塔。
        <svg viewBox="0 0 360 218" xmlns="http://www.w3.org/2000/svg">
        <rect width="360" height="218" fill="#d9e7df"/>
        <circle cx="273" cy="57" r="25" fill="#ed9963"/>
        <path fill="#8eb6aa" d="M0 100 Q70 60 130 105 T270 105 L360 82 V218 H0Z"/>
        <path fill="#4c8b89" d="M0 111 H360 V218 H0Z"/>
        <path fill="#21575a" d="M360 87 Q286 98 255 129 L190 148 V159 H360Z"/>
        <path fill="#173942" d="M0 87 L50 109 L78 144 L136 166 L198 218 H0Z"/>
        <path fill="#fff7e6" d="M114 179 L115 109 H245 L224 128Z" opacity=".13"/>
        <path fill="#fff9ec" d="M74 130 L80 64 H96 L102 130Z"/>
        <path fill="#b64632" d="M75 65 L88 53 L101 65Z M79 80 H97 L98 90 H78Z"/>
        <path stroke="#164245" stroke-width="4" d="M87 68V76 M88 111V126"/>
        <path stroke="#c2ddd4" stroke-width="2" d="M180 125h34 M146 141h26 M256 181h51 M219 196h33"/>
        </svg>
        <footer><span>北海岸步道</span><span id="distance"></span></footer>
        </main>
        <script>document.getElementById('distance').textContent='3.8 km · 约 1 小时'</script>
        </html>
        """
        let blocked = """
        <!doctype html><meta charset=utf-8>
        <p>Sample</p><img src="missing.png" alt="Photo">
        <script>
        const child = document.createElement('iframe');
        document.body.append(child);
        const off = name => [window, child.contentWindow].every(frame => {
            const property = Object.getOwnPropertyDescriptor(frame,name);
            return property && !property.configurable && !property.writable && frame[name] === undefined;
        });
        const safe = ['RTCPeerConnection','webkitRTCPeerConnection','RTCIceTransport','WebTransport'].every(off);
        document.body.dataset.ran = String(safe && typeof window.MokeBridge === 'undefined');
        </script>
        """
        try Data(blocked.utf8).write(to:project.appendingPathComponent("offline.html"))
        try FileManager.default.moveItem(at:project.appendingPathComponent("Package.swift"),to:project.appendingPathComponent("recent.ts"))
        for (name,text) in [("README.md",markdown),("recent.ts",code),("Preview.html",html),
                            ("project.json",String(repeating:"{\"name\":\"Atlas\",\"hidden\":false,\"id\":42},\n",count:22500))] {
            try Data(text.utf8).write(to:project.appendingPathComponent(name))
        }
    }

    static func checkViewer(_ w:Workspace,_ panel: FileInspector,options:Payload,
                            picture:(String)throws->Void) throws {
        let preview = panel.preview
        let split = w.split.splitView
        w.window.setFrame(NSRect(x:42,y:56,width:1370,height:795),display:false)
        w.window.contentView?.superview?.layoutSubtreeIfNeeded()
        func width(_ points:CGFloat) throws {
            split.setPosition(split.bounds.width-points-split.dividerThickness,ofDividerAt:1)
            split.layoutSubtreeIfNeeded()
            try wait("preview width") { abs(panel.width-points)<2 }
            w.arrangeFiles()
            w.window.contentView?.superview?.layoutSubtreeIfNeeded()
        }
        func show(_ file:String,_ label:String?,source:Bool = false) throws {
            guard let index = panel.list.indices[FileKey(file)] else { throw Failure.failed(file) }
            panel.focus()
            panel.table.selectRowIndexes([index+panel.list.offset],byExtendingSelection:false)
            let began = DispatchTime.now().uptimeNanoseconds
            if source { preview.togglePreview() }
            else { panel.send("preview",["key":FileKey(file).value]) }
            try wait("viewer "+file) { preview.viewer?.ready == true || preview.viewer?.failed == true }
            guard let viewer = preview.viewer, viewer.ready else { throw Failure.failed(file) }
            preview.layoutSubtreeIfNeeded()
            let mounted = DispatchTime.now().uptimeNanoseconds
            if !viewer.source.sandbox {
                var measured = false
                viewer.web.callAsyncJavaScript("""
                    await document.fonts.ready;
                    await new Promise(r => requestAnimationFrame(r));
                    return true;
                    """,arguments:[:],in:nil,in:.page) { result in
                    if case .success = result { measured = true }
                }
                try wait("line numbers") { measured }
            }
            var image:NSImage?, failure:String?
            viewer.web.takeSnapshot(with:nil) { img,err in image = img; failure = err?.localizedDescription }
            try wait("snapshot") { image != nil || failure != nil }
            let drawn = DispatchTime.now().uptimeNanoseconds
            guard let image else { throw Failure.failed(failure ?? "snapshot") }
            let ms = { (n:UInt64) in Double(n-began)/1e6 }
            print("viewer",file,source ? "source" : "preview",String(format:"ready %.1f drawn %.1f ms",ms(mounted),ms(drawn)),image.size)
            if let label {
                viewerImage = (viewer.web,image)
                defer { viewerImage = nil }
                try picture(label)
            }
        }
        func back() throws {
            preview.backToList()
            try wait("return to files") { !preview.isOpen && preview.viewer == nil }
        }
        try width(456)
        try show("README.md","01-markdown")
        var count:Payload?
        preview.viewer?.search("离线安装") { count = $0 }
        try wait("markdown result") { count != nil }
        try require(count?.number("total") == 1,"markdown match count")
        preview.viewer?.search("") { _ in }
        try show("README.md","02-source",source:true)
        var wrapped = false
        preview.viewer?.wrap(true)
        preview.viewer?.web.evaluateJavaScript("!!document.querySelector('.cm-lineWrapping')") { value,_ in wrapped = value as? Bool == true }
        try wait("wrap source") { wrapped }
        try back()
        try show("recent.ts","03-code")
        count = nil
        preview.viewer?.search("entries") { count = $0 }
        try wait("code search") { (count?.number("total") ?? 0) > 1 }
        try back()
        try show("Preview.html","04-html")
        try require(!preview.showingWarning,"self-contained HTML")
        try show("Preview.html","05-html-source",source:true)
        try back()
        var dark = options
        dark["theme"] = "dark"
        w.applySettings(dark)
        try wait("dark") { (w.pane.terminal.shown?.frame.background ?? 255) & 255 < 128 }
        try width(340)
        try show("README.md","06-narrow-dark")
        try back()
        try width(496)
        try show("recent.ts","07-code-dark")
        try back()
        try show("offline.html",nil)
        try wait("resource warning") { preview.showingWarning }
        if let web = preview.viewer?.web {
            var image: NSImage?
            web.takeSnapshot(with:nil) { result,_ in image = result }
            try wait("blocked snapshot") { image != nil }
            guard let image else { throw Failure.failed("snapshot") }
            viewerImage = (web,image)
            defer { viewerImage = nil }
            try picture("08-incomplete")
        }
        var isolated = false
        preview.viewer?.web.evaluateJavaScript("document.body.dataset.ran") { value,_ in isolated = value as? String == "true" }
        try wait("no bridge or peer connections in the page or blank subframes") { isolated }
        if let page = preview.viewer {
            page.webViewWebContentProcessDidTerminate(page.web)
            try require(preview.text?.string.hasPrefix("<!doctype html>") == true,"HTML fallback")
        }
        try back()
        try show("project.json",nil)
        try back()
        panel.setShown(false)
    }
}
#endif
