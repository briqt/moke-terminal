// Copyright (C) 2026 briqt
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

private final class Doorbell: @unchecked Sendable {
    let source = DispatchSource.makeUserDataAddSource(queue: .main)
}

private nonisolated func signalDesktop(_ context: UInt) {
    guard let pointer = UnsafeRawPointer(bitPattern: context) else { return }
    Unmanaged<Doorbell>.fromOpaque(pointer).takeUnretainedValue().source.add(data: 1)
}

@MainActor final class Host {
    private let bell = Doorbell()
    private var handle: OpaquePointer?
    private var nextID: UInt64 = 0
    private var completions = [UInt64: (Payload) -> Void]()
    private var buffer = [UInt8](repeating: 0, count: 4096)
    var event: ((Payload) -> Void)?
    var receive: ((Screen) -> Void)?
    var stopped: (() -> Void)?
    var failed: (() -> Void)?

    init?(isolatedHome: String? = nil) {
        let context = UInt(bitPattern: Unmanaged.passUnretained(bell).toOpaque())
        handle = moke_create(MOKE_ABI, signalDesktop, context, Locale.current.identifier, isolatedHome)
        guard handle != nil else { return nil }
        bell.source.setEventHandler { [weak self] in self?.drain() }
        bell.source.activate()
    }

    @discardableResult
    func send(_ body: Payload, completion: ((Payload) -> Void)? = nil) -> UInt64? {
        guard let handle, var data = try? JSONSerialization.data(withJSONObject: body) else { return nil }
        defer { data.resetBytes(in: data.startIndex..<data.endIndex) }
        nextID += 1
        let result = data.withUnsafeBytes {
            moke_command(handle, nextID, $0.bindMemory(to: UInt8.self).baseAddress, $0.count)
        }
        guard result == MOKE_OK else { failed?(); return nil }
        completions[nextID] = completion
        return nextID
    }
    func surface(_ focus: MokeFocus, _ size: MokeSize) {
        if let handle, moke_surface(handle, focus, size) != MOKE_OK { failed?() }
    }
    func key(_ focus: MokeFocus, _ key: UInt16, _ scalar: UInt32, _ modifiers: UInt8) {
        if let handle, moke_key(handle, focus, key, scalar, modifiers) < 0 { failed?() }
    }
    func text(_ focus: MokeFocus, _ value: String, paste: Bool) {
        guard let handle, !value.isEmpty else { return }
        var copy = value
        let result = copy.withUTF8 {
            moke_text(handle, focus, $0.baseAddress, $0.count, paste ? 1 : 0)
        }
        if result != MOKE_OK { failed?() }
    }
    func presented(_ binding: UInt64, _ serial: UInt64) {
        if let handle { moke_presented(handle, binding, serial) }
    }
    func cancel(_ id: UInt64) {
        if let handle { _ = moke_cancel(handle, id) }
    }
    func shutdown() { if let handle { moke_shutdown(handle) } }

    private func drain() {
        guard let handle else { return }
        while true {
            var length = 0
            let result = buffer.withUnsafeMutableBufferPointer { moke_poll(handle, $0.baseAddress, $0.count, &length) }
            if result == MOKE_EMPTY { break }
            if result == MOKE_MORE { buffer = [UInt8](repeating: 0, count: length); continue }
            guard result == MOKE_OK, let value = try? JSONSerialization.jsonObject(
                with: Data(buffer.prefix(length))) as? Payload else { failed?(); return }
            if value.string("event") == "stopped" {
                guard moke_destroy(handle) == MOKE_OK else { failed?(); return }
                self.handle = nil
                bell.source.cancel()
                completions.removeAll()
                stopped?()
                return
            }
            if let complete = completions.removeValue(forKey: value.number("id")) { complete(value) }
            else if value["event"] != nil { event?(value) }
        }
        if let screen = Screen(handle) { receive?(screen) }
    }
}
