// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke

private struct Catalog: Decodable {
    struct Pair: Decodable { let name, dark, light: String }
    struct Extra: Decodable { let name, id: String }
    let pairs: [Pair]
    let more: [Extra]
}

private func color(_ value: UInt32) -> NSColor {
    NSColor(srgbRed: CGFloat((value >> 16) & 255) / 255,
            green: CGFloat((value >> 8) & 255) / 255,
            blue: CGFloat(value & 255) / 255, alpha: 1)
}

@MainActor final class Schemes: NSPopUpButton {
    private var palettes = [String: [UInt32]]()
    private var lightID = ""
    private var darkID = ""
    private let sample: NSBox
    private let preview: NSTextField

    init(sample: NSBox, preview: NSTextField) {
        self.sample = sample
        self.preview = preview
        super.init(frame: .zero, pullsDown: false)
        guard let bytes = moke_schemes(),
              let list = try? JSONDecoder().decode(Catalog.self, from: Data(bytes: bytes, count: strlen(bytes))) else { return }
        for pair in list.pairs { add(pair.name, dark: pair.dark, light: pair.light) }
        menu?.addItem(.sectionHeader(title: label("prefs.more")))
        for extra in list.more { add(extra.name, dark: extra.id, light: nil) }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func add(_ name: String, dark: String, light: String?) {
        var colors = [[UInt32]]()
        for id in [dark, light].compactMap({ $0 }) {
            var values = [UInt32](repeating: 0, count: 18)
            guard moke_palette(id, "", &values) == MOKE_OK else { return }
            palettes[id] = values
            colors.append(values)
        }
        var patch = ["schemeDark": dark]
        patch["schemeLight"] = light
        let item = NSMenuItem(title: name, action: nil, keyEquivalent: "")
        item.representedObject = patch
        item.image = Self.swatch(colors)
        menu?.addItem(item)
    }

    private static func swatch(_ palettes: [[UInt32]]) -> NSImage {
        NSImage(size: NSSize(width: 80, height: 18), flipped: false) { rect in
            NSBezierPath(roundedRect: rect, xRadius: 4, yRadius: 4).addClip()
            let width = rect.width / CGFloat(palettes.count)
            for (i, palette) in palettes.enumerated() {
                let start = CGFloat(i) * width
                color(palette[17]).setFill()
                NSRect(x: start, y: 0, width: width, height: 18).fill()
                let step = (width - 10) / 6
                for j in 0..<6 {
                    color(palette[j+1]).setFill()
                    NSRect(x: start + 6 + CGFloat(j) * step, y: 5, width: step - 2, height: 8).fill()
                }
            }
            return true
        }
    }

    var patch: [String: String]? { selectedItem?.representedObject as? [String: String] }

    func update(_ data: Payload) {
        darkID = data.string("schemeDark")
        lightID = data.string("schemeLight")
        if let current = itemArray.first(where: {
            ($0.representedObject as? [String: String])?["schemeDark"] == darkID
        }) { select(current) }
        updateSample()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateSample()
    }

    private func updateSample() {
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        guard let palette = palettes[dark ? darkID : lightID] else { return }
        sample.fillColor = color(palette[17])
        preview.textColor = color(palette[16])
    }
}
