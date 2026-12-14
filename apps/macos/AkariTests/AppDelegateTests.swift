import AkariKit
import AppKit
import Testing

@testable import Akari

@MainActor
struct AppDelegateTests {
    final class Replies {
        var all: [Bool] = []
        let received = Gate()
    }

    let replies = Replies()

    func delegate(quit: ((Duration) async -> Void)?) -> AppDelegate {
        let delegate = AppDelegate()
        delegate.limit = .milliseconds(30)
        delegate.quit = quit
        delegate.reply = { [replies] in
            replies.all.append($0)
            replies.received.fire()
        }
        return delegate
    }

    @Test
    func quittingRepliesEvenWhenTheFlushHangs() async {
        let flushEntered = Gate()
        let releaseFlush = Gate()
        var flushFinished = false
        let delegate = delegate { _ in
            flushEntered.fire()
            await releaseFlush.wait()
            flushFinished = true
        }

        let started = ContinuousClock.now

        let answer = delegate.applicationShouldTerminate(NSApplication.shared)
        await flushEntered.wait()
        await replies.received.wait()

        #expect(answer == .terminateLater)
        #expect(replies.all == [true])
        #expect(!flushFinished, "replied because the limit expired before the flush finished")
        // The limit and the delegate's 500 ms on top of it.
        #expect(started.duration(to: .now) < .seconds(1))
        releaseFlush.fire()
    }

    @Test
    func quittingWaitsForTheFlush() async {
        final class Flush {
            var limit: Duration?
        }
        let flush = Flush()
        let entered = Gate()
        let release = Gate()
        let delegate = delegate { limit in
            flush.limit = limit
            entered.fire()
            await release.wait()
        }
        delegate.limit = .seconds(30)

        let answer = delegate.applicationShouldTerminate(NSApplication.shared)
        await entered.wait()
        await quiet(for: .milliseconds(150))

        #expect(answer == .terminateLater)
        #expect(flush.limit == .seconds(30))
        #expect(replies.all.isEmpty)

        release.fire()
        await replies.received.wait()

        #expect(replies.all == [true])
    }

    @Test
    func withoutAnAppQuittingIsImmediate() {
        let delegate = delegate(quit: nil)

        #expect(delegate.applicationShouldTerminate(NSApplication.shared) == .terminateNow)
        #expect(replies.all.isEmpty)
    }

    // The centre hands a click that launched Akari to the delegate it has once launching ends.
    @Test
    func theCentreIsHeardFromLaunchOnUnlessTesting() {
        let delegate = AppDelegate()
        var heard: [NotificationDelegate] = []

        delegate.launching(testing: false) { heard.append($0) }

        #expect(heard.count == 1)
        #expect(heard.first === delegate.notifications)
    }

    // The session lives on without its window: notifications, the Dock's badge and the cache.
    @Test
    func closingTheLastWindowKeepsAkariRunning() {
        #expect(!AppDelegate().applicationShouldTerminateAfterLastWindowClosed(NSApp))
    }

    @Test
    func theDockReopensTheWindowOnlyWhenNoneShows() {
        let delegate = AppDelegate()
        var shown = 0
        delegate.attach(nil) { shown += 1 }

        #expect(delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: true))
        #expect(shown == 0)
        #expect(!delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
        #expect(shown == 1)
    }

    @Test
    func theAppQuitsReopensAndOpensClicksThroughTheDelegate() async throws {
        let delegate = AppDelegate()
        let app = AppModel(client: IdleClient(), memory: AccountMemory(defaults: MemoryDefaults()))
        var shown = 0

        delegate.attach(app) { shown += 1 }

        app.bringForward()
        #expect(shown == 1)
        let open = try #require(delegate.notifications.open)
        open(
            NotificationRoute(
                account: UserId(rawValue: 42), channel: ChannelId(rawValue: 10), guild: nil,
                message: MessageId(rawValue: 500)))
        #expect(shown == 2, "the click brings the window forward")
        let quit = try #require(delegate.quit)
        await quit(.milliseconds(10))
    }

    @Test
    func withoutAnAppOnlyTheWindowIsAttached() {
        let delegate = AppDelegate()
        var shown = 0

        delegate.attach(nil) { shown += 1 }

        #expect(delegate.quit == nil)
        #expect(delegate.notifications.open == nil)
        _ = delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false)
        #expect(shown == 1)
    }

    // Design B.7: SwiftUI keeps a closed `Window` with its views and state, and the window's
    // own `openWindow` brings the same one back, here through the Dock's reopen.
    @Test
    func closingTheWindowKeepsAkariRunningAndAClickReopensIt() async throws {
        let window = try await mainWindow()
        let content = try #require(window.contentView)
        defer { TestHost.keepOutOfSight(window) }

        window.performClose(nil)
        try await waitUntil("closed") { !window.isVisible }

        #expect(NSApp.windows.contains(window), "kept while closed")
        let delegate = try #require(NSApp.delegate)
        #expect(delegate.applicationShouldHandleReopen?(NSApp, hasVisibleWindows: false) == false)
        try await waitUntil("reopened") { window.isVisible }
        #expect(window.contentView === content, "the same views")
    }

    private func mainWindow() async throws -> NSWindow {
        var found: NSWindow?
        try await waitUntil("main window") {
            found = NSApp.windows.first { $0.isVisible && $0.identifier?.rawValue == "main" }
            return found != nil
        }
        return try #require(found)
    }
}

// A client that is never asked for anything: the app stays on its start screen.
nonisolated private final class IdleClient: DiscordClient, @unchecked Sendable {
    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }
}
