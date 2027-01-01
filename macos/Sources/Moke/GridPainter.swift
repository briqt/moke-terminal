// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import Metal
import CMoke

final class Screen {
    let frame: MokeFrame
    private let storage: OpaquePointer
    init?(_ host: OpaquePointer) {
        var f = MokeFrame()
        guard let owner = moke_frame(host, &f) else { return nil }
        frame = f
        storage = owner
    }
    deinit { moke_release(storage) }
}

private struct Glyph: Hashable {
    let text: String
    let columns: Int
    let style: UInt16
}

// Tiles are immutable once handed to the GPU. A cache rollover allocates a
// fresh buffer so older command buffers keep exactly the pixels they bound.
private final class Atlas {
    let width: Int, height: Int
    let size: CGFloat
    let storage: MTLBuffer
    private let stride: Int
    private let fonts: [CTFont]
    private var slots = [Glyph: UInt32]()
    private var ascii = [UInt32](repeating: 0, count: 512)
    private let capacity: Int
    var remaining: Int { capacity - slots.count - 1 }

    init?(_ device: MTLDevice, width: Int, height: Int, size: CGFloat, capacity: Int = 2048) {
        self.width = width
        self.height = height
        self.capacity = capacity
        stride = 2 * width * height * 4
        guard let buffer = device.makeBuffer(length: capacity * stride, options: .storageModeShared) else { return nil }
        storage = buffer
        self.size = size
        var font = CTFontCreateWithName("Menlo" as CFString, size, nil)
        if let url = Bundle.moke.url(forResource: "jetbrains_mono", withExtension: "ttf"),
           let provider = CGDataProvider(url: url as CFURL), let cg = CGFont(provider) {
            let cascade = ["noto_sans_symbols2", "symbols_nerd_font"].compactMap { name -> CTFontDescriptor? in
                guard let file = Bundle.moke.url(forResource: name, withExtension: "ttf"),
                      let descriptors = CTFontManagerCreateFontDescriptorsFromURL(file as CFURL) as? [CTFontDescriptor]
                else { return nil }
                return descriptors.first
            }
            let descriptor = CTFontDescriptorCreateWithAttributes([kCTFontCascadeListAttribute: cascade] as CFDictionary)
            font = CTFontCreateWithGraphicsFont(cg, size, nil, descriptor)
        }
        fonts = [[], CTFontSymbolicTraits.boldTrait, .italicTrait, [.boldTrait,.italicTrait]].map {
            CTFontCreateCopyWithSymbolicTraits(font, size, nil, $0, $0) ?? font
        }
    }

    func index(_ cell: MokeCell, _ bytes: UnsafePointer<UInt8>) -> UInt32? {
        if cell.length == 0 || cell.columns == 0 || cell.flags & 8 != 0 { return 0 }
        let text = bytes.advanced(by: Int(cell.offset))
        let style = cell.flags & 3
        var key: Int?
        if cell.length == 1 && cell.columns == 1 && text.pointee < 128 {
            if text.pointee == 32 { return 0 }
            key = Int(text.pointee) + 128 * Int(style)
            if let key, ascii[key] != 0 { return ascii[key] }
        }
        let chars = String(decoding: UnsafeBufferPointer(start: text, count: Int(cell.length)), as: UTF8.self)
        let glyph = Glyph(text: chars, columns: Int(cell.columns), style: style)
        if let id = slots[glyph] { return id }
        guard remaining > 0 else { return nil }
        let id = UInt32(slots.count + 1)
        let data = storage.contents().advanced(by: Int(id) * stride)
        guard let ctx = CGContext(data: data, width: width * 2, height: height, bitsPerComponent: 8,
                                  bytesPerRow: width * 8, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.setFillColor(gray: 1, alpha: 1)
        let extent = width * glyph.columns
        if chars.unicodeScalars.count != 1 || !geometry(chars.unicodeScalars.first!.value, extent, ctx) {
            let font = fonts[Int(style)]
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: chars, attributes: [
                .font: font, .foregroundColor: NSColor.white, .ligature: 0
            ]))
            let advance = CTLineGetTypographicBounds(line, nil, nil, nil)
            let scale = min(1, CGFloat(extent) / max(1, advance))
            let baseline = (CGFloat(height) - scale * (CTFontGetAscent(font) - CTFontGetDescent(font))) / 2
            ctx.translateBy(x: max(0, (CGFloat(extent) - scale * advance) / 2), y: baseline.rounded())
            ctx.scaleBy(x: scale, y: scale)
            ctx.textPosition = .zero
            CTLineDraw(line, ctx)
        }
        slots[glyph] = id
        if let key { ascii[key] = id }
        return id
    }

    private func geometry(_ scalar: UInt32, _ extent: Int, _ ctx: CGContext) -> Bool {
        if scalar < 0x2500 { return false }
        let count = moke_geometry(scalar, UInt16(extent), UInt16(height), nil, 0)
        guard count > 0 else { return false }
        var path = [MokePath](repeating: MokePath(), count: count)
        guard moke_geometry(scalar, UInt16(extent), UInt16(height), &path, count) == count else { return false }
        ctx.translateBy(x: 0, y: CGFloat(height))
        ctx.scaleBy(x: 1, y: -1)
        for op in path {
            let point = CGPoint(x: CGFloat(op.x), y: CGFloat(op.y))
            switch op.kind {
            case 0:
                ctx.setShouldAntialias(false)
                ctx.setFillColor(gray: 1, alpha: CGFloat(op.c) / 255)
                ctx.fill(CGRect(x: point.x, y: point.y, width: CGFloat(op.a), height: CGFloat(op.b)))
            case 1:
                ctx.setShouldAntialias(true)
                ctx.setFillColor(gray: 1, alpha: 1)
                ctx.move(to: point)
            case 2: ctx.addLine(to: point)
            case 3: ctx.addCurve(to: CGPoint(x: CGFloat(op.c), y: CGFloat(op.d)), control1: point,
                                 control2: CGPoint(x: CGFloat(op.a), y: CGFloat(op.b)))
            default: ctx.closePath(); ctx.fillPath()
            }
        }
        return true
    }
}

@MainActor final class GridPainter {
    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let pipeline: MTLComputePipelineState
    private var atlas: Atlas?
    static let shared = GridPainter()

    private init?() {
        guard let gpu = MTLCreateSystemDefaultDevice(), let q = gpu.makeCommandQueue(),
              let library = try? gpu.makeLibrary(source: Self.shader, options: nil),
              let function = library.makeFunction(name: "grid"),
              let state = try? gpu.makeComputePipelineState(function: function) else { return nil }
        device = gpu
        pipeline = state
        queue = q
    }

    private func build(_ frame: MokeFrame, _ query: UInt64, _ atlas: Atlas, _ words: UnsafeMutablePointer<SIMD4<UInt32>>) -> Bool {
        guard let cells = frame.cells, let text = frame.text else { return false }
        let count = Int(frame.cols) * Int(frame.rows)
        var tail: UInt32 = 0
        for i in 0..<count {
            let c = cells[i]
            var tile = i % Int(frame.cols) == 0 ? 0 : tail
            tail = 0
            if c.columns != 0 {
                guard let index = atlas.index(c, text) else { return false }
                tile = index * 2
                if c.columns == 2 { tail = tile + 1 }
            }
            let mark: UInt32 = (c.highlight == 1 || (query != 0 && query == frame.find_query)) ? UInt32(c.highlight) : 0
            words[i] = SIMD4(tile, c.foreground, c.background, UInt32(c.flags) | (mark << 16))
        }
        return true
    }

    func encode(_ frame: MokeFrame, to output: MTLTexture, grid: GridMetrics, scale: CGFloat,
                focused: Bool, query: UInt64 = 0, into batch: MTLCommandBuffer? = nil) -> MTLCommandBuffer? {
        let cw = Int((grid.width * scale).rounded()), ch = Int((grid.height * scale).rounded())
        let count = Int(frame.cols) * Int(frame.rows)
        guard count > 0, let buffer = device.makeBuffer(length: count * 16, options: .storageModeShared) else { return nil }
        let words = buffer.contents().bindMemory(to: SIMD4<UInt32>.self, capacity: count)
        let size = grid.points * scale
        if atlas?.width != cw || atlas?.height != ch || atlas?.size != size {
            atlas = Atlas(device, width: cw, height: ch, size: size)
        }
        if let cache = atlas, !build(frame, query, cache, words) {
            let capacity = min(32768, max(2048, count + 1))
            guard let replacement = Atlas(device, width: cw, height: ch, size: size, capacity: capacity),
                  build(frame, query, replacement, words) else { return nil }
            atlas = replacement
        }
        guard let atlas, let command = batch ?? queue.makeCommandBuffer(),
              let encoder = command.makeComputeCommandEncoder() else { return nil }
        var dims = SIMD4(UInt32(cw), UInt32(ch), UInt32(frame.cols), UInt32(frame.rows))
        let shape = moke_cursor_shape(frame.visible, frame.shape, focused ? 1 : 0)
        var cursor = SIMD4(UInt32(frame.x), UInt32(frame.y), UInt32(shape),
                           UInt32((grid.inset * scale).rounded()))
        var viewport = SIMD4(frame.background, UInt32(frame.crop), UInt32(frame.terminal_rows), UInt32(frame.high_contrast))
        encoder.setComputePipelineState(pipeline)
        encoder.setTexture(output, index: 0)
        encoder.setBuffer(atlas.storage, offset: 0, index: 0)
        encoder.setBuffer(buffer, offset: 0, index: 1)
        encoder.setBytes(&dims, length: 16, index: 2)
        encoder.setBytes(&cursor, length: 16, index: 3)
        encoder.setBytes(&viewport, length: 16, index: 4)
        var caret = frame.cursor
        encoder.setBytes(&caret, length: 4, index: 5)
        encoder.dispatchThreads(MTLSize(width: output.width, height: output.height, depth: 1),
                                threadsPerThreadgroup: MTLSize(width: 16, height: 16, depth: 1))
        encoder.endEncoding()
        return command
    }

    private static let shader = """
    #include <metal_stdlib>
    using namespace metal;
    float3 rgb(uint v) { return float3((v >> 16) & 255, (v >> 8) & 255, v & 255) / 255.0; }
    bool bright(float3 v) { return dot(v, float3(299, 587, 114)) * 255 > 128000; }
    kernel void grid(texture2d<float,access::write> output [[texture(0)]],
                     device const uchar4 *atlas [[buffer(0)]], device const uint4 *cells [[buffer(1)]],
                     constant uint4 &d [[buffer(2)]], constant uint4 &cursor [[buffer(3)]],
                     constant uint4 &viewport [[buffer(4)]], constant uint &ink [[buffer(5)]], uint2 pos [[thread_position_in_grid]]) {
        uint2 xy = pos - cursor.w;
        bool below = xy.y >= viewport.z * d.y;
        xy.y += viewport.y;
        uint2 cell = xy / d.xy;
        if (below || any(pos < cursor.w) || any(cell >= d.zw)) {
            output.write(float4(rgb(viewport.x),1),pos);
            return;
        }
        uint2 p = xy % d.xy;
        uint4 c = cells[cell.y*d.z+cell.x];
        uint offset = (c.x/2*d.y+p.y)*d.x*2 + (c.x%2)*d.x + p.x;
        float4 sampleColor = float4(atlas[offset])/255.0;
        float3 fg = rgb(c.y), bg = rgb(c.z);
        switch (c.w >> 16) {
            case 1: bg = rgb(0x385a80); fg = float3(1); break;
            case 2: bg = rgb(0x704e18); fg = float3(1); break;
            case 3: bg = rgb(0xf1c76e); fg = viewport.w ? float3(0) : rgb(0x141516); break;
        }
        uint pen = max(1u,d.y/18);
        bool bar = p.x < pen, low = p.y >= d.y-pen;
        if (cursor.z && all(cursor.xy==cell) && (cursor.z==2 || (cursor.z==1 && bar)
            || (cursor.z==3 && low) || (cursor.z==4 && (bar || low || p.y<pen || p.x>=d.x-pen)))) {
            float3 caret = rgb(ink);
            if (bright(caret) == bright(bg)) caret = float3(bright(bg) ? 0 : 1);
            fg = viewport.w ? float3(bright(caret) ? 0 : 1) : bg;
            bg = caret;
        }
        bool color = sampleColor.r != sampleColor.g || sampleColor.r != sampleColor.b;
        float3 v = bg*(1-sampleColor.a) + (color ? sampleColor.rgb : fg*sampleColor.a);
        if (((c.w & 4) && p.y/pen==d.y/pen/2) || ((c.w & 1792) && (d.y-p.y-1)/pen==1)) v=fg;
        output.write(float4(v,1),pos);
    }
    """
}
