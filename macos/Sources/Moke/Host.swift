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
    private var nextID: UInt64 = 0
    private var completions = [UInt64: (Payload) -> Void]()
    private var buffer = [UInt8](repeating: 0, count: 4096)
    var event: ((Payload) -> Void)?
    var receive: ((Screen) -> Void)?
    var stopped: (() -> Void)?
    var failed: (() -> Void)?

    init?(isolatedHome: String? = nil) {
        let bell = endpoint.bell
        bell.source.setEventHandler { [weak self] in self?.drain() }
        bell.source.activate()
        let context = UInt(bitPattern: Unmanaged.passUnretained(bell).toOpaque())
        endpoint.handle = moke_create(MOKE_ABI, signalDesktop, context, Locale.current.identifier, isolatedHome)
        guard handle != nil else { bell.source.cancel(); return nil }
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

    private func failClosed() {
        completions.removeAll()
        endpoint.abandon { [weak self] in self?.stopped?() }
        failed?()
    }

    private func drain() {
        guard let handle else { return }
        while true {
            var length = 0
            let result = buffer.withUnsafeMutableBufferPointer { moke_poll(handle, $0.baseAddress, $0.count, &length) }
            if result == MOKE_EMPTY { break }
            if result == MOKE_MORE { buffer = [UInt8](repeating: 0, count: length); continue }
            guard result == MOKE_OK, let value = try? JSONSerialization.jsonObject(
                with: Data(buffer.prefix(length))) as? Payload else { failClosed(); return }
            if value.string("event") == "stopped" {
                guard moke_destroy(handle) == MOKE_OK else { failClosed(); return }
                endpoint.handle = nil
                endpoint.bell.source.cancel()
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
