import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// Discord's stylesheet (canary 671549): 420 wide under the button, as tall as what it shows
// between 200 and 80% of the window; cards with their message 16 inside, shifted 4 left.
@MainActor
@Suite(.releasesWhatItShows)
struct PinsLayoutTests {
    @Test
    func thePopoutHangsUnderTheButtonWithItsRightEdgeOnTheButtons() {
        let frame = PinsLayout.frame(
            button: CGRect(x: 1052, y: 40, width: 32, height: 32), content: 300,
            area: CGSize(width: 1100, height: 813))

        #expect(frame == CGRect(x: 664, y: 81, width: 420, height: 357))
    }

    @Test
    func itIsAsTallAsWhatItShowsBetween200And80PercentOfTheWindow() {
        #expect(PinsLayout.headerHeight == 57)
        #expect(PinsLayout.height(content: 100, window: 813) == 200)
        #expect(PinsLayout.height(content: 300, window: 813) == 357)
        #expect(PinsLayout.height(content: 2000, window: 813) == 650)
        // CSS: the minimum wins over the maximum.
        #expect(PinsLayout.height(content: 2000, window: 200) == 200)
    }

    // The card's 1 border, 16 inside above and below the message, which starts with the list's 2
    // above a row; 402 wide: 4 left of the card's 406 inside and 24 short of its right.
    @Test
    func aCardHoldsItsMessage16InsideAboveAndBelow() {
        let message = row(1, at: berlinTime(2026, 10, 10, 12, 0), content: "short")
        let preview = MessagePreview.height(of: message.shown, spaced: false, width: 402)

        #expect(PinsLayout.cardWidth == 408)
        #expect(PinsLayout.previewWidth == 402)
        #expect(PinsLayout.cardHeight(message) == 1 + 14 + preview + 16 + 1)
    }

    func pins(_ count: Int, more: Bool = false, state: PinsState = .loaded) throws -> PinsModel {
        let fake = FakeBrowserStore()
        fake.pins = count
        fake.pinsMore = more
        fake.pinsState = state
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        session.togglePins()
        return try #require(session.pins)
    }

    // The last card's 8 is the room above Load more or the spinner: Load more 8 below the card
    // and 16 above the bottom, the spinner 32 from both.
    @Test
    func loadMoreAndTheNextPagesSpinnerTakeTheirRoomUnderTheCards() throws {
        let more = try pins(2, more: true)
        let cards = PinsLayout.listTop + more.rows.map { PinsLayout.cardHeight($0) + PinsLayout.cardGap }.reduce(0, +)
        #expect(more.offersMore)
        #expect(PinsLayout.contentHeight(more, upTo: 2000, scrollers: .overlay) == cards + 32 + 16)

        let loading = try pins(2, more: true, state: .loading)
        #expect(loading.loadingMore)
        #expect(PinsLayout.contentHeight(loading, upTo: 2000, scrollers: .overlay) == cards + 32 + 32 + 24)

        #expect(PinsLayout.contentHeight(try pins(2), upTo: 2000, scrollers: .overlay) == cards)
    }

    // Akari: a failed first page or reload with cards: the failed state's words 8 under the last
    // card, Try Again 16 under them and 16 above the bottom; with more to come, Load more alone.
    @Test
    func tryAgainUnderTheCardsTakesItsRoomWithItsWords() throws {
        let failed = try pins(2, state: .failed)
        let cards = PinsLayout.listTop + failed.rows.map { PinsLayout.cardHeight($0) + PinsLayout.cardGap }.reduce(0, +)
        #expect(failed.offersRetry)
        #expect(PinsLayout.wordsHeight(PinsModel.failedText) == 20)
        #expect(PinsLayout.contentHeight(failed, upTo: 2000, scrollers: .overlay) == cards + 20 + 16 + 32 + 16)

        let more = try pins(2, more: true, state: .failed)
        #expect(more.offersMore && !more.offersRetry)
        #expect(PinsLayout.contentHeight(more, upTo: 2000, scrollers: .overlay) == cards + 32 + 16)
    }

    // The first page's spinner 100 under the header and 120 above the bottom; Try Again 16 under
    // the failed state's words and 32 above the bottom.
    @Test
    func theFirstPagesSpinnerAndTheFailedStateTakeTheirRoom() throws {
        #expect(PinsLayout.contentHeight(try pins(0, state: .loading), upTo: 2000) == 252)
        let failed = try pins(0, state: .failed)
        #expect(failed.phase == .failed)
        #expect(
            PinsLayout.contentHeight(failed, upTo: 2000)
                == PinsLayout.emptyHeight(PinsModel.failedText) + 16 + 32 + 32)
    }

    // 8 under the header, the art's 120, 20, and each line of the words 20.
    @Test
    func theEmptyStatesWordsTakeALineEach() {
        #expect(PinsLayout.emptyHeight("a") == 168)
        #expect(PinsLayout.emptyHeight("a\nb") == 188)
    }

    @Test
    func aLongListIsMeasuredOnlyAsFarAsItCanShow() throws {
        let fake = FakeBrowserStore()
        fake.pins = 40
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        session.togglePins()
        let pins = try #require(session.pins)

        let measured = PinsLayout.contentHeight(pins, upTo: 500)

        #expect(measured > 500)
        #expect(measured < 500 + PinsLayout.cardHeight(try #require(pins.rows.last)) + 200)
        #expect(PinsLayout.frame(of: pins, button: .zero, area: CGSize(width: 1100, height: 813)).height == 650)
    }

    @Test
    func pinHeightCacheReusesMeasurementsInvalidatesEditsAndSeparatesWidths() throws {
        var measurements = 0
        let cache = PinHeightCache { shown, reply, width in
            measurements += 1
            return MessagePreview.height(of: shown, reply: reply, spaced: false, width: width)
        }
        let pins = try pins(2)
        let first = try #require(pins.rows.first)
        let second = try #require(pins.rows.last)

        let h1 = PinsLayout.contentHeight(pins, upTo: 2000, heights: cache, scrollers: .overlay)
        #expect(measurements == 2)
        let h2 = PinsLayout.contentHeight(pins, upTo: 2000, heights: cache, scrollers: .overlay)
        #expect(h2 == h1)
        #expect(measurements == 2)
        _ = PinsLayout.previewHeight(first, width: PinsLayout.previewWidth, heights: cache)
        #expect(measurements == 2)

        // Different width (e.g. legacy scrollbar width 387 vs popout frame width 402) caches separately without thrashing.
        let narrowWidth = PinsLayout.previewWidth(for: PinsLayout.cardWidth(for: 405))
        _ = PinsLayout.previewHeight(first, width: narrowWidth, heights: cache)
        #expect(measurements == 3)
        _ = PinsLayout.previewHeight(first, width: PinsLayout.previewWidth, heights: cache)
        _ = PinsLayout.previewHeight(first, width: narrowWidth, heights: cache)
        #expect(measurements == 3)

        // Editing message content invalidates only the edited row.
        let editedRow = row(
            first.message.id.rawValue, at: first.message.timestamp,
            content: "edited content with\nmultiple lines")
        _ = PinsLayout.previewHeight(editedRow, width: PinsLayout.previewWidth, heights: cache)
        #expect(measurements == 4)
        _ = PinsLayout.previewHeight(second, width: PinsLayout.previewWidth, heights: cache)
        #expect(measurements == 4)

        // Reply line presence change invalidates the row.
        let withReply = MessageListModel.Row(
            id: editedRow.id, message: editedRow.message,
            reply: ReplyLine(
                channelId: editedRow.message.channelId, messageId: MessageId(rawValue: 999),
                target: .notLoaded, mentionsAuthor: false, authorName: nil))
        _ = PinsLayout.previewHeight(withReply, width: PinsLayout.previewWidth, heights: cache)
        #expect(measurements == 5)

        // clear() drops cached heights so the next pass remeasures.
        cache.clear()
        _ = PinsLayout.previewHeight(second, width: PinsLayout.previewWidth, heights: cache)
        #expect(measurements == 6)
    }
}

// The popout's content, hosted as its panel hosts it; its buttons found by their hand.
@MainActor
@Suite(.releasesWhatItShows)
final class PinsPopoutTests {
    let fake = FakeBrowserStore()
    var shift = false
    private var shown: ShownView?
    let windows = ShownWindows()

    init() {
        fake.lines = true
        fake.pins = 3
    }

    func opened() async throws -> (SessionModel, PinsModel) {
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        session.togglePins()
        let pins = try #require(session.pins)
        await pins.open()
        return (session, pins)
    }

    func host(_ pins: PinsModel, hovered: MessageId? = nil, height: CGFloat = 600) -> ShownView {
        let size = CGSize(width: PinsLayout.width, height: height)
        let view = ShownView(
            PinsPanel(pins: pins, size: size, hovered: hovered)
                .environment(\.clickModifiers) { [unowned self] in shift ? .shift : [] },
            size: size)
        shown?.close()
        shown = view
        return view
    }

    func previews(in view: ShownView) -> [MessagePreviewView] {
        all(view.host).compactMap { $0 as? MessagePreviewView }
            .sorted { view.host.convert($0.bounds, from: $0).minY < view.host.convert($1.bounds, from: $1).minY }
    }

    func all(_ view: NSView) -> [NSView] {
        view.layoutSubtreeIfNeeded()
        return [view] + view.subviews.flatMap(all)
    }

    func card(_ index: Int, in view: ShownView) throws -> NSRect {
        let preview = try #require(previews(in: view).dropFirst(index).first)
        let frame = view.host.convert(preview.bounds, from: preview)
        let width = frame.width + 2 - PinsLayout.messageShift + (24 - 16)
        return NSRect(
            x: frame.minX - 1 + PinsLayout.messageShift, y: frame.minY - 1 - PinsLayout.messageInset + PinsLayout.rowTop,
            width: width, height: frame.height + 2 * PinsLayout.messageInset + 2 - PinsLayout.rowTop)
    }

    private func pumpRunLoop() {
        RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.002))
    }

    // SwiftUI takes a press and its release over a few run loop turns.
    func click(_ rect: NSRect, in view: ShownView) async throws {
        try settleEvents(in: view.window)
        let location = view.host.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
        try await Presses.one {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                view.window.sendEvent(
                    try #require(
                        NSEvent.mouseEvent(
                            with: type, location: location, modifierFlags: [],
                            timestamp: ProcessInfo.processInfo.systemUptime,
                            windowNumber: view.window.windowNumber, context: nil, eventNumber: 0,
                            clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1)))
                for _ in 0..<3 {
                    pumpRunLoop()
                    await Task.yield()
                }
            }
        }
    }

    // Each test closes what it opened, as the app does: a list or a spinner left in a window keeps
    // the main thread busy beside every suite after it.
    func close(_ session: SessionModel) {
        shown?.close()
        shown = nil
        session.close()
        windows.expectNoneLeft()
    }

    func waitUntil(
        _ what: String = "", _ condition: () throws -> Bool,
        sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            shown?.host.layoutSubtreeIfNeeded()
            if try condition() {
                return
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        Issue.record("not within 5 s: \(what)", sourceLocation: sourceLocation)
    }

    @Test
    func theCardsShowThePinnedMessagesNewestPinFirstAndTakeNoPointer() async throws {
        let (session, pins) = try await opened()
        let view = host(pins)

        let shown = previews(in: view)
        let contents: [String] = shown.compactMap { $0.cell.message?.content }

        #expect(shown.count == 3)
        #expect(contents == FakeBrowserStore.pinTexts)
        for preview in shown {
            let middle = NSPoint(x: preview.bounds.midX, y: preview.bounds.midY)
            #expect(preview.hitTest(preview.convert(middle, to: preview.superview)) == nil)
        }
        close(session)
    }

    // Jump 8 from the card's top and right, the ✕ after it, each 32 high.
    @Test
    func jumpAndTheCrossShowOnlyOverTheirCardAtItsTopRight() async throws {
        let (session, pins) = try await opened()
        #expect(host(pins).hands().isEmpty)

        let view = host(pins, hovered: pins.rows[1].id)
        let card = try card(1, in: view)
        let hands = view.hands().sorted { $0.minX < $1.minX }

        #expect(hands.count == 2)
        let jump = try #require(hands.first)
        let cross = try #require(hands.last)
        #expect(hands.allSatisfy { card.contains($0) })
        #expect(abs(cross.maxX - (card.maxX - 1 - 8)) <= 0.5, "\(cross) in \(card)")
        #expect(abs(cross.minY - (card.minY + 1 + 8)) <= 0.5, "\(cross) in \(card)")
        #expect(cross.width == 32 && cross.height == 32)
        #expect(jump.height == 32 && abs(cross.minX - jump.maxX - 8) <= 0.5)
        close(session)
    }

    @Test
    func aCardWithoutUnpinHasJumpAlone() async throws {
        let (session, pins) = try await opened()
        let row = try #require(pins.rows.first)
        let view = ShownView(
            PinnedCard(row: row, unpins: false, busy: false, hoveredLook: true, jump: { _ in }, unpin: { _ in }),
            size: NSSize(width: PinsLayout.cardWidth, height: PinsLayout.cardHeight(row)))

        #expect(view.hands().count == 1)
        view.close()
        close(session)
    }

    @Test(arguments: [false, true])
    func jumpGoesToTheMessageAndClosesThePopoutUnlessShiftIsHeld(shift: Bool) async throws {
        let (session, pins) = try await opened()
        let target = pins.rows[1].message.id
        self.shift = shift
        let view = host(pins, hovered: pins.rows[1].id)
        let jump = try #require(view.hands().min { $0.minX < $1.minX })

        try await click(jump, in: view)

        try await waitUntil("the jump") { session.messages?.messageJump?.messageId == target }
        #expect((session.pins != nil) == shift)
        close(session)
    }

    @Test(arguments: [false, true])
    func theCrossAsksBeforeItUnpinsUnlessShiftIsHeld(shift: Bool) async throws {
        let (session, pins) = try await opened()
        let target = pins.rows[0].message.id
        self.shift = shift
        let view = host(pins, hovered: pins.rows[0].id)
        let cross = try #require(view.hands().max { $0.minX < $1.minX })

        try await click(cross, in: view)

        if shift {
            try await waitUntil("the unpin") {
                fake.account?.pinCalls.withLock { $0 }.contains("unpin \(target.rawValue)") == true
            }
            #expect(session.pinQuestion == nil)
        } else {
            try await waitUntil("the question") { session.pinQuestion != nil }
            #expect(session.pinQuestion?.row.message.id == target)
            #expect(session.pinQuestion?.pins == false)
            #expect(fake.account?.pinCalls.withLock { $0 }.contains("unpin \(target.rawValue)") == false)
        }
        #expect(session.pins != nil)
        close(session)
    }

    // The protip's label in the official client's green, on the footer's band at the bottom.
    @Test
    func theEmptyStateEndsInItsProtip() async throws {
        fake.pins = 0
        let (session, pins) = try await opened()
        #expect(pins.phase == .empty)
        let height = PinsLayout.height(content: PinsLayout.contentHeight(pins, upTo: 800), window: 1000)
        let size = NSSize(width: PinsLayout.width, height: height)

        let image = try Rendered(
            PinsPanel(pins: pins, size: size).frame(width: size.width, height: size.height).ignoresSafeArea(),
            size: size)

        let footer = PinsLayout.footerHeight(pins)
        let band = try #require(image.color(4, height - 4))
        let surface = try #require(image.color(4, height - footer - 4))
        #expect(band.brightnessComponent > surface.brightnessComponent)
        // The measure is the band's: it starts where the panel's height leaves room for it.
        #expect(same(image.color(4, height - footer + 1), band))
        #expect(same(image.color(4, height - footer - 1), surface))
        var greens = 0
        for x in stride(from: CGFloat(16), to: PinsLayout.width - 16, by: 0.5) {
            for y in stride(from: height - footer + 16, to: height - 16, by: 0.5) {
                if let color = image.color(x, y), color.greenComponent > 0.5, color.redComponent < 0.4,
                    color.blueComponent < 0.5
                {
                    greens += 1
                }
            }
        }
        #expect(greens > 0, "Protip: in green")
        #expect(previews(in: host(pins)).isEmpty)
        close(session)
    }

    // Each line of the words centered: the second, shorter one too.
    @Test
    func theEmptyStatesWordsAreCentered() async throws {
        fake.pins = 0
        let (session, pins) = try await opened()
        let size = NSSize(width: PinsLayout.width, height: 400)

        let image = try Rendered(
            PinsPanel(pins: pins, size: size).frame(width: size.width, height: size.height).ignoresSafeArea(),
            size: size)

        let surface = try #require(image.color(4, 300)).brightnessComponent
        let line = PinsLayout.headerHeight + PinsLayout.emptyTop + PinsLayout.emptyArt + PinsLayout.emptyTextGap
            + TypeScale.pinsEmpty.line
        var ink: [CGFloat] = []
        for y in stride(from: line + 4, to: line + TypeScale.pinsEmpty.line - 4, by: 0.5) {
            for x in stride(from: CGFloat(0), to: size.width, by: 0.5)
            where abs((image.color(x, y)?.brightnessComponent ?? surface) - surface) > 0.2 {
                ink.append(x)
            }
        }
        let left = try #require(ink.min())
        let right = try #require(ink.max())
        #expect(abs((left + right) / 2 - size.width / 2) <= 2, "\(left)…\(right)")
        close(session)
    }

    // Akari: the official client shows a failed first page as an empty channel.
    @Test
    func aFailedFirstPageOffersToTryAgain() async throws {
        fake.pins = 0
        fake.pinsState = .failed
        let (session, pins) = try await opened()
        #expect(pins.phase == .failed)
        let view = host(pins)
        let loads = { self.fake.account?.pinCalls.withLock { $0 }.filter { $0 == "load" }.count ?? 0 }
        // The panel's opening asks too.
        try await waitUntil("opened") { loads() == 2 }
        let retry = try #require(view.hands().first)

        try await click(retry, in: view)

        try await waitUntil("asked again") { loads() == 3 }
        close(session)
    }

    // Akari: the cards stay; the failed state's words and Try Again come under the last one.
    @Test
    func aFailedReloadOffersToTryAgainUnderTheCards() async throws {
        fake.pinsState = .failed
        let (session, pins) = try await opened()
        #expect(pins.offersRetry)
        let view = host(pins, height: PinsLayout.contentHeight(pins, upTo: 2000) + PinsLayout.headerHeight)
        let loads = { self.fake.account?.pinCalls.withLock { $0 }.filter { $0 == "load" }.count ?? 0 }
        try await waitUntil("opened") { loads() == 2 }
        let last = try card(2, in: view)
        let hands = view.hands()
        let retry = try #require(hands.first)

        #expect(hands.count == 1)
        let top = last.maxY + PinsLayout.moreTop + PinsLayout.wordsHeight(PinsModel.failedText) + PinsLayout.retryTop
        #expect(abs(retry.minY - top) <= 0.5, "\(retry) under \(last)")
        #expect(abs(retry.midX - (PinsLayout.listLeading + PinsLayout.width - PinsLayout.cardTrailing) / 2) <= 1, "\(retry)")
        try await click(retry, in: view)

        try await waitUntil("asked again") { loads() == 3 }
        close(session)
    }

    var mores: Int {
        fake.account?.pinCalls.withLock { $0 }.filter { $0 == "more" }.count ?? 0
    }

    // The short list ends in view, so its end asks first; a page that brings nothing spends it, and
    // then only the button asks.
    @Test
    func loadMoreAsksForTheNextPageWhileDiscordHasMore() async throws {
        fake.pinsMore = true
        let (session, pins) = try await opened()
        let height = PinsLayout.contentHeight(pins, upTo: 2000) + PinsLayout.headerHeight
        let view = host(pins, height: height)
        try await waitUntil("the end's page") { mores == 1 && pins.offersMore }
        let more = try #require(view.hands().first)

        #expect(abs(more.width - (PinsLayout.width - PinsLayout.listLeading - 2 * PinsLayout.moreInset)) <= 4, "\(more)")
        try await click(more, in: view)

        try await waitUntil("the button's page") { mores == 2 }
        close(session)
    }

    // Discord asks for the next page within 250 of the list's end.
    @Test
    func scrollingNearTheEndAsksForTheNextPage() async throws {
        fake.pins = 40
        fake.pinsMore = true
        let (session, pins) = try await opened()
        let view = host(pins)
        let scroll = try #require(all(view.host).compactMap { $0 as? NSScrollView }.first)
        let document = try #require(scroll.documentView)
        #expect(document.frame.height > 2000)

        let clip = scroll.contentView
        let above = document.frame.height - clip.bounds.height - 200
        clip.scroll(to: NSPoint(x: 0, y: document.isFlipped ? above : 200))
        scroll.reflectScrolledClipView(clip)

        try await waitUntil("the next page") { mores == 1 }
        close(session)
    }

    @Test
    func aPinTheCoreDoesntLetTheUserUnpinHasJumpAlone() async throws {
        fake.unpinnable = false
        let (session, pins) = try await opened()

        let view = host(pins, hovered: pins.rows[0].id)

        #expect(view.hands().count == 1)
        close(session)
    }

    // While its unpin is on its way the ✕ is a spinner without the hand; Jump keeps its own.
    // The ✕'s action, not a click: AppKit drops a press while another test's is still held.
    @Test
    func theCrossIsASpinnerWhileItsUnpinIsOnItsWay() async throws {
        fake.holdsUnpins = true
        let (session, pins) = try await opened()
        let view = host(pins, hovered: pins.rows[0].id)
        let cross = try #require(view.hands().max { $0.minX < $1.minX })

        pins.unpin(pins.rows[0], shift: true)

        try await waitUntil("busy") { pins.unpinning.contains(pins.rows[0].message.id) }
        var spinner: NSView?
        try await waitUntil("the spinner") {
            spinner = all(view.host).first { $0 is NSProgressIndicator }
            return spinner != nil
        }
        let place = view.host.convert(try #require(spinner).bounds, from: spinner)
        #expect(cross.contains(NSPoint(x: place.midX, y: place.midY)), "\(place) in \(cross)")
        #expect(view.hands().count == 1)
        close(session)
    }

    @Test
    func theNextPagesSpinnerShowsUnderTheCards() async throws {
        fake.pinsMore = true
        fake.pinsState = .loading
        let (session, pins) = try await opened()
        #expect(pins.loadingMore)
        let view = host(pins, height: PinsLayout.contentHeight(pins, upTo: 2000) + PinsLayout.headerHeight)

        let last = try card(2, in: view)
        let spinner = try #require(all(view.host).first { $0 is NSProgressIndicator })

        #expect(view.host.convert(spinner.bounds, from: spinner).minY >= last.maxY)
        close(session)
    }

    // 8 under the header's 57, and 8 apart.
    @Test
    func theCardsStartUnderTheHeaderAndStand8Apart() async throws {
        let (session, pins) = try await opened()
        let view = host(pins)

        let first = try card(0, in: view)
        let second = try card(1, in: view)

        #expect(abs(first.minY - (PinsLayout.headerHeight + PinsLayout.listTop)) <= 0.5, "\(first)")
        #expect(abs(second.minY - first.maxY - PinsLayout.cardGap) <= 0.5, "\(first) \(second)")
        close(session)
    }

    // A pinned reply's card has its line, and its images come from the session's cache.
    @Test
    func aCardShowsItsReplyLineWithTheSessionsImages() async throws {
        fake.pinnedReply = true
        let (session, pins) = try await opened()
        let size = CGSize(width: PinsLayout.width, height: 600)
        let view = ShownView(PinsPanel(pins: pins, size: size).imageEnvironment(session), size: size)

        let preview = try #require(previews(in: view).first)

        #expect(!preview.cell.replyLine.isHidden)
        #expect(preview.cell.images === session.images)
        view.close()
        close(session)
    }

    @Test
    func theFirstPageShowsTheSpinner() async throws {
        fake.pins = 0
        fake.pinsState = .loading
        let (session, pins) = try await opened()
        let view = host(pins)

        #expect(pins.phase == .loading)
        #expect(all(view.host).contains { $0 is NSProgressIndicator })
        close(session)
    }

    @Test
    func aPinnedPreviewSkipsRedundantReconfigurationAndInvalidatesOnChange() throws {
        let calendar = Calendar.current
        let start = calendar.startOfDay(for: Date().addingTimeInterval(-3 * 86_400))
        let past = start.addingTimeInterval(12 * 3_600)
        let dayAfter = try #require(calendar.date(byAdding: .day, value: 1, to: past))
        let sameDay = dayAfter.addingTimeInterval(3_600)
        let later = try #require(calendar.date(byAdding: .day, value: 2, to: past))
        let initial = row(1, at: past, content: "before")
        let edited = row(1, at: past, content: "after")
        let cache1 = ImageCache(source: FakeImageSource.failing())
        let cache2 = ImageCache(source: FakeImageSource.failing())
        let size = NSSize(width: PinsLayout.previewWidth, height: 120)

        let expectedDayAfter = MessageFormat.groupTime(
            past, now: dayAfter, calendar: .current, locale: .current)
        let expectedLater = MessageFormat.groupTime(
            past, now: later, calendar: .current, locale: .current)
        let expectedToday = MessageFormat.groupTime(
            past, now: Date(), calendar: .current, locale: .current)
        #expect(expectedDayAfter != expectedLater)
        #expect(expectedDayAfter != expectedToday)

        let view = ShownView(
            PinnedPreview(row: initial, now: dayAfter).environment(\.imageCache, cache1), size: size)
        defer {
            view.close()
            windows.expectNoneLeft()
        }

        let preview = try #require(previews(in: view).first)
        let visibleLabels: () -> [String] = {
            self.all(preview.cell).compactMap { view in
                guard let field = view as? NSTextField, !field.isHidden else { return nil }
                return field.stringValue
            }
        }
        #expect(visibleLabels().contains(expectedDayAfter))
        #expect(preview.cell.message?.content == "before")
        #expect(preview.cell.images === cache1)

        // Same row, same cache, the same day: nothing to write again.
        preview.cell.images = nil
        view.host.rootView = AnyView(
            PinnedPreview(row: initial, now: sameDay).environment(\.imageCache, cache1)
                .frame(width: size.width, height: size.height))
        view.host.layoutSubtreeIfNeeded()
        #expect(try #require(previews(in: view).first) === preview)
        #expect(preview.cell.images == nil)
        #expect(visibleLabels().contains(expectedDayAfter))

        // Without a time of its own, today's.
        view.host.rootView = AnyView(
            PinnedPreview(row: initial, now: nil).environment(\.imageCache, cache1)
                .frame(width: size.width, height: size.height))
        view.host.layoutSubtreeIfNeeded()
        #expect(visibleLabels().contains(expectedToday))
        #expect(preview.cell.images === cache1)

        // Mutated row invalidates.
        view.host.rootView = AnyView(
            PinnedPreview(row: edited, now: nil).environment(\.imageCache, cache1)
                .frame(width: size.width, height: size.height))
        view.host.layoutSubtreeIfNeeded()
        #expect(preview.cell.message?.content == "after")

        // Replaced ImageCache invalidates.
        view.host.rootView = AnyView(
            PinnedPreview(row: edited, now: nil).environment(\.imageCache, cache2)
                .frame(width: size.width, height: size.height))
        view.host.layoutSubtreeIfNeeded()
        #expect(preview.cell.images === cache2)

        // Explicit new `now` invalidates.
        view.host.rootView = AnyView(
            PinnedPreview(row: edited, now: later).environment(\.imageCache, cache2)
                .frame(width: size.width, height: size.height))
        view.host.layoutSubtreeIfNeeded()
        #expect(visibleLabels().contains(expectedLater))
    }

    @Test
    func cardsAndUnpinButtonFitInsideLegacyScrollbars() async throws {
        fake.pins = 8
        let (session, pins) = try await opened()
        let view = host(pins, hovered: pins.rows[0].id, height: 320)
        let scroll = try #require(all(view.host).compactMap { $0 as? NSScrollView }.first)
        scroll.scrollerStyle = .legacy
        scroll.hasVerticalScroller = true
        scroll.tile()
        view.host.layoutSubtreeIfNeeded()

        let clipMaxX = view.host.convert(scroll.contentView.bounds, from: scroll.contentView).maxX
        #expect(clipMaxX < PinsLayout.width - 5, "legacy scroller should narrow the clip view: \(clipMaxX)")

        try await waitUntil("card fits legacy scroller") {
            guard let firstCard = try? self.card(0, in: view) else { return false }
            return firstCard.maxX <= clipMaxX - PinsLayout.cardTrailing + 0.5
        }
        let firstCard = try card(0, in: view)
        let cross = try #require(view.hands().max { $0.minX < $1.minX })
        #expect(firstCard.maxX <= clipMaxX - PinsLayout.cardTrailing + 0.5, "\(firstCard) vs \(clipMaxX)")
        #expect(cross.maxX <= clipMaxX, "\(cross) vs \(clipMaxX)")
        close(session)
    }

    // Words that take a line more beside a legacy scroller than without one.
    func wrappingBesideTheScroller(at narrow: CGFloat) throws -> String {
        let texts = ["a", "pin", "pinned"].flatMap { word in
            (1...120).map { Array(repeating: word, count: $0).joined(separator: " ") }
        }
        return try #require(
            texts.first { text in
                let shown = row(1, at: FakeBrowserStore.now, content: text)
                return PinsLayout.previewHeight(shown, width: narrow)
                    > PinsLayout.previewHeight(shown, width: PinsLayout.previewWidth)
            })
    }

    // Shown always, a legacy scroller narrows the cards, and the popout is as tall as they are then.
    @Test
    func besideALegacyScrollerThePopoutIsMeasuredAtTheCardsWidth() async throws {
        let beside = PinsLayout.width - NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        #expect(PinsLayout.listWidth(.legacy) == beside)
        let cardWidth = PinsLayout.cardWidth(for: beside)
        fake.pins = 1
        fake.pinText = try self.wrappingBesideTheScroller(at: PinsLayout.previewWidth(for: cardWidth))
        let (session, pins) = try await opened()
        let view = host(pins)
        let scroll = try #require(all(view.host).compactMap { $0 as? NSScrollView }.first)
        scroll.scrollerStyle = .legacy
        scroll.autohidesScrollers = false
        scroll.hasVerticalScroller = true
        scroll.tile()
        view.host.layoutSubtreeIfNeeded()

        try await waitUntil("the card beside the scroller") {
            (try? self.card(0, in: view).width) == cardWidth
        }
        let first = try self.card(0, in: view)
        #expect(
            PinsLayout.contentHeight(pins, upTo: 2000, scrollers: .legacy)
                == PinsLayout.listTop + first.height + PinsLayout.cardGap)
        #expect(
            PinsLayout.contentHeight(pins, upTo: 2000, scrollers: .overlay)
                < PinsLayout.listTop + first.height + PinsLayout.cardGap)
        close(session)
    }
}

// The header's button: its dot while the channel has pins the user hasn't seen, dimmed and without
// the hand behind the age gate, no tooltip while its popout is open.
@MainActor
@Suite(.releasesWhatItShows)
struct PinsButtonTests {
    let windows = ShownWindows()

    func rendered(
        unread: Bool, selected: Bool = false, disabled: Bool = false, hovered: Bool? = nil,
        theme: NSAppearance.Name = .darkAqua
    ) throws -> Rendered {
        try Rendered(
            PinsButton(selected: selected, unread: unread, disabled: disabled, hovered: hovered) {}
                .frame(width: 48, height: 48)
                .background(Color(nsColor: Palette.chat))
                .ignoresSafeArea(),
            appearance: theme, size: NSSize(width: 48, height: 48))
    }

    func reddish(_ color: NSColor?) -> Bool {
        guard let color else {
            return false
        }
        return color.redComponent > 0.75 && color.redComponent - color.greenComponent > 0.35
            && color.redComponent - color.blueComponent > 0.35
    }

    // The 32 box at 8, 8; the pin's 20 in its middle, from 14 to 34; the dot and its ring end 3
    // past the pin's corner.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theDotShowsAtThePinsBottomRightOnlyWhileUnread(theme: NSAppearance.Name) throws {
        let dot = try rendered(unread: true, theme: theme)
        let plain = try rendered(unread: false, theme: theme)
        let middle = 34 + PinsButton.dotRing + 1 - PinsButton.dotRing - PinsButton.dot / 2

        #expect(reddish(dot.color(middle, middle)))
        #expect(!reddish(plain.color(middle, middle)))
        // The ring: the header's color between the dot and the pin.
        let ring = middle - PinsButton.dot / 2 - PinsButton.dotRing / 2
        #expect(same(dot.color(ring, middle), plain.color(4, 4)))
    }

    // The most any pixel of the pin's 20 box stands out from the header's color.
    func ink(_ image: Rendered) -> CGFloat {
        let header = image.color(4, 4)?.brightnessComponent ?? 0
        var most: CGFloat = 0
        for x in stride(from: CGFloat(14), to: 34, by: 0.5) {
            for y in stride(from: CGFloat(14), to: 34, by: 0.5) {
                most = max(most, abs((image.color(x, y)?.brightnessComponent ?? header) - header))
            }
        }
        return most
    }

    // Dimmed by its disabled state alone: an opacity over it would leave a quarter.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func behindTheAgeGateItIsDimmedToAboutHalfWithoutTheHand(theme: NSAppearance.Name) throws {
        let enabled = try rendered(unread: false, theme: theme)
        let disabled = try rendered(unread: false, disabled: true, theme: theme)

        let share = ink(disabled) / ink(enabled)
        #expect(share > 0.4 && share < 0.7, "\(share)")
        let size = NSSize(width: 48, height: 48)
        let shown = ShownView(PinsButton(selected: false, unread: false) {}, size: size)
        let gated = ShownView(PinsButton(selected: false, unread: false, disabled: true) {}, size: size)
        #expect(shown.hands().count == 1)
        #expect(gated.hands().isEmpty)
        shown.close()
        gated.close()
        windows.expectNoneLeft()
    }

    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func whileThePopoutIsOpenItIsSelected(theme: NSAppearance.Name) throws {
        let rest = try rendered(unread: false, theme: theme)
        let selected = try rendered(unread: false, selected: true, theme: theme)

        #expect(ink(selected) > ink(rest) + 0.1, "\(ink(selected)) against \(ink(rest))")
    }

    // At a fixed scale, as a screen of either kind draws it.
    func drawn(unread: Bool, scale: CGFloat) throws -> NSBitmapImageRep {
        let window = ScaledWindow.make(scale: scale)
        window.appearance = NSAppearance(named: .darkAqua)
        let host = NSHostingView(
            rootView: PinsButton(selected: false, unread: unread) {}
                .frame(width: 48, height: 48)
                .background(Color(nsColor: Palette.chat))
                .ignoresSafeArea())
        window.setContentSize(NSSize(width: 48, height: 48))
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        return rep
    }

    // The ring is the header's color between the dot and the pin, also where it covers the pin:
    // every pixel wholly inside the ring's band, whatever the scale.
    @Test(arguments: [1, 2] as [CGFloat])
    func theDotsRingCoversThePin(scale: CGFloat) throws {
        let plain = try drawn(unread: false, scale: scale)
        let dot = try drawn(unread: true, scale: scale)
        let brightness = { (rep: NSBitmapImageRep, x: Int, y: Int) in
            rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)?.brightnessComponent ?? 0
        }
        let header = brightness(plain, Int(4 * scale), Int(4 * scale))
        let middle = 34 + PinsButton.dotRing + 1 - PinsButton.dotRing - PinsButton.dot / 2
        let band = PinsButton.dot / 2 + PinsButton.dotRing / 2
        let slack = PinsButton.dotRing / 2 - 0.5.squareRoot() / scale
        var covered = 0
        for x in Int((middle - 7) * scale)..<Int((middle + 7) * scale) {
            for y in Int((middle - 7) * scale)..<Int((middle + 7) * scale) {
                let center = (x: (CGFloat(x) + 0.5) / scale, y: (CGFloat(y) + 0.5) / scale)
                guard abs(hypot(center.x - middle, center.y - middle) - band) <= slack,
                    abs(brightness(plain, x, y) - header) > 0.15
                else {
                    continue
                }
                covered += 1
                #expect(abs(brightness(dot, x, y) - header) < 0.05, "\(x), \(y) at \(scale)x")
            }
        }
        #expect(covered > 0, "the ring lies over the pin")
    }

    // Hover lights an enabled button, not one behind the age gate.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func hoverLightsTheButtonOnlyWhereItCanBeUsed(theme: NSAppearance.Name) throws {
        var looks: [Bool: (rest: CGFloat, hovered: CGFloat)] = [:]
        for disabled in [false, true] {
            let rest = try rendered(unread: false, disabled: disabled, hovered: false, theme: theme)
            let hovered = try rendered(unread: false, disabled: disabled, hovered: true, theme: theme)
            looks[disabled] = (ink(rest), ink(hovered))
        }

        let enabled = try #require(looks[false])
        let gated = try #require(looks[true])
        #expect(enabled.hovered > enabled.rest + 0.05, "\(looks)")
        #expect(abs(gated.hovered - gated.rest) < 0.02, "\(looks)")
    }

    @Test
    func itsTooltipGoesWhileThePopoutIsOpen() {
        #expect(PinsButton.tooltip(selected: false) == "Pinned Messages")
        #expect(PinsButton.tooltip(selected: true) == "")
    }
}
