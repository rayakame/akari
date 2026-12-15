import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// Discord's stylesheets (0.0.427): 560 wide, as tall as what it shows up to a share of the window;
// boxes 16 apart with the message 12 under the channel's header.
@MainActor
@Suite(.releasesWhatItShows)
struct InboxLayoutTests {
    @Test
    func thePopoutHangsUnderTheButtonWithItsRightEdgeOnTheButtons() {
        let frame = InboxLayout.frame(
            button: CGRect(x: 1064, y: 4, width: 24, height: 24), content: 300,
            area: CGSize(width: 1100, height: 813))

        #expect(frame == CGRect(x: 528, y: 36, width: 560, height: 401))
    }

    @Test
    func itIsAsTallAsWhatItShowsUpToTheWindowsShare() {
        #expect(InboxLayout.headerHeight == 101)
        #expect(InboxLayout.height(content: 100, window: 1000) == 201)
        #expect(InboxLayout.height(content: 2000, window: 1000) == 700)
        #expect(InboxLayout.height(content: 2000, window: 800) == 640)
        #expect(InboxLayout.height(content: 2000, window: 700) == 595)
    }

    // The card's border, the header's 12 and 36, the message 12 under it and 12 above the border.
    @Test
    func aCardHoldsItsChannelHeaderAndItsMessage() {
        let message = row(1, at: berlinTime(2026, 10, 10, 12, 0), content: "short")
        let preview = MessagePreview.height(of: message.shown, spaced: false, width: 518)

        #expect(InboxLayout.cardWidth == 528)
        #expect(InboxLayout.previewWidth(for: InboxLayout.cardWidth) == 518)
        #expect(InboxLayout.cardHeight(preview: preview) == 1 + 12 + 36 + 12 + preview + 12 + 1)
    }

    func inbox(_ count: Int, more: Bool = false, state: MentionsState = .loaded) async throws -> InboxModel {
        let fake = FakeBrowserStore()
        fake.mentions = count
        fake.mentionsMore = more
        fake.mentionsState = state
        let session = fake.session()
        session.toggleInbox()
        return try #require(session.inbox)
    }

    // The list's 16 on top, each box and its 16; Load more's 32 and 16 under the last box's 16,
    // the spinner's 48 around it in the margin's place.
    @Test
    func theListTakesItsBoxesAndWhatComesUnderThem() async throws {
        let list = try await inbox(2)
        let boxes = list.rows.map { InboxLayout.cardHeight($0, previewWidth: 518) + 16 }.reduce(0, +)
        #expect(InboxLayout.contentHeight(list, upTo: 2000, scrollers: .overlay) == 16 + boxes)

        let more = try await inbox(2, more: true)
        #expect(more.offersMore)
        #expect(InboxLayout.contentHeight(more, upTo: 2000, scrollers: .overlay) == 16 + boxes + 32 + 16)

        let loading = try await inbox(2, more: true, state: .loading)
        #expect(loading.loadingMore)
        #expect(InboxLayout.contentHeight(loading, upTo: 2000, scrollers: .overlay) == 16 + boxes + 48 + 32 + 48 - 16)

        let failed = try await inbox(2, state: .failed)
        #expect(failed.offersRetry)
        #expect(InboxLayout.contentHeight(failed, upTo: 2000, scrollers: .overlay) == 16 + boxes + 20 + 16 + 32 + 16)
    }

    @Test
    func theFirstPagesSpinnerAndTheEmptyStateTakeTheirRoom() async throws {
        #expect(InboxLayout.contentHeight(try await inbox(0, state: .loading), upTo: 2000) == 128)
        #expect(InboxLayout.contentHeight(try await inbox(0), upTo: 2000) == 360)
        #expect(InboxLayout.contentHeight(try await inbox(0, state: .failed), upTo: 2000) == 360)
    }

    @Test
    func aLongListIsMeasuredOnlyAsFarAsItCanShow() async throws {
        let long = try await inbox(40)

        let measured = InboxLayout.contentHeight(long, upTo: 500)

        #expect(measured > 500)
        #expect(measured < 500 + 400)
        #expect(InboxLayout.frame(of: long, button: .zero, area: CGSize(width: 1100, height: 813)).height == 569)
    }
}

// The popout's content, hosted as its panel hosts it; its buttons found by their hand.
@MainActor
@Suite(.releasesWhatItShows)
final class InboxPopoutTests {
    let fake = FakeBrowserStore()
    var shift = false
    private var shown: ShownView?
    private var scrollers = NSScroller.preferredScrollerStyle
    let windows = ShownWindows()

    init() {
        fake.lines = true
        fake.mentions = 3
    }

    func opened() async throws -> (SessionModel, InboxModel) {
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        session.toggleInbox()
        let inbox = try #require(session.inbox)
        await inbox.open()
        return (session, inbox)
    }

    func host(
        _ inbox: InboxModel, height: CGFloat = 700, scrollers: NSScroller.Style = NSScroller.preferredScrollerStyle
    ) -> ShownView {
        let size = CGSize(width: InboxLayout.width, height: height)
        self.scrollers = scrollers
        let view = ShownView(
            InboxPanel(inbox: inbox, size: size, scrollers: scrollers)
                .environment(\.clickModifiers) { [unowned self] in shift ? .shift : [] },
            size: size)
        shown?.close()
        shown = view
        return view
    }

    // A lazy stack keeps a removed card's view, hidden.
    func previews(in view: ShownView) -> [MessagePreviewView] {
        descendantViews(MessagePreviewView.self, in: view.host)
            .filter { !$0.isHiddenOrHasHiddenAncestor }
            .sorted { view.host.convert($0.bounds, from: $0).minY < view.host.convert($1.bounds, from: $1).minY }
    }

    func card(_ index: Int, in view: ShownView) throws -> NSRect {
        view.host.layoutSubtreeIfNeeded()
        let preview = try #require(previews(in: view).dropFirst(index).first)
        let frame = view.host.convert(preview.bounds, from: preview)
        let top = 1 + InboxLayout.channelTop + InboxLayout.channelRow + InboxLayout.messageMargin
        return NSRect(
            x: frame.minX - 1, y: frame.minY - top, width: InboxLayout.cardWidth(for: InboxLayout.listWidth(scrollers)),
            height: InboxLayout.cardHeight(preview: frame.height))
    }

    // The hands inside a card, left to right: the channel, Jump and ✓.
    func hands(in card: NSRect, of view: ShownView) -> [NSRect] {
        view.hands().filter { card.contains(NSPoint(x: $0.midX, y: $0.midY)) }.sorted { $0.minX < $1.minX }
    }

    func click(_ rect: NSRect, in view: ShownView) async throws {
        try await view.click(at: NSPoint(x: rect.midX, y: rect.midY))
    }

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
        try await AkariTests.waitUntil(what, layingOut: shown?.host, condition, sourceLocation: sourceLocation)
    }

    var calls: [String] {
        fake.account?.mentionCalls.withLock { $0 } ?? []
    }

    @Test
    func theCardsShowTheMentionsNewestFirstAndTakeNoPointer() async throws {
        let (session, inbox) = try await opened()
        let view = host(inbox)

        let shown = previews(in: view)

        #expect(shown.count == 3)
        #expect(shown.compactMap { $0.cell.message?.content } == FakeBrowserStore.pinTexts)
        for preview in shown {
            let middle = NSPoint(x: preview.bounds.midX, y: preview.bounds.midY)
            #expect(preview.hitTest(preview.convert(middle, to: preview.superview)) == nil)
        }
        close(session)
    }

    // The first box 16 under the header, the next 16 under it.
    @Test
    func theCardsStartUnderTheHeaderAndStand16Apart() async throws {
        let (session, inbox) = try await opened()
        let view = host(inbox)

        let first = try card(0, in: view)
        let second = try card(1, in: view)

        #expect(abs(first.minY - (InboxLayout.headerHeight + InboxLayout.listTop)) <= 0.5, "\(first)")
        #expect(abs(first.minX - InboxLayout.inset) <= 0.5, "\(first)")
        #expect(abs(second.minY - first.maxY - InboxLayout.cardGap) <= 0.5, "\(first) \(second)")
        close(session)
    }

    // Jump and ✓ always show, 32 square, 8 apart, the ✓ 12 from the card's right; the channel's
    // icon and name before them.
    @Test
    func eachCardHasItsChannelJumpAndTheCheckAtItsTop() async throws {
        let (session, inbox) = try await opened()
        let view = host(inbox)
        let card = try card(1, in: view)

        let hands = hands(in: card, of: view)

        #expect(hands.count == 3, "\(hands) in \(card)")
        let channel = try #require(hands.first)
        let jump = hands[1]
        let check = hands[2]
        #expect(abs(check.maxX - (card.maxX - 1 - InboxLayout.channelTrailing)) <= 0.5, "\(check) in \(card)")
        #expect(abs(check.midY - (card.minY + 1 + InboxLayout.channelTop + InboxLayout.channelRow / 2)) <= 0.5)
        #expect(check.width == 32 && check.height == 32 && jump.width == 32 && jump.height == 32)
        #expect(abs(check.minX - jump.maxX - 8) <= 0.5)
        #expect(abs(channel.minX - (card.minX + 1 + InboxLayout.channelLeading)) <= 0.5, "\(channel)")
        #expect(view.hands().count == 1 + 3 * 3, "the filter and three cards'")
        close(session)
    }

    @Test(arguments: [false, true])
    func jumpGoesToTheMessageAndClosesTheInboxUnlessShiftIsHeld(shift: Bool) async throws {
        let (session, inbox) = try await opened()
        let target = inbox.rows[1].row.message.id
        self.shift = shift
        let view = host(inbox)
        let jump = hands(in: try card(1, in: view), of: view)[1]

        try await click(jump, in: view)

        try await waitUntil("the jump") { session.messages?.messageJump?.messageId == target }
        #expect((session.inbox != nil) == shift)
        #expect(!calls.contains { $0.hasPrefix("remove") }, "nothing is read")
        close(session)
    }

    // The core lists a poll's result: its card reads as the list's line, not as an empty message.
    @Test
    func aPollsResultCardReadsAsTheListsLine() async throws {
        fake.mentionsPoll = true
        let (session, inbox) = try await opened()
        let row = try #require(inbox.rows.first)
        let view = host(inbox)

        let card = try card(0, in: view)

        let texts = descendantViews(MessageTextView.self, in: view.host)
            .filter { !$0.isHiddenOrHasHiddenAncestor && card.contains(view.host.convert($0.bounds, from: $0)) }
            .map(\.string)
        #expect(texts.contains { $0.hasPrefix("Ray's poll Lunch? has closed.") }, "\(texts)")
        let time = MessageFormat.groupTime(row.row.shown.timestamp, now: Date(), calendar: .current, locale: .current)
        let line = NoticeCell.height(
            row.row.shown, notice: try #require(row.row.noticeParts), time: time, followsLine: true, width: 518)
        #expect(card.height == InboxLayout.cardHeight(preview: line), "\(card)")
        close(session)
    }

    // A click on the channel jumps too, as in the official client.
    @Test
    func aClickOnTheChannelJumpsToo() async throws {
        let (session, inbox) = try await opened()
        let target = inbox.rows[0].row.message.id
        let view = host(inbox)
        let channel = try #require(hands(in: try card(0, in: view), of: view).first)

        try await click(channel, in: view)

        try await waitUntil("the jump") { session.messages?.messageJump?.messageId == target }
        #expect(session.inbox == nil)
        close(session)
    }

    @Test
    func theCheckTakesTheCardAndTellsDiscord() async throws {
        let (session, inbox) = try await opened()
        let target = inbox.rows[1].row.message.id
        let view = host(inbox)
        let check = hands(in: try card(1, in: view), of: view)[2]

        try await click(check, in: view)

        try await waitUntil("the removal") { calls.contains("remove \(target.rawValue)") }
        try await waitUntil("the card gone") { previews(in: view).count == 2 }
        #expect(!inbox.rows.contains { $0.id == target })
        #expect(session.inbox != nil)
        close(session)
    }

    // The official words under the @ in its circle, "Protip:" in the official client's green: the
    // panel draws what the empty state draws with them, and nothing of the list.
    @Test
    func theEmptyStateSaysSoInTheOfficialWords() async throws {
        fake.mentions = 0
        let (session, inbox) = try await opened()
        #expect(inbox.phase == .empty)
        let size = NSSize(width: InboxLayout.width, height: InboxLayout.headerHeight + InboxLayout.emptyHeight)

        let image = try Rendered(
            InboxPanel(inbox: inbox, size: size).frame(width: size.width, height: size.height).ignoresSafeArea(),
            size: size)
        let words = try Rendered(
            VStack(spacing: 0) {
                Color.clear.frame(height: InboxLayout.headerHeight)
                InboxEmptyState(
                    title: "You made it through everything!",
                    protip: "Whenever someone mentions you it will be saved here for 7 days.")
            }
            .frame(width: size.width, height: size.height, alignment: .top)
            .background(Color(nsColor: Palette.surfaceHigh))
            .ignoresSafeArea(),
            size: size)

        var differing = 0
        var greens = 0
        for x in stride(from: CGFloat(16), to: size.width - 16, by: 0.5) {
            for y in stride(from: InboxLayout.headerHeight + 8, to: size.height - 8, by: 0.5) {
                let color = image.color(x, y)
                if !same(color, words.color(x, y)) {
                    differing += 1
                }
                if let color, color.greenComponent > 0.5, color.redComponent < 0.4, color.blueComponent < 0.5 {
                    greens += 1
                }
            }
        }
        #expect(differing == 0, "\(differing) pixels differ")
        #expect(greens > 0, "Protip: in green")
        #expect(previews(in: host(inbox)).isEmpty)
        close(session)
    }

    // The official Heading's own color: text-strong; only the title can draw it here.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theEmptyStatesTitleIsInTheStrongTextColor(theme: NSAppearance.Name) throws {
        let size = NSSize(width: InboxLayout.width, height: InboxLayout.emptyHeight)
        let image = try Rendered(
            InboxEmptyState(title: InboxModel.emptyTitle)
                .frame(width: size.width, height: size.height)
                .background(Color(nsColor: Palette.surfaceHigh))
                .ignoresSafeArea(),
            appearance: theme, size: size)
        let strong = try #require(try Rendered.token(Palette.textStrong, appearance: theme))

        var inked = 0
        for x in 0..<image.rep.pixelsWide {
            for y in 0..<image.rep.pixelsHigh where same(image.pixel(x, y), strong) {
                inked += 1
            }
        }

        #expect(inked > 20, "\(inked) pixels in text-strong")
    }

    // The @'s circle in background-base-low; in light it is the chat's color too.
    @Test
    func theEmptyStatesCircleIsInBackgroundBaseLow() throws {
        let size = NSSize(width: InboxLayout.width, height: InboxLayout.emptyHeight)
        let image = try Rendered(
            InboxEmptyState(title: InboxModel.emptyTitle)
                .frame(width: size.width, height: size.height)
                .background(Color(nsColor: Palette.surfaceHigh))
                .ignoresSafeArea(),
            size: size)
        let low = try #require(try Rendered.token(Palette.panel))

        var filled = 0
        for x in 0..<image.rep.pixelsWide {
            for y in 0..<image.rep.pixelsHigh where same(image.pixel(x, y), low) {
                filled += 1
            }
        }

        let circle = CGFloat.pi * pow(InboxLayout.emptyIcon / 2 + InboxLayout.emptyIconPadding, 2)
        #expect(CGFloat(filled) > circle * pow(image.scale, 2) * 0.6, "\(filled) pixels")
    }

    // Akari: the official client keeps its spinner.
    @Test
    func aFailedFirstPageOffersToTryAgain() async throws {
        fake.mentions = 0
        fake.mentionsState = .failed
        let (session, inbox) = try await opened()
        #expect(inbox.phase == .failed)
        let view = host(inbox)
        let loads = { self.calls.filter { $0 == "load" }.count }
        try await waitUntil("opened") { loads() == 2 }
        let retry = try #require(view.hands().first { $0.minY > InboxLayout.headerHeight })

        try await click(retry, in: view)

        try await waitUntil("asked again") { loads() == 3 }
        close(session)
    }

    // A short list ends in view, so its end asks first; then the button asks.
    @Test
    func loadMoreAsksForTheNextPageWhileDiscordHasMore() async throws {
        fake.mentionsMore = true
        let (session, inbox) = try await opened()
        let height = InboxLayout.contentHeight(inbox, upTo: 2000) + InboxLayout.headerHeight
        let view = host(inbox, height: height)
        let mores = { self.calls.filter { $0 == "more" }.count }
        try await waitUntil("the end's page") { mores() == 1 && inbox.offersMore }
        let last = try card(2, in: view)
        let more = try #require(view.hands().first { $0.minY > last.maxY })

        #expect(abs(more.width - last.width) <= 4, "\(more)")
        try await click(more, in: view)

        try await waitUntil("the button's page") { mores() == 2 }
        close(session)
    }

    // The next page's spinner overflows the list and a legacy scroller shows; the cards keep its room
    // once it goes, so Load more stays where it is and takes its click.
    @Test
    func besideALegacyScrollerLoadMoreTakesItsClickAfterTheSpinner() async throws {
        fake.mentionsMore = true
        let (session, inbox) = try await opened()
        let height = InboxLayout.contentHeight(inbox, upTo: 2000, scrollers: .legacy) + InboxLayout.headerHeight
        let page = try #require(fake.account?.store() as? BrowserStore).mentionsPage
        page.withLock { $0.state = .loading }
        let view = host(inbox, height: height, scrollers: .legacy)
        let scroll = try #require(descendantViews(NSScrollView.self, in: view.host).first)
        scroll.scrollerStyle = .legacy
        try await waitUntil("the scroller beside the spinner") {
            inbox.loadingMore && scroll.verticalScroller?.isHidden == false
        }
        let mores = { self.calls.filter { $0 == "more" }.count }
        page.withLock { $0.state = .loaded }
        await inbox.open()
        try await waitUntil("the end's page") { mores() == 1 && inbox.offersMore }
        let last = try card(2, in: view)
        let more = try #require(view.hands().first { $0.minY > last.maxY })

        try await click(more, in: view)

        try await waitUntil("the button's page") { mores() == 2 }
        close(session)
    }

    // Discord asks for the next page within 250 of the list's end.
    @Test
    func scrollingNearTheEndAsksForTheNextPage() async throws {
        fake.mentions = 40
        fake.mentionsMore = true
        let (session, inbox) = try await opened()
        let view = host(inbox)
        let scroll = try #require(descendantViews(NSScrollView.self, in: view.host).first)
        let document = try #require(scroll.documentView)
        #expect(document.frame.height > 2000)
        #expect(!calls.contains("more"), "far from the end")

        let clip = scroll.contentView
        let above = document.frame.height - clip.bounds.height - 200
        clip.scroll(to: NSPoint(x: 0, y: document.isFlipped ? above : 200))
        scroll.reflectScrolledClipView(clip)

        try await waitUntil("the next page") { calls.contains("more") }
        close(session)
    }

    // Nothing scrolls: the list's end comes into range as the cards above it go.
    @Test
    func removingCardsUntilTheEndIsNearAsksForTheNextPage() async throws {
        fake.mentions = 25
        fake.mentionsMore = true
        let (session, inbox) = try await opened()
        _ = host(inbox)

        for row in inbox.rows.prefix(23) {
            inbox.remove(row)
        }
        try await waitUntil("shrinking into range loads more") { calls.contains("more") }
        close(session)
    }

    @Test
    func theNextPagesSpinnerShowsUnderTheCards() async throws {
        fake.mentionsMore = true
        fake.mentionsState = .loading
        let (session, inbox) = try await opened()
        #expect(inbox.loadingMore)
        let view = host(inbox, height: InboxLayout.contentHeight(inbox, upTo: 2000) + InboxLayout.headerHeight)

        let last = try card(2, in: view)
        let spinner = try #require(descendantViews(NSProgressIndicator.self, in: view.host).first)

        #expect(view.host.convert(spinner.bounds, from: spinner).minY >= last.maxY + InboxLayout.spinnerMargin - 1)
        close(session)
    }

    func drawn(_ view: some View, theme: NSAppearance.Name) throws -> Rendered {
        try Rendered(
            view.frame(width: 48, height: 48).background(Color(nsColor: Palette.surfaceHigh)).ignoresSafeArea(),
            appearance: theme, size: NSSize(width: 48, height: 48))
    }

    // The official filter, Jump and ✓ are one small secondary button: the same box and ring.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theFilterButtonHasTheCardButtonsRing(theme: NSAppearance.Name) async throws {
        let (session, inbox) = try await opened()

        let filter = try drawn(InboxFilterButton(inbox: inbox), theme: theme)
        let check = try drawn(CardIconButton(symbol: "checkmark", label: InboxModel.markRead) {}, theme: theme)

        for (x, y) in [(8.25, 24.0), (24.0, 8.25), (39.75, 24.0), (24.0, 39.75), (12.0, 24.0)] as [(CGFloat, CGFloat)] {
            #expect(same(filter.color(x, y), check.color(x, y)), "\(x), \(y)")
        }
        #expect(!same(filter.color(8.25, 24), filter.color(12, 24)), "the ring")
        close(session)
    }

    // In a server the menu also offers "Include all servers"; at home it doesn't.
    @Test
    func theFilterMenuOffersTheOfficialItemsAndKeepsTheChoice() async throws {
        let (session, inbox) = try await opened()

        let items = InboxFilterButton.items(inbox)
        #expect(items.map(\.title) == ["Include @everyone mentions", "Include @role mentions", "Include all servers"])
        #expect(items.map(\.checked) == [true, true, true])
        inbox.setFilter(try #require(items.last).toggled)

        #expect(inbox.filter == InboxFilter(allServers: false))
        #expect(calls.contains("filter \(FakeBrowserStore.guild.rawValue) true true"))
        #expect(InboxFilterButton.items(inbox).map(\.checked) == [true, true, false])
        inbox.setFilter(InboxFilterButton.items(inbox)[0].toggled)
        #expect(inbox.filter == InboxFilter(everyone: false, allServers: false))
        session.open(.home)
        #expect(InboxFilterButton.items(inbox).map(\.title) == ["Include @everyone mentions", "Include @role mentions"])
        close(session)
    }

    // Discord's inbox cards render through MessagePreview (module 636922) without the list's
    // yellow mention bar and background tint.
    @Test
    func inboxCardsSitOnTheCardSurfaceWithoutTheListsMentionBar() throws {
        var mentioned = FakeBrowserStore.pinned(0).message.unpinned
        mentioned.mentionsMe = true
        let messageRow = MessageListModel.Row(
            id: mentioned.id, message: mentioned,
            noticeContext: Message.NoticeContext(currentUserId: FakeBrowserStore.me))
        let header = InboxModel.Header(
            channelId: FakeBrowserStore.parent, guildId: FakeBrowserStore.guild, kind: .guildText,
            name: "new", place: "Akari Lab", icon: .server(name: "Akari Lab", icon: nil))
        let inboxRow = InboxModel.Row(row: messageRow, header: header, hidesAccessories: false)
        let previewHeight = PinsLayout.previewHeight(messageRow, width: InboxLayout.previewWidth(for: InboxLayout.cardWidth))
        let size = NSSize(width: InboxLayout.cardWidth, height: InboxLayout.cardHeight(preview: previewHeight))

        let image = try Rendered(
            InboxCard(row: inboxRow, jump: { _ in }, check: {}).ignoresSafeArea(),
            size: size)
        let cardSurface = try #require(try Rendered.token(Palette.surfaceHigher))
        let y = 1 + InboxLayout.channelTop + InboxLayout.channelRow + InboxLayout.messageMargin + 10

        #expect(same(image.color(2, y), cardSurface), "no mention bar at the preview's left edge")
        #expect(same(image.color(10, y), cardSurface), "no mention tint behind the preview")
    }
}

// The title bar's button and the popout in windows of their own over the session's, as the pins
// popout: a clear shield and the popout's key panel.
@MainActor
@Suite(.serialized, .releasesWhatItShows)
final class InboxWindowsTests {
    let fake = FakeBrowserStore()
    let session: SessionModel
    let window: ThreadBrowserWindowsTests.KeyWindow
    let host: NSHostingView<AnyView>
    var keyed: [NSWindow] = []
    let notifications = NotificationCenter()
    let windows = ShownWindows()

    init() {
        fake.lines = true
        fake.mentions = 2
        session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        window = TestWindow.hide(
            ThreadBrowserWindowsTests.KeyWindow(
                contentRect: NSRect(origin: .zero, size: NSSize(width: 1100, height: 813)),
                styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false))
        // As the app's window: the title bar's strip is Akari's.
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        host = NSHostingView(rootView: AnyView(EmptyView()))
        let focus = WindowFocus(
            makeKey: { [weak self] in self?.keyed.append($0) }, keyWindow: { [weak self] in self?.keyed.last },
            notifications: notifications)
        host.rootView = AnyView(
            SessionScreen(session: session, splitWidth: SplitWidth()).environment(\.windowFocus, focus))
        window.contentView = host
        window.orderFrontRegardless()
    }

    deinit {
        nonisolated(unsafe) let window = window
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                for child in window.childWindows ?? [] {
                    child.orderOut(nil)
                }
                window.orderOut(nil)
            }
        }
    }

    func waitUntil(
        _ what: String = "", _ condition: () throws -> Bool,
        sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        try await AkariTests.waitUntil(what, layingOut: host, condition, sourceLocation: sourceLocation)
    }

    var inboxPanel: ContainerPanel? {
        let found = (window.childWindows ?? []).compactMap { $0 as? ShieldWindow }
            .lazy.compactMap { $0.childWindows?.compactMap { $0 as? ContainerPanel }.first }
            .first { $0.accessibilityLabel() == InboxModel.title }
        Releases.watch(found)
        return found
    }

    func close() {
        Releases.watch(window)
        session.closeInbox()
        session.close()
        host.rootView = AnyView(EmptyView())
        host.layoutSubtreeIfNeeded()
        for child in window.childWindows ?? [] {
            child.orderOut(nil)
            child.close()
        }
        window.contentView = nil
        window.orderOut(nil)
        window.close()
        windows.expectNoneLeft()
    }

    // The title bar's button: 24 square, 12 from the window's right edge, in the 32 strip's middle.
    func button() -> NSRect? {
        host.layoutSubtreeIfNeeded()
        return descendantViews(CursorArea.Area.self, in: host)
            .filter { $0.cursor == .pointingHand }
            .map { window.rectFromTop(window.convertToScreen($0.convert($0.bounds, to: nil))) }
            .first { $0.minY < TitleBar.height }
    }

    @Test
    func theInboxButtonSitsAtTheTitleBarsTrailingEdge() throws {
        let button = try #require(self.button())

        #expect(button.width == 24 && button.height == 24, "\(button)")
        #expect(abs(button.maxX - (1100 - 12)) <= 0.5, "\(button)")
        #expect(abs(button.midY - TitleBar.height / 2) <= 0.5, "\(button)")
        close()
    }

    // A click opens the popout under the button, its right edge on the button's; a second press
    // lands on the shield and closes it.
    @Test
    func theButtonOpensThePopoutUnderItAndAPressOutsideClosesIt() async throws {
        let button = try #require(self.button())
        let point = window.screenPoint(fromTop: button.midX, button.midY)

        try await window.screenClick(at: point)

        try await waitUntil("opened") { session.inbox != nil && inboxPanel?.isVisible == true }
        let panel = try #require(inboxPanel)
        let frame = window.rectFromTop(panel.frame)
        #expect(abs(frame.maxX - button.maxX) <= 1 && abs(frame.minY - (button.maxY + 8)) <= 1, "\(frame)")
        #expect(frame.width == 560)
        #expect(keyed.last === panel)
        try await waitUntil("asked") { fake.account?.mentionCalls.withLock { $0 }.first == "open" }
        let cover = try #require((window.childWindows ?? []).compactMap { $0 as? ShieldWindow }.first)

        cover.sendEvent(try window.screenMouse(.leftMouseDown, at: point))

        try await waitUntil("closed") { session.inbox == nil && (window.childWindows ?? []).isEmpty }
        #expect(fake.account?.mentionCalls.withLock { $0 }.last == "close")
        close()
    }

    @Test
    func escapeClosesIt() async throws {
        session.toggleInbox()
        try await waitUntil("the popout's panel") { inboxPanel?.isVisible == true }
        let panel = try #require(inboxPanel)

        panel.sendEvent(try #require(escapeKey(windowNumber: panel.windowNumber)))

        try await waitUntil("closed") { session.inbox == nil && (window.childWindows ?? []).isEmpty }
        close()
    }
}

// The channel's header over a card, drawn alone on the card's surface.
@MainActor
struct InboxChannelHeaderTests {
    func drawn(_ header: InboxModel.Header, theme: NSAppearance.Name = .darkAqua) throws -> Rendered {
        let size = NSSize(width: InboxLayout.cardWidth, height: 60)
        return try Rendered(
            InboxChannelHeader(header: header, jump: {}, check: {})
                .frame(width: size.width, height: size.height, alignment: .top)
                .background(Color(nsColor: Palette.surfaceHigher))
                .ignoresSafeArea(),
            appearance: theme, size: size)
    }

    // Where the row through the icon's middle leaves the card's color, up to the name.
    func iconSpan(_ image: Rendered) -> (from: CGFloat, to: CGFloat)? {
        let y = Int((InboxLayout.channelTop + InboxLayout.channelRow / 2) * image.scale)
        let card = image.pixel(0, y)
        let inked = (0..<Int(52 * image.scale)).filter { !same(image.pixel($0, y), card) }
        guard let first = inked.first, let last = inked.last else {
            return nil
        }
        return (CGFloat(first) / image.scale, CGFloat(last + 1) / image.scale)
    }

    // GuildIcon's small size; avatars and a group's icon are 32.
    @Test
    func aServersIconIs30AndAnAvatar32() throws {
        let server = InboxModel.Header(
            channelId: ChannelId(rawValue: 11), guildId: GuildId(rawValue: 1), kind: .guildText, name: "general",
            place: "Akari Lab", icon: .server(name: "Akari Lab", icon: nil))
        let person = InboxModel.Header(
            channelId: ChannelId(rawValue: 20), guildId: nil, kind: .dm, name: "Ray", place: nil,
            icon: .avatar(.defaultAvatar(index: 1)))

        let tile = try #require(iconSpan(try drawn(server)))
        let disc = try #require(iconSpan(try drawn(person)))

        #expect(tile.from == InboxLayout.channelLeading && tile.to == InboxLayout.channelLeading + 30, "\(tile)")
        #expect(disc.from >= InboxLayout.channelLeading && disc.to <= InboxLayout.channelLeading + 32, "\(disc)")
        #expect(disc.to - disc.from > 30, "\(disc)")
    }

    // As in the DM list: Discord's default group icon is its own asset.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func aGroupWithoutAnIconShowsTheGroupSymbol(theme: NSAppearance.Name) throws {
        let trio = InboxModel.Header(
            channelId: ChannelId(rawValue: 22), guildId: nil, kind: .groupDm, name: "trio", place: "3 Members",
            icon: .group(nil))
        let image = try drawn(trio, theme: theme)
        let symbol = try #require(try Rendered.token(Palette.textDefault, appearance: theme))

        var inked = 0
        let box = (InboxLayout.channelLeading * image.scale)..<((InboxLayout.channelLeading + 32) * image.scale)
        let rows = (InboxLayout.channelTop + 2) * image.scale..<((InboxLayout.channelTop + 34) * image.scale)
        for x in Int(box.lowerBound)..<Int(box.upperBound) {
            for y in Int(rows.lowerBound)..<Int(rows.upperBound) where same(image.pixel(x, y), symbol) {
                inked += 1
            }
        }

        #expect(inked > 10, "\(inked) pixels of the symbol")
    }
}

// The title bar's button: muted at rest, lit under the pointer with its box, active while the
// popout is open, without its tooltip then and selected for VoiceOver.
@MainActor
struct InboxButtonTests {
    func rendered(selected: Bool = false, hovered: Bool, theme: NSAppearance.Name) throws -> Rendered {
        try Rendered(
            InboxButton(selected: selected, hovered: hovered) {}
                .frame(width: 48, height: 48)
                .background(Color(nsColor: Palette.chat))
                .ignoresSafeArea(),
            appearance: theme, size: NSSize(width: 48, height: 48))
    }

    // The most any pixel of the 24 box stands out from the title bar's color.
    func ink(_ image: Rendered) -> CGFloat {
        let bar = image.color(4, 4)?.brightnessComponent ?? 0
        var most: CGFloat = 0
        for x in stride(from: CGFloat(12), to: 36, by: 0.5) {
            for y in stride(from: CGFloat(12), to: 36, by: 0.5) {
                most = max(most, abs((image.color(x, y)?.brightnessComponent ?? bar) - bar))
            }
        }
        return most
    }

    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theIconIsMutedLitUnderThePointerAndActiveWhileOpen(theme: NSAppearance.Name) throws {
        let rest = ink(try rendered(hovered: false, theme: theme))
        let hovered = ink(try rendered(hovered: true, theme: theme))
        let open = ink(try rendered(selected: true, hovered: true, theme: theme))

        #expect(hovered > rest + 0.04, "\(rest) \(hovered)")
        #expect(open > hovered + 0.1, "\(hovered) \(open)")
    }

    // The box's corner, clear of the icon: the hover background only while lit.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theHoverBoxShowsUnderThePointerButNotWhileOpen(theme: NSAppearance.Name) throws {
        let corner = (x: CGFloat(14), y: CGFloat(14))
        let lit = try #require(try Rendered.token(Palette.hoverBackground, over: Palette.chat, appearance: theme))
        let bar = try #require(try Rendered.token(Palette.chat, appearance: theme))

        #expect(same(try rendered(hovered: true, theme: theme).color(corner.x, corner.y), lit))
        #expect(same(try rendered(hovered: false, theme: theme).color(corner.x, corner.y), bar))
        #expect(same(try rendered(selected: true, hovered: true, theme: theme).color(corner.x, corner.y), bar))
        #expect(same(try rendered(hovered: true, theme: theme).color(4, 4), bar), "the box ends at its edge")
    }

    @Test
    func whileThePopoutIsOpenItHasNoTooltipAndIsSelected() {
        #expect(InboxButton.tooltip(selected: false) == "Inbox")
        #expect(InboxButton.tooltip(selected: true) == "")
        #expect(InboxButton.traits(selected: true) == .isSelected)
        #expect(InboxButton.traits(selected: false).isEmpty)
    }
}
