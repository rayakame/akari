import AkariFFI
import AkariKit
import AppKit
import SwiftUI
import Testing

let berlin: Calendar = {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "Europe/Berlin")!
    calendar.locale = Locale(identifier: "en_US")
    return calendar
}()

func berlinTime(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Date {
    berlin.date(
        from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute))!
}

func author(_ raw: UInt64, _ name: String = "Mira", bot: Bool = false) -> User {
    User(
        id: UserId(rawValue: raw), username: name.lowercased(), globalName: name,
        displayName: name, bot: bot, system: false, avatar: .defaultAvatar(index: UInt8(raw % 6)))
}

/// A PNG sticker named `name`.
func sticker(_ raw: UInt64, _ name: String, format: StickerFormatType = .png) -> Sticker {
    Sticker(
        id: StickerId(rawValue: raw), name: name, format: format,
        key: .sticker(stickerId: StickerId(rawValue: raw), format: format))
}

/// An attachment shown as a file row, as the core gives one without a size.
func file(_ id: UInt64, _ name: String, size: UInt64 = 2_000_000, message: UInt64 = 1) -> AkariFFI.Attachment {
    Attachment(
        id: AttachmentId(rawValue: id), filename: name, title: nil, description: nil,
        contentType: nil, size: size, kind: .file, width: 0, height: 0, placeholder: nil,
        spoiler: false, animated: false,
        key: .attachment(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: message),
            attachmentId: AttachmentId(rawValue: id)),
        display: .file, cover: nil)
}

/// An image or video in the mosaic.
func media(
    _ id: UInt64, _ name: String = "photo.png", width: UInt32 = 640, height: UInt32 = 480,
    kind: AttachmentKind = .image, animated: Bool = false, cover: MediaCover? = nil,
    description: String? = nil, placeholder: String? = nil, message: UInt64 = 1
) -> AkariFFI.Attachment {
    Attachment(
        id: AttachmentId(rawValue: id), filename: name, title: nil, description: description,
        contentType: nil, size: 100_000, kind: kind, width: width, height: height,
        placeholder: placeholder, spoiler: cover == .spoiler, animated: animated,
        key: .attachment(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: message),
            attachmentId: AttachmentId(rawValue: id)),
        display: .media, cover: cover)
}

/// An embed's text: markdown for a rich embed, as the core parses it.
func richText(_ text: String) -> RichText {
    RichText(text: text, formatted: formattedText(content: text))
}

/// An embed image of message `message`'s embed `embed`.
func embedImage(
    _ width: UInt32, _ height: UInt32, embed: UInt8 = 0, slot: EmbedSlot = .image, animated: Bool = false,
    message: UInt64 = 1
) -> EmbedImage {
    EmbedImage(
        key: .embedMedia(
            channelId: ChannelId(rawValue: 10), messageId: MessageId(rawValue: message), embed: embed, slot: slot),
        width: width, height: height, placeholder: nil, animated: animated)
}

/// A rich card unless told otherwise.
func embed(
    _ index: UInt8 = 0, kind: EmbedKind = .rich, inline: Bool = false, title: String? = "Release notes",
    description: String? = "Version **2.0** is out.", url: String? = "https://example.com/",
    color: UInt32? = 0x5865F2, provider: EmbedLink? = nil, author: EmbedAuthor? = nil,
    fields: [EmbedFieldText] = [], media: [EmbedImage] = [], video: EmbedVideo? = nil,
    thumbnail: EmbedImage? = nil, footer: EmbedFooter? = nil, tall: Bool = false,
    cover: MediaCover? = nil
) -> Embed {
    Embed(
        index: index, kind: kind, inline: inline, color: color, url: url, provider: provider,
        author: author, title: title.map(richText), description: description.map(richText), fields: fields,
        media: media, video: video, thumbnail: thumbnail, footer: footer, tall: tall, cover: cover)
}

func field(_ name: String, _ value: String, inline: Bool = true) -> EmbedFieldText {
    EmbedFieldText(name: richText(name), value: richText(value), inline: inline)
}

func row(
    _ raw: UInt64, by user: User = author(1), at time: Date, kind: MessageType = .default,
    content: String? = nil, key: UInt64? = nil, componentsV2: Bool = false,
    attachments: [String] = [], files: [AkariFFI.Attachment]? = nil, embeds: [Embed] = [],
    hidesContent: Bool = false,
    stickers: [String] = [],
    stickerFormat: StickerFormatType = .png, delivery: Delivery = .sent, edited: Date? = nil, reference: MessageReference? = nil,
    hasThread: Bool = false, fields: [EmbedField] = [],
    context: Message.NoticeContext = .init(), authorName: String? = nil,
    threadBox: ThreadBox? = nil, reply: ReplyLine? = nil
) -> MessageListModel.Row {
    let files =
        files
        ?? attachments.enumerated().map { index, name in
            file(raw * 100 + UInt64(index), name, message: raw)
        }
    let content = content ?? "message \(raw)"
    let message = Message(
        id: MessageId(rawValue: raw), channelId: ChannelId(rawValue: 10), kind: kind,
        author: user, fromWebhook: false, content: content, timestamp: time,
        editedTimestamp: edited, pinned: false, mentionEveryone: false, attachments: files,
        embeds: embeds, hidesContent: hidesContent, stickers: stickers.enumerated().map { index, name in
            sticker(raw * 10 + UInt64(index), name, format: stickerFormat)
        }, componentsV2: componentsV2,
        delivery: delivery, formatted: formattedText(content: content), mentionsMe: false,
        reference: reference, hasThread: hasThread, mentions: [],
        call: nil, roleSubscription: nil, purchasedProduct: nil, actor: nil,
        applicationName: nil, embedFields: fields)
    return MessageListModel.Row(
        id: MessageId(rawValue: key ?? raw), message: message, noticeContext: context,
        authorName: authorName, threadBox: threadBox, reply: reply)
}

func keyDown(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [])
    -> NSEvent?
{
    NSEvent.keyEvent(
        with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: 0,
        context: nil, characters: characters, charactersIgnoringModifiers: characters,
        isARepeat: false, keyCode: keyCode)
}

/// Runs one press and its release while no other test's press is held: AppKit drops a press that
/// comes while another is held, and the suites run side by side.
@MainActor
enum Presses {
    private static var held = false
    private static var waiting: [CheckedContinuation<Void, Never>] = []

    static func one<T>(_ press: () async throws -> T) async rethrows -> T {
        while held {
            await withCheckedContinuation { waiting.append($0) }
        }
        held = true
        defer {
            held = false
            if !waiting.isEmpty {
                waiting.removeFirst().resume()
            }
        }
        return try await press()
    }
}

/// Returns once the event queue gives back a location in `window` as it was posted. On macOS 26
/// a mouse event for a window made in the same run-loop turn comes back at a wrong location until
/// AppKit learns from the window server where the window is (seen on CI's runner, not on 27).
func settleEvents(in window: NSWindow) throws {
    let posted = NSPoint(x: 1, y: 1)
    let deadline = Date(timeIntervalSinceNow: 5)
    while true {
        var matched = false
        var wrongLocation: NSPoint?
        var failure: (any Error)?
        autoreleasepool {
            do {
                let marker = try #require(
                    NSEvent.mouseEvent(
                        with: .otherMouseUp, location: posted, modifierFlags: [], timestamp: 0,
                        windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                        pressure: 0))
                NSApp.postEvent(marker, atStart: true)
                let read = NSApp.nextEvent(matching: .otherMouseUp, until: .distantPast, inMode: .default, dequeue: true)
                if read?.locationInWindow == posted {
                    matched = true
                } else {
                    wrongLocation = read?.locationInWindow
                }
            } catch {
                failure = error
            }
        }
        if let failure {
            throw failure
        }
        if matched {
            return
        }
        try #require(Date() < deadline, "events for window \(window.windowNumber) come back at \(String(describing: wrongLocation))")
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
    }
}

// Escape and Cmd+. send the same command, cancelOperation(_:).
func escapeKey(_ modifiers: NSEvent.ModifierFlags = []) -> NSEvent? {
    keyDown("\u{1b}", keyCode: 53, modifiers: modifiers)
}

func periodKey(_ modifiers: NSEvent.ModifierFlags) -> NSEvent? {
    keyDown(".", keyCode: 47, modifiers: modifiers)
}

/// A view rendered offscreen in a window with a transparent title bar, read by pixel.
@MainActor
struct Rendered {
    let rep: NSBitmapImageRep
    let scale: CGFloat

    init<Content: View>(
        _ view: Content, appearance: NSAppearance.Name = .darkAqua,
        size: NSSize = NSSize(width: 1100, height: 600)
    ) throws {
        var capturedRep: NSBitmapImageRep?
        var capturedScale: CGFloat = 1
        var failure: (any Error)?
        autoreleasepool {
            let window = TestWindow.make(size: size, style: [.titled, .fullSizeContentView])
            defer {
                window.contentView = nil
                window.close()
            }
            window.titlebarAppearsTransparent = true
            window.appearance = NSAppearance(named: appearance)
            let host = NSHostingView(rootView: view)
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            do {
                let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                capturedRep = bitmap
                capturedScale = CGFloat(bitmap.pixelsWide) / host.bounds.width
            } catch {
                failure = error
            }
            Releases.watch(window)
        }
        if let failure {
            throw failure
        }
        rep = try #require(capturedRep)
        scale = capturedScale
    }

    var width: CGFloat { CGFloat(rep.pixelsWide) / scale }

    /// The pixel at a point, measured from the top left.
    func color(_ x: CGFloat, _ y: CGFloat) -> NSColor? {
        pixel(Int(x * scale), Int(y * scale))
    }

    func pixel(_ x: Int, _ y: Int) -> NSColor? {
        rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)
    }

    /// The first pixel row below `y` whose color at `x` differs from the color at `y`.
    func firstChange(at x: CGFloat, below y: CGFloat) -> Int? {
        let column = Int(x * scale)
        let start = Int(y * scale)
        guard let base = pixel(column, start) else {
            return nil
        }
        return (start + 1..<rep.pixelsHigh).first { !same(pixel(column, $0), base) }
    }

    /// The first pixel row above `y` whose color at `x` differs from the color at `y`.
    func firstChange(at x: CGFloat, above y: CGFloat) -> Int? {
        let column = Int(x * scale)
        let start = Int(y * scale)
        guard let base = pixel(column, start) else {
            return nil
        }
        return (0..<start).reversed().first { !same(pixel(column, $0), base) }
    }
}

/// A red like the mention badge's.
func isRed(_ color: NSColor?) -> Bool {
    guard let color else {
        return false
    }
    return color.redComponent > 0.6 && color.greenComponent < 0.35 && color.blueComponent < 0.35
}

/// Near white, like a bright name or the unread pill.
func isBright(_ color: NSColor?) -> Bool {
    guard let color else {
        return false
    }
    return min(color.redComponent, color.greenComponent, color.blueComponent) > 0.85
}

/// The pixels in the columns `xs` that pass `test`.
func count(_ rendered: Rendered, in xs: Range<CGFloat>, where test: (NSColor?) -> Bool)
    -> Int
{
    let columns = Int(xs.lowerBound * rendered.scale)..<Int(xs.upperBound * rendered.scale)
    return columns.reduce(0) { total, x in
        total + (0..<rendered.rep.pixelsHigh).filter { test(rendered.pixel(x, $0)) }.count
    }
}

// Tokens come out shifted by the bitmap's color space, so tests compare rendered colors.
func same(_ color: NSColor?, _ other: NSColor?) -> Bool {
    guard let color, let other else {
        return false
    }
    return abs(color.redComponent - other.redComponent) < 0.5 / 255
        && abs(color.greenComponent - other.greenComponent) < 0.5 / 255
        && abs(color.blueComponent - other.blueComponent) < 0.5 / 255
}

func loadReport(newConnection: Bool = false) -> LoadReport {
    LoadReport(
        outcome: .applied, queued: 0, limited: 0, headers: 0.182, newConnection: newConnection,
        body: 0.012,
        bytes: 48_213, decode: 0.0021, store: 0.0004, received: 50, retries: 0, remaining: 4,
        resetAfter: 1.2, parse: 0.0004, parsed: 50)
}

// Where `takingFirstClicks()` works.
nonisolated let firstClicks = ProcessInfo.processInfo.isOperatingSystemAtLeast(
    OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0))

extension View {
    // A test's app isn't always active (CI's is, a local run's often isn't), and SwiftUI takes a
    // click in an inactive app's window only as its activation.
    @ViewBuilder
    func takingFirstClicks() -> some View {
        if #available(macOS 15.0, *) {
            allowsWindowActivationEvents(true)
        } else {
            self
        }
    }
}

/// What an ordinary message of another user allows, for fake stores.
nonisolated func testMessageActions(
    createThread: Bool = false, viewThread: Bool = false, reply: Bool = false, edit: Bool = false,
    delete: Bool = false, pin: Bool = false, unpin: Bool = false
) -> MessageActions {
    MessageActions(
        reply: reply, replyPings: reply, mentionToggle: reply, edit: edit, delete: delete,
        pin: pin, unpin: unpin, react: false, toggleReaction: false, removeReactions: false,
        markUnread: true, copyLink: true, createThread: createThread, viewThread: viewThread)
}

// The windows on screen as a test starts; at its end none it showed may be left there, nor
// anything they hold that keeps laying out or animating beside the suites after it.
@MainActor
struct ShownWindows {
    private let before = Self.visible()

    static func visible() -> Set<ObjectIdentifier> {
        Set(NSApp.windows.filter(\.isVisible).map(ObjectIdentifier.init))
    }

    func expectNoneLeft(sourceLocation: SourceLocation = #_sourceLocation) {
        let left = Self.visible().subtracting(before)
        #expect(left.isEmpty, "\(left.count) of the test's windows left on screen", sourceLocation: sourceLocation)
    }
}
