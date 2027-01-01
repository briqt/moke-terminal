// Copyright (C) 2026 郑州墨客智能科技有限公司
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
        guard width <= moke_image_pixels() / height else { return -1 }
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
        switch offer {
        case .text(let text): if acceptsInput { sendText?(text, true) }
        case .files, .picture:
            guard acceptsFiles, !hiddenInput else { return }
            sendAttachment?(offer)
        }
    }

    func readClipboard() {
        guard acceptsInput, window?.isKeyWindow == true, window?.firstResponder === self else { return }
        discardComposition()
        clipboardAction?()
        guard let host = linkHost, let target = readTarget, let ticket = host.beginRead(target) else { return }
        let count = NSPasteboard.general.changeCount
        Task { [weak self, weak host] in
            let offer = await Task.detached(priority:.userInitiated) { TerminalOffer.read(.general) }.value
            let current = self?.retired == false && NSPasteboard.general.changeCount == count
            host?.finishRead(target, ticket, current ? offer : nil)
        }
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard acceptsFiles, !hiddenInput, sender.draggingSourceOperationMask.contains(.copy) else { return [] }
        return .copy
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        drop(sender.draggingPasteboard, operations:sender.draggingSourceOperationMask)
    }

    func drop(_ board: NSPasteboard, operations: NSDragOperation) -> Bool {
        guard acceptsFiles, !hiddenInput, operations.contains(.copy),
              let offer = TerminalOffer.read(board, filesOnly:true) else { return false }
        if let owner = (window as? SessionWindow)?.owner, let pane = superview as? PaneView,
           let row = pane.session, pane !== owner.pane {
            owner.select(row)
            guard owner.pane === pane, pane.terminal === self, !retired, acceptsFiles else { return false }
        }
        discardComposition()
        receive(offer)
        return true
    }
}
