// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation

/// The row label may be lossy. Keys and native paths are compared as
/// bytes, including names with canonically equivalent Unicode spellings.
struct FileKey: Hashable, Sendable {
    let bytes: Data
    init(_ text: String) { bytes = Data(text.utf8) }
    init?(raw: Any?) {
        if let text = raw as? String { bytes = Data(text.utf8) }
        else if let raw = raw as? [UInt8] { bytes = Data(raw) }
        else { return nil }
    }
    var value: Any {
        if let text = String(data: bytes, encoding: .utf8) { return text }
        return Array(bytes)
    }
    var display: String { String(decoding: bytes, as: UTF8.self) }
}

struct FileSegment: Sendable {
    let title:String
    let path:FileKey
    init?(_ item:Payload) {
        guard let key = FileKey(raw:item["path"]) else { return nil }
        path = key
        title = item.string("title")
    }
}

struct FileLocation: Sendable {
    let revision: UInt64
    let source: String
    let host: String
    let home: String
    let path: FileKey?
    let following, atTerminal, writable, hasParent, showFollow, insertable: Bool
    let segments:[FileSegment]
    let short:String
    let hidden: Bool
    let sort: String
    let reverse: Bool
    let filter: String
    init(_ body: Payload) {
        revision = body.number("revision")
        source = body.string("source")
        host = body.string("host")
        home = body.string("home")
        path = FileKey(raw: (body["location"] as? Payload)?["path"])
        following = body["following"] as? Bool == true
        atTerminal = body["atTerminal"] as? Bool == true
        writable = body["writable"] as? Bool == true
        segments = (body["segments"] as? [Payload] ?? []).compactMap(FileSegment.init)
        short = body.string("short")
        hasParent = body["parent"] as? Bool == true
        showFollow = body["showFollow"] as? Bool == true
        insertable = body["insertable"] as? Bool == true
        hidden = body["hidden"] as? Bool == true
        sort = body.string("sort")
        reverse = body["reverse"] as? Bool == true
        filter = body.string("filter")
    }
}

final class FileEntry: Sendable {
    let key: FileKey
    let name: String
    let folder, image, hidden, link, offline, insertable: Bool
    let size: String
    let modified: Date?
    let mode: String?
    init?(_ raw: Payload) {
        guard let identity = FileKey(raw: raw["key"]) else { return nil }
        key = identity
        name = raw.string("name")
        let detail = raw["detail"] as? Payload
        folder = raw["directory"] as? Bool == true
        insertable = raw["insertable"] as? Bool == true
        image = raw.string("icon") == "image"
        hidden = raw["hidden"] as? Bool == true
        link = raw.string("type") == "link"
        offline = detail?["offline"] as? Bool == true
        size = detail?.string("sizeLabel") ?? ""
        modified = (detail?["modified"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) }
        mode = (detail?["mode"] as? NSNumber).map { String(format:"%04o", $0.intValue & 0o7777) }
    }
}

struct FileStatus: Sendable {
    let code, text, action, button: String
    init?(_ reason: Any?) {
        guard let reason = reason as? Payload, !reason.string("text").isEmpty else { return nil }
        code = reason.string("code")
        text = reason.string("text")
        let choice = reason["button"] as? Payload
        action = choice?.string("action") ?? ""
        button = choice?.string("label") ?? ""
    }
}

struct FileListing: Sendable {
    var revision: UInt64 = 0
    var location: FileLocation?
    var rows = [FileEntry]()
    var indices = [FileKey:Int]()
    var selected = Set<FileKey>()
    var complete = false
    private(set) var selectedRows = IndexSet()

    // Map keys on the decoding queue. A restored selection may arrive in
    // many blocks and the table only needs the resulting ranges.
    mutating func indexSelection() {
        if selected.count == rows.count {
            selectedRows = IndexSet(integersIn:offset..<(offset+rows.count))
        } else {
            selectedRows = IndexSet(selected.compactMap { key in indices[key].map { $0 + offset } })
        }
    }
    var status: FileStatus?
    var error: FileStatus?
    var anchor: (FileKey, Int)?
    var disconnected: Bool { status?.code == "files.disconnected" }
    var unavailable: Bool { disconnected || location?.source == "localSsh" || location?.source == "telnet" }
    var offset: Int { !unavailable && location?.hasParent == true ? 1 : 0 }
    func entry(_ index: Int) -> FileEntry? {
        let i = index - offset
        return rows.indices.contains(i) ? rows[i] : nil
    }

    /// Insertion offsets refer to the final order. Merge a whole block in
    /// one pass, without shifting a large array once for every inserted row.
    mutating func apply(_ block: Payload) {
        if let all = block["all"] as? Bool {
            selected = all ? Set(rows.map(\.key)) : []
            return
        } else if let pairs = block["insert"] as? [[Any]] {
            var result = [FileEntry]()
            result.reserveCapacity(rows.count + pairs.count)
            var i = 0
            for pair in pairs {
                guard pair.count == 2, let at = pair[0] as? Int,
                      let raw = pair[1] as? Payload, let entry = FileEntry(raw) else { continue }
                while result.count < at && i < rows.count { result.append(rows[i]); i += 1 }
                result.append(entry)
            }
            result.append(contentsOf:rows[i...])
            rows = result
        } else if let updates = block["update"] as? [Payload] {
            for raw in updates {
                guard let entry = FileEntry(raw), let i = indices[entry.key] else { continue }
                rows[i] = entry
            }
            return
        } else if let removed = block["remove"] as? [Any] {
            let keys = Set(removed.compactMap { FileKey(raw:$0) })
            selected.subtract(keys)
            rows.removeAll { keys.contains($0.key) }
        } else if let values = block["keys"] as? [Any] {
            let keys = values.compactMap { FileKey(raw:$0) }
            if block["selected"] as? Bool == true { selected.formUnion(keys) }
            else { selected.subtract(keys) }
            return
        } else { return }
        reindex()
    }

    mutating func reindex() {
        indices.removeAll(keepingCapacity:true)
        indices.reserveCapacity(rows.count)
        for (i, item) in rows.enumerated() { indices[item.key] = i }
    }
}

// JSONSerialization creates an immutable tree. Only small control
// messages cross as dictionaries. Row batches stay on the file queue.
struct FileMessage: @unchecked Sendable {
    let value: Payload
    fileprivate init(_ body:Payload) { value = body }
}

enum FileUpdate: Sendable {
    case action(FileMessage)
    case listing(String,FileListing)
    case copy(UInt64,String)
    case notice(FileStatus)
}

/// Only the serial queue below accesses the decoder and its working set.
/// Immutable snapshots cross back to AppKit in event order.
final class FileFeed: @unchecked Sendable {
    private let queue = DispatchQueue(label:"file-listing",qos:.userInitiated)
    private var model = FileListing()
    private var pane: UInt64 = 0
    private var newest: UInt64 = 0
    private var order = [FileEntry]()
    private let receive: @MainActor @Sendable (UInt64,FileUpdate) -> Void

    init(receive: @escaping @MainActor @Sendable (UInt64,FileUpdate) -> Void) {
        self.receive = receive
    }

    // The host queues a command's acknowledgement before dispatching its
    // read. Process that boundary in order with the decoded file events.
    func afterPending(_ action: @MainActor @Sendable @escaping () -> Void) {
        queue.async { DispatchQueue.main.async(execute:action) }
    }

    func retire(_ snapshot: FileListing) {
        // Release the references to a large directory away from AppKit.
        // Wait until the current render has returned before dropping the
        // extra reference, even when the decoder is already idle.
        DispatchQueue.main.async { [queue] in
            queue.async { withExtendedLifetime(snapshot) {} }
        }
    }

    func submit(_ data: Data) {
        queue.async { [self] in
            guard let packet = try? JSONSerialization.jsonObject(with:data) as? Payload,
                  let body = packet["value"] as? Payload else { return }
            let view = packet.number("view")
            guard let update = consume(view,body) else { return }
            DispatchQueue.main.async { [receive] in receive(view,update) }
        }
    }

    private func consume(_ view: UInt64,_ body: Payload) -> FileUpdate? {
        let kind = body.string("kind")
        if kind == "native", body.string("operation") == "copy" {
            return .copy(body.number("request"),body.string("text"))
        }
        if kind == "notice", let reason = FileStatus(body["reason"]) { return .notice(reason) }
        switch kind {
        case "location","reset","rows","end","status","navigationError": break
        default: return .action(FileMessage(body))
        }
        guard view != 0 else { return nil }
        if pane != view {
            guard kind == "location" || kind == "reset" else { return nil }
            pane = view
            model = FileListing()
            newest = 0
            order.removeAll()
        }
        let revision = body.number("revision")
        guard revision == 0 || revision >= newest else { return nil }
        // A staged listing starts with a header and can arrive over
        // several turns. A click on the previous rows must keep their number.
        if revision != 0 {
            newest = revision
            if model.rows.isEmpty || kind == "reset" || kind == "end" ||
                kind == "navigationError" || kind == "status" {
                model.revision = revision
            }
        }
        switch kind {
        case "location":
            let next = FileLocation(body)
            if model.location?.path != next.path { model.error = nil; model.status = nil }
            model.location = next
        case "reset":
            model.complete = false
            model.rows.removeAll()
            model.indices.removeAll()
            model.selected.removeAll()
            model.anchor = nil
            model.status = nil
            order.removeAll()
        case "rows":
            guard let block = body["block"] as? Payload else { return nil }
            if let raw = block["order"] as? [Any] {
                if block.number("start") == 0 { order.removeAll(keepingCapacity: true) }
                guard order.count == Int(block.number("start")) else { return nil }
                for key in raw {
                    if let key = FileKey(raw:key), let i = model.indices[key] { order.append(model.rows[i]) }
                }
                guard order.count == model.rows.count else { return nil }
                model.rows = order
                model.reindex()
                order = []
            } else { model.apply(block) }
        case "end":
            model.complete = true
            model.error = nil
            model.anchor = nil
            if let anchor = body["anchor"] as? Payload, let key = FileKey(raw:anchor["key"]) {
                model.anchor = (key, (anchor["offset"] as? Int) ?? 0)
            }
        case "status": model.status = FileStatus(body["reason"])
        case "navigationError": model.error = FileStatus(body["reason"])
        default: return nil
        }
        if kind == "rows" || kind == "reset" { model.indexSelection() }
        return .listing(kind,model)
    }
}
