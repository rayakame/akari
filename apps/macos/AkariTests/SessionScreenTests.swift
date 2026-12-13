import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

@MainActor
struct SessionScreenTests {
    func session(_ account: GuildAccount, defaults: UserDefaults) -> SessionModel {
        let session = SessionModel(
            userId: UserId(rawValue: 1), account: account,
            memory: AccountMemory(defaults: defaults)
        ) { _ in }
        session.open(.guild(GuildId(rawValue: 1)))
        return session
    }

    func waitForLoad(_ account: GuildAccount) async throws {
        try await eventually { account.loads.withLock { $0 } > 0 }
    }

    // A reconnect replaces the session with one for the same channel.
    @Test
    func aNewSessionForTheSameChannelLoadsIt() async throws {
        let defaults = MemoryDefaults()
        let first = GuildAccount()
        let second = GuildAccount()
        let firstSession = session(first, defaults: defaults)
        var secondSession: SessionModel?
        let host = NSHostingView(
            rootView: AnyView(SessionScreen(session: firstSession)))
        let window = TestWindow.make(size: NSSize(width: 1100, height: 600))
        window.contentView = host
        window.orderFrontRegardless()
        defer {
            firstSession.close()
            secondSession?.close()
            close(window)
        }
        try await waitForLoad(first)
        #expect(first.loads.withLock { $0 } == 1)

        let next = session(second, defaults: defaults)
        secondSession = next
        host.rootView = AnyView(SessionScreen(session: next))
        try await waitForLoad(second)

        #expect(second.loads.withLock { $0 } == 1)
    }

    // SwiftUI applies a change over a few run loop turns; at most 5 s.
    func waitUntil(
        _ host: NSView, _ condition: () throws -> Bool,
        sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        try await AkariTests.waitUntil(
            layingOut: host, condition, sourceLocation: sourceLocation)
    }

    // Once the list's newest row is that message and the list has stopped moving.
    func shown(_ newest: MessageId, in host: NSView) async throws -> MessageTableView {
        var table: MessageTableView?
        var last: NSPoint?
        try await waitUntil(host) {
            guard let shown = descendantViews(MessageTableView.self, in: host).first,
                let items = (shown.delegate as? MessageTableController)?.timeline.items,
                items.last(where: { if case .message = $0 { true } else { false } })?.id
                    == .message(newest)
            else {
                return false
            }
            let origin = shown.enclosingScrollView?.contentView.bounds.origin
            defer { last = origin }
            table = shown
            return origin == last
        }
        return try #require(table)
    }

    func formattedSession(_ account: FormattedAccount) -> SessionModel {
        let session = SessionModel(
            userId: UserId(rawValue: 1), account: account,
            memory: AccountMemory(defaults: MemoryDefaults())
        ) { _ in }
        session.start()
        session.open(.guild(GuildId(rawValue: 1)))
        session.open(channel: FormattedStore.channelIds[0])
        return session
    }

    func shownWindow(_ host: NSView) -> NSWindow {
        let window = TestWindow.make(size: NSSize(width: 1100, height: 600))
        window.contentView = host
        window.orderFrontRegardless()
        return window
    }

    func close(_ window: NSWindow, _ session: SessionModel? = nil) {
        session?.close()
        window.contentView = nil
        window.close()
    }

    // How far the newest row reaches below what the list shows above its bottom inset.
    func newestRowHidden(in host: NSView) throws -> CGFloat {
        let table = try #require(descendantViews(MessageTableView.self, in: host).first)
        let scroll = try #require(table.enclosingScrollView)
        let newest = table.rect(ofRow: table.numberOfRows - 1)
        return newest.maxY - (scroll.contentView.bounds.maxY - scroll.contentInsets.bottom)
    }

    @Test(arguments: [false, true])
    func returningToAChannelLeftAtTheBottomShowsItsNewestMessage(arrivals: Bool) async throws {
        let account = FormattedAccount(contents: FormattedSamples.contents)
        let store = account.formattedStore
        let (first, second) = (FormattedStore.channelIds[0], FormattedStore.channelIds[1])
        let session = formattedSession(account)
        let host = NSHostingView(rootView: SessionScreen(session: session))
        let window = shownWindow(host)
        defer { close(window, session) }
        _ = try await shown(store.newest(of: first), in: host)
        #expect(try newestRowHidden(in: host) <= 0.5)

        session.open(channel: second)
        _ = try await shown(store.newest(of: second), in: host)
        if arrivals {
            store.add(3, to: first)
        }
        session.open(channel: first)
        _ = try await shown(store.newest(of: first), in: host)

        #expect(try newestRowHidden(in: host) <= 0.5)
    }

    // The composer's box is its field's scroll view, in window coordinates.
    func composerBox(in host: NSView) throws -> NSRect {
        let field = try #require(descendantViews(ComposerTextView.self, in: host).first?.enclosingScrollView)
        return field.convert(field.bounds, to: nil)
    }

    // As in the official client: messages scroll on under the strip above the composer, and its
    // texts stay readable on a backdrop.
    @Test
    func theListRunsBehindTheStatusStripDownToTheComposer() async throws {
        let account = FormattedAccount(
            contents: ["test"], formattedEvery: 1000,
            slowmode: Slowmode(interval: 30, exempt: false, until: nil), mentioned: true)
        let model = formattedSession(account)
        let host = NSHostingView(rootView: SessionScreen(session: model))
        let window = shownWindow(host)
        defer { close(window, model) }
        let table = try await shown(
            account.formattedStore.newest(of: FormattedStore.channelIds[0]), in: host)
        let scroll = try #require(table.enclosingScrollView)
        let box = try composerBox(in: host)
        let list = scroll.convert(scroll.bounds, to: nil)
        let stripTop = box.maxY + ComposerStatus.height

        #expect(abs(list.minY - box.maxY) <= 0.5, "list \(list), composer \(box)")
        let newest = table.convert(table.rect(ofRow: table.numberOfRows - 1), to: nil)
        #expect(newest.minY >= stripTop - 0.5, "newest \(newest), strip top \(stripTop)")

        // The newest row, tinted for its mention, moves down behind the strip.
        let clip = scroll.contentView
        clip.scroll(to: NSPoint(x: 0, y: clip.bounds.minY - 32))
        scroll.reflectScrolledClipView(clip)
        host.layoutSubtreeIfNeeded()
        let topDownY = max(0, host.bounds.height - (stripTop + 12))
        let stripHeight = min(host.bounds.height - topDownY, (stripTop + 12) - max(0, box.minY - 4))
        let captureRect =
            host.isFlipped
            ? NSRect(x: 0, y: topDownY, width: host.bounds.width, height: stripHeight)
            : NSRect(
                x: 0, y: host.bounds.height - (topDownY + stripHeight),
                width: host.bounds.width, height: stripHeight)
        let rep = try #require(host.bitmapImageRepForCachingDisplay(in: captureRect))
        host.cacheDisplay(in: captureRect, to: rep)
        let rendered = Rendered(rep: rep, scale: CGFloat(rep.pixelsWide) / captureRect.width)
        let color = { (x: CGFloat, y: CGFloat) in
            rendered.color(x, (host.bounds.height - y) - topDownY)
        }
        let stripMiddle = box.maxY + ComposerStatus.height / 2
        let inStrip = color(list.midX, stripMiddle)
        let inRow = color(list.midX, stripTop + 4)
        let chat = color(list.minX + 3, box.midY)

        #expect(same(inStrip, inRow), "\(String(describing: inStrip)) \(String(describing: inRow))")
        #expect(!same(inStrip, chat))
        // Inside the slowmode text's backdrop, right of its last glyph.
        #expect(same(color(list.maxX - 14, stripMiddle), chat))
    }

    @Test
    func anEndedSessionEndsItsLinkConfirmation() async throws {
        let recorder = LinkTests.Recorder()
        let follower = recorder.follower(
            TrustedLinks(account: UserId(rawValue: 1), defaults: MemoryDefaults()))
        let account = FormattedAccount(contents: ["test"])
        let model = formattedSession(account)
        let host = NSHostingView(
            rootView: AnyView(SessionScreen(session: model, links: follower)))
        let window = shownWindow(host)
        defer { close(window, model) }
        try await waitUntil(host) { !descendantViews(MessageTableView.self, in: host).isEmpty }
        follower.follow(try #require(URL(string: "https://example.com/a")), masked: true)

        host.rootView = AnyView(Color.clear)
        try await waitUntil(host) { recorder.dismissed > 0 }

        #expect(recorder.dismissed == 1)
    }

    @Test
    func shiftEscapeInTheComposerMarksTheServerRead() async throws {
        let account = GuildAccount()
        let model = session(account, defaults: MemoryDefaults())
        let host = NSHostingView(
            rootView: SessionScreen(session: model))
        let window = shownWindow(host)
        defer { close(window, model) }
        var found: ComposerTextView?
        try await waitUntil(host) {
            found = descendantViews(ComposerTextView.self, in: host).first
            return found != nil
        }
        let composer = try #require(found)

        let shiftEscape = try #require(escapeKey(.shift))
        composer.currentEvent = { shiftEscape }
        composer.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(account.markedGuildsRead.withLock { $0 } == [[GuildId(rawValue: 1)]])
        #expect(account.markedRead.withLock { $0 }.isEmpty)

        let escape = try #require(escapeKey())
        composer.currentEvent = { escape }
        composer.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        try await waitUntil(host) { !account.markedRead.withLock { $0 }.isEmpty }
        #expect(account.markedRead.withLock { $0 } == [ChannelId(rawValue: 11)])
        #expect(account.markedGuildsRead.withLock { $0 }.count == 1)
    }

    // Cmd+. comes from the window as the same command; its mark as read would land first.
    @Test
    func escapeStillMarksRead() async throws {
        let account = GuildAccount()
        let model = session(account, defaults: MemoryDefaults())
        let host = NSHostingView(
            rootView: SessionScreen(session: model))
        let window = shownWindow(host)
        defer { close(window, model) }
        var found: MessageTableView?
        try await waitUntil(host) {
            found = descendantViews(MessageTableView.self, in: host).first
            return found != nil
        }
        let table = try #require(found)
        window.makeFirstResponder(table)

        let period = try #require(periodKey(.command))
        table.currentEvent = { period }
        table.cancelOperation(nil)
        let escape = try #require(escapeKey())
        table.currentEvent = { escape }
        table.interpretKeyEvents([escape])

        try await waitUntil(host) { !account.markedRead.withLock { $0 }.isEmpty }
        #expect(account.markedRead.withLock { $0 } == [ChannelId(rawValue: 11)])
    }

    @Test
    func anUnloadedChannelShowsPlaceholdersAndNoSpinner() async throws {
        let defaults = MemoryDefaults()
        let account = GuildAccount(holdsLoads: true)
        let model = session(account, defaults: defaults)
        let host = NSHostingView(
            rootView: SessionScreen(session: model))
        let window = TestWindow.make(size: NSSize(width: 1100, height: 600))
        window.contentView = host
        window.orderFrontRegardless()
        defer { close(window, model) }
        try await waitForLoad(account)
        try await waitUntil(host) { !descendantViews(PlaceholderCell.self, in: host).isEmpty }
        await quiet(for: .milliseconds(100))
        host.layoutSubtreeIfNeeded()

        #expect(!descendantViews(PlaceholderCell.self, in: host).isEmpty)
        #expect(descendantViews(NSProgressIndicator.self, in: host).isEmpty)
    }
}

@MainActor
struct ComposerAlignmentTests {
    // Bottom and top edges in pixels, found by scanning a column for color changes.
    func edges(_ image: Rendered, x: CGFloat) throws -> (top: Int, bottom: Int) {
        let height = CGFloat(image.rep.pixelsHigh) / image.scale
        let below = try #require(image.firstChange(at: x, above: height - 1))
        let top = try #require(image.firstChange(at: x, above: CGFloat(below - 3) / image.scale))
        return (top, below)
    }

    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theComposerLinesUpWithTheUserPanel(appearance: NSAppearance.Name) throws {
        let defaults = MemoryDefaults()
        let session = SessionModel(
            userId: UserId(rawValue: 1), account: GuildAccount(),
            memory: AccountMemory(defaults: defaults)
        ) { _ in }
        defer { session.close() }
        session.open(.guild(GuildId(rawValue: 1)))
        let image = try Rendered(SessionScreen(session: session), appearance: appearance)

        let panel = try edges(image, x: 40)
        let composer = try edges(image, x: image.width - 60)

        #expect(abs(panel.bottom - composer.bottom) <= 1, "panel \(panel), composer \(composer)")
        #expect(
            abs((panel.bottom - panel.top) - (composer.bottom - composer.top)) <= 2,
            "panel \(panel), composer \(composer)")
    }
}
