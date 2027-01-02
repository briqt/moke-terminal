// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

extension FileKey {
    init?(url:URL) {
        guard url.isFileURL, let data = url.withUnsafeFileSystemRepresentation({ path in
            path.map { Data(bytes:$0,count:strlen($0)) }
        }), data.first == 47 else { return nil }
        bytes = data
    }
    var url:URL? {
        guard bytes.first == 47, !bytes.contains(0) else { return nil }
        return (bytes + [0]).withUnsafeBytes { raw in
            URL(fileURLWithFileSystemRepresentation:raw.bindMemory(to:CChar.self).baseAddress!,
                isDirectory:false,relativeTo:nil)
        }
    }
}

extension FileInspector {
    // Native completions cannot be dropped when the command queue fills.
    // Only retry a message the host did not accept.
    func reply(_ fields:Payload, view:UInt64) {
        guard let owner, !owner.closing else { return }
        var body = fields
        body["op"] = "files"
        body["view"] = view
        if owner.host.send(body) == nil {
            if let data = try? JSONSerialization.data(withJSONObject:body), data.count > 1_048_576 {
                if fields.string("action") == "nativeReply" {
                    native.complete(fields.number("request"),view:view,["status":"cancelled"])
                }
                owner.feedback.show(fileLabel("tooMany"))
                return
            }
            DispatchQueue.main.asyncAfter(deadline:.now()+0.03) { [weak self] in self?.reply(fields,view:view) }
        }
    }
    func showNotice(_ status:FileStatus) {
        let retry = status.action == "retry" && status.code.hasPrefix("files.records")
        if retry { transfers.canRetry = true }
        let button = retry ? StripButton(status.button) { [weak self] in self?.send("retryStorage") } : nil
        owner?.feedback.show(status.text,action:button)
    }
}

private enum TrashResult: Sendable {
    case moved, unavailable, cancelled, refused(String)
    var report:Payload {
        switch self {
        case .moved: return ["status":"moved"]
        case .unavailable: return ["status":"unavailable"]
        case .cancelled: return ["status":"cancelled"]
        case .refused(let code): return ["status":"refused","code":code]
        }
    }
    static func trash(_ url:URL)->Self {
        do {
            try FileManager.default.trashItem(at:url,resultingItemURL:nil)
            return .moved
        } catch {
            let e = error as NSError
            let cause = (e.userInfo[NSUnderlyingErrorKey] as? NSError) ?? e
            if cause.domain == NSPOSIXErrorDomain {
                switch Int32(cause.code) {
                case ENOTSUP, EOPNOTSUPP, ENOSYS, EXDEV: return .unavailable
                case ENOENT: return .refused("files.itemMissing")
                case EACCES, EPERM: return .refused("files.fileDenied")
                case EBUSY: return .refused("files.inUse")
                case EROFS: return .refused("files.readOnly")
                case ENOSPC: return .refused("files.full")
                default: break
                }
            }
            if let error = error as? CocoaError {
                switch error.code {
                case .userCancelled: return .cancelled
                case .featureUnsupported, .fileWriteUnsupportedScheme: return .unavailable
                case .fileNoSuchFile, .fileReadNoSuchFile: return .refused("files.itemMissing")
                case .fileWriteNoPermission, .fileReadNoPermission: return .refused("files.fileDenied")
                case .fileWriteVolumeReadOnly: return .refused("files.readOnly")
                case .fileWriteOutOfSpace: return .refused("files.full")
                default: break
                }
            }
            return .refused("files.deleteFailed")
        }
    }
}

@MainActor final class FileNative {
    private weak var panel: FileInspector?
    private var chooser: (id:UInt64,view:UInt64,panel:NSSavePanel)?
    private var opening = Set<UInt64>()
    #if DEBUG
    var isolated: ((UInt64, Payload)->Payload)?
    #endif

    func complete(_ id:UInt64,view:UInt64,_ result:Payload) {
        panel?.reply(["action":"nativeReply","request":id,"result":result],view:view)
    }

    func cancel(_ id:UInt64) {
        if id == chooser?.id { chooser?.panel.cancel(nil) }
        opening.remove(id)
        // A trash operation already handed to the system must still
        // report its result. The host verifies the original item.
    }
    func leave() {
        chooser?.panel.cancel(nil)
        opening.removeAll()
    }

    func run(_ value:Payload,view:UInt64,in panel:FileInspector) {
        guard let owner = panel.owner else { return }
        self.panel = panel
        let id = value.number("request"), operation = value.string("operation")
        guard id != 0 else { return }
        let trash = operation == "trash"
        guard trash || (panel.visible && panel.current == view && owner.canOperate) else {
            complete(id,view:view,["status":"cancelled"])
            return
        }
        #if DEBUG
        if panel.isolatedCopy != nil, operation != "insert" {
            complete(id,view:view,isolated?(view,value) ?? ["status":"cancelled"])
            return
        }
        #endif
        switch operation {
        case "chooseSources","saveAs":
            choose(id,view:view,save:operation == "saveAs",name:value.string("name"),owner:owner)
        case "insert":
            let p = owner.pane
            let text = value.string("text")
            let allowed = panel.canInsert && p.focus.view == view &&
                panel.inputBinding == p.binding && panel.inputAttempt == p.focus.attempt &&
                !text.contains("\n") && !text.contains("\r")
            let ok = allowed && owner.host.text(p.focus,text,paste:false)
            if ok { p.focusTerminal() }
            complete(id,view:view,["status":ok ? "ok" : "cancelled"])
        case "trash":
            guard let url = FileKey(raw:value["path"])?.url else {
                complete(id,view:view,["status":"refused","code":"files.deleteFailed"])
                return
            }
            Task { [weak self] in
                let result = await Task.detached(priority:.userInitiated) { TrashResult.trash(url) }.value
                self?.complete(id,view:view,result.report)
            }
        case "open","launch","reveal":
            let url: URL?
            if operation == "launch" {
                if case let (data,true)? = owner.host.fileContent(value.number("token"),view:view,copy:true) {
                    url = FileKey(raw:Array(data))?.url
                } else { url = nil }
            } else { url = FileKey(raw:value["path"])?.url }
            guard let url else {
                complete(id,view:view,["status":"refused","code":"files.itemMissing"])
                return
            }
            if operation == "reveal" {
                NSWorkspace.shared.activateFileViewerSelecting([url])
                complete(id,view:view,["status":"ok"])
            } else {
                opening.insert(id)
                NSWorkspace.shared.open(url,configuration:.init()) { [weak self] _,error in
                    let ok = error == nil
                    Task { @MainActor [weak self] in
                        guard let self, self.opening.remove(id) != nil else { return }
                        self.complete(id,view:view,ok ? ["status":"ok"] : ["status":"refused","code":"files.localRead"])
                    }
                }
            }
        default: complete(id,view:view,["status":"cancelled"])
        }
    }
    private func choose(_ id:UInt64,view:UInt64,save:Bool,name:String,owner:Workspace) {
        guard chooser == nil, owner.window.attachedSheet == nil else {
            complete(id,view:view,["status":"cancelled"])
            return
        }
        let dialog: NSSavePanel
        if save {
            dialog = NSSavePanel()
            dialog.nameFieldStringValue = name
        } else {
            let open = NSOpenPanel()
            open.canChooseDirectories = false
            open.allowsMultipleSelection = true
            open.resolvesAliases = false
            dialog = open
        }
        chooser = (id,view,dialog)
        dialog.beginSheetModal(for:owner.window) { [weak self,weak dialog] response in
            guard let self, chooser?.id == id else { return }
            chooser = nil
            defer { panel?.sheets.next() }
            guard response == .OK, let dialog, panel?.current == view, panel?.visible == true else {
                complete(id,view:view,["status":"cancelled"])
                return
            }
            if let open = dialog as? NSOpenPanel {
                let paths = open.urls.compactMap { FileKey(url:$0)?.value }
                if !paths.isEmpty && paths.count == open.urls.count {
                    complete(id,view:view,["status":"sources","paths":paths])
                    return
                }
            } else if let url = dialog.url, let path = FileKey(url:url) {
                complete(id,view:view,["status":"destination","path":path.value])
                return
            }
            complete(id,view:view,["status":"cancelled"])
        }
    }
}
