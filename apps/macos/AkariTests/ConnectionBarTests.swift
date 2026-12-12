import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

@MainActor
struct ConnectionBarTests {
    func bar(_ notice: ConnectionNotice) -> some View {
        ConnectionBar(notice: notice) {}.frame(width: 400)
    }

    // On screen, since SwiftUI starts a view's tasks only once it appears.
    func host(_ notice: ConnectionNotice) -> (NSHostingView<some View>, NSWindow) {
        host(bar(notice))
    }

    func host<Content: View>(_ content: Content) -> (NSHostingView<Content>, NSWindow) {
        let host = NSHostingView(rootView: content)
        let window = TestWindow.make(size: NSSize(width: 400, height: 60), style: [.borderless])
        window.contentView = host
        window.orderFrontRegardless()
        return (host, window)
    }

    @Test
    func aClosedSessionShowsTheBarAtOnce() async throws {
        let started = ContinuousClock.now
        let (host, window) = host(.closed(.Stopped))
        defer {
            window.contentView = nil
            window.close()
        }
        try await eventually {
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.height == 32
        }
        // Reconnecting's delay is 1 s: a bar that waited would come later.
        #expect(started.duration(to: .now) < .milliseconds(500))
    }

    @Test
    func reconnectingShowsOnlyAfterItsDelay() async throws {
        let started = ContinuousClock.now
        let (host, window) = host(.reconnecting)
        defer {
            window.contentView = nil
            window.close()
        }
        try await Task.sleep(for: .milliseconds(300))
        host.layoutSubtreeIfNeeded()
        #expect(host.fittingSize.height == 0)

        try await eventually {
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.height == 32
        }
        #expect(started.duration(to: .now) < .milliseconds(1600))
    }

    // A quick resume: the notice that went before its delay ended never shows.
    @Test
    func aNoticeReplacedWithinItsDelayNeverShows() async throws {
        let (host, window) = host(bar(.reconnecting))
        defer {
            window.contentView = nil
            window.close()
        }
        try await Task.sleep(for: .milliseconds(100))

        let replaced = ContinuousClock.now
        host.rootView = bar(.connecting)
        host.layoutSubtreeIfNeeded()
        await quiet(for: .milliseconds(300))
        host.layoutSubtreeIfNeeded()
        #expect(host.fittingSize.height == 0)

        try await eventually {
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.height == 32
        }
        #expect(replaced.duration(to: .now) >= .seconds(1), "connecting's own delay")
    }
}
