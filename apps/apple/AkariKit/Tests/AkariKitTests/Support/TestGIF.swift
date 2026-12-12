import Foundation

/// An animated GIF that decodes, `bytes` to the byte: full frames kept underneath the next
/// (disposal 1), noise on transparency after the first, 40 ms apart (the last 120), looping.
nonisolated enum TestGIF {
    struct Shape {
        var width: Int
        var height: Int
        var frames: Int
        var bytes: Int

        /// Every frame decoded at the file's own size, RGBA.
        var decodedBytes: Int { width * height * 4 * frames }
    }

    /// The GIF that never played in Akari: 286 MB decoded.
    static let heavy = Shape(width: 540, height: 405, frames: 327, bytes: 10_159_614)

    private static let transparent: UInt8 = 255

    static func data(_ shape: Shape) -> Data {
        let pixels = shape.width * shape.height
        let capacity = max(shape.bytes, 16 * 1024)
        let raw = malloc(capacity)!
        let out = raw.assumingMemoryBound(to: UInt8.self)
        var outLen = 0
        // GIF89a header + logical screen descriptor.
        out[0] = 0x47; out[1] = 0x49; out[2] = 0x46; out[3] = 0x38; out[4] = 0x39; out[5] = 0x61
        let wLo = UInt8(truncatingIfNeeded: shape.width)
        let wHi = UInt8(truncatingIfNeeded: shape.width >> 8)
        let hLo = UInt8(truncatingIfNeeded: shape.height)
        let hHi = UInt8(truncatingIfNeeded: shape.height >> 8)
        out[6] = wLo; out[7] = wHi; out[8] = hLo; out[9] = hHi
        out[10] = 0xf7; out[11] = 0; out[12] = 0
        outLen = 13
        var index = 0
        while index < 256 {
            out[outLen] = UInt8(truncatingIfNeeded: index)
            out[outLen &+ 1] = UInt8(truncatingIfNeeded: index &* 7)
            out[outLen &+ 2] = UInt8(truncatingIfNeeded: index &* 13)
            outLen &+= 3
            index &+= 1
        }
        let netscape: [UInt8] = [
            0x21, 0xff, 0x0b,
            0x4e, 0x45, 0x54, 0x53, 0x43, 0x41, 0x50, 0x45, 0x32, 0x2e, 0x30,
            3, 1, 0, 0, 0,
        ]
        netscape.withUnsafeBytes { _ = memcpy(out + outLen, $0.baseAddress!, $0.count) }
        outLen &+= netscape.count
        // Room for the comment and for a frame that came out heavier than the last.
        let target = max(0, shape.bytes - 8 * 1024)
        var seed: UInt32 = 0x2545_f491
        var cost = 1.5
        let table = UnsafeMutablePointer<UInt16>.allocate(capacity: 4096 << 8)
        table.initialize(repeating: 0, count: 4096 << 8)
        defer { table.deallocate() }
        let canvas = UnsafeMutablePointer<UInt8>.allocate(capacity: pixels)
        defer { canvas.deallocate() }
        let used = UnsafeMutablePointer<Int>.allocate(capacity: 4096)
        defer { used.deallocate() }
        // Worst case: every pixel emits a 12-bit code plus clear codes.
        let scratch = UnsafeMutablePointer<UInt8>.allocate(capacity: pixels * 2 + 16)
        defer { scratch.deallocate() }

        var frame = 0
        while frame < shape.frames {
            let share = max(0, target - outLen) / (shape.frames - frame)
            let noisy = frame == 0 ? 0 : min(pixels, Int(Double(max(0, share - 64 - pixels / 2048)) / cost))
            memset(canvas, Int32(frame == 0 ? 0 : transparent), pixels)
            if noisy > 0 {
                var pos = (frame * 7 * shape.width) % pixels
                let limit = transparent - 1
                var rem = noisy
                while rem > 0 {
                    rem &-= 1
                    seed = seed &* 1_664_525 &+ 1_013_904_223
                    let value = UInt8(truncatingIfNeeded: seed &>> 24)
                    canvas[pos] = value < limit ? value : limit
                    pos &+= 1
                    if pos == pixels {
                        pos = 0
                    }
                }
            }
            let before = outLen
            let delay: UInt8 = frame + 1 == shape.frames ? 12 : 4
            out[outLen] = 0x21; out[outLen &+ 1] = 0xf9; out[outLen &+ 2] = 4
            out[outLen &+ 3] = frame == 0 ? 0x04 : 0x05; out[outLen &+ 4] = delay
            out[outLen &+ 5] = 0; out[outLen &+ 6] = transparent; out[outLen &+ 7] = 0
            out[outLen &+ 8] = 0x2c; out[outLen &+ 9] = 0; out[outLen &+ 10] = 0
            out[outLen &+ 11] = 0; out[outLen &+ 12] = 0
            out[outLen &+ 13] = wLo; out[outLen &+ 14] = wHi
            out[outLen &+ 15] = hLo; out[outLen &+ 16] = hHi; out[outLen &+ 17] = 0
            outLen &+= 18
            lzw(canvas, count: pixels, table: table, used: used, scratch: scratch, out: out, outLen: &outLen)
            if noisy > 0 {
                cost = Double(outLen - before) / Double(noisy)
            }
            frame &+= 1
        }
        precondition(outLen + 1 <= shape.bytes, "the frames alone weigh more than \(shape.bytes)")
        comment(shape.bytes - outLen - 1, out: out, outLen: &outLen)
        out[outLen] = 0x3b
        outLen &+= 1
        precondition(outLen == shape.bytes)
        return Data(bytesNoCopy: raw, count: outLen, deallocator: .free)
    }

    // A comment extension of exactly `size` bytes; nothing for 0.
    private static func comment(_ size: Int, out: UnsafeMutablePointer<UInt8>, outLen: inout Int) {
        guard size > 0 else {
            return
        }
        precondition(size >= 5, "a comment takes at least 5 bytes")
        out[outLen] = 0x21
        out[outLen &+ 1] = 0xfe
        outLen &+= 2
        // Sub-blocks of a length byte and up to 255 bytes, then the terminator.
        var left = size - 3
        while left > 0 {
            let block = left == 257 ? 255 : min(left, 256)
            let payload = block - 1
            out[outLen] = UInt8(truncatingIfNeeded: payload)
            outLen &+= 1
            memset(out + outLen, 0x2e, payload)
            outLen &+= payload
            left -= block
        }
        out[outLen] = 0
        outLen &+= 1
    }

    // `table` holds the code by prefix and pixel, 0 for none, and comes back all zero.
    private static func lzw(
        _ pixels: UnsafePointer<UInt8>, count: Int, table: UnsafeMutablePointer<UInt16>,
        used: UnsafeMutablePointer<Int>, scratch: UnsafeMutablePointer<UInt8>,
        out: UnsafeMutablePointer<UInt8>, outLen: inout Int
    ) {
        let clear: UInt64 = 256
        let end: UInt64 = 257
        var buffer: UInt64 = clear
        var bits = 9
        var width = 9
        var outCount = 0

        var usedCount = 0
        var next = 258
        var nextLimit = 1 << 9
        var prefix = Int(pixels[0])

        var index = 1
        while index < count {
            let pixel = Int(pixels[index])
            index &+= 1
            let key = (prefix &<< 8) | pixel
            let hit = Int(table[key])
            if hit != 0 {
                prefix = hit
                continue
            }
            buffer |= UInt64(prefix) &<< bits
            bits &+= width
            if bits >= 32 {
                UnsafeMutableRawPointer(scratch + outCount).storeBytes(
                    of: UInt32(truncatingIfNeeded: buffer).littleEndian, as: UInt32.self)
                outCount &+= 4
                buffer &>>= 32
                bits &-= 32
            }
            if next == 4096 {
                buffer |= clear &<< bits
                bits &+= width
                if bits >= 32 {
                    UnsafeMutableRawPointer(scratch + outCount).storeBytes(
                        of: UInt32(truncatingIfNeeded: buffer).littleEndian, as: UInt32.self)
                    outCount &+= 4
                    buffer &>>= 32
                    bits &-= 32
                }
                var u = 0
                while u < usedCount {
                    table[used[u]] = 0
                    u &+= 1
                }
                usedCount = 0
                next = 258
                width = 9
                nextLimit = 1 << 9
            } else {
                if next >= nextLimit {
                    width &+= 1
                    nextLimit &<<= 1
                }
                table[key] = UInt16(truncatingIfNeeded: next)
                used[usedCount] = key
                usedCount &+= 1
                next &+= 1
            }
            prefix = pixel
        }

        buffer |= UInt64(prefix) &<< bits
        bits &+= width
        if bits >= 32 {
            UnsafeMutableRawPointer(scratch + outCount).storeBytes(
                of: UInt32(truncatingIfNeeded: buffer).littleEndian, as: UInt32.self)
            outCount &+= 4
            buffer &>>= 32
            bits &-= 32
        }
        // A decoder adds a code for the last one too, and reads END at the width that gives.
        if next >= nextLimit, width < 12 {
            width &+= 1
        }
        var u = 0
        while u < usedCount {
            table[used[u]] = 0
            u &+= 1
        }
        buffer |= end &<< bits
        bits &+= width
        while bits >= 8 {
            scratch[outCount] = UInt8(truncatingIfNeeded: buffer)
            outCount &+= 1
            buffer &>>= 8
            bits &-= 8
        }
        if bits > 0 {
            scratch[outCount] = UInt8(truncatingIfNeeded: buffer)
            outCount &+= 1
        }

        out[outLen] = 8
        outLen &+= 1
        var offset = 0
        while offset < outCount {
            let rem = outCount &- offset
            let block = rem < 255 ? rem : 255
            out[outLen] = UInt8(truncatingIfNeeded: block)
            outLen &+= 1
            memcpy(out + outLen, scratch + offset, block)
            outLen &+= block
            offset &+= block
        }
        out[outLen] = 0
        outLen &+= 1
    }
}

extension TestGIF {
    // Written once per run, off the main actor: the encoder takes seconds in a debug build.
    private static let heavyFile = Task.detached { () throws -> URL in
        let files = FileManager.default
        let prefix = "akari-test-heavy-"
        // A run that crashed left its file behind.
        for name in (try? files.contentsOfDirectory(atPath: files.temporaryDirectory.path)) ?? []
        where name.hasPrefix(prefix) {
            let old = files.temporaryDirectory.appending(path: name)
            let written = (try? files.attributesOfItem(atPath: old.path))?[.modificationDate] as? Date
            if let written, written.timeIntervalSinceNow < -3600 {
                try? files.removeItem(at: old)
            }
        }
        let url = files.temporaryDirectory.appending(path: "\(prefix)\(UUID().uuidString).gif")
        try data(heavy).write(to: url)
        atexit_b { try? FileManager.default.removeItem(at: url) }
        return url
    }

    /// Starts building `heavyURL` off the main actor so tests that use it don't wait for encoding.
    static func warmHeavyURL() {
        _ = heavyFile
    }

    /// `heavy` as a file, shared by the run's tests.
    static var heavyURL: URL {
        get async throws { try await heavyFile.value }
    }
}
