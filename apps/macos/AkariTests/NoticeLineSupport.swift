import AppKit
import Testing

func index(of part: String, in text: NSTextView) throws -> Int {
    let range = (text.string as NSString).range(of: part)
    try #require(range.location != NSNotFound)
    return range.location
}

func attribute(_ key: NSAttributedString.Key, of part: String, in text: NSTextView) throws
    -> Any?
{
    text.textStorage?.attribute(key, at: try index(of: part, in: text), effectiveRange: nil)
}

func changedPixels(in rect: NSRect, _ one: NSBitmapImageRep, _ other: NSBitmapImageRep)
    -> Int
{
    let xs = Int(rect.minX * 2)..<Int(rect.maxX * 2)
    let ys = Int(rect.minY * 2)..<Int(rect.maxY * 2)
    var changed = 0
    if !one.isPlanar, !other.isPlanar,
        one.bitsPerPixel == other.bitsPerPixel,
        one.bitsPerPixel % 8 == 0,
        one.colorSpaceName == other.colorSpaceName,
        one.bitmapFormat == other.bitmapFormat,
        let a = one.bitmapData, let b = other.bitmapData
    {
        let bpp = one.bitsPerPixel / 8
        let strideA = one.bytesPerRow
        let strideB = other.bytesPerRow
        for y in ys {
            guard y >= 0, y < one.pixelsHigh, y < other.pixelsHigh else { continue }
            for x in xs {
                guard x >= 0, x < one.pixelsWide, x < other.pixelsWide else { continue }
                if memcmp(a + y * strideA + x * bpp, b + y * strideB + x * bpp, bpp) != 0 {
                    changed += 1
                }
            }
        }
        return changed
    }
    for x in xs {
        for y in ys where one.colorAt(x: x, y: y) != other.colorAt(x: x, y: y) {
            changed += 1
        }
    }
    return changed
}

// The middle of `part`'s glyphs in the text view's coordinates.
func middle(of part: String, in text: NSTextView) throws -> NSPoint {
    let rect = try glyphs(of: part, in: text, within: text)
    return NSPoint(x: rect.midX, y: text.isFlipped ? rect.midY : text.bounds.height - rect.midY)
}
