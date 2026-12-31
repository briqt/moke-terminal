// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

@MainActor final class HostDraft {
    var base: Payload?
    var blocked = false
    var wasTelnet = false

    init(_ entry: Payload?) {
        base = entry
    }

    func review(_ values: Payload, _ latest: Payload?, _ cancel: Bool) -> Payload? {
        var input: Payload = ["base": base ?? [:], "draft": values, "cancel": cancel,
                              "chinese": Bundle.main.preferredLocalizations.first?.hasPrefix("zh") == true]
        input["latest"] = latest
        guard let data = try? JSONSerialization.data(withJSONObject: input) else { return nil }
        return data.withUnsafeBytes { bytes -> Payload? in
            guard let result = moke_host_edit(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
            else { return nil }
            defer { moke_host_edit_release(result) }
            return try? JSONSerialization.jsonObject(with: Data(bytes: result, count: strlen(result))) as? Payload
        }
    }
}
