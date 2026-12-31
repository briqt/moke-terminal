// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation
import Security

// The storage worker calls this only on a read of existing ciphertext
// or after obtaining the exclusive commit lock for a new profile.
nonisolated func unlockProfile(_ create: UInt8, _ output: UnsafeMutablePointer<UInt8>?) -> Int32 {
    #if DEBUG
    return errSecInteractionNotAllowed
    #else
    guard let output, let service = Bundle.moke.bundleIdentifier else { return errSecParam }
    let match: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: service,
        kSecAttrAccount as String: "profile-v1",
        kSecAttrSynchronizable as String: false
    ]
    func read() -> OSStatus {
        var item: CFTypeRef?
        var query = match
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess else { return status }
        guard var data = item as? Data, data.count == 32 else { return errSecDecode }
        data.copyBytes(to: output, count: 32)
        data.resetBytes(in: data.startIndex..<data.endIndex)
        return errSecSuccess
    }
    let status = read()
    guard status == errSecItemNotFound && create != 0 else { return status }
    var key = Data(count: 32)
    defer { key.resetBytes(in: key.startIndex..<key.endIndex) }
    let generated = key.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }
    guard generated == errSecSuccess else { return generated }
    var attributes = match
    attributes[kSecValueData as String] = key
    let added = SecItemAdd(attributes as CFDictionary, nil)
    guard added == errSecSuccess || added == errSecDuplicateItem else { return added }
    return read()
    #endif
}

struct Profile {
    let home: String?
    let data: String
    #if DEBUG
    private let owned: URL?
    #endif

    init?(isolated: String?) {
        #if DEBUG
        if let isolated {
            guard isolated.hasPrefix("/") else { return nil }
            home = isolated
            data = URL(fileURLWithPath: isolated).appendingPathComponent("profile").path
            owned = nil
        } else {
            let temp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            do { try FileManager.default.createDirectory(at: temp, withIntermediateDirectories: false,
                                                          attributes: [.posixPermissions: 0o700]) }
            catch { return nil }
            home = temp.path
            data = temp.appendingPathComponent("profile").path
            owned = temp
        }
        #else
        guard isolated == nil, let id = Bundle.moke.bundleIdentifier,
              let parent = try? FileManager.default.url(for: .applicationSupportDirectory,
                in: .userDomainMask, appropriateFor: nil, create: true) else { return nil }
        home = nil
        data = parent.appendingPathComponent(id, isDirectory: true).path
        #endif
        // The worker checks ownership, permissions and links independently for
        // each store. An inaccessible profile must still allow a local shell.
        _ = mkdir(data, 0o700)
    }
    func cleanup() {
        #if DEBUG
        if let owned { try? FileManager.default.removeItem(at: owned) }
        #endif
    }
}
