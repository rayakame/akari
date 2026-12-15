import AppKit
import Testing

@testable import Akari

@MainActor
@Suite(.releasesWhatItShows)
struct ScrollEndTests {
    // Before its first layout a list has no height, which is no end to page from.
    @Test
    func aListWithoutHeightAsksForNothingUntilItIsLaidOut() throws {
        let window = TestWindow.hide(NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 200),
            styleMask: [.titled], backing: .buffered, defer: true))
        let scroll = NSScrollView(frame: .zero)
        let document = NSView(frame: .zero)
        scroll.documentView = document
        try #require(window.contentView).addSubview(scroll)
        let probe = ScrollEnd.Probe(frame: .zero)
        probe.distance = 200
        var asked = 0
        probe.near = { asked += 1 }

        document.addSubview(probe)
        probe.check()
        #expect(asked == 0)

        scroll.frame = NSRect(x: 0, y: 0, width: 200, height: 200)
        document.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        probe.check()
        #expect(asked > 0, "laid out with its end in reach")
    }
}
