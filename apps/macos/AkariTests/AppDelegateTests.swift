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

    // The window only hides, but a window closed some other way still leaves the session on.
    @Test
    func closingTheLastWindowKeepsAkariRunning() {
        #expect(!AppDelegate().applicationShouldTerminateAfterLastWindowClosed(NSApp))
    }

    @Test
    func theDockShowsTheWindowOnlyWhenNoneShows() {
        let delegate = AppDelegate()
        var shown = 0
        delegate.attach(nil) { shown += 1 }

        #expect(delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: true))
        #expect(shown == 0)
        #expect(!delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
        #expect(shown == 1)
    }

    // A minimized main window still reopens from the Dock even when an auxiliary panel is visible.
    @Test
    func theDockReopensAMinimizedMainWindowEvenWhenAPanelShows() {
        final class MinimizedMainWindow: OutOfSightWindow {
            override var isMiniaturized: Bool { true }
        }
        let main = TestWindow.hide(
            MinimizedMainWindow(
                contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
                styleMask: [.titled, .closable], backing: .buffered, defer: false))
        main.identifier = NSUserInterfaceItemIdentifier("main")
        defer { main.close() }
        let delegate = AppDelegate()
        var shown = 0
        delegate.attach(nil) { shown += 1 }

        #expect(!delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: true))
        #expect(shown == 1)
    }

    // Before the window's content attached, SwiftUI's own reopen shows the window.
    @Test
    func theDockLeavesTheReopenToSwiftUIUntilTheWindowAttached() {
        #expect(AppDelegate().applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
    }

    // The window's opener, a click and the quit reach the attached app's session.
    @Test
    func theAppQuitsReopensAndOpensClicksThroughTheDelegate() async throws {
        let account = CrowdedAccount()
        let memory = AccountMemory(defaults: MemoryDefaults())
        memory.lastAccount = UserId(rawValue: 42)
        let app = AppModel(client: SessionClient(account: account), memory: memory)
        await app.start()
        guard case .session(let session) = app.screen else {
            Issue.record("the account wasn't restored")
            return
        }
        defer { session.close() }
        let delegate = AppDelegate()
        var shown = 0

        delegate.attach(app) { shown += 1 }

        app.bringForward()
        #expect(shown == 1)
        let open = try #require(delegate.notifications.open)
        open(
            NotificationRoute(
                account: UserId(rawValue: 42), channel: ChannelId(rawValue: 1001),
                guild: GuildId(rawValue: 1), message: MessageId(rawValue: 500)))
        #expect(shown == 2, "the click brings the window forward")
        #expect(session.messages?.channelId == ChannelId(rawValue: 1001), "and opens its channel")
        let quit = try #require(delegate.quit)
        await quit(.seconds(1))
        #expect(account.cacheFlushes.withLock { $0 } == 1, "quitting writes the session's cache")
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

    @Test
    func bringingTheMainWindowForwardUnhidesBeforeOpeningAndActivating() {
        var steps: [String] = []

        AppDelegate.bringMainWindowForward(
            unhide: { steps.append("unhide") },
            openWindow: { steps.append("open") },
            activate: { steps.append("activate") }
        )

        #expect(steps == ["unhide", "open", "activate"])
    }

}

// Restores account 42 with the given account.
nonisolated private final class SessionClient: DiscordClient, @unchecked Sendable {
    private let restored: Account

    init(account: Account) {
        restored = account
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func warmUp() {}
    override func preload(userId: UserId) {}
    override func loadToken(account: UserId) async throws -> Token? { StoredToken() }
    override func account(token: Token, userId: UserId) throws -> Account { restored }
}

nonisolated private final class StoredToken: Token, @unchecked Sendable {
    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }
}
