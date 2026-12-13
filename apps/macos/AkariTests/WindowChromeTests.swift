import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// One window for all of them, and one of them renames it.
@MainActor @Suite(.serialized)
struct WindowChromeTests {
    // The session draws the title itself, centered on the window; the window keeps its title
    // for the Window menu, Mission Control and VoiceOver.
    @Test
    func theTitleBarShowsTheSidebarColorAndNoNativeTitle() async throws {
        let window = try await mainWindow()

        #expect(window.titlebarAppearsTransparent)
        #expect(window.titleVisibility == .hidden)
        #expect(window.title == "Akari")
        #expect(window.styleMask.contains(.fullSizeContentView))
        #expect(window.backgroundColor == Palette.frame)
    }

    @Test
    func theStripUnderTheTitleBarIsTheSidebarColorAcrossTheWindow() throws {
        let session = SessionModel(userId: UserId(rawValue: 1), account: EmptyAccount()) { _ in }
        let image = try Rendered(SessionView(session: session) { _, _ in EmptyView() })
        let right = image.width - 20

        // The rail is `frame`.
        let rail = image.color(20, 300)
        #expect(!same(image.color(right, 300), rail), "the page has its own color")
        #expect(same(image.color(right, 10), rail), "over the page")
        #expect(same(image.color(20, 10), rail), "over the rail")
    }

    // A session names the window through navigationTitle; SwiftUI shows such a title in the
    // title bar unless the scene says not to.
    @Test
    func noNativeTitleShowsWhenTheWindowIsNamed() async throws {
        let window = try await mainWindow()
        let shared = TestingWindowTitle.shared
        defer { shared.text = "Akari" }

        shared.text = "testserver"
        try await eventually { window.title == "testserver" }
        await quiet(for: .milliseconds(300))
        window.contentView?.superview?.layoutSubtreeIfNeeded()

        #expect(window.title == "testserver")
        let shown = nativeTitles(in: window).map { "\(type(of: $0)) at \($0.frame)" }
        #expect(shown.isEmpty, "the title bar draws the title in \(shown)")
    }

    // What AppKit draws in the title bar sits beside the content view, not in it.
    private func nativeTitles(in window: NSWindow) -> [NSView] {
        guard let content = window.contentView, let frame = content.superview else {
            return []
        }
        return frame.subviews.filter { $0 !== content }
            .flatMap { [$0] + descendantViews(NSView.self, in: $0) }
            .filter { view in
            guard let field = view as? NSTextField, field.stringValue == window.title else {
                return false
            }
            return !field.isHiddenOrHasHiddenAncestor && field.alphaValue > 0
                && !field.bounds.isEmpty
        }
    }

    // SwiftUI styles its window once it shows, so wait until that's done.
    private func mainWindow() async throws -> NSWindow {
        var found: NSWindow?
        try await waitUntil("main window") {
            found = NSApp.windows.first(where: {
                $0.isVisible && $0.title == "Akari" && $0.styleMask.contains(.fullSizeContentView)
                    && $0.titleVisibility == .hidden
            })
            return found != nil
        }
        return try #require(found)
    }
}

nonisolated private final class EmptyAccount: Account, @unchecked Sendable {
    override func requestImage(request: ImageRequest) -> PendingImage { UnavailableImage() }

    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func close() {}

    override func store() -> Store {
        EmptyStore()
    }

    override func setReading(channelIds: [ChannelId]) {}


    override func setOpenChannels(channelIds: [ChannelId]) {}
    override func markRead(channelId: ChannelId) {}
    override func markGuildsRead(guildIds: [GuildId]) {}
}

nonisolated private final class EmptyStore: Store, @unchecked Sendable {
    override func displaySettings() -> DisplaySettings { displayDefaults() }
    override func reactions(channelId: ChannelId, messageId: MessageId) -> [Reaction] { [] }
    override func messageReactions(channelId: ChannelId, messageIds: [MessageId]) -> [MessageReactions] { [] }
    override func ageGate(channelId: ChannelId) -> AgeGate { .open }

    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func hidesMediaDownloads(channelId: ChannelId) -> Bool { false }

    // Nothing to create here.
    override func threadCreation(parentId: ChannelId) -> ThreadCreation {
        ThreadCreation(public: false, private: false)
    }

    override func pinsUnread(channelId: ChannelId) -> Bool { false }

    override func messageActions(channelId: ChannelId, messageId: MessageId) -> MessageActions {
        testMessageActions(createThread: canStartThread(channelId: channelId, messageId: messageId))
    }

    override func canStartThread(channelId: ChannelId, messageId: MessageId) -> Bool { false }
    override func threadSlowmode(parentId: ChannelId) -> Slowmode? { nil }
}
