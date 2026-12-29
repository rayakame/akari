import AkariFFI
import AkariKit
import AppKit
import SwiftUI
import Testing
import os

@testable import Akari

nonisolated private let parsedTexts = OSAllocatedUnfairLock<[String: FormattedText]>(initialState: [:])

nonisolated func cachedFormattedText(_ content: String) -> FormattedText {
    if let cached = parsedTexts.withLock({ $0[content] }) {
        return cached
    }
    let parsed = formattedText(content: content)
    return parsedTexts.withLock {
        if let existing = $0[content] {
            return existing
        }
        $0[content] = parsed
        return parsed
    }
}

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
    RichText(text: text, formatted: cachedFormattedText(text))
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
        delivery: delivery, formatted: cachedFormattedText(content), mentionsMe: false,
        reference: reference, hasThread: hasThread, mentions: [],
        call: nil, roleSubscription: nil, purchasedProduct: nil, actor: nil,
        applicationName: nil, embedFields: fields)
    return MessageListModel.Row(
        id: MessageId(rawValue: key ?? raw), message: message, noticeContext: context,
        authorName: authorName, threadBox: threadBox, reply: reply)
}

func keyDown(
    _ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [],
    windowNumber: Int = 0, timestamp: TimeInterval = 0
) -> NSEvent? {
    NSEvent.keyEvent(
        with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: timestamp,
        windowNumber: windowNumber, context: nil, characters: characters,
        charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode)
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

/// An off-screen test window that reports itself as key so clicks and focus reach its views.
class KeyOutOfSightWindow: OutOfSightWindow {
    override var isKeyWindow: Bool { true }
    override var canBecomeKey: Bool { true }
}

/// All descendant views of `view` matching `type`, in depth-first order.
@MainActor
func descendantViews<View: NSView>(_ type: View.Type, in view: NSView) -> [View] {
    view.subviews.flatMap { subview in
        [subview as? View].compactMap { $0 } + descendantViews(type, in: subview)
    }
}

/// Frames (in window coordinates) of all pointing-hand `CursorArea` subviews inside `view` laid out
/// at `size`.
@MainActor
func handAreas<Content: View>(in view: Content, size: NSSize) -> [NSRect] {
    let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
    let window = TestWindow.make(size: size)
    window.contentView = host
    defer {
        window.contentView = nil
        window.close()
    }
    host.layoutSubtreeIfNeeded()
    return descendantViews(CursorArea.Area.self, in: host)
        .filter { $0.cursor == .pointingHand }.map {
            $0.convert($0.bounds, to: nil)
        }
}

/// Polls `condition` on the main actor (optionally laying out `view` each turn) with yield-first
/// checks followed by progressive 2 ms to 20 ms backoff, for at most 5 s.
@MainActor
func waitUntil(
    _ what: String = "", layingOut view: NSView? = nil, _ condition: () throws -> Bool,
    sourceLocation: SourceLocation = #_sourceLocation
) async throws {
    for _ in 0..<3 {
        view?.layoutSubtreeIfNeeded()
        if try condition() {
            return
        }
        await Task.yield()
    }
    let deadline = ContinuousClock.now + .seconds(5)
    var delay: Duration = .milliseconds(2)
    while ContinuousClock.now < deadline {
        view?.layoutSubtreeIfNeeded()
        if try condition() {
            return
        }
        try await Task.sleep(for: delay)
        delay = nextPollDelay(delay)
    }
    let message: Comment = what.isEmpty ? "not within 5 s" : "not within 5 s: \(what)"
    Issue.record(message, sourceLocation: sourceLocation)
}

/// Polls the main actor until `condition` holds, at most 5 s.
@MainActor
func eventually(
    _ condition: @MainActor () throws -> Bool, sourceLocation: SourceLocation = #_sourceLocation
) async throws {
    try await waitUntil("", condition, sourceLocation: sourceLocation)
}

/// Flushes Core Animation and polls `done` with yield-first checks followed by progressive
/// 2 ms to 20 ms backoff up to `limit`.
@MainActor
func settle(for limit: Duration = .seconds(1), until done: () -> Bool) async {
    CATransaction.flush()
    for _ in 0..<3 {
        if done() {
            return
        }
        await Task.yield()
    }
    let deadline = ContinuousClock.now + limit
    var delay: Duration = .milliseconds(2)
    while !done() && ContinuousClock.now < deadline {
        try? await Task.sleep(for: delay)
        delay = nextPollDelay(delay)
    }
}

/// Flushes Core Animation and either drains main-queue turns (when `done` is nil) or polls
/// `done` with progressive 2 ms to 20 ms backoff up to `limit`.
@MainActor
func settle(for limit: Duration = .seconds(1), until done: (() -> Bool)? = nil) async {
    guard let done else {
        CATransaction.flush()
        await nextMainTurns(3)
        return
    }
    await settle(for: limit, until: done)
}

/// Drains `turns` cycles of the main dispatch queue so queued Core Animation completions and
/// deferred AppKit callbacks settle without fixed wall-clock sleeps.
@MainActor
func nextMainTurns(_ turns: Int = 2) async {
    for _ in 0..<turns {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }
}

// Ahead of a check that something didn't happen: work off the main actor needs wall time.
@MainActor
func quiet(for duration: Duration) async {
    CATransaction.flush()
    try? await Task.sleep(for: duration)
    await nextMainTurns(3)
}

/// Runs one brief default-mode turn of the main run loop synchronously so SwiftUI gestures
/// process a posted press/release without a long sleep.
@MainActor
func pumpMainRunLoop() {
    RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.002))
}

/// Progressive polling interval: starts at 2 ms for fast UI updates and backs off to 20 ms.
func nextPollDelay(_ current: Duration) -> Duration {
    min(current * 2, .milliseconds(20))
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
func escapeKey(_ modifiers: NSEvent.ModifierFlags = [], windowNumber: Int = 0) -> NSEvent? {
    keyDown("\u{1b}", keyCode: 53, modifiers: modifiers, windowNumber: windowNumber)
}

func periodKey(_ modifiers: NSEvent.ModifierFlags) -> NSEvent? {
    keyDown(".", keyCode: 47, modifiers: modifiers)
}

/// A view rendered offscreen in a window with a transparent title bar, read by pixel.
@MainActor
struct Rendered {
    let rep: NSBitmapImageRep
    let scale: CGFloat
    private let cache: PixelCache

    // Memoizes `rep.colorAt(x:y:)?.usingColorSpace(.sRGB)` keyed by the raw pixel bytes so pixel
    // scans return identical colors without repeated ColorSync transforms.
    private final class PixelCache {
        private struct Slot {
            var key: UInt64 = 0
            var occupied = false
            var color: NSColor?
        }

        private let rep: NSBitmapImageRep
        private let base: UnsafePointer<UInt8>?
        private let width: Int
        private let height: Int
        private let bytesPerRow: Int
        private let bytesPerPixel: Int
        private var slots = [Slot](repeating: Slot(), count: 4096)

        init(_ rep: NSBitmapImageRep) {
            self.rep = rep
            self.width = rep.pixelsWide
            self.height = rep.pixelsHigh
            self.bytesPerRow = rep.bytesPerRow
            let bpp = rep.bitsPerPixel
            if !rep.isPlanar, (bpp == 24 || bpp == 32 || bpp == 64), let data = rep.bitmapData {
                self.base = UnsafePointer(data)
                self.bytesPerPixel = bpp / 8
            } else {
                self.base = nil
                self.bytesPerPixel = 0
            }
        }

        func pixel(_ x: Int, _ y: Int) -> NSColor? {
            guard x >= 0, y >= 0, x < width, y < height else {
                return nil
            }
            guard let base else {
                return rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)
            }
            let p = base + y * bytesPerRow + x * bytesPerPixel
            var key: UInt64 = 0
            memcpy(&key, p, bytesPerPixel)
            let index = Int((key &* 0x9E37_79B9_7F4A_7C15) &>> 52)
            if slots[index].occupied, slots[index].key == key {
                return slots[index].color
            }
            let converted = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)
            slots[index] = Slot(key: key, occupied: true, color: converted)
            return converted
        }
    }

    init(rep: NSBitmapImageRep, scale: CGFloat) {
        self.rep = rep
        self.scale = scale
        self.cache = PixelCache(rep)
    }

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
        self.init(rep: try #require(capturedRep), scale: capturedScale)
    }

    var width: CGFloat { CGFloat(rep.pixelsWide) / scale }

    private struct SwatchKey: Hashable {
        let color: ObjectIdentifier
        let surface: ObjectIdentifier?
        let appearance: NSAppearance.Name
    }

    private static var swatches: [SwatchKey: (keep: (NSColor, NSColor?), drawn: NSColor?)] = [:]

    /// Renders a 10×10 swatch of `color` (optionally overlaid on `surface`) once per
    /// `(color, surface, appearance)` and returns its sRGB sample at `(5, 5)`.
    static func token(
        _ color: NSColor, over surface: NSColor? = nil,
        appearance: NSAppearance.Name = .darkAqua
    ) throws -> NSColor? {
        let key = SwatchKey(
            color: ObjectIdentifier(color), surface: surface.map(ObjectIdentifier.init),
            appearance: appearance)
        if let cached = swatches[key] {
            return cached.drawn
        }
        let drawn: NSColor?
        if let surface {
            drawn = try Rendered(
                Color(nsColor: surface).overlay(Color(nsColor: color)).ignoresSafeArea(),
                appearance: appearance, size: NSSize(width: 10, height: 10)
            ).color(5, 5)
        } else {
            drawn = try Rendered(
                Color(nsColor: color).ignoresSafeArea(), appearance: appearance,
                size: NSSize(width: 10, height: 10)
            ).color(5, 5)
        }
        swatches[key] = ((color, surface), drawn)
        return drawn
    }

    /// The pixel at a point, measured from the top left.
    func color(_ x: CGFloat, _ y: CGFloat) -> NSColor? {
        pixel(Int(x * scale), Int(y * scale))
    }

    func pixel(_ x: Int, _ y: Int) -> NSColor? {
        cache.pixel(x, y)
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

    // The host's own window is WindowChromeTests'.
    static func visible() -> Set<ObjectIdentifier> {
        Set(
            NSApp.windows.filter { $0.isVisible && $0.identifier?.rawValue != "main" }
                .map(ObjectIdentifier.init))
    }

    func expectNoneLeft(sourceLocation: SourceLocation = #_sourceLocation) {
        let left = Self.visible().subtracting(before)
        #expect(left.isEmpty, "\(left.count) of the test's windows left on screen", sourceLocation: sourceLocation)
    }
}

/// Clears a test window's content view and closes it on the next main-queue turn once its
/// owning test harness goes out of scope.
final class WindowLifetime {
    let window: NSWindow
    let beforeClose: (@MainActor () -> Void)?

    init(_ window: NSWindow, beforeClose: (@MainActor () -> Void)? = nil) {
        self.window = window
        self.beforeClose = beforeClose
    }

    deinit {
        nonisolated(unsafe) let window = window
        let beforeClose = beforeClose
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                beforeClose?()
                window.contentView = nil
                window.close()
            }
        }
    }
}

extension NSView {
    /// Rasterizes `rect` (or the view's `bounds`) into a `Rendered` bitmap.
    @MainActor
    func rendered(in rect: NSRect? = nil) throws -> Rendered {
        layoutSubtreeIfNeeded()
        let target = rect ?? bounds
        let rep = try #require(bitmapImageRepForCachingDisplay(in: target))
        cacheDisplay(in: target, to: rep)
        return Rendered(rep: rep, scale: CGFloat(rep.pixelsWide) / target.width)
    }
}

extension NSButton {
    /// Fires the button's action with `performClick`'s state transition, without its highlight delay.
    @MainActor
    func click() {
        guard isEnabled else {
            return
        }
        setNextState()
        _ = sendAction(action, to: target)
    }
}

extension NSView {
    /// Auto Layout's `fittingSize.height` when constrained to `width`.
    @MainActor
    func fittingHeight(atWidth width: CGFloat) -> CGFloat {
        translatesAutoresizingMaskIntoConstraints = false
        let constraint = widthAnchor.constraint(equalToConstant: width)
        constraint.isActive = true
        defer {
            constraint.isActive = false
            translatesAutoresizingMaskIntoConstraints = true
        }
        layoutSubtreeIfNeeded()
        return fittingSize.height
    }
}

extension NSWindow {
    @MainActor
    func rectFromTop(_ rect: NSRect) -> NSRect {
        NSRect(
            x: rect.minX - frame.minX, y: frame.maxY - rect.maxY,
            width: rect.width, height: rect.height)
    }

    @MainActor
    func screenPoint(fromTop x: CGFloat, _ y: CGFloat) -> NSPoint {
        NSPoint(x: frame.minX + x, y: frame.maxY - y)
    }

    @MainActor
    func screenMouse(_ type: NSEvent.EventType, at point: NSPoint, settle: Bool = true) throws -> NSEvent {
        if settle {
            try settleEvents(in: self)
        }
        return try #require(
            NSEvent.mouseEvent(
                with: type, location: convertPoint(fromScreen: point), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: windowNumber,
                context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
    }

    @MainActor
    func screenClick(at point: NSPoint) async throws {
        try await Presses.one {
            sendEvent(try screenMouse(.leftMouseDown, at: point))
            sendEvent(try screenMouse(.leftMouseUp, at: point, settle: false))
        }
    }
}
