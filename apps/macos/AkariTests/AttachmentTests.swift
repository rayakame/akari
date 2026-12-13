import AkariFFI
import AkariKit
import AppKit
import Testing

@testable import Akari

/// What the list asked for, in order.
final class RecordingMediaActions: MessageListActions {
    func messageMenu(for row: MessageListModel.Row) -> [[MessageActionItem]] {
        [[MessageTableTests.RecordingActions.item(.copyText, "Copy Text")]]
    }

    var opened: [ImageKey] = []
    var revealed: [MediaKey] = []
    var toggled: [MediaKey] = []
    var links: [(URL, masked: Bool)] = []
    var videos: [ImageKey] = []
    var video: URL?
    /// Set, a click opens the viewer instead of the browser.
    var viewerAccount: Account?
    var viewed: [(keys: [ImageKey], index: Int)] = []

    func retry(_ message: MessageId) {}
    func delete(_ message: MessageId) {}
    func loadMore(_ edge: MessageTimeline.Edge) {}
    func jumpToLatest() {}
    func escape() {}
    func markServerRead() {}
    func jumpToUnread() {}
    func newMessagesLineOnScreen(_ onScreen: Bool, line: MessageId) {}
    func atBottomChanged(_ atBottom: Bool) {}
    func userScrolled(by distance: CGFloat, height: CGFloat) {}
    func reveal(_ spoiler: SpoilerKey) {}
    func openChannel(_ id: ChannelId) {}
    func openThread(_ id: ChannelId, from parent: ChannelId) {}
    func openThreads(of channel: ChannelId) {}
    func jump(to message: MessageId) {}
    func openGuild(_ id: GuildId) {}
    func openLink(_ url: URL, masked: Bool) { links.append((url, masked)) }
    func mediaURL(_ key: ImageKey) async -> URL? {
        videos.append(key)
        return video
    }
    func openMedia(_ key: ImageKey) { opened.append(key) }
    func viewer(_ items: [ViewerModel.Item], at index: Int, of row: MessageListModel.Row) -> ViewerModel? {
        viewed.append((items.map(\.key), index))
        return viewerAccount.flatMap {
            ViewerModel(
                items: items, index: index, author: row.shown.author, authorName: row.authorName,
                timestamp: row.shown.timestamp, hidesDownloads: false, account: $0)
        }
    }
    func revealMedia(_ key: MediaKey) { revealed.append(key) }
    func toggleSensitive(_ key: MediaKey) { toggled.append(key) }
    /// The channel hides downloads of media.
    var hidesDownloads = false
    var saved: [(key: ImageKey, destination: URL)] = []
    var failsSaves = false
    var hidesDownloadsAsked = 0
    var saveAttempts = 0
    func hidesDownloads(of row: MessageListModel.Row) -> Bool {
        hidesDownloadsAsked += 1
        return hidesDownloads
    }
    func saveOriginal(_ key: ImageKey, to destination: URL) async throws {
        saveAttempts += 1
        if failsSaves {
            throw ImageError.Unavailable
        }
        saved.append((key, destination))
    }
}

// A message's attachments (D141–D144): Discord's mosaic from metadata only, the media asked at
// its pixels in the media tier and dropped with its view, file rows, the covers, GIFs and
// videos, the list's cursor and clicks.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class AttachmentTests {
    let images = TestImages()
    // Prefetching waits for a window on screen; the test's never is.
    private var _list: MessageTableTests?
    var list: MessageTableTests {
        if let _list {
            return _list
        }
        let made = MessageTableTests(onScreen: { _ in true })
        made.controller.actions = actions
        // Wide enough for Discord's 550: the text column is the window less 72 and 16.
        made.window.setContentSize(NSSize(width: 900, height: 700))
        made.window.layoutIfNeeded()
        _list = made
        return made
    }
    let actions = RecordingMediaActions()

    func show(
        _ files: [AkariFFI.Attachment], content: String = "hi", cache: ImageCache,
        revealed: Set<MediaKey> = [], shownSensitive: Set<MediaKey> = [], altText: Bool = false,
        motion: MotionPolicy = .default, focused: Bool = true, placeholders: PlaceholderCache? = nil
    ) {
        list.show(
            MessageTableState(
                rows: [row(1, at: list.noon, content: content, files: files)], reachedOldest: true,
                revealedMedia: revealed, shownSensitive: shownSensitive, showsAltText: altText,
                images: ImageCacheRef(cache, placeholders: placeholders), motion: motion,
                focused: focused))
    }

    func cell() throws -> MessageCell {
        try #require(try list.cell(of: 1) as? MessageCell)
    }

    func tiles() throws -> [MediaTileView] {
        try #require(try cell().attachments).tiles.filter { !$0.isHidden }
    }

    func fileRows() throws -> [FileRowView] {
        try #require(try cell().attachments).files.filter { !$0.isHidden }
    }

    func key(_ id: UInt64) -> MediaKey {
        MediaKey(messageId: MessageId(rawValue: 1), attachmentId: AttachmentId(rawValue: id))
    }

    // MARK: Layout

    // Module 394839 and 619517's numbers: one item contained in 550 × 350, four in a 2 × 2 grid,
    // the whole mosaic scaled down to a narrower column; files 12 under the mosaic, 8 apart.
    @Test
    func theLayoutFollowsDiscordsMosaic() {
        let wide = [media(1, width: 1920, height: 1080)]
        #expect(AttachmentsView.layout(wide, width: 600).mosaic == NSRect(x: 0, y: 0, width: 550, height: 309))
        #expect(AttachmentsView.layout(wide, width: 300).mosaic == NSRect(x: 0, y: 0, width: 300, height: 169))
        let tall = [media(1, width: 1080, height: 1920)]
        #expect(AttachmentsView.layout(tall, width: 600).mosaic?.size == NSSize(width: 197, height: 350))

        let four = (1...4).map { media($0, width: 800, height: 600) }
        let grid = AttachmentsView.layout(four, width: 600)
        #expect(grid.mosaic?.size == NSSize(width: 550, height: 350))
        #expect(grid.cells.map(\.size) == Array(repeating: NSSize(width: 273, height: 173), count: 4))
        #expect(grid.cells[1].minX == grid.cells[0].maxX + 4, "4 apart")

        let mixed = AttachmentsView.layout(
            [media(1, width: 1920, height: 1080), file(2, "a.zip"), file(3, "b.zip")], width: 600)
        #expect(mixed.files == [
            NSRect(x: 0, y: 309 + 12, width: 432, height: 74),
            NSRect(x: 0, y: 309 + 12 + 74 + 8, width: 432, height: 74),
        ])
        // 309 + 12 + 74 + 8 + 74.
        let expected: CGFloat = 477
        #expect(mixed.height == expected)
        // A narrow column keeps Download's 8 overhang and its ring inside it.
        let onlyFiles = AttachmentsView.layout([file(2, "a.zip")], width: 300)
        #expect(onlyFiles.files == [NSRect(x: 0, y: 8, width: 291, height: 74)])
        #expect(onlyFiles.mosaic == nil)
    }

    // On screen as in the layout: the large item left, the next top right, the last under it.
    @Test
    func theMosaicIsPlacedFromTheTop() throws {
        show([media(5), media(6), media(7)], cache: ImageCache(source: FakeImageSource.stalling()))
        let cell = try cell()
        let frames = try tiles().map { ThreadBoxViewTests.frame(of: $0, in: cell) }

        #expect(frames[1].minX > frames[0].maxX)
        #expect(frames[1].minY == frames[0].minY, "top right")
        #expect(frames[2].minY == frames[1].maxY + 4, "under it")
    }

    @Test
    func aVideoAloneIsAtLeast150By110() {
        let small = [media(1, "clip.mp4", width: 100, height: 50, kind: .video)]
        #expect(AttachmentsView.layout(small, width: 600).mosaic?.size == NSSize(width: 150, height: 110))
    }

    // Heights come from metadata (D135): the row is as tall before the image as after.
    @Test
    func theRowsHeightIsFinalBeforeTheImageLands() async throws {
        let source = FakeImageSource.serving(try images.png("a", pixels: 1100), pixels: 1100)
        let gate = Gate()
        let slow = FakeImageSource { request in
            await gate.wait()
            return try await source.image(request)
        }
        show([], cache: ImageCache(source: slow))
        let textOnly = list.table.rect(ofRow: list.index(of: 1)).height

        show([media(5, width: 1920, height: 1080)], cache: ImageCache(source: slow))
        let before = list.table.rect(ofRow: list.index(of: 1)).height
        let tile = try #require(try tiles().first)
        gate.fire()
        try await eventually { tile.picture.imageLayer.contents != nil }
        list.window.layoutIfNeeded()

        #expect(before == textOnly + 2 + 309)
        #expect(list.table.rect(ofRow: list.index(of: 1)).height == before)
        #expect(tile.frame.size == NSSize(width: 550, height: 309))
        let text = try #require(list.messageTexts(in: try cell()).first)
        let tileFrame = ThreadBoxViewTests.frame(of: tile, in: try cell())
        #expect(tileFrame.minY == ThreadBoxViewTests.frame(of: text, in: try cell()).maxY + 2, "2 under the text")
    }

    // MARK: Asking

    var attachmentKey: ImageKey {
        .attachment(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
            attachmentId: AttachmentId(rawValue: 5))
    }

    // The author's avatar asks too.
    func mediaRequests(_ source: FakeImageSource) -> [ImageRequest] {
        source.requests.withLock { $0.filter { if case .attachment = $0.key { true } else { false } } }
    }

    @Test
    func aTileAsksAtItsPixelsInTheMediaTier() async throws {
        let source = FakeImageSource.serving(try images.png("a", pixels: 1100), pixels: 1100)
        let cache = ImageCache(source: source)
        show([media(5, width: 1920, height: 1080)], cache: cache)
        let tile = try #require(try tiles().first)

        try await eventually { tile.picture.imageLayer.contents != nil }

        let scale = list.window.backingScaleFactor
        let request = try #require(mediaRequests(source).first)
        #expect(request.key == attachmentKey)
        #expect(request.width == UInt32((550 * scale).rounded(.up)))
        #expect(request.height == UInt32((309 * scale).rounded(.up)))
        #expect(request.animated == nil)
        let spec = ImageSpec(key: attachmentKey, width: Int(request.width), height: Int(request.height))
        #expect(cache.mediaBytes > 0, "the media tier")
        #expect(cache.cached(spec) != nil)
    }

    // A reused cell lets its media go: the ask is cancelled with its view.
    @Test
    func anAskGoesWithItsView() async throws {
        let source = FakeImageSource.stalling()
        let cache = ImageCache(source: source)
        show([media(5)], cache: cache)
        try await eventually { self.mediaRequests(source).count == 1 }
        let before = source.cancelled.withLock { $0 }

        list.show(MessageTableState(rows: [row(1, at: list.noon, content: "hi")], reachedOldest: true, images: ImageCacheRef(cache)))

        try await eventually { source.cancelled.withLock { $0 } == before + 1 }
        #expect(try tiles().isEmpty)
    }

    // Discord's placeholder lies under the media while it loads.
    @Test
    func thePlaceholderShowsWhileItLoads() throws {
        show(
            [media(5, placeholder: "3PcNNYSFeXh/d3eld0iHZoZgVwh2")],
            cache: ImageCache(source: FakeImageSource.stalling()), placeholders: PlaceholderCache())
        let tile = try #require(try tiles().first)

        #expect(tile.placeholderShown)
    }

    // D142: a load over 200 ms fades in over 0.2 s, a quicker one 0.05 s, the decoded LRU's none.
    @Test
    func mediaFadesInAsDiscordsDoes() async throws {
        let url = try images.png("a", pixels: 128)
        let gate = Gate()
        let slow = FakeImageSource.serving(url, pixels: 128, gate: gate)
        let view = ImageLayerView()
        let window = ScaledWindow.make(scale: 2)
        defer {
            window.contentView = nil
            window.close()
        }
        window.contentView?.addSubview(view)
        view.frame = NSRect(x: 0, y: 0, width: 32, height: 32)
        view.fadesIn = true
        view.tier = .media
        let cache = ImageCache(source: slow)
        view.images = cache
        let key = ImageKey.attachment(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
            attachmentId: AttachmentId(rawValue: 5))
        view.show(ImageLayerView.Content(key: key, canAnimate: false))
        view.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(250))
        gate.fire()
        try await eventually { view.imageLayer.contents != nil }
        #expect(view.imageLayer.animation(forKey: "fade")?.duration == 0.2)

        // Discord's rule as a function, so the quick case doesn't hang on a busy runner's timing.
        #expect(ImageLayerView.fadeDuration(after: .milliseconds(150)) == 0.05)
        #expect(ImageLayerView.fadeDuration(after: .milliseconds(250)) == 0.2)

        let quick = ImageLayerView()
        window.contentView?.addSubview(quick)
        quick.frame = NSRect(x: 40, y: 0, width: 32, height: 32)
        quick.fadesIn = true
        quick.images = ImageCache(source: FakeImageSource.serving(url, pixels: 128))
        quick.show(ImageLayerView.Content(key: key, canAnimate: false))
        quick.layoutSubtreeIfNeeded()
        try await eventually { quick.imageLayer.contents != nil }
        #expect(quick.imageLayer.animation(forKey: "fade") != nil)

        // Asked again at new pixels, a shown image swaps without fading.
        quick.frame = NSRect(x: 40, y: 0, width: 33, height: 33)
        quick.layoutSubtreeIfNeeded()
        quick.imageLayer.removeAllAnimations()
        try await eventually { quick.imageLayer.image?.width == 66 }
        #expect(quick.imageLayer.animation(forKey: "fade") == nil)

        let cached = ImageLayerView()
        window.contentView?.addSubview(cached)
        cached.frame = NSRect(x: 0, y: 0, width: 32, height: 32)
        cached.fadesIn = true
        cached.images = cache
        cached.show(ImageLayerView.Content(key: key, canAnimate: false))
        cached.layoutSubtreeIfNeeded()
        #expect(cached.imageLayer.contents != nil, "decoded already")
        #expect(cached.imageLayer.animation(forKey: "fade") == nil)
    }

    // Discord's spinner after 2 s of loading, top right, 4 in.
    @Test
    func aSlowLoadShowsTheSpinnerAfterTwoSeconds() async throws {
        let loaded = Gate()
        let source = FakeImageSource.serving(try images.png("a", pixels: 640), pixels: 640, gate: loaded)
        show([media(5)], cache: ImageCache(source: source))
        let tile = try #require(try tiles().first)
        try await Task.sleep(for: .seconds(1.5))
        #expect(!tile.spinnerShown)

        try await eventually { tile.spinnerShown }

        #expect(tile.spinnerFrame == NSRect(x: tile.bounds.maxX - 28, y: 4, width: 24, height: 24))
        let spinner = try #require(spinnerLayer(in: tile))
        #expect(!spinner.isHidden)

        loaded.fire()

        try await eventually { !tile.spinnerShown }
        #expect(spinner.isHidden)
    }

    func spinnerLayer(in tile: MediaTileView) -> CALayer? {
        func find(in layer: CALayer) -> CALayer? {
            if layer.frame == tile.spinnerFrame, layer.cornerRadius == 12 {
                return layer
            }
            return layer.sublayers?.lazy.compactMap(find).first
        }
        return tile.layer.flatMap(find)
    }

    // "Image failed to load." with Akari's symbol; a click asks again (D142's addition).
    @Test
    func aFailedImageSaysSoAndAClickRetries() async throws {
        let source = FakeImageSource.failing()
        show([media(5)], cache: ImageCache(source: source))
        let tile = try #require(try tiles().first)
        try await eventually { tile.failureShown }
        #expect(tile.failureText == "Image failed to load.")
        let asked = source.count

        tile.click()

        try await eventually { source.count > asked }
        #expect(actions.opened.isEmpty, "a failed image doesn't open")
    }

    // Review: the placeholder and the 4 % fill go once the image is there (a transparent image
    // would show them through).
    @Test
    func aLoadedImageHasNothingUnderIt() async throws {
        let source = FakeImageSource.serving(try images.png("a", pixels: 640), pixels: 640)
        show(
            [media(5, placeholder: "3PcNNYSFeXh/d3eld0iHZoZgVwh2")], cache: ImageCache(source: source),
            placeholders: PlaceholderCache())
        let tile = try #require(try tiles().first)
        #expect(tile.placeholderShown)

        try await eventually { tile.picture.imageLayer.contents != nil }

        #expect(!tile.placeholderShown)
        #expect(tile.layer?.backgroundColor == nil)
    }

    // Review: a revealed spoiler that loads slowly gets the spinner too.
    @Test
    func aRevealedSpoilerThatLoadsSlowlyShowsTheSpinner() async throws {
        let cache = ImageCache(source: FakeImageSource.stalling())
        show([media(5, cover: .spoiler)], cache: cache)
        show([media(5, cover: .spoiler)], cache: cache, revealed: [key(5)])
        let tile = try #require(try tiles().first)

        try await eventually { tile.spinnerShown }
    }

    // Review: VoiceOver hears what covers the media.
    @Test
    func theLabelSaysWhatCoversTheMedia() throws {
        show(
            [media(5, cover: .spoiler), media(6, cover: .pending), media(7, cover: .sensitive), media(8, "clip.mp4", kind: .video)],
            cache: ImageCache(source: FakeImageSource.stalling()))
        let labels = try tiles().map { $0.accessibilityLabel() }

        #expect(labels == ["Spoiler, Image", "Image, waiting for Discord's scan", "Sensitive content, Image", "Video"])
    }

    // MARK: Covers

    // D-5: covered by its placeholder (or the spoiler color) and the pill; nothing loads until
    // the click reveals it.
    @Test
    func aSpoilerAsksNothingUntilRevealed() async throws {
        let source = FakeImageSource.serving(try images.png("a", pixels: 64), pixels: 64)
        let cache = ImageCache(source: source)
        show([media(5, cover: .spoiler)], cache: cache)
        let tile = try #require(try tiles().first)
        #expect(tile.coverShown == .spoiler)
        #expect(tile.spoilerPillShown)
        #expect(tile.layer?.cornerRadius == 8)
        await quiet(for: .milliseconds(100))
        #expect(mediaRequests(source).isEmpty)

        tile.click()
        #expect(actions.revealed == [key(5)])
        show([media(5, cover: .spoiler)], cache: cache, revealed: [key(5)])

        let shown = try #require(try tiles().first)
        #expect(shown.coverShown == nil)
        try await eventually { self.mediaRequests(source).count == 1 }
    }

    // Pending: plain black, nothing to click, no eye (module 302031).
    @Test
    func aPendingScanIsABlackBox() throws {
        show([media(5, cover: .pending)], cache: ImageCache(source: FakeImageSource.stalling()))
        let tile = try #require(try tiles().first)

        #expect(tile.coverShown == .pending)
        #expect(!tile.isEnabled)
        #expect(tile.eye.isHidden)
        #expect(!tile.sensitiveWarningShown)
        // Even a click that reached it opens nothing.
        tile.sendAction(tile.action, to: tile.target)
        #expect(actions.opened.isEmpty && actions.revealed.isEmpty)
    }

    // D-1: black with the warning and, where it fits on a single item, Discord's sentence; the
    // eye shows it and hides it again; a click on the cover does nothing.
    @Test
    func sensitiveMediaHidesBehindItsEye() throws {
        let cache = ImageCache(source: FakeImageSource.stalling())
        show([media(5, width: 1920, height: 1080, cover: .sensitive)], cache: cache)
        let tile = try #require(try tiles().first)
        #expect(tile.coverShown == .sensitive(shown: false))
        #expect(tile.sensitiveWarningShown && tile.sensitiveTextShown)
        #expect(!tile.isEnabled)
        tile.sendAction(tile.action, to: tile.target)
        #expect(actions.opened.isEmpty, "a click on the cover does nothing")
        #expect(!tile.eye.isHidden)
        #expect(tile.eye.symbol == "eye.slash")
        #expect(tile.eye.frame == NSRect(x: tile.bounds.maxX - 36, y: tile.bounds.maxY - 36, width: 32, height: 32))

        tile.eye.click()
        #expect(actions.toggled == [key(5)])
        show([media(5, width: 1920, height: 1080, cover: .sensitive)], cache: cache, shownSensitive: [key(5)])
        let shown = try #require(try tiles().first)
        #expect(shown.coverShown == nil)
        #expect(shown.eye.symbol == "eye")
        #expect(!shown.eye.isHidden, "it hides again")

        show(
            [media(5, cover: .sensitive), media(6, cover: .sensitive)], cache: cache)
        #expect(try tiles().allSatisfy { $0.sensitiveWarningShown && !$0.sensitiveTextShown }, "only a single item says why")
        show([media(5, width: 1920, height: 300, cover: .sensitive)], cache: cache)
        #expect(try #require(try tiles().first).frame.height < 212)
        #expect(!(try tiles().first!.sensitiveTextShown), "where it fits")
        show([media(5, width: 300, height: 1920, cover: .sensitive)], cache: cache)
        #expect(try #require(try tiles().first).frame.width < 146)
        #expect(!(try tiles().first!.sensitiveTextShown), "where it fits")
    }

    // MARK: Cursor and clicks

    @Test
    func theListShowsTheHandWhereAClickDoesSomething() throws {
        show(
            [
                media(5, width: 800, height: 600), media(6, cover: .spoiler), media(7, cover: .pending),
                media(8, cover: .sensitive), file(9, "notes.zip"),
            ], cache: ImageCache(source: FakeImageSource.stalling()))
        let tiles = try tiles()
        let at = { (view: NSView, point: NSPoint) in view.convert(point, to: nil) }
        let middle = { (view: NSView) in at(view, NSPoint(x: view.bounds.midX, y: view.bounds.midY)) }

        #expect(list.controller.cursor(at: middle(tiles[0])) == .pointingHand, "an image")
        #expect(list.controller.cursor(at: middle(tiles[1])) == .pointingHand, "a spoiler")
        #expect(list.controller.cursor(at: middle(tiles[2])) == .arrow, "pending")
        #expect(list.controller.cursor(at: middle(tiles[3])) == .arrow, "a sensitive cover")
        #expect(list.controller.cursor(at: middle(tiles[3].eye)) == .pointingHand, "its eye")
        let row = try #require(try fileRows().first)
        #expect(list.controller.cursor(at: middle(row.name)) == .pointingHand, "a file's name")
        #expect(list.controller.cursor(at: at(row, NSPoint(x: row.bounds.maxX - 8, y: row.bounds.midY))) == .arrow)
    }

    // D-7: until the viewer, an image and a video's Play open the original in the browser.
    @Test
    func aClickOpensTheMediaAndAFilesName() throws {
        show([media(5), media(6, "clip.mp4", kind: .video), file(7, "notes.zip")], cache: ImageCache(source: FakeImageSource.stalling()))
        let tiles = try tiles()
        #expect(tiles[1].showsPlay)
        #expect(!tiles[0].showsPlay)

        tiles[0].click()
        tiles[1].click()
        try #require(try fileRows().first).name.click()

        let keys = [5, 6, 7].map {
            ImageKey.attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
                attachmentId: AttachmentId(rawValue: UInt64($0)))
        }
        #expect(actions.opened == keys)
    }

    // D146: an image or a video opens the viewer on the message's media the user sees, from the
    // clicked one; a file's name still opens the browser.
    @Test
    func aClickOpensTheViewer() throws {
        actions.viewerAccount = ViewerAccount()
        show(
            [media(5), media(6, cover: .sensitive), media(7, "clip.mp4", kind: .video), file(8, "notes.zip")],
            cache: ImageCache(source: FakeImageSource.stalling()))
        let viewer = list.controller.viewer
        defer { viewer.close() }
        let keys = [5, 6, 7, 8].map {
            ImageKey.attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
                attachmentId: AttachmentId(rawValue: UInt64($0)))
        }

        try tiles()[2].click()

        let shown = try #require(viewer.view)
        #expect(shown.model.items.map(\.key) == [keys[0], keys[2]], "the sensitive one stays out")
        #expect(shown.model.index == 1)
        #expect(shown.model.authorName == "Mira")
        #expect(viewer.panel?.parent === list.window)
        #expect(actions.opened.isEmpty)

        viewer.close()
        try #require(try fileRows().first).name.click()
        #expect(actions.opened == [keys[3]])
    }

    // D143: what a cover hides stays out (a spoiler not revealed, flagged media not shown, media
    // waiting for its scan); what the user uncovered goes in.
    @Test
    func theViewerTakesWhatTheUserSees() throws {
        actions.viewerAccount = ViewerAccount()
        let files = [media(5), media(6, cover: .spoiler), media(7, cover: .pending), media(8, cover: .sensitive)]
        let viewer = list.controller.viewer
        defer { viewer.close() }
        let keys = [5, 6, 7, 8].map {
            ImageKey.attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
                attachmentId: AttachmentId(rawValue: UInt64($0)))
        }

        show(files, cache: ImageCache(source: FakeImageSource.stalling()))
        try tiles()[0].click()
        #expect(viewer.view?.model.items.map(\.key) == [keys[0]])
        viewer.close()

        show(
            files, cache: ImageCache(source: FakeImageSource.stalling()), revealed: [key(6)],
            shownSensitive: [key(8)])
        try tiles()[0].click()
        #expect(viewer.view?.model.items.map(\.key) == [keys[0], keys[1], keys[3]])
    }

    // The Play button and the GIF badge draw over the loaded image, not under it.
    @Test
    func playAndTheBadgeShowOverTheImage() async throws {
        let red = try images.png("red", pixels: 512)
        var still = MotionPolicy.default
        still.gifAutoPlay = false
        show(
            [media(5, "cat.gif", animated: true), media(6, "clip.mp4", kind: .video)],
            cache: ImageCache(source: FakeImageSource.serving(red, pixels: 512)), motion: still)
        let tiles = try tiles()
        try await eventually { tiles.allSatisfy { $0.picture.imageLayer.contents != nil } }
        list.window.displayIfNeeded()

        let gif = try AttachmentDrawingTests.layerImage(of: tiles[0], scale: 1)
        let badge = try #require(gif.colorAt(x: 6 + 4, y: 6 + 11))
        #expect(badge.redComponent < 0.7, "the badge, not the image: \(badge)")
        let video = try AttachmentDrawingTests.layerImage(of: tiles[1], scale: 1)
        let play = try #require(video.colorAt(x: Int(tiles[1].bounds.midX) - 12, y: Int(tiles[1].bounds.midY)))
        #expect(play.redComponent < 0.7, "the Play circle, not the image: \(play)")
    }

    // MARK: GIFs

    // D136: a GIF plays by `gif_auto_play` while 60 % shows and the window is key, else only
    // under the pointer; our own badge shows while it doesn't play.
    @Test
    func aGifPlaysByTheSettingOrItsHover() throws {
        let gif = [media(5, "cat.gif", animated: true)]
        let cache = ImageCache(source: FakeImageSource.stalling())
        show(gif, cache: cache)
        #expect(try #require(try tiles().first).animates)
        #expect(!(try tiles().first!.showsGifBadge))

        var still = MotionPolicy.default
        still.gifAutoPlay = false
        show(gif, cache: cache, motion: still)
        let tile = try #require(try tiles().first)
        #expect(!tile.animates)
        #expect(tile.showsGifBadge)

        list.pointer.location = tile.convert(NSPoint(x: tile.bounds.midX, y: tile.bounds.midY), to: nil)
        list.controller.pointerMoved()
        #expect(tile.animates, "hovered")

        show(gif, cache: cache, focused: false)
        #expect(!(try tiles().first!.animates), "not key")
    }

    // Review: a GIF that a jump or the keyboard brings into view plays without the pointer.
    @Test
    func aGifScrolledIntoViewPlays() async throws {
        var rows: [MessageListModel.Row] = []
        for raw in UInt64(1)...40 {
            let files = raw == 2 ? [media(20, "cat.gif", animated: true, message: 2)] : []
            rows.append(row(raw, at: list.noon + Double(raw) * 60, content: "m \(raw)", files: files))
        }
        list.show(MessageTableState(rows: rows, reachedOldest: true, images: ImageCacheRef(ImageCache(source: FakeImageSource.stalling())), focused: true))
        list.clip.scroll(to: NSPoint(x: 0, y: 0))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        list.window.layoutIfNeeded()

        let cell = try #require(try list.cell(of: 2) as? MessageCell)
        let tile = try #require(cell.attachments?.tiles.first)
        try await eventually { tile.animates }
    }

    // Review: a reveal under a still pointer leaves the hover on the revealed tile.
    @Test
    func aRevealUnderThePointerKeepsItsHover() async throws {
        let gif = [media(5, "cat.gif", animated: true, cover: .spoiler)]
        let cache = ImageCache(source: FakeImageSource.stalling())
        var still = MotionPolicy.default
        still.gifAutoPlay = false
        show(gif, cache: cache, motion: still)
        let tile = try #require(try tiles().first)
        list.pointer.location = tile.convert(NSPoint(x: tile.bounds.midX, y: tile.bounds.midY), to: nil)
        list.controller.pointerMoved()

        show(gif, cache: cache, revealed: [key(5)], motion: still)

        let revealed = try #require(try tiles().first)
        #expect(revealed.isHovered)
        #expect(revealed.animates, "hovered, it plays")
    }

    // Review: a reload's new views take the hover from where the pointer rests, though it
    // didn't move.
    @Test
    func aReloadHoversWhatLiesUnderThePointer() async throws {
        let gif = [media(5, "cat.gif", animated: true, cover: .spoiler)]
        let cache = ImageCache(source: FakeImageSource.stalling())
        show(gif, cache: cache)
        let tile = try #require(try tiles().first)
        list.pointer.location = tile.convert(NSPoint(x: tile.bounds.midX, y: tile.bounds.midY), to: nil)

        show(gif, cache: cache, revealed: [key(5)])

        #expect(try #require(try tiles().first).isHovered)
    }

    // Review: a tile of another list over this one (a floating split's card) isn't this list's to
    // hover.
    @Test
    func anotherListsTileIsntHovered() throws {
        show([media(5)], cache: ImageCache(source: FakeImageSource.stalling()))
        let content = try #require(list.window.contentView)
        let foreign = MediaTileView()
        foreign.frame = NSRect(x: 100, y: 100, width: 100, height: 100)
        content.addSubview(foreign)
        defer { foreign.removeFromSuperview() }
        list.pointer.location = foreign.convert(NSPoint(x: 50, y: 50), to: nil)

        list.controller.pointerMoved()

        #expect(!foreign.isHovered)
    }

    // Review: a covered GIF never plays, hovered or not.
    @Test
    func aCoveredGifNeverPlays() async throws {
        let source = FakeImageSource.serving(still: try images.png("s", pixels: 64), animation: try images.png("a", pixels: 64))
        show([media(5, "cat.gif", animated: true, cover: .spoiler)], cache: ImageCache(source: source))
        let tile = try #require(try tiles().first)
        list.pointer.location = tile.convert(NSPoint(x: tile.bounds.midX, y: tile.bounds.midY), to: nil)
        list.controller.pointerMoved()
        await quiet(for: .milliseconds(100))

        #expect(tile.picture.player == nil)
        #expect(source.count == 1, "only the author's avatar")
    }

    // Review: reveals key by the row, which keeps a pending message's key once Discord confirmed
    // it.
    @Test
    func aConfirmedMessagesRevealKeysByItsRow() throws {
        let cache = ImageCache(source: FakeImageSource.stalling())
        let pending = MediaKey(messageId: MessageId(rawValue: 500), attachmentId: AttachmentId(rawValue: 5))
        let shownRow = { (revealed: Set<MediaKey>) in
            self.list.show(MessageTableState(
                rows: [row(1, at: self.list.noon, content: "hi", key: 500, files: [media(5, cover: .spoiler)])],
                reachedOldest: true, revealedMedia: revealed, images: ImageCacheRef(cache)))
        }
        shownRow([])
        let cell = try #require(try list.cell(of: 500) as? MessageCell)
        let tile = try #require(cell.attachments?.tiles.first)

        tile.click()
        #expect(actions.revealed == [pending])
        shownRow([pending])

        let after = try #require(try list.cell(of: 500) as? MessageCell)
        let revealed = try #require(after.attachments?.tiles.first)
        #expect(revealed.coverShown == nil)
    }

    // MARK: Files and alt text

    @Test
    func aFileRowShowsItsSymbolNameAndSize() throws {
        var titled = file(9, "IMG_0001.zip", size: 2_000_000)
        titled.title = "Holiday"
        show([file(8, "song.mp3", size: 512), titled], cache: ImageCache(source: FakeImageSource.stalling()))
        let rows = try fileRows()

        #expect(rows.map(\.symbolName) == ["waveform", "doc.zipper"])
        #expect(rows.map(\.shownSize) == ["512 bytes", "1.91 MB"])
        #expect(rows.map { $0.name.attributedTitle.string } == ["song.mp3", "Holiday.zip"])
        #expect(rows.allSatisfy { $0.frame.size == NSSize(width: 432, height: 74) })
    }

    // `view_image_descriptions`: the ALT button bottom left, its popout Discord's title and the
    // text; never over a cover.
    @Test
    func altTextShowsWithTheSetting() throws {
        let cache = ImageCache(source: FakeImageSource.stalling())
        show([media(5, description: "a cat"), media(6, cover: .spoiler, description: "a dog")], cache: cache)
        #expect(try tiles().allSatisfy { $0.alt.isHidden })

        show([media(5, description: "a cat"), media(6, cover: .spoiler, description: "a dog")], cache: cache, altText: true)
        let tiles = try tiles()
        #expect(!tiles[0].alt.isHidden)
        #expect(tiles[1].alt.isHidden, "covered")
        #expect(tiles[0].alt.frame.minX == 4.5)
        #expect(tiles[0].alt.frame.maxY == tiles[0].bounds.maxY - 4)

        tiles[0].alt.click()
        let popover = try #require(list.controller.altText)
        let content = try #require(popover.contentViewController as? AltTextController)
        #expect(content.text == "a cat")
        #expect(AltTextController.title == "IMAGE DESCRIPTION (ALT TEXT)")

        // Review: it doesn't outlive its row's reload, nor its row's place on screen.
        let resting = list.clip.bounds.origin
        show(
            [media(5, description: "a cat"), media(6, cover: .spoiler, description: "a dog")], cache: cache,
            revealed: [key(6)], altText: true)
        #expect(list.clip.bounds.origin == resting, "no scroll closed it")
        #expect(list.controller.altText == nil)
        popover.close()
        try self.tiles()[0].alt.click()
        let reopened = try #require(list.controller.altText)
        list.clip.scroll(to: NSPoint(x: 0, y: list.clip.bounds.minY + 1))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        #expect(list.controller.altText == nil)
        reopened.close()
    }

    // MARK: Prefetch

    // D135: the media of rows within a screen below what shows is asked before it scrolls in;
    // rows further away aren't, and a spoiler isn't.
    @Test
    func mediaAScreenAwayIsAskedEarly() async throws {
        let source = FakeImageSource.stalling()
        var rows: [MessageListModel.Row] = []
        for raw in UInt64(1)...60 {
            let cover: MediaCover? = raw == 4 ? .spoiler : nil
            let time = list.noon + Double(raw) * 60
            rows.append(row(raw, at: time, content: "m", files: [media(raw * 10, cover: cover, message: raw)]))
        }
        list.show(MessageTableState(rows: rows, reachedOldest: true, images: ImageCacheRef(ImageCache(source: source))))
        let table = list.table
        // The rows land at the bottom: the ones above are asked.
        let atBottom = table.rows(in: table.visibleRect)
        let above = try #require(
            (1...60).last { raw in table.rect(ofRow: list.index(of: UInt64(raw))).maxY <= table.visibleRect.minY - 1 })
        #expect(atBottom.location > 0)
        try await eventually {
            self.mediaRequests(source).contains { $0.key == .attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: UInt64(above)),
                attachmentId: AttachmentId(rawValue: UInt64(above) * 10)) }
        }
        list.clip.scroll(to: NSPoint(x: 0, y: 0))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        let visible = table.rows(in: table.visibleRect)
        let lastShown = visible.location + visible.length - 1
        let screen = table.rows(in: table.visibleRect.offsetBy(dx: 0, dy: table.visibleRect.height))
        let asked = { (raw: Int) in
            self.mediaRequests(source).contains {
                $0.key == .attachment(
                    channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: UInt64(raw)),
                    attachmentId: AttachmentId(rawValue: UInt64(raw) * 10))
            }
        }
        let rawOf = { (index: Int) -> Int? in
            if case .message(let row, _) = self.list.controller.timeline.items[index] {
                Int(row.message.id.rawValue)
            } else {
                nil
            }
        }

        let next = try #require(rawOf(lastShown + 1))
        try await eventually { asked(next) }
        let far = try #require(rawOf(min(screen.location + screen.length + 3, table.numberOfRows - 1)))
        #expect(!asked(far), "two screens away")

    }

    func attachmentKey(_ raw: UInt64) -> ImageKey {
        .attachment(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: raw),
            attachmentId: AttachmentId(rawValue: raw * 10))
    }

    func asked(_ source: FakeImageSource, _ raw: UInt64) -> Int {
        mediaRequests(source).filter { $0.key == attachmentKey(raw) }.count
    }

    func mediaRows(_ count: UInt64, spoiler: UInt64? = nil, spoilerKey: UInt64? = nil) -> [MessageListModel.Row] {
        var rows: [MessageListModel.Row] = []
        for raw in UInt64(1)...count {
            let cover: MediaCover? = raw == spoiler ? .spoiler : nil
            rows.append(row(
                raw, at: list.noon + Double(raw) * 60, content: "m", key: raw == spoiler ? spoilerKey : nil,
                files: [media(raw * 10, cover: cover, message: raw)]))
        }
        return rows
    }

    // Review: a spoiler just below what shows isn't asked; the row after it is.
    @Test
    func aSpoilerAScreenAwayIsntAsked() async throws {
        let source = FakeImageSource.stalling()
        let cache = ImageCache(source: source)
        list.show(MessageTableState(rows: mediaRows(60), reachedOldest: true, images: ImageCacheRef(cache)))
        list.clip.scroll(to: NSPoint(x: 0, y: 0))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        let visible = list.table.rows(in: list.table.visibleRect)
        guard case .message(let below, _) = list.controller.timeline.items[visible.location + visible.length] else {
            Issue.record("a message row below")
            return
        }
        let next = below.message.id.rawValue

        list.show(MessageTableState(rows: mediaRows(60, spoiler: next), reachedOldest: true, images: ImageCacheRef(cache)))
        list.controller.prefetchMedia()

        try await eventually { self.asked(source, next + 1) > 0 }
        #expect(asked(source, next) == 0)

        // Revealed, it is, by its row's key: a confirmed message keeps the one it was sent with.
        let revealed = MediaKey(messageId: MessageId(rawValue: 9000), attachmentId: AttachmentId(rawValue: next * 10))
        list.show(MessageTableState(
            rows: mediaRows(60, spoiler: next, spoilerKey: 9000), reachedOldest: true, revealedMedia: [revealed],
            images: ImageCacheRef(cache)))
        list.controller.prefetchMedia()
        try await eventually { self.asked(source, next) > 0 }
    }

    // Review: a prefetch that failed isn't asked again on every change, and none runs while the
    // window doesn't show.
    @Test
    func aFailedPrefetchWaitsAndAHiddenWindowPrefetchesNothing() async throws {
        let source = FakeImageSource.failing()
        let cache = ImageCache(source: source)
        let rows = mediaRows(60)
        list.show(MessageTableState(rows: rows, reachedOldest: true, images: ImageCacheRef(cache)))
        list.clip.scroll(to: NSPoint(x: 0, y: 0))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        let visible = list.table.rows(in: list.table.visibleRect)
        guard case .message(let below, _) = list.controller.timeline.items[visible.location + visible.length] else {
            Issue.record("a message row below")
            return
        }
        let next = below.message.id.rawValue
        try await eventually { self.asked(source, next) == 1 }
        try await eventually { self.list.controller.prefetching.isEmpty }

        list.controller.prefetchMedia()
        list.controller.prefetchMedia()
        try await eventually { self.list.controller.prefetching.isEmpty }
        #expect(asked(source, next) == 1, "remembered until the cache says retry")
        cache.retryFailed()
        list.controller.prefetchMedia()
        try await eventually { self.asked(source, next) == 2 }

        let hidden = FakeImageSource.stalling()
        let other = MessageTableTests(onScreen: { _ in false })
        other.controller.show(MessageTableState(rows: rows, reachedOldest: true, images: ImageCacheRef(ImageCache(source: hidden))))
        other.controller.prefetchMedia()
        await quiet(for: .milliseconds(50))
        #expect(other.controller.prefetching.isEmpty)
    }

    // Hits through the window reach the tile, the eye and a file's name, which take the click.
    @Test
    func hitsThroughTheWindowReachTheMedia() throws {
        show(
            [media(5), media(6, cover: .sensitive), file(7, "notes.zip")],
            cache: ImageCache(source: FakeImageSource.stalling()))
        let window = list.keyWindow()
        defer { window.close() }
        let content = try #require(window.contentView)
        let tiles = try tiles()
        let click = { (view: NSView) in
            let point = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
            let hit = content.hitTest(content.superview?.convert(point, from: nil) ?? point)
            #expect(hit === view, "\(String(describing: hit))")
            (hit as? NSButton)?.click()
        }

        click(tiles[0])
        click(tiles[1].eye)
        click(try #require(try fileRows().first).name)

        let opened = [5, 7].map {
            ImageKey.attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: 1),
                attachmentId: AttachmentId(rawValue: UInt64($0)))
        }
        #expect(actions.opened == opened)
        #expect(actions.toggled == [key(6)])
    }

    // An older page lands above while the list keeps its place: its media is asked too.
    @Test
    func anOlderPagesMediaIsAskedWhereTheListStays() async throws {
        let source = FakeImageSource.stalling()
        let cache = ImageCache(source: source)
        func rows(_ range: ClosedRange<UInt64>) -> [MessageListModel.Row] {
            range.map { raw in
                let time = list.noon + Double(raw) * 60
                return row(raw, at: time, content: "m", files: [media(raw * 10, message: raw)])
            }
        }
        list.show(MessageTableState(rows: rows(100...140), reachedOldest: false, images: ImageCacheRef(cache)))
        list.clip.scroll(to: NSPoint(x: 0, y: 0))
        list.controller.scrollView.reflectScrolledClipView(list.clip)
        let top = list.controller.timeline.items.firstIndex { if case .message = $0 { true } else { false } }
        try #require(top != nil)

        list.show(MessageTableState(rows: rows(80...140), reachedOldest: false, images: ImageCacheRef(cache)))

        let table = list.table
        let above = try #require(
            (80...99).last { raw in table.rect(ofRow: list.index(of: UInt64(raw))).maxY <= table.visibleRect.minY - 1 })
        try await eventually {
            self.mediaRequests(source).contains { $0.key == .attachment(
                channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: UInt64(above)),
                attachmentId: AttachmentId(rawValue: UInt64(above) * 10)) }
        }
    }
}

// Discord's hover Download (module 96782) on files, videos and audio, shown under the pointer;
// a click saves the original where the save panel says.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class AttachmentDownloadTests {
    let list = MessageTableTests(onScreen: { _ in true })
    let actions = RecordingMediaActions()
    let destination = FileManager.default.temporaryDirectory.appending(path: "download-\(UUID().uuidString).pdf")
    var asked: [String] = []
    var failures: [String] = []

    init() {
        list.controller.actions = actions
        list.window.setContentSize(NSSize(width: 900, height: 700))
        list.window.layoutIfNeeded()
        list.controller.chooseSaveURL = { [unowned self] name in
            asked.append(name)
            return destination
        }
        list.controller.onSaveFailure = { [unowned self] in failures.append($0) }
    }

    func show(_ files: [AkariFFI.Attachment], hidingDownloads: Set<ChannelId> = []) {
        var state = MessageTableState(
            rows: [row(1, at: list.noon, content: "hi", files: files)], reachedOldest: true,
            images: ImageCacheRef(ImageCache(source: FakeImageSource.stalling()), placeholders: nil))
        state.hiddenDownloads = hidingDownloads
        list.show(state)
    }

    func attachments() throws -> AttachmentsView {
        let cell = try #require(try list.cell(of: 1) as? MessageCell)
        return try #require(cell.attachments)
    }

    func hover(_ view: NSView, at point: NSPoint) {
        list.pointer.location = view.convert(point, to: nil)
        list.controller.pointerMoved()
    }

    func leave() {
        list.pointer.location = nil
        list.controller.pointerMoved()
    }

    @Test
    func aFileShowsDownloadAtItsCornerWhileHovered() throws {
        show([file(9, "notes.pdf")])
        let row = try #require(try attachments().files.first)
        #expect(!row.showsDownload)
        // The 32 box 8 past the corner, in a 1 pt ring.
        #expect(row.download.frame == NSRect(x: row.bounds.maxX + 8 - 32 - 1, y: -8 - 1, width: 34, height: 34))

        hover(row, at: NSPoint(x: 20, y: row.bounds.midY))
        #expect(row.showsDownload)
        let outside = NSPoint(x: row.bounds.maxX + 4, y: -4)
        hover(row, at: outside)
        #expect(row.showsDownload, "its part outside the card keeps it")
        #expect(list.controller.cursor(at: row.convert(outside, to: nil)) == .pointingHand)

        leave()
        #expect(!row.showsDownload)
    }

    @Test
    func aVideoShowsDownloadTopRightWhileHoveredAndAnImageNone() throws {
        show([media(5, "clip.mp4", kind: .video), media(6)])
        let tiles = try attachments().tiles.filter { !$0.isHidden }
        try #require(tiles.count == 2)
        let (video, image) = (tiles[0], tiles[1])

        hover(video, at: NSPoint(x: video.bounds.midX, y: video.bounds.midY))
        #expect(video.showsDownload)
        #expect(video.download.frame == NSRect(x: video.bounds.maxX - 4 - 32, y: 4, width: 32, height: 32))

        hover(image, at: NSPoint(x: image.bounds.midX, y: image.bounds.midY))
        #expect(!image.showsDownload)
        #expect(!video.showsDownload)
    }

    @Test
    func aChannelThatHidesDownloadsKeepsOnlyFilesTheirs() throws {
        actions.hidesDownloads = true
        var audio = file(8, "voice.ogg")
        audio.kind = .audio
        show([media(5, "clip.mp4", kind: .video), file(9, "notes.pdf"), audio])
        let view = try attachments()
        let video = try #require(view.tiles.first)
        let (notes, voice) = (view.files[0], view.files[1])

        hover(video, at: NSPoint(x: video.bounds.midX, y: video.bounds.midY))
        #expect(!video.showsDownload)
        hover(notes, at: NSPoint(x: 20, y: notes.bounds.midY))
        #expect(notes.showsDownload)
        hover(voice, at: NSPoint(x: 20, y: voice.bounds.midY))
        #expect(!voice.showsDownload)
    }

    // Only a row with a video or audio asks: the option changes nothing else, and rows are many.
    @Test
    func onlyAVideoOrAudioAsksWhetherDownloadsAreHidden() throws {
        show([file(9, "notes.pdf"), media(6)])
        list.show(
            MessageTableState(
                rows: [row(1, at: list.noon, content: "hi")], reachedOldest: true,
                images: ImageCacheRef(ImageCache(source: FakeImageSource.stalling()), placeholders: nil)))
        #expect(actions.hidesDownloadsAsked == 0)

        show([media(5, "clip.mp4", kind: .video)])

        #expect(actions.hidesDownloadsAsked > 0)
    }

    // In a column too narrow for the card's 432, it leaves room for Download's overhang, which
    // takes the pointer there too.
    @Test
    func aNarrowColumnLeavesRoomForDownload() throws {
        list.window.setContentSize(NSSize(width: 450, height: 700))
        list.window.layoutIfNeeded()
        show([file(9, "notes.pdf")])
        let view = try attachments()
        let row = try #require(view.files.first)

        #expect(row.frame.maxX + FileRowView.downloadOverhang < view.bounds.width, "\(row.frame) in \(view.bounds)")
        let overhang = NSPoint(x: row.bounds.maxX + 6, y: -4)
        hover(row, at: overhang)
        #expect(row.showsDownload)
        #expect(list.controller.cursor(at: row.convert(overhang, to: nil)) == .pointingHand)
    }

    // Each Download says which file it saves; the tooltip stays Discord's word.
    @Test
    func eachDownloadNamesItsFile() throws {
        show([media(5, "clip.mp4", kind: .video), file(9, "notes.pdf")])
        let view = try attachments()

        #expect(view.files.first?.download.accessibilityLabel() == "Download notes.pdf")
        #expect(view.tiles.first?.download.accessibilityLabel() == "Download clip.mp4")
        #expect(view.files.first?.download.toolTip == "Download")
    }

    // Outside the list (the New Thread form's preview) nothing offers Download.
    @Test
    func aCellOutsideTheListOffersNoDownload() throws {
        let cell = MessageCell()
        cell.frame = NSRect(x: 0, y: 0, width: 700, height: 400)
        let message = row(1, at: list.noon, content: "hi", files: [media(5, "clip.mp4", kind: .video), file(9, "notes.pdf")])
            .shown
        cell.configure(message, body: NSAttributedString(string: "hi"), startsGroup: true, groupTime: "", shortTime: "", fullDate: "")

        let view = try #require(cell.attachments)
        #expect(view.files.first?.download.isHidden == true)
        #expect(view.tiles.first?.download.isHidden == true)
    }

    // Download asks where with the system's save panel over the window: a sandboxed app gets it
    // only with the user-selected files entitlement. Cancelled, nothing is saved.
    @Test(.tags(.onScreen), .enabled(if: TestWindow.screenTests))
    func downloadShowsTheSavePanelOverTheWindow() async throws {
        list.controller.chooseSaveURL = nil
        list.window.orderFrontRegardless()
        defer { list.window.orderOut(nil) }
        show([file(9, "notes.pdf")])
        let row = try #require(try attachments().files.first)

        row.download.click()

        try await eventually { self.list.window.attachedSheet != nil }
        let sheet = try #require(list.window.attachedSheet as? NSSavePanel, "the save panel")
        #expect(sheet.nameFieldStringValue == "notes.pdf")
        list.window.endSheet(sheet, returnCode: .cancel)
        try await eventually { self.list.window.attachedSheet == nil }
        #expect(actions.saveAttempts == 0)
    }

    // A save that fails once its window has gone says nothing there.
    @Test
    func aFailedSaveAfterTheWindowClosedShowsNoAlert() async throws {
        list.controller.onSaveFailure = nil
        actions.failsSaves = true
        show([file(9, "notes.pdf")])
        let row = try #require(try attachments().files.first)
        list.controller.chooseSaveURL = { [list, destination] _ in
            list.window.orderOut(nil)
            return destination
        }

        row.download.click()
        try await eventually { self.actions.saveAttempts == 1 }
        await Task.yield()

        #expect(list.window.attachedSheet == nil)
    }

    // A covered video shows no Download, as nothing of it shows.
    @Test
    func aCoveredVideoHasNoDownload() {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 300, height: 200)
        var content = MediaTileView.Content(attachment: media(5, "clip.mp4", kind: .video), cover: .spoiler)
        content.downloadable = true
        tile.configure(content)
        tile.isHovered = true
        tile.layoutSubtreeIfNeeded()

        #expect(!tile.showsDownload)
    }

    // On a short revealed sensitive video Download overlaps the eye: the one drawn on top takes
    // the click.
    @Test
    func theButtonOnTopTakesTheClick() {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 300, height: 60)
        var content = MediaTileView.Content(
            attachment: media(5, "clip.mp4", kind: .video), cover: .sensitive(shown: true))
        content.downloadable = true
        tile.configure(content)
        tile.isHovered = true
        tile.layoutSubtreeIfNeeded()
        let both = NSPoint(x: 280, y: 30)
        #expect(tile.download.frame.contains(both) && tile.eye.frame.contains(both))

        #expect(tile.hitTest(both) === tile.download)
    }

    // CodeRabbit on #61: when the channel starts hiding downloads, the rows showing take it.
    @Test
    func theChannelsOptionChangingReachesTheRowsShowing() throws {
        let clip = [media(5, "clip.mp4", kind: .video)]
        show(clip)
        let video = try #require(try attachments().tiles.first)
        hover(video, at: NSPoint(x: video.bounds.midX, y: video.bounds.midY))
        #expect(video.showsDownload)

        actions.hidesDownloads = true
        show(clip, hidingDownloads: [ChannelId(rawValue: 10)])

        let now = try #require(try attachments().tiles.first)
        hover(now, at: NSPoint(x: now.bounds.midX, y: now.bounds.midY))
        #expect(!now.showsDownload)
    }

    // Discord hides the group on media under 40 points.
    @Test
    func aVideoUnder40PointsHasNoDownload() {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 39, height: 200)
        var content = MediaTileView.Content(attachment: media(5, "clip.mp4", kind: .video))
        content.downloadable = true
        tile.configure(content)
        tile.isHovered = true
        tile.layoutSubtreeIfNeeded()

        #expect(!tile.showsDownload)
    }

    @Test
    func aDownloadSavesTheOriginalWhereThePanelSays() async throws {
        let notes = file(9, "notes.pdf")
        show([notes])
        let row = try #require(try attachments().files.first)
        hover(row, at: NSPoint(x: 20, y: row.bounds.midY))

        row.download.click()

        try await eventually { !self.actions.saved.isEmpty }
        #expect(asked == ["notes.pdf"])
        #expect(actions.saved.map(\.key) == [notes.key])
        #expect(actions.saved.map(\.destination) == [destination])
        #expect(failures.isEmpty)
    }

    @Test
    func aCancelledPanelSavesNothingAndAFailedSaveSaysSo() async throws {
        show([media(5, "clip.mp4", kind: .video)])
        let video = try #require(try attachments().tiles.first)
        hover(video, at: NSPoint(x: video.bounds.midX, y: video.bounds.midY))
        list.controller.chooseSaveURL = { [unowned self] name in
            asked.append(name)
            return nil
        }

        video.download.click()
        try await eventually { self.asked == ["clip.mp4"] }
        #expect(actions.saved.isEmpty)

        actions.failsSaves = true
        list.controller.chooseSaveURL = { [destination] _ in destination }
        video.download.click()
        try await eventually { !self.failures.isEmpty }
        #expect(failures == [ViewerActions.saveFailed])
    }
}

// Discord's numbers at 2×, measured on the drawing (D130's sharpness rule for media too).
@MainActor @Suite(.timeLimit(.minutes(1)))
struct AttachmentDrawingTests {
    // The layer tree as Core Animation composites it at `scale`, read from the top left.
    // Dark on the view itself: callers resolve their colors after the window has gone.
    func drawn(_ view: NSView, scale: CGFloat) throws -> NSBitmapImageRep {
        view.appearance = NSAppearance(named: .darkAqua)
        return try ScaledWindow.with(scale: scale, size: view.frame.size) { window in
            window.contentView = view
            view.layoutSubtreeIfNeeded()
            return try Self.layerImage(of: view, scale: scale)
        }
    }

    // A view's layer tree where it is, its top left first, over `backdrop` if given.
    static func layerImage(of view: NSView, scale: CGFloat, over backdrop: NSColor? = nil) throws
        -> NSBitmapImageRep
    {
        let layer = try #require(view.layer)
        let rep = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(view.bounds.width * scale),
                pixelsHigh: Int(view.bounds.height * scale), bitsPerSample: 8, samplesPerPixel: 4,
                hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                bitsPerPixel: 0))
        let context = try #require(NSGraphicsContext(bitmapImageRep: rep)).cgContext
        if let backdrop {
            context.setFillColor(backdrop.cgColor)
            context.fill(CGRect(x: 0, y: 0, width: rep.pixelsWide, height: rep.pixelsHigh))
        }
        context.scaleBy(x: scale, y: scale)
        // Core Animation draws upward; the bitmap's rows run down.
        context.translateBy(x: 0, y: view.bounds.height)
        context.scaleBy(x: 1, y: -1)
        view.effectiveAppearance.performAsCurrentDrawingAppearance {
            layer.render(in: context)
        }
        return rep
    }

    // Review: the Play symbol keeps its 24 pt inside the 48 pt circle on every screen.
    @Test(arguments: [1, 2] as [CGFloat])
    func playKeepsItsSize(scale: CGFloat) throws {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 300, height: 200)
        let rep = try ScaledWindow.with(scale: scale, size: tile.frame.size, appearance: nil) { window in
            window.contentView = tile
            tile.configure(MediaTileView.Content(attachment: media(5, "clip.mp4", kind: .video)))
            // AppKit puts the subviews' layers into the tree when the window displays.
            window.displayIfNeeded()
            return try Self.layerImage(of: tile, scale: scale)
        }
        // 18 right of the middle: inside the circle, outside the 24 pt symbol.
        let beside = try #require(rep.colorAt(x: Int((150 + 18) * scale), y: Int(100 * scale)))
        #expect(beside.redComponent < 0.5, "the dark circle, not the symbol: \(beside)")
        let middle = try #require(rep.colorAt(x: Int(151 * scale), y: Int(100 * scale)))
        #expect(middle.redComponent > 0.8, "the symbol: \(middle)")
    }

    // Discord's play cover: the circle and its symbol at 60 % together (#9a9a9a over a black
    // video), at 80 % while the pointer is over the video (#cccccc).
    @Test
    func playIsDimmedUntilTheVideoIsHovered() throws {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 300, height: 200)
        try ScaledWindow.with(scale: 2, size: tile.frame.size, appearance: nil) { window in
            window.contentView = tile
            tile.configure(MediaTileView.Content(attachment: media(5, "clip.mp4", kind: .video)))
            window.displayIfNeeded()
            @MainActor func symbol() throws -> CGFloat {
                let rep = try Self.layerImage(of: tile, scale: 2, over: .black)
                return try #require(rep.colorAt(x: 151 * 2, y: 100 * 2)).redComponent
            }

            let idle = try symbol()
            tile.isHovered = true
            tile.layoutSubtreeIfNeeded()
            let hovered = try symbol()

            #expect(abs(idle - 0.6) < 0.03, "\(idle)")
            #expect(abs(hovered - 0.8) < 0.03, "\(hovered)")
        }
    }

    // A file's Download: the 32 box on base-low past the card's corner, ringed in the chat's color.
    @Test
    func aFilesDownloadIsDiscordsButton() throws {
        let row = FileRowView()
        row.frame = NSRect(x: 0, y: 20, width: 432, height: 74)
        row.configure(file(9, "notes.zip"), downloadable: true)
        row.isHovered = true
        let container = FlippedView(frame: NSRect(x: 0, y: 0, width: 460, height: 100))
        container.wantsLayer = true
        container.addSubview(row)
        container.appearance = NSAppearance(named: .darkAqua)
        let rep = try ScaledWindow.with(scale: 2, size: container.frame.size) { window in
            window.contentView = container
            container.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            return try Self.layerImage(of: container, scale: 2, over: .white)
        }
        var panel: NSColor?
        var chat: NSColor?
        container.effectiveAppearance.performAsCurrentDrawingAppearance {
            panel = Palette.panel.usingColorSpace(.deviceRGB)
            chat = Palette.chat.usingColorSpace(.deviceRGB)
        }

        // The box's corner inside the ring, and the ring at its top, 9 above the card.
        let fill = try #require(rep.colorAt(x: Int((432 + 8 - 32 + 3) * 2), y: Int((20 - 8 + 3) * 2)))
        let ring = try #require(rep.colorAt(x: Int((432 + 8 - 16) * 2), y: Int((20 - 9) * 2)))
        #expect(abs(fill.redComponent - (panel?.redComponent ?? 0)) < 0.02, "\(fill)")
        #expect(abs(ring.redComponent - (chat?.redComponent ?? 0)) < 0.02, "\(ring)")
        // Over the card: its border doesn't cross the button.
        let overBorder = try #require(rep.colorAt(x: Int((432 - 12) * 2), y: Int(20 * 2)))
        #expect(abs(overBorder.redComponent - (panel?.redComponent ?? 0)) < 0.02, "\(overBorder)")
    }

    // The spoiler pill: 15/600 uppercase, 12 and 8 around, radius 20, black .6.
    @Test
    func theSpoilerPillHasDiscordsPadding() throws {
        let tile = MediaTileView()
        tile.frame = NSRect(x: 0, y: 0, width: 300, height: 200)
        tile.configure(MediaTileView.Content(attachment: media(5, cover: .spoiler), cover: .spoiler))
        tile.layoutSubtreeIfNeeded()

        let pill = tile.spoilerPillFrame
        let text = NSAttributedString(
            string: "SPOILER",
            attributes: [.font: NSFont.systemFont(ofSize: 15, weight: .semibold), .kern: 0.5]).size()
        #expect(pill.width == ceil(text.width) + 24)
        #expect(pill.height == ceil(text.height) + 16)
        #expect(abs(pill.midX - 150) < 0.5 && abs(pill.midY - 100) < 0.5, "centered")
    }

    // The file row: 432 × 74, 1 pt subtle border, 8 corners, Discord's surface-high inside.
    @Test(arguments: [1, 2] as [CGFloat])
    func theFileRowIsDiscordsBox(scale: CGFloat) throws {
        let row = FileRowView()
        row.frame = NSRect(x: 0, y: 0, width: 432, height: 74)
        row.configure(file(9, "notes.zip"))
        let rep = try drawn(row, scale: scale)

        #expect(rep.pixelsWide == Int(432 * scale) && rep.pixelsHigh == Int(74 * scale))
        let inside = try #require(rep.colorAt(x: Int(200 * scale), y: Int(4 * scale)))
        var surface: NSColor?
        row.effectiveAppearance.performAsCurrentDrawingAppearance {
            surface = Palette.surfaceHigh.usingColorSpace(.deviceRGB)
        }
        let expected = try #require(surface)
        #expect(abs(inside.redComponent - expected.redComponent) < 0.02, "\(inside) \(expected)")
        let corner = try #require(rep.colorAt(x: 0, y: 0))
        #expect(corner.alphaComponent < 0.5, "rounded")
    }

    // MessageListBridge.openMedia only opens http/https URLs and drops file/javascript schemes.
    @Test
    func bridgeOpenMediaRejectsNonHttpSchemes() async throws {
        let account = FormattedAccount(contents: ["test"])
        let channel = ChannelId(rawValue: 1001)
        let message = MessageId(rawValue: 1)
        let fileKey = ImageKey.attachment(channelId: channel, messageId: message, attachmentId: AttachmentId(rawValue: 1))
        let scriptKey = ImageKey.attachment(channelId: channel, messageId: message, attachmentId: AttachmentId(rawValue: 2))
        let httpKey = ImageKey.attachment(channelId: channel, messageId: message, attachmentId: AttachmentId(rawValue: 3))
        let httpsKey = ImageKey.attachment(channelId: channel, messageId: message, attachmentId: AttachmentId(rawValue: 4))
        account.links.withLock {
            $0[fileKey] = "file:///etc/passwd"
            $0[scriptKey] = "javascript:alert(1)"
            $0[httpKey] = "http://example.com/a.zip"
            $0[httpsKey] = "HTTPS://cdn.discordapp.com/attachments/1001/1/b.zip"
        }
        let session = SessionScreenTests().formattedSession(account)
        defer { session.close() }
        let messages = try #require(session.messages)
        var opened: [URL] = []
        let bridge = MessageListBridge(
            messages: messages, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in },
            markServerRead: {})
        bridge.openURL = { opened.append($0) }

        bridge.openMedia(fileKey)
        bridge.openMedia(scriptKey)
        bridge.openMedia(httpKey)
        bridge.openMedia(httpsKey)

        try await eventually { opened.count == 2 && account.linkLookups.withLock { $0 } == 4 }
        // Let any blocked tasks finish on the main actor before asserting.
        await Task.yield()
        #expect(
            Set(opened.map(\.absoluteString)) == [
                "http://example.com/a.zip",
                "HTTPS://cdn.discordapp.com/attachments/1001/1/b.zip",
            ])
    }
}

private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}
