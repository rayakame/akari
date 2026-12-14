import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// One window for all of them, the test host's: one of them renames it, one closes it.
@MainActor @Suite(.serialized)
struct WindowChromeTests {
    // The session draws the title itself, centered on the window; the window keeps its title
    // for the Window menu, Mission Control and VoiceOver.
    @Test
    func theTitleBarShowsTheSidebarColorAndNoNativeTitle() async throws {
        let window = try await mainWindow()

        expectChrome(of: window)
        #expect(window.title == "Akari")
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

    // The official client's close on macOS (main 70527): the window stays, Akari hides; the
    // close button and ⌘W both ask the window's delegate.
    @Test
    func closingTheWindowHidesAkariAndKeepsTheWindowAsItWas() async throws {
        let window = try await mainWindow()
        let close = try #require(window.delegate as? MainWindowClose)
        let (hide, leave) = (close.hide, close.leaveFullScreen)
        defer { (close.hide, close.leaveFullScreen) = (hide, leave) }
        var hidden = 0
        close.hide = { hidden += 1 }
        let content = window.contentView

        window.performClose(nil)
        window.standardWindowButton(.closeButton)?.performClick(nil)

        #expect(hidden == 2)
        #expect(window.isVisible)
        #expect(NSApp.windows.contains(window))
        #expect(window.contentView === content, "the same views")
        expectChrome(of: window)
        #expect(nativeTitles(in: window).isEmpty)
        #expect(!MainWindowClose.leaveFullScreen(window), "not in full screen")

        // In full screen the close only leaves it.
        var left: [NSWindow] = []
        close.leaveFullScreen = { left.append($0); return true }
        window.performClose(nil)
        #expect(left == [window])
        #expect(hidden == 2)
    }

    // SwiftUI's own delegate keeps hearing the window, once.
    @Test
    func theCloseSitsInFrontOfSwiftUIsDelegateOnce() async throws {
        let window = try await mainWindow()
        let close = try #require(window.delegate as? MainWindowClose)

        MainWindowClose.install(on: window)

        #expect(window.delegate === close)
        #expect(close.responds(to: #selector(NSWindowDelegate.windowDidResize(_:))))
        #expect(close.forwardingTarget(for: #selector(NSWindowDelegate.windowDidResize(_:))) is NSWindowController)
        #expect(!close.responds(to: NSSelectorFromString("noSuchWindowMethod:")))
    }

    @Test
    func theMainWindowShowsWhileItIsOnScreen() {
        let window = TestWindow.hide(NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled],
            backing: .buffered, defer: true))
        window.identifier = NSUserInterfaceItemIdentifier("main")

        #expect(!MainWindowClose.shows([window]), "never ordered in")
        #expect(MainWindowClose.shows(NSApp.windows), "the test host's")
    }

    @Test
    func aMinimizedMainWindowDoesntCountAsShown() {
        final class MinimizedMainWindow: OutOfSightWindow {
            override var isVisible: Bool { true }
            override var isMiniaturized: Bool { true }
        }
        let window = TestWindow.hide(
            MinimizedMainWindow(
                contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled],
                backing: .buffered, defer: true))
        window.identifier = NSUserInterfaceItemIdentifier("main")
        defer { window.close() }

        #expect(!MainWindowClose.shows([window]))
    }

    private func expectChrome(of window: NSWindow, sourceLocation: SourceLocation = #_sourceLocation) {
        #expect(window.titlebarAppearsTransparent, sourceLocation: sourceLocation)
        #expect(window.titleVisibility == .hidden, sourceLocation: sourceLocation)
        #expect(window.styleMask.contains(.fullSizeContentView), sourceLocation: sourceLocation)
        #expect(window.backgroundColor == Palette.frame, sourceLocation: sourceLocation)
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
