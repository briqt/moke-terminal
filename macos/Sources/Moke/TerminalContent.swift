// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

import AppKit
import CMoke
import ImageIO

// The worker owns one immutable source until the PNG has been copied or
// the originating paste is abandoned. The UI never waits for the encoder.
final class Picture {
    private let source: Data
    private var encoded: NSData?
    init(_ source: Data) { self.source = source }

    func encode(_ out: UnsafeMutablePointer<UnsafePointer<UInt8>?>) -> Int {
        guard let reader = CGImageSourceCreateWithData(source as CFData, nil),
              let info = CGImageSourceCopyPropertiesAtIndex(reader, 0, nil) as? [CFString:Any],
              let width = info[kCGImagePropertyPixelWidth] as? Int,
              let height = info[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { return 0 }
        guard width <= 75_000_000 / height else { return -1 }
        let data = NSMutableData()
        guard let image = CGImageSourceCreateImageAtIndex(reader, 0, nil),
              let writer = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil) else { return 0 }
        CGImageDestinationAddImage(writer, image, nil)
        guard CGImageDestinationFinalize(writer) else { return 0 }
        encoded = data
        out.pointee = data.bytes.assumingMemoryBound(to: UInt8.self)
        return data.length
    }
}

nonisolated func encodePicture(_ token: UInt, _ output: UnsafeMutablePointer<UnsafePointer<UInt8>?>?) -> Int {
    guard let address = UnsafeRawPointer(bitPattern:token), let output else { return 0 }
    return autoreleasepool { Unmanaged<Picture>.fromOpaque(address).takeUnretainedValue().encode(output) }
}

nonisolated func releasePicture(_ token: UInt) {
    if let address = UnsafeRawPointer(bitPattern:token) { Unmanaged<Picture>.fromOpaque(address).release() }
}

enum TerminalOffer: Sendable {
    case text(String), files([String]), picture(Data)

    static func read(_ board: NSPasteboard, filesOnly: Bool = false) -> Self? {
        let options: [NSPasteboard.ReadingOptionKey:Any] = [.urlReadingFileURLsOnly:true]
        if board.canReadObject(forClasses:[NSURL.self], options:options) ||
           board.types?.contains(.fileURL) == true {
            guard let urls = board.readObjects(forClasses:[NSURL.self], options:options) as? [URL],
                  !urls.isEmpty, urls.allSatisfy({ $0.isFileURL }) else { return nil }
            return .files(urls.map { $0.path })
        }
        if !filesOnly, let text = board.string(forType:.string), !text.isEmpty { return .text(text) }
        if let data = board.data(forType:.png) ?? board.data(forType:.tiff) { return .picture(data) }
        return nil
    }
}

extension TerminalView {
    func receive(_ offer: TerminalOffer) {
        guard acceptsInput else { return }
        switch offer {
        case .text(let text): sendText?(text, true)
        case .files, .picture:
            guard !hiddenInput else { return }
            sendAttachment?(offer)
        }
    }

    func readClipboard() {
        guard acceptsInput, window?.isKeyWindow == true, window?.firstResponder === self else { return }
        discardComposition()
        clipboardAction?()
        let count = NSPasteboard.general.changeCount
        let ticket = UUID()
        reading = ticket
        Task { [weak self] in
            let offer = await Task.detached(priority:.userInitiated) { TerminalOffer.read(.general) }.value
            guard let self, reading == ticket else { return }
            reading = nil
            guard window?.isKeyWindow == true, window?.firstResponder === self,
                  NSPasteboard.general.changeCount == count, let offer else { return }
            receive(offer)
        }
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard acceptsInput, !hiddenInput, sender.draggingSourceOperationMask.contains(.copy) else { return [] }
        return .copy
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard acceptsInput, !hiddenInput,
              let offer = TerminalOffer.read(sender.draggingPasteboard, filesOnly:true) else { return false }
        discardComposition()
        receive(offer)
        return true
    }
}
