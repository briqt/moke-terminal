// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

/// The measured frame used for both admission and display. Reserve the
/// same strip for each row. The top one can extend into the toolbar.
struct PaneLayout {
    static let strip: CGFloat = 26
    let height: CGFloat
    let scale: CGFloat
    let grid: GridMetrics
    private let query: Payload
    private var measuredBounds = [Int]()
    var frames: [UInt64: NSRect] = [:]
    var dividers: [NSRect] = []

    init(tree: Payload, size: NSSize, scale: CGFloat, grid: GridMetrics, includeCovered: Bool = false, fullScreen: Bool = false) {
        self.scale = scale
        self.height = size.height
        self.grid = grid
        func px(_ n: CGFloat) -> Int { Int((n * scale).rounded()) }
        query = ["bounds":[0, 0, px(size.width), px(size.height)],
                 "strip":fullScreen ? 0 : px(Self.strip), "includeCovered":includeCovered,
                 "cell":[px(grid.width),px(grid.height)], "scale":scale,
                 "chrome":[px(2 * grid.inset), px(2 * grid.inset + Self.strip)], "tree":tree]
        read(ask(["ask":"geometry"]))
    }

    func ask(_ fields: Payload) -> Payload {
        nativeAnswer(query.merging(fields) { _, value in value }, moke_layout)
    }

    func rect(_ value: Any?) -> NSRect? {
        guard let edges = value as? [Int], edges.count == 4 else { return nil }
        return NSRect(x: CGFloat(edges[0]) / scale, y: height - CGFloat(edges[3]) / scale,
                      width: CGFloat(edges[2] - edges[0]) / scale, height: CGFloat(edges[3] - edges[1]) / scale)
    }

    mutating func read(_ data: Payload) {
        guard let panes = data["panes"] as? [Payload], let lines = data["dividers"] as? [Payload] else { return }
        measuredBounds = data["bounds"] as? [Int] ?? []
        frames.removeAll(keepingCapacity: true)
        for pane in panes { frames[pane.number("view")] = rect(pane["rect"]) }
        dividers = lines.compactMap { rect($0["rect"]) }
    }

    var needsSeparateTitle: Bool { measuredBounds.count == 4 && measuredBounds[1] == 0 }

    func resizing(_ index: Int, by delta: Int) -> Self {
        var next = self
        next.read(ask(["ask":"resize","divider":index,"delta":delta]))
        return next
    }

    func terminal(_ slot: NSRect) -> NSRect {
        NSRect(x: slot.minX, y: slot.minY, width: slot.width, height: max(0, slot.height - Self.strip))
    }

    var measurements: Payload {
        var args = query.filter { ["scale","cell","chrome"].contains($0.key) }
        args["bounds"] = measuredBounds
        return args
    }

    func placement(_ fields: Payload) -> Payload? {
        let result = ask(fields)
        guard result["highlight"] != nil, let bounds = result["bounds"] as? [Int] else { return nil }
        var args = measurements
        args["bounds"] = bounds
        return args
    }
}

extension Workspace {
    static let splits = ProcessInfo.processInfo.environment["MOKE_SPLITS"] == "1"

    func measured(_ tab: TabList.Tab, includeCovered: Bool = false) -> PaneLayout {
        let scale = window.backingScaleFactor
        let grid = GridMetrics(halfPoints:pane.halfPoints, scale:scale)
        return PaneLayout(tree:tab.tree, size:content.view.bounds.size,
                          scale:scale, grid:grid, includeCovered:includeCovered, fullScreen:paneTitles.fullScreen)
    }

    func layout(for row: SessionRow) -> PaneLayout? {
        guard Self.splits, let tab = tabs.tab(row.id), tab.views.count > 1 else { return nil }
        return measured(tab)
    }

    func splitRequest(_ row: SessionRow, side: String) -> Payload? {
        guard Self.splits, canOperate, hostsPage == nil, let revision = tabs.revision,
              let tab = tabs.tab(row.id), !row.restarting else { return nil }
        let next = nextView + 1
        let placement: Payload = ["ask":"place","view":next,"source":["root":["pane":next]],
                                  "drag":"tab","target":row.id,"zone":side]
        guard var args = measured(tab).placement(placement) else { return nil }
        args["revision"] = revision
        args["target"] = row.id
        args["side"] = side
        return args
    }

    func splitPane(_ row: SessionRow, side: String) {
        guard let request = splitRequest(row, side: side) else { return }
        open(row.target, duplicate: row.target == nil ? row : nil, split: request)
    }
}
