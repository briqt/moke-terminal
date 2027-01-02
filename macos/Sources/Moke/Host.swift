// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

typealias Payload = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func number(_ key: String) -> UInt64 { (self[key] as? NSNumber)?.uint64Value ?? 0 }
    func string(_ key: String) -> String { self[key] as? String ?? "" }
    var ok: Bool { string("status") == "ok" }
    var data: Payload { self["data"] as? Payload ?? [:] }
}

func nativeAnswer(_ question: Payload, _ query: (UnsafePointer<UInt8>?, Int, UnsafeMutablePointer<UInt8>?, Int, UnsafeMutablePointer<Int>?) -> Int32) -> Payload {
    guard let bytes = try? JSONSerialization.data(withJSONObject: question) else { return [:] }
    return bytes.withUnsafeBytes { input in
        var output = [UInt8](repeating: 0, count: 4096)
        var size = 0
        func ask() -> Int32 {
            output.withUnsafeMutableBufferPointer {
                query(input.bindMemory(to: UInt8.self).baseAddress, input.count, $0.baseAddress, $0.count, &size)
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

private final class Doorbell: @unchecked Sendable {
    let source = DispatchSource.makeUserDataAddSource(queue: .main)
    var profile: Profile?
    deinit { profile?.cleanup() }
}

private nonisolated func signalDesktop(_ context: UInt) {
    guard let pointer = UnsafeRawPointer(bitPattern: context) else { return }
    Unmanaged<Doorbell>.fromOpaque(pointer).takeUnretainedValue().source.add(data: 1)
}

// A normal close drains first. If the consumer goes away instead, transfer
// the handle and its wake target together to the queue that joins the worker.
private final class Endpoint {
    let bell = Doorbell()
    var handle: OpaquePointer?

    func abandon(_ finished: (@MainActor @Sendable () -> Void)? = nil) {
        guard let handle else { return }
        self.handle = nil
        let address = UInt(bitPattern: handle)
        let target = bell
        target.source.cancel()
        DispatchQueue.global(qos: .utility).async {
            withExtendedLifetime(target) {
                _ = moke_abandon(OpaquePointer(bitPattern: address))
            }
            if let finished { DispatchQueue.main.async { finished() } }
        }
    }
    deinit { abandon() }
}

@MainActor final class Host {
    private let endpoint = Endpoint()
    private var handle: OpaquePointer? { endpoint.handle }
    private var exchanges = [UInt64: URLSession]()
    static let backupRefresh = Notification.Name("BackupRefresh")
    private var nextID: UInt64 = 0
    // Bindings are monotonic across the entire host, including restored tabs.
    private var lastBinding: UInt64 = 0
    let programCopy = ProgramCopy()
    func nextBinding() -> UInt64 {
        lastBinding += 1
        return lastBinding
    }

    private var completions = [UInt64: (Payload) -> Void]()
    private var buffer = [UInt8](repeating: 0, count: 4096)
    var event: ((Payload) -> Void)?
    var fileEvent: ((Data) -> Void)?
    var receive: ((Screen) -> Void)?
    var stopped: (() -> Void)?
    var failed: (() -> Void)?

    init?(isolatedHome: String? = nil, testKey: Data? = nil) {
        let bell = endpoint.bell
        bell.source.setEventHandler { [weak self] in self?.drain() }
        bell.source.activate()
        let context = UInt(bitPattern: Unmanaged.passUnretained(bell).toOpaque())
        guard let profile = Profile(isolated: isolatedHome) else { bell.source.cancel(); return nil }
        bell.profile = profile
        let build = isolatedHome == nil ? Self.buildInfo() : MokeBuild()
        #if DEBUG
        var key = testKey ?? Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        guard key.count == 32 else { bell.source.cancel(); return nil }
        defer { key.resetBytes(in: key.startIndex..<key.endIndex) }
        endpoint.handle = key.withUnsafeBytes {
            moke_create(MOKE_ABI, signalDesktop, context, Locale.current.identifier, profile.home, profile.data,
                        nil, $0.bindMemory(to: UInt8.self).baseAddress, build)
        }
        #else
        endpoint.handle = moke_create(MOKE_ABI, signalDesktop, context, Locale.current.identifier, nil,
                                      profile.data, unlockProfile, nil, build)
        #endif
        guard handle != nil else { bell.source.cancel(); return nil }
    }

    private static func buildInfo() -> MokeBuild {
        let info = Bundle.moke.infoDictionary
        let code = UInt64(info?["CFBundleVersion"] as? String ?? "") ?? 0
        let version = (info?["MokeReleaseVersion"] as? String ?? "")
            .split(whereSeparator: { !$0.isNumber }).compactMap { UInt16($0) } + [0, 0, 0, 0]
        let os = ProcessInfo.processInfo.operatingSystemVersion
        return MokeBuild(code: code, version: (version[0], version[1], version[2], version[3]),
                         os: (UInt16(clamping: os.majorVersion), UInt16(clamping: os.minorVersion),
                              UInt16(clamping: os.patchVersion)))
    }

    @discardableResult
    func send(_ body: Payload, completion: ((Payload) -> Void)? = nil) -> UInt64? {
        guard let handle, var data = try? JSONSerialization.data(withJSONObject: body) else { return nil }
        defer { data.resetBytes(in: data.startIndex..<data.endIndex) }
        nextID += 1
        let result = data.withUnsafeBytes {
            moke_command(handle, nextID, $0.bindMemory(to: UInt8.self).baseAddress, $0.count)
        }
        guard result == MOKE_OK else { return nil }
        completions[nextID] = completion
        return nextID
    }
    private func check(_ result: Int32) {
        if result < 0 && result != MOKE_BUSY { failed?() }
    }
    private var appearanceRetry: Task<Void, Never>?
    func appearance(dark: Bool, high: Bool) {
        appearanceRetry?.cancel()
        guard let handle else { return }
        let result = moke_appearance(handle, dark ? 1 : 0, high ? 1 : 0)
        if result == MOKE_BUSY {
            appearanceRetry = Task { [weak self] in
                do { try await Task.sleep(for: .milliseconds(30)) } catch { return }
                self?.appearance(dark: dark, high: high)
            }
        } else { check(result) }
    }
    func beginRead(_ focus:MokeFocus) -> UInt64? {
        guard let handle else { return nil }
        nextID += 1
        return moke_begin_read(handle,focus,nextID) == MOKE_OK ? nextID : nil
    }
    func finishRead(_ focus:MokeFocus, _ id:UInt64, _ offer: TerminalOffer?) {
        guard let handle else { return }
        var bytes: Data
        let kind: UInt8
        switch offer {
        case .picture(let data): picture(focus,data,read:id); return
        case .text(let text): kind = 1; bytes = Data(text.utf8)
        case .files(let paths): kind = 2; bytes = (try? JSONSerialization.data(withJSONObject:paths)) ?? Data()
        case nil: kind = 0; bytes = Data()
        }
        defer { bytes.resetBytes(in:bytes.startIndex..<bytes.endIndex) }
        bytes.withUnsafeBytes { check(moke_finish_read(handle,id,kind,$0.bindMemory(to:UInt8.self).baseAddress,$0.count)) }
    }
    func picture(_ focus: MokeFocus, _ data: Data, read:UInt64 = 0) {
        guard let handle else { return }
        let token = UInt(bitPattern:Unmanaged.passRetained(Picture(data)).toOpaque())
        check(moke_picture(handle,focus,read,token,encodePicture,releasePicture))
    }
    func composing(_ focus: MokeFocus, _ on: Bool) {
        if let handle { check(moke_composing(handle,focus,on ? 1 : 0)) }
    }
    func activity(_ window: UInt64, _ sequence: UInt64, covered: Bool = false) {
        if let handle { check(moke_activity(handle, window, sequence, covered ? 1 : 0, pasteboardVersion)) }
    }
    func surface(_ focus: MokeFocus, _ size: MokeSize, select: Bool = false) -> Int32? {
        guard let handle else { return nil }
        var result = moke_surface(handle, focus, size)
        if result == MOKE_OK && select { result = moke_current(handle, focus) }
        check(result)
        return result
    }
    func withdraw(_ focus: MokeFocus) {
        guard let handle else { return }
        let result = moke_withdraw(handle, focus)
        if result == MOKE_BUSY {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.016) { [weak self] in self?.withdraw(focus) }
        } else { check(result) }
    }
    func pointer(_ focus: MokeFocus, _ serial: UInt64, _ event: MokePointer) {
        if let handle { check(moke_pointer(handle, focus, serial, event)) }
    }
    func key(_ focus: MokeFocus, _ key: UInt16, _ scalar: UInt32, _ modifiers: UInt8) {
        if let handle { check(moke_key(handle, focus, key, scalar, modifiers)) }
    }
    @discardableResult
    func text(_ focus: MokeFocus, _ value: String, paste: Bool) -> Bool {
        guard let handle, !value.isEmpty else { return false }
        var copy = value
        let result = copy.withUTF8 {
            moke_text(handle, focus, $0.baseAddress, $0.count, paste ? 1 : 0)
        }
        check(result)
        return result == MOKE_OK
    }
    func presented(_ binding: UInt64, _ serial: UInt64) {
        if let handle { moke_presented(handle, binding, serial) }
    }
    func cancel(_ id: UInt64) {
        if let handle { _ = moke_cancel(handle, id) }
    }
    func sessionEnding(_ ending: Bool) { if let handle { moke_session_ending(handle,ending ? 1 : 0) } }
    func shutdown() {
        stopExchanges()
        if let handle { moke_shutdown(handle) }
    }

    private func stopExchanges() {
        exchanges.values.forEach { $0.invalidateAndCancel() }
        exchanges.removeAll()
    }

    private func failClosed() {
        stopExchanges()
        completions.removeAll()
        endpoint.abandon { [weak self] in self?.stopped?() }
        failed?()
    }

    private func drain() {
        guard let handle else { return }
        // Each picture follows its session event. Collect first, then
        // apply all pending identity changes before displaying any of them.
        var screens = [Screen]()
        while let screen = Screen(handle) { screens.append(screen) }
        while true {
            var length = 0
            let result = buffer.withUnsafeMutableBufferPointer { moke_poll(handle, $0.baseAddress, $0.count, &length) }
            if result == MOKE_EMPTY { break }
            if result == MOKE_MORE { buffer = [UInt8](repeating: 0, count: length); continue }
            if result == MOKE_FILE_EVENT {
                fileEvent?(Data(buffer.prefix(length)))
                continue
            }
            guard result == MOKE_OK, let value = try? JSONSerialization.jsonObject(
                with: Data(buffer.prefix(length))) as? Payload else { failClosed(); return }
            if value.string("event") == "stopped" {
                guard moke_destroy(handle) == MOKE_OK else { failClosed(); return }
                stopExchanges()
                endpoint.handle = nil
                endpoint.bell.source.cancel()
                completions.removeAll()
                stopped?()
                return
            }
            deliver(value)
        }
        for screen in screens { receive?(screen) }
    }

    func deliver(_ value: Payload) {
        switch value.string("event") {
        case "backupHttp":
            if let info = value["value"] as? Payload { exchange(info.number("request")) }
            return
        case "backupHttpCancel":
            if let info = value["value"] as? Payload {
                exchanges.removeValue(forKey: info.number("request"))?.invalidateAndCancel()
            }
            return
        case "backupRefresh":
            NotificationCenter.default.post(name: Self.backupRefresh, object: self)
        default: break
        }
        if let complete = completions.removeValue(forKey: value.number("id")) { complete(value) }
        else if value["event"] != nil { event?(value) }
    }
}

#if DEBUG
extension Host {
    static func checkOwnership(home: String) throws {
        try Check.require(Host(isolatedHome: "relative") == nil, "invalid home rejected")
        weak var target: Doorbell?
        do {
            guard let early = Host(isolatedHome: home) else { throw Check.Failure.failed("early host") }
            target = early.endpoint.bell
            try Check.require(Host(isolatedHome: home) == nil, "reject second host")
            early.send(["op": "hosts"])
        }
        try Check.wait("abandoned signal target") { target == nil }
        guard let broken = Host(isolatedHome: home), let handle = broken.handle else {
            throw Check.Failure.failed("reclaim host")
        }
        try Check.require(moke_destroy(handle) != MOKE_OK, "reject early destroy")
        var stopped = false
        broken.stopped = { stopped = true }
        broken.failClosed()
        try withExtendedLifetime(broken) {
            try Check.wait("failed drain") { stopped }
        }
    }
}
#endif

extension Host {
    /// The host owns the content until the preview closes. Copy the bytes
    /// before giving any work to a background decoder. No handle escapes.
    func fileContent(_ id:UInt64, view:UInt64, copy:Bool = false)->(Data,Bool)? {
        guard let handle, id != 0 else { return nil }
        var length = 0, path:UInt8 = 0
        let status = moke_file_bytes(handle,view,id,copy ? 1 : 0,nil,0,&length,&path)
        guard status == MOKE_MORE || status == MOKE_OK else { return nil }
        var data = Data(count:length)
        let code = data.withUnsafeMutableBytes { bytes in
            moke_file_bytes(handle,view,id,copy ? 1 : 0,bytes.bindMemory(to:UInt8.self).baseAddress,
                            bytes.count,&length,&path)
        }
        guard code == MOKE_OK && data.count == length else { return nil }
        return (data,path != 0)
    }
}

extension Host {
    private func exchange(_ id: UInt64) {
        guard let handle else { return }
        func bytes(_ part: UInt32) -> Data? {
            var count = 0
            let first = moke_backup_bytes(handle, id, part, nil, 0, &count)
            guard first == MOKE_MORE || first == MOKE_OK else { return nil }
            var data = Data(count: count)
            let result = data.withUnsafeMutableBytes {
                moke_backup_bytes(handle, id, part, $0.bindMemory(to: UInt8.self).baseAddress, $0.count, &count)
            }
            return result == MOKE_OK && data.count == count ? data : nil
        }
        guard var spec = bytes(0) else { return }
        defer { spec.resetBytes(in: spec.indices) }
        guard let body = bytes(1) else { return }
        exchanges[id] = BackupHTTP.start(spec, body: body) { [weak self] metadata, result in
            guard let self, exchanges.removeValue(forKey: id) != nil else { return }
            reply(id, metadata, result)
        }
        if exchanges[id] == nil { reply(id, BackupHTTP.failure(), Data()) }
    }

    private func reply(_ id: UInt64, _ metadata: Data, _ body: Data) {
        guard let handle else { return }
        let result = metadata.withUnsafeBytes { info in
            body.withUnsafeBytes { bytes in
                moke_backup_reply(handle, id, info.bindMemory(to: UInt8.self).baseAddress, info.count,
                                  bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
            }
        }
        if result != MOKE_OK && metadata.count > 65536 {
            reply(id, BackupHTTP.failure(), Data())
        }
    }
}
