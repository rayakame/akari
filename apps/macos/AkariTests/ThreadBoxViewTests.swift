import AkariFFI
import AkariKit
import AppKit
import Testing

@testable import Akari

// Ray's 14:30 message 20 started thread "t1"; its newest message is Mira's, 25 minutes before the
// list's now (15:00). Measures from the user's screenshots (amendment 175) and Discord's CSS.
@MainActor
struct ThreadBoxViewTests {
    let list = MessageTableTests()
    let now = berlinTime(2026, 10, 10, 15, 0)
    let newest = berlinTime(2026, 10, 10, 14, 35)

    init() {
        list.window.appearance = NSAppearance(named: .darkAqua)
    }

    func latest(_ content: String = "the newest") -> Message {
        row(25, by: author(3, "Mira"), at: newest, content: content).message
    }

    func box(_ bottom: ThreadBox.Bottom? = nil, time: Date?? = nil) -> ThreadBox {
        ThreadBox(
            threadId: ChannelId(rawValue: 20), name: "t1", link: "16 Messages ›",
            bottom: bottom ?? .latest(latest(), authorName: "Mira"), time: time ?? newest)
    }

    func shown(_ box: ThreadBox? = nil) throws -> (cell: MessageCell, box: ThreadBoxView) {
        list.show([
            row(
                20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test",
                hasThread: true, threadBox: box ?? self.box())
        ])
        let cell = try #require(try list.cell(of: 20) as? MessageCell)
        return (cell, try #require(Self.boxView(in: cell)))
    }

    static func boxView(in view: NSView) -> ThreadBoxView? {
        for subview in view.subviews {
            if let box = subview as? ThreadBoxView, !box.isHidden {
                return box
            }
            if let box = boxView(in: subview) {
                return box
            }
        }
        return nil
    }

    // From `view`'s top left, in points.
    static func frame(of subview: NSView, in view: NSView) -> NSRect {
        let converted = subview.convert(subview.bounds, to: view)
        return view.isFlipped
            ? converted
            : NSRect(
                x: converted.minX, y: view.bounds.height - converted.maxY,
                width: converted.width, height: converted.height)
    }

    // A token as the 2x bitmap renders it: the color space shifts it (Support.swift).
    static func rendered(_ color: NSColor) throws -> NSColor? {
        let swatch = NSView(frame: NSRect(x: 0, y: 0, width: 4, height: 4))
        swatch.wantsLayer = true
        swatch.appearance = NSAppearance(named: .darkAqua)
        swatch.effectiveAppearance.performAsCurrentDrawingAppearance {
            swatch.layer?.backgroundColor = color.cgColor
        }
        return try renderedAt2x(swatch).colorAt(x: 4, y: 4)?.usingColorSpace(.sRGB)
    }

    // Nothing drawn: the cell renders on a clear background.
    func blank(_ color: NSColor?) -> Bool {
        (color?.alphaComponent ?? 1) < 0.05
    }

    static func pixel(_ rep: NSBitmapImageRep, _ x: CGFloat, _ y: CGFloat) -> NSColor? {
        rep.colorAt(x: Int(x * 2), y: Int(y * 2))?.usingColorSpace(.sRGB)
    }

    @Test
    func aMessageWithAThreadShowsItsBox() throws {
        let (_, box) = try shown()

        #expect(box.box == self.box())
        #expect(box.accessibilityRole() == .button)
        #expect(box.accessibilityLabel() == "Thread t1, 16 Messages")
        #expect(box.accessibilityValue() as? String == "Mira: the newest, 25m ago")
    }

    @Test
    func aMessageWithoutAThreadShowsNoBox() throws {
        list.show([row(21, at: now - 60)])

        #expect(Self.boxView(in: try list.cell(of: 21)) == nil)
    }

    @Test
    func theBoxMatchesItsMeasures() throws {
        let (cell, view) = try shown()
        let frame = Self.frame(of: view, in: cell)
        let box = view.boxFrame.offsetBy(dx: frame.minX, dy: frame.minY)

        #expect(box.minX == 72)
        #expect(box.height == 56)
        #expect(box.width <= 480)

        let rep = try renderedAt2x(cell)
        let fill = try Self.rendered(Palette.threadBoxFill)
        let border = try Self.rendered(Palette.threadBoxBorder)
        // 1 pt of border, then the fill, on every side.
        #expect(same(Self.pixel(rep, box.minX + 0.25, box.midY), border))
        #expect(same(Self.pixel(rep, box.minX + 0.75, box.midY), border))
        #expect(same(Self.pixel(rep, box.minX + 1.25, box.midY), fill))
        #expect(same(Self.pixel(rep, box.maxX - 0.25, box.midY), border))
        #expect(same(Self.pixel(rep, box.maxX - 1.25, box.midY), fill))
        #expect(same(Self.pixel(rep, box.minX + 20, box.minY + 0.25), border))
        #expect(same(Self.pixel(rep, box.minX + 20, box.maxY - 0.25), border))
        #expect(blank(Self.pixel(rep, box.minX + 20, box.minY - 0.25)))
        // As Discord's, the box ends with the message (a row's height rounds up to a point).
        #expect(cell.bounds.height - box.maxY < 1)
        // A 4 pt radius leaves the corner itself to the chat behind it.
        #expect(blank(Self.pixel(rep, box.minX + 0.25, box.minY + 0.25)))
        #expect(same(Self.pixel(rep, box.minX + 0.25, box.minY + 4.25), border))
    }

    // The bottom of a text's ink without descenders, in points from the view's top: its baseline.
    static func baseline(of rect: NSRect, in rep: NSBitmapImageRep) -> CGFloat? {
        let rendered = Rendered(rep: rep, scale: 2)
        var last: Int?
        for y in Int(rect.minY * 2)..<Int(rect.maxY * 2) {
            let inked = (Int(rect.minX * 2)..<Int(rect.maxX * 2)).contains { x in
                guard let color = rendered.pixel(x, y) else {
                    return false
                }
                return color.alphaComponent > 0.5 && color.brightnessComponent > 0.5
            }
            if inked {
                last = y
            }
        }
        return last.map { CGFloat($0 + 1) / 2 }
    }

    // Measured on the official client at 2x: 15.5 from a message's baseline to the box's border.
    @Test
    func theBoxSitsWhereDiscordsDoesUnderAMessage() throws {
        let (cell, view) = try shown()
        let content = try #require(list.messageTexts(in: cell).first)
        let frame = Self.frame(of: view, in: cell)
        let box = view.boxFrame.offsetBy(dx: frame.minX, dy: frame.minY)
        let rep = try renderedAt2x(cell)

        let baseline = try #require(
            Self.baseline(of: try glyphs(of: "test", in: content, within: cell), in: rep))

        #expect(abs(box.minY - baseline - 15.5) <= 0.5, "\(box.minY - baseline)")
    }

    // And 9.5 from a "started a thread" line's (Chris: about 10).
    @Test
    func theBoxSitsWhereDiscordsDoesUnderALine() throws {
        list.show([
            row(
                22, by: author(2, "Ray"), at: newest, kind: .threadCreated, content: "t13",
                reference: MessageReference(
                    messageId: nil, channelId: ChannelId(rawValue: 22),
                    guildId: GuildId(rawValue: 1)),
                hasThread: true, threadBox: box())
        ])
        let cell = try #require(try list.cell(of: 22) as? NoticeCell)
        let view = try #require(Self.boxView(in: cell))
        let text = try #require(list.messageTexts(in: cell).first)
        let frame = Self.frame(of: view, in: cell)
        let box = view.boxFrame.offsetBy(dx: frame.minX, dy: frame.minY)
        let rep = try renderedAt2x(cell)

        let baseline = try #require(
            Self.baseline(of: try glyphs(of: "t13", in: text, within: cell), in: rep))

        #expect(abs(box.minY - baseline - 9.5) <= 0.5, "\(box.minY - baseline)")
    }

    @Test
    func theConnectorIsTheSpinesCurve() throws {
        let (cell, view) = try shown()
        let frame = Self.frame(of: view, in: cell)
        let box = view.boxFrame.offsetBy(dx: frame.minX, dy: frame.minY)
        let avatarBottom = try #require(cell.avatarFrame).maxY
        let rep = try renderedAt2x(cell)
        let spine = try Self.rendered(Palette.threadSpine)

        // 2 wide on the avatar's center, from 5 below it.
        #expect(same(Self.pixel(rep, 36.25, avatarBottom + 5.25), spine))
        #expect(same(Self.pixel(rep, 35.25, avatarBottom + 5.25), spine))
        #expect(blank(Self.pixel(rep, 34.75, avatarBottom + 8)))
        #expect(blank(Self.pixel(rep, 37.25, avatarBottom + 8)))
        #expect(blank(Self.pixel(rep, 36, avatarBottom + 4.75)))
        // Into the box's middle, ending 3 before it.
        #expect(same(Self.pixel(rep, 55, box.midY - 0.75), spine))
        #expect(same(Self.pixel(rep, 55, box.midY + 0.75), spine))
        #expect(blank(Self.pixel(rep, 55, box.midY - 1.25)))
        #expect(same(Self.pixel(rep, 68.75, box.midY), spine))
        #expect(blank(Self.pixel(rep, 69.25, box.midY)))
        // The bend: no corner, the line curves away 7 above the middle.
        #expect(same(Self.pixel(rep, 36, box.midY - 10), spine))
        #expect(blank(Self.pixel(rep, 36, box.midY)))
        #expect(blank(Self.pixel(rep, 36, box.midY - 1.5)))
    }

    // The box under Ray's message with every image a red picture, once its line's emoji landed.
    func shownWithImages(_ content: String, focused: Bool = true) async throws -> ThreadBoxView {
        let images = TestImages()
        let cache = ImageCache(
            source: FakeImageSource.serving(try images.png("red", pixels: 64, color: [255, 0, 0, 255]), pixels: 64))
        list.show(
            MessageTableState(
                rows: [
                    row(
                        20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test",
                        hasThread: true, threadBox: box(.latest(latest(content), authorName: "Mira")))
                ],
                reachedOldest: true, images: ImageCacheRef(cache), focused: focused))
        let cell = try #require(try list.cell(of: 20) as? MessageCell)
        let view = try #require(Self.boxView(in: cell))
        try await eventually {
            view.layoutSubtreeIfNeeded()
            return view.preview.emojiViews.first?.hasImage == true
        }
        return view
    }

    // The newest message's custom emoji is its image in the line, on the author's baseline.
    @Test
    func theLineShowsACustomEmojisImage() async throws {
        let view = try await shownWithImages("TTT <a:pog:5>")

        let layer = try #require(view.preview.emojiViews.first)
        #expect(layer.content?.key == .emoji(emojiId: EmojiId(rawValue: 5), animated: true))
        #expect(layer.imageLayer.contents != nil && !layer.imageLayer.isHidden)
        #expect(layer.frame.size == NSSize(width: 19, height: 19))
        #expect(view.bottom == ["Mira", "TTT \u{FFFC}", "25m ago"])
        #expect(view.preview.frame == view.rect(of: "TTT \u{FFFC}"))
        #expect(view.accessibilityValue() as? String == "Mira: TTT :pog:, 25m ago")
        #expect(!view.preview.isAccessibilityElement())
        let rep = try renderedAt2x(view)
        let name = try #require(view.rect(of: "Mira"))
        let author = try #require(Self.baseline(of: name, in: rep))
        var text = view.preview.frame
        text.size.width = layer.frame.minX - 2
        let message = try #require(Self.baseline(of: text, in: rep))
        #expect(abs(author - message) <= 0.5, "one baseline: \(author) and \(message)")
    }

    // A message of only an emoji: the line is the emoji's box.
    @Test
    func aLineOfOnlyAnEmojiIsItsBox() async throws {
        let view = try await shownWithImages("<:pog:5>")

        #expect(view.bottom == ["Mira", "\u{FFFC}", "25m ago"])
        #expect(view.preview.frame.width == 19)
        #expect(view.preview.emojiViews.first?.frame.size == NSSize(width: 19, height: 19))
        #expect(view.accessibilityValue() as? String == "Mira: :pog:, 25m ago")
    }

    // Without a cache the box stays, empty.
    @Test
    func withoutACacheTheLinesBoxStays() throws {
        let (_, plain) = try shown(box(.latest(latest("look <:pog:5>"), authorName: "Mira")))

        #expect(plain.preview.shown.string == "look \u{FFFC}")
        #expect(plain.preview.emojiViews.count == 1)
    }

    // An image that failed gives its box up to the emoji's name, and the thread's box grows by it.
    @Test
    func theLineNamesAnEmojiOnlyOnceItsImageFailed() async throws {
        list.show(
            MessageTableState(
                rows: [
                    row(
                        20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test",
                        hasThread: true, threadBox: box(.latest(latest("look <:pog:5>"), authorName: "Mira")))
                ],
                reachedOldest: true, images: ImageCacheRef(ImageCache(source: FakeImageSource.failing()))))
        let cell = try #require(try list.cell(of: 20) as? MessageCell)
        let view = try #require(Self.boxView(in: cell))
        let reserved = view.preview.frame
        let time = try #require(view.rect(of: "25m ago"))

        try await eventually {
            view.layoutSubtreeIfNeeded()
            return view.preview.shown.string == "look :pog:"
        }

        #expect(view.preview.emojiViews.isEmpty)
        #expect(view.preview.frame.width > reserved.width, "\(view.preview.frame) after \(reserved)")
        #expect(view.preview.frame.width == view.preview.textWidth)
        let moved = try #require(view.rect(of: "25m ago"))
        #expect(moved.minX > time.minX, "the time moves over")
    }

    // The line's emoji play with their message's: by the setting while the window is key.
    @Test
    func theLinesEmojiPlayWithTheMessages() async throws {
        let playing = try await shownWithImages("<a:pog:5>")
        #expect(playing.preview.emojiViews.first?.animates == true)

        let resting = try await shownWithImages("<a:pog:5>", focused: false)
        #expect(resting.preview.emojiViews.first?.animates == false)
    }

    // A reused cell without a thread lets its old box's pictures go: nothing plays unseen.
    @Test
    func aCellWithoutABoxLetsItsLinesEmojiGo() async throws {
        let view = try await shownWithImages("<a:pog:5>")
        #expect(view.preview.emojiViews.count == 1)
        #expect(view.avatarView.content != nil)

        list.show([row(20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test")])
        view.layoutSubtreeIfNeeded()

        #expect(view.isHidden)
        #expect(view.preview.emojiViews.isEmpty)
        #expect(view.avatarView.content == nil)
    }

    // CodeRabbit on #61: a "started a thread" line's box follows the same rules: its emoji play
    // with the line, and a reused line without a thread lets them go.
    @Test
    func aNoticesBoxPlaysAndLetsGoAsAMessages() async throws {
        let images = TestImages()
        let cache = ImageCache(
            source: FakeImageSource.serving(try images.png("red", pixels: 64, color: [255, 0, 0, 255]), pixels: 64))
        func line(_ box: ThreadBox?) -> MessageListModel.Row {
            row(
                22, by: author(2, "Ray"), at: newest, kind: .threadCreated, content: "t13",
                reference: MessageReference(
                    messageId: nil, channelId: ChannelId(rawValue: 22), guildId: GuildId(rawValue: 1)),
                hasThread: box != nil, threadBox: box)
        }
        list.show(
            MessageTableState(
                rows: [line(box(.latest(latest("<a:pog:5>"), authorName: "Mira")))], reachedOldest: true,
                images: ImageCacheRef(cache), focused: true))
        let cell = try #require(try list.cell(of: 22) as? NoticeCell)
        let view = try #require(Self.boxView(in: cell))
        try await eventually {
            view.layoutSubtreeIfNeeded()
            return view.preview.emojiViews.first?.hasImage == true
        }
        #expect(view.preview.emojiViews.first?.animates == true)

        cell.configure(
            line(nil).message, notice: [.text("t13")], time: "", fullDate: "", threadBox: nil)
        view.layoutSubtreeIfNeeded()

        #expect(view.isHidden)
        #expect(view.preview.emojiViews.isEmpty)
        #expect(view.avatarView.content == nil)
    }

    // The box is made after its cell was told to play: it takes the cell's word with it.
    @Test
    func aBoxMadeLaterTakesItsCellsWord() throws {
        list.show([row(20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test")])
        let cell = try #require(try list.cell(of: 20) as? MessageCell)
        cell.animatesEmoji = true

        let message = row(
            20, by: author(2, "Ray"), at: berlinTime(2026, 10, 10, 14, 30), content: "test", hasThread: true
        ).message
        cell.configure(
            message, body: NSAttributedString(string: "test"), startsGroup: true, groupTime: "",
            shortTime: "", fullDate: "", threadBox: (box(), nil, nil))

        let made = try #require(Self.boxView(in: cell))
        #expect(made.animatesEmoji)
    }

    // A box without a newest message has no line of its own.
    @Test
    func aBoxWithoutAMessageHasNoPreviewLine() throws {
        let (_, view) = try shown(box(.noRecentMessages))

        #expect(view.preview.isHidden)
        #expect(view.preview.emojiViews.isEmpty)
    }

    // Nothing on a one-line preview is larger than its text: an emoji-only message isn't jumbo
    // there (Discord's previews never are), a heading isn't large.
    @Test(arguments: ["🗿", "<:pog:5>", "🗿 <:pog:5> 🗿", "# Loud", "plain **bold** `code`"])
    func nothingOnAPreviewIsLargerThanItsText(content: String) {
        let times = TimestampText(locale: .current, timeZone: .current, calendar: .current)
        let built = MessageText.build(latest(content), revealed: [], now: now, times: times).text

        let line = ThreadBoxView.content(built)

        var sizes: Set<CGFloat> = []
        line.enumerateAttribute(.font, in: NSRange(location: 0, length: line.length)) { value, _, _ in
            sizes.insert((value as? NSFont)?.pointSize ?? 0)
        }
        #expect(sizes.max() == TypeScale.size(14), "\(content): \(sizes)")
        #expect(line.size().height <= 20, "\(content): \(line.size().height)")
    }

    // Code stays smaller than the text it stands in, in a heading too.
    @Test(arguments: ["a `code` b", "# Title `code`"])
    func aPreviewsCodeIsSmallerThanItsText(content: String) throws {
        let times = TimestampText(locale: .current, timeZone: .current, calendar: .current)
        let line = ThreadBoxView.content(
            MessageText.build(latest(content), revealed: [], now: now, times: times).text)
        let string = line.string as NSString

        let code = try #require(line.attribute(.font, at: string.range(of: "code").location, effectiveRange: nil) as? NSFont)
        let text = try #require(line.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect(text.pointSize == TypeScale.size(14))
        #expect(code.pointSize == TypeScale.size(14) * 0.875, "\(code.pointSize)")
    }

    // A caller's own size: the forum card's message is 15.
    @Test
    func aPreviewTakesItsCallersSize() {
        let times = TimestampText(locale: .current, timeZone: .current, calendar: .current)
        let built = MessageText.build(latest("🗿 **bold**"), revealed: [], now: now, times: times).text

        let line = ThreadBoxView.content(built, size: 15)

        var sizes: Set<CGFloat> = []
        line.enumerateAttribute(.font, in: NSRange(location: 0, length: line.length)) { value, _, _ in
            sizes.insert((value as? NSFont)?.pointSize ?? 0)
        }
        #expect(sizes == [15])
        #expect(ForumCardMessage.size == TypeScale.forumMessage.size)
    }

    @Test
    func theBoxShowsTheLatestMessage() throws {
        let (_, view) = try shown()

        #expect(view.top == ["t1", "16 Messages ›"])
        #expect(view.bottom == ["Mira", "the newest", "25m ago"])

        let rep = try renderedAt2x(view)
        func brightestInk(_ part: String) throws -> CGFloat {
            brightest(in: try #require(view.rect(of: part)), of: rep)
        }
        // textStrong at 64% over the fill (#ADADAF), textDefault (#EFEFF1), textMuted (#96979D).
        let author = try brightestInk("Mira")
        let content = try brightestInk("the newest")
        let time = try brightestInk("25m ago")
        #expect(author > 0.64 && author < 0.72, "\(author)")
        #expect(content > 0.9, "\(content)")
        #expect(time > 0.55 && time < 0.63, "\(time)")
        #expect(try brightestInk("t1") > 0.95)
    }

    @Test
    func aThreadWithNoRecentMessagesSaysSo() throws {
        let (_, view) = try shown(box(.noRecentMessages))

        #expect(view.bottom == ["There are no recent messages in this thread.", "25m ago"])
    }

    @Test
    func anArchivedThreadsLineHasNoTime() throws {
        let (_, view) = try shown(box(.noRecentMessages, time: .some(nil)))

        #expect(view.bottom == ["There are no recent messages in this thread."])
    }

    @Test
    func anEmptyNewestMessageShowsItsPlaceholder() throws {
        let (_, view) = try shown(box(.latest(latest(""), authorName: "Mira")))

        #expect(view.bottom == ["Mira", "Click to see attachment", "25m ago"])
    }

    @Test
    func clickingTheBoxOpensTheThread() throws {
        let actions = MessageTableTests.RecordingActions()
        list.controller.actions = actions
        let (_, view) = try shown()
        actions.calls = []

        view.click()

        #expect(actions.calls == ["thread 20 from 10"])
    }

    // A click reaches the box through the window's hit test; performClick skips it.
    @Test
    func aClickHitsTheBoxInsideItsBorderAndNowhereElse() throws {
        let (_, view) = try shown()
        let root = try #require(list.window.contentView)
        let hit = { (point: NSPoint) -> NSView? in
            let inWindow = view.convert(point, to: nil)
            return root.hitTest(root.superview?.convert(inWindow, from: nil) ?? inWindow)
        }
        let box = view.boxFrame

        for inside in [
            NSPoint(x: box.minX + 1, y: box.minY + 1), NSPoint(x: box.maxX - 1, y: box.minY + 1),
            NSPoint(x: box.minX + 1, y: box.maxY - 1), NSPoint(x: box.maxX - 1, y: box.maxY - 1),
            NSPoint(x: box.midX, y: box.midY),
        ] {
            #expect(hit(inside) === view, "\(inside) in \(box)")
        }
        for outside in [
            NSPoint(x: box.minX - 1, y: box.midY), NSPoint(x: box.maxX + 1, y: box.midY),
            NSPoint(x: box.midX, y: box.minY - 1), NSPoint(x: box.midX, y: box.maxY + 1),
        ] {
            #expect(hit(outside) !== view, "\(outside) by \(box)")
        }
    }

    // Discord's --text-link: #4d96ee in its Dark theme (amendment 220).
    @Test
    func theCountIsInTheLinkColor() throws {
        let (_, view) = try shown()

        let color = view.text(of: "16 Messages ›")?
            .attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        #expect(color == Palette.textLink)
    }

    @Test
    func onlyTheCountUnderlinesWhileHovered() throws {
        let (_, view) = try shown()
        let underline = { (part: String) in
            view.text(of: part)?.attribute(.underlineStyle, at: 0, effectiveRange: nil)
        }
        #expect(underline("16 Messages ›") == nil)

        view.hovered = true

        #expect(underline("16 Messages ›") as? Int == NSUnderlineStyle.single.rawValue)
        #expect(underline("t1") == nil)
        #expect(underline("the newest") == nil)
    }

    // A reused cell starts without the last row's hover.
    @Test
    func aReconfiguredBoxForgetsItsHover() throws {
        let (_, view) = try shown()
        view.hovered = true

        view.configure(box(.noMessages, time: .some(nil)), content: nil, time: nil)

        #expect(!view.hovered)
    }

    @Test
    func voiceOverReadsAHiddenSpoilerAsSpoiler() throws {
        let latest = row(25, by: author(3, "Mira"), at: newest, content: "the ||secret||").message
        let (_, view) = try shown(box(.latest(latest, authorName: "Mira")))

        let value = try #require(view.accessibilityValue() as? String)
        #expect(!value.contains("secret"), "\(value)")
        #expect(value.contains("Spoiler"), "\(value)")
    }

    // Focused with Tab, the ring follows the box, not the full width or the gap above it.
    @Test
    func theFocusRingIsTheBoxs() throws {
        let (_, view) = try shown()

        #expect(view.focusRingMaskBounds == view.boxFrame)
    }

    @Test
    func aLineAboutAThreadStartedWithoutAMessageHasItsBoxRightUnderIt() throws {
        list.show([
            row(
                22, by: author(2, "Ray"), at: newest, kind: .threadCreated, content: "t2",
                reference: MessageReference(
                    messageId: nil, channelId: ChannelId(rawValue: 22),
                    guildId: GuildId(rawValue: 1)),
                hasThread: true, threadBox: box())
        ])
        let cell = try #require(try list.cell(of: 22) as? NoticeCell)
        let view = try #require(Self.boxView(in: cell))
        let text = try #require(list.messageTexts(in: cell).first)

        let box = view.boxFrame.offsetBy(
            dx: Self.frame(of: view, in: cell).minX, dy: Self.frame(of: view, in: cell).minY)
        #expect(box.minY > Self.frame(of: text, in: cell).maxY - 1)
        #expect(box.minX == 72)
    }

    @Test
    func rowsWithABoxAreAsTallAsTheirCells() throws {
        list.show([
            row(
                20, by: author(2, "Ray"), at: newest, content: "test", hasThread: true,
                threadBox: box()),
            row(
                22, by: author(2, "Ray"), at: newest + 60, kind: .threadCreated, content: "t2",
                hasThread: true, threadBox: box(.noMessages, time: .some(nil))),
            row(23, by: author(2, "Ray"), at: newest + 120, content: "after"),
        ])

        for raw: UInt64 in [20, 22, 23] {
            let index = list.index(of: raw)
            #expect(list.table.rect(ofRow: index).height == list.fittingHeight(ofRow: index), "\(raw)")
        }
    }

    @Test
    func theBoxsNewestMessageIsBuiltOnceForItsRow() {
        final class Builds {
            var ids: [MessageId] = []
        }
        let builds = Builds()
        let fixture = MessageListFixture { message, revealed, now, times in
            builds.ids.append(message.id)
            return MessageText.build(message, revealed: revealed, now: now, times: times)
        }
        fixture.show([
            row(
                20, by: author(2, "Ray"), at: newest, content: "test", hasThread: true,
                threadBox: box())
        ])

        _ = fixture.controller.cell(forRow: fixture.index(of: 20))
        _ = fixture.controller.cell(forRow: fixture.index(of: 20))

        #expect(builds.ids.filter { $0 == latest().id } == [latest().id])
    }
}

// The box's time moves on with the list's relative-time timer.
@MainActor
struct ThreadBoxTimeTests {
    let refresh = TimeRefreshTests()

    @Test
    func theRelativeTimeIsShortAndAdvances() throws {
        let since = refresh.clock.now - 30
        refresh.show([
            row(
                20, by: author(2, "Ray"), at: refresh.clock.now - 3600, content: "test",
                hasThread: true,
                threadBox: ThreadBox(
                    threadId: ChannelId(rawValue: 20), name: "t1", link: "1 Message ›",
                    bottom: .noRecentMessages, time: since))
        ])
        let box = { () throws -> ThreadBoxView in
            let index = try #require(
                refresh.controller.timeline.items.firstIndex {
                    $0.id == .message(MessageId(rawValue: 20))
                })
            let cell = try #require(
                refresh.table.view(atColumn: 0, row: index, makeIfNecessary: true))
            return try #require(ThreadBoxViewTests.boxView(in: cell))
        }
        #expect(try box().bottom.last == "1m ago")
        #expect(refresh.timers.active.map(\.date) == [since + 120])

        refresh.clock.now = since + 120
        refresh.timers.fire()

        #expect(try box().bottom.last == "2m ago")
        #expect(refresh.timers.active.map(\.date) == [since + 180])
    }

    // AppKit keeps row views ready beyond the visible rows; a slight scroll shows them as they are.
    @Test
    func aBoxTimeReachesRowViewsPreparedOutOfSight() throws {
        let since = refresh.clock.now - 30
        let box = ThreadBox(
            threadId: ChannelId(rawValue: 1), name: "t1", link: "1 Message ›",
            bottom: .noRecentMessages, time: since)
        var rows = (1...60).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: refresh.clock.now - 3600 + Double(raw))
        }
        rows[0] = row(
            1, by: author(2), at: refresh.clock.now - 3600, content: "test", hasThread: true,
            threadBox: box)
        rows[59] = row(
            60, by: author(1), at: refresh.clock.now - 60, content: "last", hasThread: true,
            threadBox: box)
        refresh.show(rows)
        let first = try #require(
            refresh.controller.timeline.items.firstIndex {
                $0.id == .message(MessageId(rawValue: 1))
            })
        try #require(!refresh.table.visibleRect.intersects(refresh.table.rect(ofRow: first)))
        // As AppKit's overdraw does ahead of a scroll.
        _ = try #require(refresh.table.view(atColumn: 0, row: first, makeIfNecessary: true))
        refresh.window.layoutIfNeeded()

        refresh.clock.now = since + 120
        refresh.timers.fire()

        let prepared = try #require(
            refresh.table.view(atColumn: 0, row: first, makeIfNecessary: false))
        #expect(ThreadBoxViewTests.boxView(in: prepared)?.bottom.last == "2m ago")
    }
}
