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
}
