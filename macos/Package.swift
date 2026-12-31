// swift-tools-version: 6.0
// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import PackageDescription

let package = Package(
    name: "Moke",
    platforms: [.macOS(.v15)],
    targets: [
        .systemLibrary(name: "CMoke"),
        .executableTarget(name: "Moke", dependencies: ["CMoke"],
                          linkerSettings: [.linkedLibrary("moke_desktop"), .linkedLibrary("resolv"),
                                           .linkedFramework("Security"), .linkedFramework("SystemConfiguration")])
    ])
