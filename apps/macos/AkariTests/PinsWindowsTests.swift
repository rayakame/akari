import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// The pins popout in windows of its own over the session's, as the Threads popout: a clear
// shield and the popout's key panel; the unpin question over both.
@MainActor
@Suite(.serialized, .releasesWhatItShows)
final class PinsWindowsTests {
    let fake = FakeBrowserStore()
    let session: SessionModel
    let window: ThreadBrowserWindowsTests.KeyWindow
    let host: NSHostingView<AnyView>
    var keyed: [NSWindow] = []
    let notifications = NotificationCenter()
    let windows = ShownWindows()

    init() {
        fake.lines = true
        fake.pins = 3
        session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        window = TestWindow.hide(
            ThreadBrowserWindowsTests.KeyWindow(
                contentRect: NSRect(origin: .zero, size: NSSize(width: 1100, height: 813)),
                styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false))
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        host = NSHostingView(rootView: AnyView(EmptyView()))
        // The key is where the test last put it, so another suite's window taking it closes nothing here.
        let focus = WindowFocus(
            makeKey: { [weak self] in self?.keyed.append($0) }, keyWindow: { [weak self] in self?.keyed.last },
            notifications: notifications)
        host.rootView = AnyView(
            SessionScreen(session: session, splitWidth: SplitWidth()).environment(\.windowFocus, focus))
        window.contentView = host
        window.orderFrontRegardless()
    }

    // A test's instance can go away off the main thread.
    deinit {
        nonisolated(unsafe) let window = window
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                for child in window.childWindows ?? [] {
                    for grandchild in child.childWindows ?? [] {
                        grandchild.orderOut(nil)
                    }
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
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            host.layoutSubtreeIfNeeded()
            if try condition() {
                return
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        Issue.record("not within 5 s: \(what)", sourceLocation: sourceLocation)
    }

    var shields: [ShieldWindow] {
        window.childWindows?.compactMap { $0 as? ShieldWindow } ?? []
    }

    // Every panel a test looks at must be released once it closes.
    func panel(_ label: String) -> ContainerPanel? {
        let found = shields.lazy.compactMap { $0.childWindows?.compactMap { $0 as? ContainerPanel }.first }
            .first { $0.accessibilityLabel() == label }
        Releases.watch(found)
        return found
    }

    var pinsPanel: ContainerPanel? { panel(PinsModel.title) }

    // Each test closes what it opened, as the app does: a popout or a question left in a window keeps
    // the main thread busy beside every suite after it.
    func close() {
        Releases.watch(window)
        if session.pinQuestion != nil {
            session.answerPinQuestion(false)
        }
        session.closePins()
        session.close()
        host.rootView = AnyView(EmptyView())
        host.layoutSubtreeIfNeeded()
        for child in window.childWindows ?? [] {
            child.orderOut(nil)
        }
        window.orderOut(nil)
        windows.expectNoneLeft()
    }

    func fromTop(_ rect: NSRect) -> NSRect {
        NSRect(
            x: rect.minX - window.frame.minX, y: window.frame.maxY - rect.maxY,
            width: rect.width, height: rect.height)
    }

    func screenPoint(fromTop x: CGFloat, _ y: CGFloat) -> NSPoint {
        NSPoint(x: window.frame.minX + x, y: window.frame.maxY - y)
    }

    func mouse(_ type: NSEvent.EventType, at point: NSPoint, in target: NSWindow, settle: Bool = true) throws -> NSEvent {
        if settle {
            try settleEvents(in: target)
        }
        return try #require(
            NSEvent.mouseEvent(
                with: type, location: target.convertPoint(fromScreen: point), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: target.windowNumber,
                context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
    }

    func click(at point: NSPoint, in target: NSWindow) async throws {
        try await Presses.one {
            target.sendEvent(try mouse(.leftMouseDown, at: point, in: target))
            target.sendEvent(try mouse(.leftMouseUp, at: point, in: target, settle: false))
        }
    }

    func opened() async throws -> ContainerPanel {
        try await waitUntil("the header") { window.firstResponder is ComposerTextView }
        session.togglePins()
        try await waitUntil("the popout's panel") { pinsPanel?.isVisible == true }
        return try #require(pinsPanel)
    }

    // Its right edge on the pins button's (1084, 16 from the window's), its top 81 from the
    // window's top, 420 wide; the shield is clear.
    @Test
    func thePopoutIsAKeyPanelUnderThePinsButton() async throws {
        let pins = try await opened()
        let cover = try #require(shields.first)

        let frame = fromTop(pins.frame)
        #expect(abs(frame.maxX - 1084) <= 1 && abs(frame.minY - 81) <= 1, "\(frame)")
        #expect(frame.width == 420)
        #expect(cover.frame == window.frame)
        #expect(cover.backgroundColor.alphaComponent == 0)
        #expect(keyed.last === pins)
        close()
    }

    // The button: the popout opens; a second press lands on the shield and closes it.
    @Test
    func thePinsButtonOpensThePopoutAndAPressOutsideClosesIt() async throws {
        try await waitUntil("the header") { window.firstResponder is ComposerTextView }
        let button = screenPoint(fromTop: 1068, 56)
        try await click(at: button, in: window)
        try await waitUntil("opened") { session.pins != nil && pinsPanel?.isVisible == true }
        let cover = try #require(shields.first)

        cover.sendEvent(try mouse(.leftMouseDown, at: button, in: cover))

        try await waitUntil("closed") { session.pins == nil && (window.childWindows ?? []).isEmpty }
        #expect(keyed.last === window)
        close()
    }

    @Test
    func escapeClosesItAndTheComposerHasTheFocusAgain() async throws {
        let pins = try await opened()
        window.makeFirstResponder(nil)

        pins.sendEvent(
            try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: pins.windowNumber, context: nil, characters: "\u{1b}",
                    charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))

        try await waitUntil("closed") { session.pins == nil && (window.childWindows ?? []).isEmpty }
        #expect(keyed.last === window)
        try await waitUntil("the composer's focus") { window.firstResponder is ComposerTextView }
        close()
    }

    @Test
    func escapeRestoresPriorViewFirstResponderInsteadOfStealingToMainComposer() async throws {
        final class FocusableView: NSView {
            override var acceptsFirstResponder: Bool { true }
        }
        let pins = try await opened()
        let prior = FocusableView(frame: NSRect(x: 0, y: 0, width: 10, height: 10))
        window.contentView?.addSubview(prior)
        defer { prior.removeFromSuperview() }
        #expect(window.makeFirstResponder(prior))

        pins.sendEvent(
            try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: pins.windowNumber, context: nil, characters: "\u{1b}",
                    charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))

        try await waitUntil("closed") { session.pins == nil && (window.childWindows ?? []).isEmpty }
        #expect(keyed.last === window)
        #expect(window.firstResponder === prior)
        close()
    }

    // The question takes the key over the popout and gives it back to the popout, not the window.
    @Test
    func theUnpinQuestionStandsOverThePopoutAndGivesItTheKeyBack() async throws {
        let pins = try await opened()
        let model = try #require(session.pins)

        model.unpin(try #require(model.rows.first), shift: false)
        try await waitUntil("the question") { panel("Unpin Message")?.isVisible == true }
        let question = try #require(panel("Unpin Message"))
        #expect(keyed.last === question)
        let order = (NSWindow.windowNumbers(options: []) ?? []).map(\.intValue)
        let questionIndex = try #require(order.firstIndex(of: question.windowNumber))
        let pinsIndex = try #require(order.firstIndex(of: pins.windowNumber))
        #expect(questionIndex < pinsIndex, "front to back")

        session.answerPinQuestion(false)

        try await waitUntil("the question's windows go") { panel("Unpin Message") == nil }
        #expect(keyed.last === pins)
        #expect(session.pins != nil && pins.isVisible)
        close()
    }

    func escape(in panel: NSWindow) throws {
        panel.sendEvent(
            try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: panel.windowNumber, context: nil, characters: "\u{1b}",
                    charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))
    }

    func attached<W: NSWindow>(_ panel: W, to parent: NSWindow) -> W {
        panel.setFrame(NSRect(x: 0, y: 0, width: 100, height: 100), display: false)
        let hidden = TestWindow.hide(panel)
        parent.addChildWindow(hidden, ordered: .above)
        return hidden
    }

    // The key goes back past a panel of another kind, one that never takes the key and another
    // window's: to the session's window.
    @Test
    func theKeyGoesBackOnlyToTheSessionsOwnKeyPanels() async throws {
        let pins = try await opened()
        let other = TestWindow.make(size: NSSize(width: 100, height: 100))
        other.orderFrontRegardless()
        let decoys = [
            attached(TestWindow.panel(size: NSSize(width: 100, height: 100), style: [.titled]), to: window),
            attached(ContainerPanel(keyable: false), to: window),
            attached(ContainerPanel(keyable: true), to: other),
        ]

        try escape(in: pins)

        try await waitUntil("closed") { session.pins == nil }
        #expect(keyed.last === window)
        for decoy in decoys {
            decoy.parent?.removeChildWindow(decoy)
            decoy.orderOut(nil)
        }
        other.orderOut(nil)
        close()
    }

    @Test
    func theKeyGoesBackToTheFrontmostOfTwoPanels() async throws {
        _ = try await opened()
        let front = attached(ContainerPanel(keyable: true), to: window)
        let model = try #require(session.pins)
        model.unpin(try #require(model.rows.first), shift: false)
        try await waitUntil("the question") { panel("Unpin Message")?.isVisible == true }

        session.answerPinQuestion(false)

        try await waitUntil("the question's windows go") { panel("Unpin Message") == nil }
        #expect(keyed.last === front)
        window.removeChildWindow(front)
        front.orderOut(nil)
        close()
    }

    @Test
    func theCardsDrawWithTheSessionsImages() async throws {
        let pins = try await opened()
        let content = try #require(pins.contentView)

        let previews = MessageMenuAreaTests.views(MessagePreviewView.self, in: content)

        #expect(!previews.isEmpty)
        #expect(previews.allSatisfy { $0.cell.images === session.images })
        close()
    }

    // The line of a thread's pin opens the thread's own popout in a window of its own.
    @Test
    func anotherChannelsPopoutHasItsOwnWindow() async throws {
        let first = try await opened()
        let thread = ChannelId(rawValue: 1_000)

        session.togglePins(of: thread)

        try await waitUntil("the thread's popout") {
            session.pins?.channelId == thread && pinsPanel !== first && pinsPanel?.isVisible == true
        }
        #expect(!first.isVisible)
        close()
    }

    @Test
    func closingThePopoutUnderTheQuestionLeavesTheQuestionTheKey() async throws {
        _ = try await opened()
        let model = try #require(session.pins)
        model.unpin(try #require(model.rows.first), shift: false)
        try await waitUntil("the question") { panel("Unpin Message")?.isVisible == true }
        let question = try #require(panel("Unpin Message"))

        session.closePins()

        try await waitUntil("the popout's windows go") { pinsPanel == nil }
        #expect(keyed.last === question)
        #expect(session.pinQuestion != nil)
        session.answerPinQuestion(false)
        close()
    }

    // As the app's makeKey does: the window has the key and says so.
    func takeKey(_ window: NSWindow) {
        keyed.append(window)
        notifications.post(name: NSWindow.didBecomeKeyNotification, object: window)
    }

    // The popout looks at the key a main queue turn after the notification.
    func nextTurn() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }

    // Its question taking the key, the popout taking it back and another app coming forward leave
    // the popout open; another window taking the key closes it and keeps the key.
    @Test
    func thePopoutStaysWhileItsQuestionHasTheKeyAndClosesWhenAnotherWindowTakesIt() async throws {
        let pins = try await opened()
        let model = try #require(session.pins)
        model.unpin(try #require(model.rows.first), shift: false)
        try await waitUntil("the question") { panel("Unpin Message")?.isVisible == true }

        takeKey(try #require(panel("Unpin Message")))
        await nextTurn()
        #expect(session.pins != nil && pins.isVisible, "under its question")
        session.answerPinQuestion(false)
        try await waitUntil("the question's windows go") { panel("Unpin Message") == nil }
        #expect(keyed.last === pins)
        takeKey(pins)
        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)
        await nextTurn()
        #expect(session.pins != nil && pins.isVisible, "with the key back, another app in front")
        notifications.post(name: NSApplication.didBecomeActiveNotification, object: NSApp)

        let other = TestWindow.make(size: NSSize(width: 400, height: 300))
        takeKey(other)

        try await waitUntil("closed") { session.pins == nil && pinsPanel == nil }
        #expect(keyed.last === other)
        other.orderOut(nil)
        close()
    }
}

// Pin's and Unpin's window as the session shows it: over the dimmed session, its yes pins, and
// Cancel, Escape and every way of closing it answer no; it stays while another app is active.
@MainActor
@Suite(.releasesWhatItShows)
struct PinQuestionWindowTests {
    let fake = FakeBrowserStore()
    let windows = ShownWindows()
    let notifications = NotificationCenter()
    let session: SessionModel
    let view: ShownView

    init() {
        fake.lines = true
        fake.pinsLines = true
        session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        view = ShownView(
            SessionScreen(session: session, splitWidth: SplitWidth())
                .environment(
                    \.windowFocus,
                    WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: notifications)),
            size: NSSize(width: 1100, height: 700))
    }

    var shield: ShieldWindow? {
        view.window.childWindows?.compactMap { $0 as? ShieldWindow }.first
    }

    // Every question's panel must be released once it closes.
    var panel: ContainerPanel? {
        let found = shield?.childWindows?.compactMap { $0 as? ContainerPanel }.first
        Releases.watch(found)
        return found
    }

    var pinCalls: [String] {
        (fake.account?.pinCalls.withLock { $0 } ?? []).filter { $0.hasPrefix("pin ") }
    }

    func rows() throws -> (MessageListModel.Row, MessageListModel.Row) {
        let rows = try #require(session.messages?.rows)
        return (try #require(rows.first), try #require(rows.last))
    }

    func ask(_ row: MessageListModel.Row) async throws -> ContainerPanel {
        let list = try #require(session.messages)
        session.messageActions(for: list) { _ in }.perform(.pin, on: row, shift: false, from: .menu)
        try await view.waitUntil("the question") { panel?.isVisible == true }
        return try #require(panel)
    }

    func question(in panel: ContainerPanel) throws -> MessageQuestionView {
        let content = try #require(panel.contentView)
        return try #require(MessageMenuAreaTests.views(MessageQuestionView.self, in: content).first)
    }

    func close() {
        Releases.watch(childrenOf: view.window)
        if session.pinQuestion != nil {
            session.answerPinQuestion(false)
        }
        session.close()
        view.close()
        windows.expectNoneLeft()
    }

    // Whatever an earlier answer started reaches the account before this pin does.
    func pinAfterwards(_ row: MessageListModel.Row) async throws {
        try question(in: try await ask(row)).confirm.performClick(nil)
        try await view.waitUntil("the pin") { pinCalls.contains("pin \(row.message.id.rawValue)") }
    }

    @Test
    func theQuestionShowsOverTheDimmedSessionAndItsYesPins() async throws {
        let (row, _) = try rows()

        let panel = try await ask(row)
        #expect((shield?.backgroundColor.alphaComponent ?? 0) > 0.5)
        try question(in: panel).confirm.performClick(nil)

        try await view.waitUntil("the pin") { !pinCalls.isEmpty }
        #expect(pinCalls == ["pin \(row.message.id.rawValue)"])
        #expect(session.pinQuestion == nil)
        close()
    }

    enum Closing: CaseIterable {
        case cancel, escape, commandW, pressOutside, miniaturize
    }

    @Test(arguments: Closing.allCases)
    func everyOtherWayOutPinsNothing(_ closing: Closing) async throws {
        let (row, other) = try rows()
        let panel = try await ask(row)

        switch closing {
        case .cancel:
            try question(in: panel).cancel.performClick(nil)
        case .escape:
            panel.sendEvent(
                try #require(
                    NSEvent.keyEvent(
                        with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                        windowNumber: panel.windowNumber, context: nil, characters: "\u{1b}",
                        charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))
        case .commandW:
            panel.performClose(nil)
        case .pressOutside:
            try #require(shield).onPress()
        case .miniaturize:
            NotificationCenter.default.post(name: NSWindow.willMiniaturizeNotification, object: view.window)
        }

        try await view.waitUntil("closed") { session.pinQuestion == nil && self.panel == nil }
        try await pinAfterwards(other)
        #expect(pinCalls == ["pin \(other.message.id.rawValue)"])
        close()
    }

    @Test
    func theQuestionStaysWhileAnotherAppIsActive() async throws {
        let (row, _) = try rows()
        let panel = try await ask(row)

        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)

        #expect(session.pinQuestion != nil)
        #expect(self.panel === panel && panel.isVisible)
        session.answerPinQuestion(false)
        close()
    }

    @Test
    func aNewQuestionHasAWindowOfItsOwn() async throws {
        let (row, other) = try rows()
        let first = try await ask(row)
        let list = try #require(session.messages)

        session.messageActions(for: list) { _ in }.perform(.pin, on: other, shift: false, from: .menu)

        try await view.waitUntil("the new window") { panel !== first && panel?.isVisible == true }
        #expect(!first.isVisible)
        session.answerPinQuestion(false)
        close()
    }
}

// "pinned messages" in a pin's line, through the app's wiring: the bridge, the message area and
// the session screen.
@MainActor
@Suite(.releasesWhatItShows)
struct PinLineWiringTests {
    let windows = ShownWindows()

    @Test
    func theBridgeHandsTheLinesChannelOn() throws {
        let fake = FakeBrowserStore()
        fake.lines = true
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        let messages = try #require(session.messages)
        var toggled: [ChannelId] = []
        let bridge = MessageListBridge(
            messages: messages, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in },
            togglePins: { toggled.append($0) }, markServerRead: {})

        bridge.togglePins(of: FakeBrowserStore.parent)

        #expect(toggled == [FakeBrowserStore.parent])
    }

    @Test
    func pinnedMessagesInTheListOpensThePopout() async throws {
        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        fake.pinLine = true
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        let view = ShownView(
            SessionScreen(session: session, splitWidth: SplitWidth())
                .environment(
                    \.windowFocus,
                    WindowFocus(
                        makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())),
            size: NSSize(width: 1100, height: 700))
        var line: MessageTextView?
        try await view.waitUntil("the pin's line") {
            line = MessageMenuAreaTests.views(MessageTextView.self, in: view.host)
                .first { $0.string.contains("pinned messages") }
            return line != nil
        }
        let text = try #require(line)
        let link = try #require(try attribute(.link, of: "pinned messages", in: text))

        text.clicked(onLink: link, at: try index(of: "pinned messages", in: text))

        try await view.waitUntil("the popout") { session.pins?.channelId == FakeBrowserStore.parent }
        Releases.watch(childrenOf: view.window)
        session.closePins()
        session.close()
        view.close()
        windows.expectNoneLeft()
    }
}

// The header's pins button as the session shows it: its dot, selected while the popout is open,
// and without the hand behind the age gate.
@MainActor
@Suite(.releasesWhatItShows)
struct PinsButtonInTheHeaderTests {
    let windows = ShownWindows()

    func screen(_ configure: (FakeBrowserStore) -> Void = { _ in }) -> (SessionModel, ShownView) {
        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        configure(fake)
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        let view = ShownView(
            SessionScreen(session: session, splitWidth: SplitWidth())
                .environment(
                    \.windowFocus,
                    WindowFocus(
                        makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())),
            size: NSSize(width: 1100, height: 700))
        view.window.appearance = NSAppearance(named: .darkAqua)
        return (session, view)
    }

    // The rightmost 32 box with the hand in the header.
    func button(in view: ShownView) async throws -> NSRect {
        var found: NSRect?
        try await view.waitUntil("the header's buttons") {
            found = view.hands().filter { $0.width == 32 && $0.minY < 100 }.max { $0.minX < $1.minX }
            return found != nil
        }
        return try #require(found)
    }

    func drawn(_ view: ShownView) throws -> (NSPoint) -> NSColor? {
        view.host.layoutSubtreeIfNeeded()
        let rep = try #require(view.host.bitmapImageRepForCachingDisplay(in: view.host.bounds))
        view.host.cacheDisplay(in: view.host.bounds, to: rep)
        let scale = CGFloat(rep.pixelsWide) / view.host.bounds.width
        return { rep.colorAt(x: Int($0.x * scale), y: Int($0.y * scale))?.usingColorSpace(.sRGB) }
    }

    // The brightest of the pin's 20 box, in the 32 box's middle.
    func ink(_ color: (NSPoint) -> NSColor?, in box: NSRect) -> CGFloat {
        var most: CGFloat = 0
        for x in stride(from: box.minX + 6, to: box.minX + 26, by: 0.5) {
            for y in stride(from: box.minY + 6, to: box.minY + 26, by: 0.5) {
                most = max(most, color(NSPoint(x: x, y: y))?.brightnessComponent ?? 0)
            }
        }
        return most
    }

    func close(_ session: SessionModel, _ view: ShownView) {
        Releases.watch(childrenOf: view.window)
        session.closePins()
        session.close()
        view.close()
        windows.expectNoneLeft()
    }

    @Test
    func theDotShowsWhileTheChannelHasPinsTheUserHasntSeen() async throws {
        let (session, view) = screen { $0.pinsDot = true }
        let box = try await button(in: view)

        let dot = try drawn(view)(NSPoint(x: box.minX + 23, y: box.minY + 23))

        let red = dot?.redComponent ?? 0
        #expect(red > 0.75 && red - (dot?.greenComponent ?? 1) > 0.35 && red - (dot?.blueComponent ?? 1) > 0.35, "\(String(describing: dot))")
        close(session, view)
    }

    @Test
    func itIsSelectedWhileThePopoutIsOpen() async throws {
        let (session, view) = screen()
        let box = try await button(in: view)
        let rest = ink(try drawn(view), in: box)

        session.togglePins()

        var open = rest
        try await view.waitUntil("selected") {
            open = ink(try drawn(view), in: box)
            return open > rest + 0.1
        }
        #expect(open > rest + 0.1, "\(open) against \(rest)")
        close(session, view)
    }

    @Test
    func behindTheAgeGateItHasNoHand() async throws {
        let (session, view) = screen()
        let box = try await button(in: view)
        close(session, view)

        let (gated, gate) = screen { $0.ageGated = true }
        try await gate.waitUntil("the header") { !gate.hands().isEmpty }

        #expect(gated.pinsDisabled)
        #expect(!gate.hands().contains { $0.intersects(box) })
        close(gated, gate)
    }
}

// Outside the main actor: Swift 6.3's @TaskLocal gives `$current` the enclosing type's isolation.
nonisolated enum ReleasesScope {
    @TaskLocal static var current: Releases?
}

// What a test's windows held, by weak reference, must be gone once it is over: one kept alive
// keeps laying out and taking frame notifications beside every suite after it.
@MainActor
final class Releases {

    private final class Held {
        weak var object: AnyObject?
        let name: String

        init(_ object: AnyObject) {
            self.object = object
            name = String(describing: type(of: object)).components(separatedBy: "<").first ?? ""
        }
    }

    private var held: [ObjectIdentifier: Held] = [:]

    private static func kept(_ view: NSView) -> Bool {
        view is NSScrollView || view is NSTextView || view is MessagePreviewView || view is MessagePreviewBox
            || view is MessageQuestionView || view is NSProgressIndicator
            || String(describing: type(of: view)).contains("HostingView")
    }

    /// Watches the window, its children and their views as they are now.
    static func watch(_ window: NSWindow?) {
        ReleasesScope.current?.watch(window)
    }

    static func watch(childrenOf window: NSWindow) {
        for child in window.childWindows ?? [] {
            ReleasesScope.current?.watch(child)
        }
    }

    private func watch(_ window: NSWindow?) {
        guard let window else {
            return
        }
        held[ObjectIdentifier(window)] = Held(window)
        var views = window.contentView.map { [$0] } ?? []
        while let view = views.popLast() {
            if Self.kept(view) {
                held[ObjectIdentifier(view)] = Held(view)
            }
            views += view.subviews
        }
        for child in window.childWindows ?? [] {
            watch(child)
        }
    }

    func expectReleased() async throws {
        // A window still alive now shows what it keeps.
        for window in held.values.compactMap({ $0.object as? NSWindow }) {
            watch(window)
        }
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline, held.values.contains(where: { $0.object != nil }) {
            try await Task.sleep(for: .milliseconds(20))
        }
        var alive: [String: Int] = [:]
        for kept in held.values where kept.object != nil {
            alive[kept.name, default: 0] += 1
        }
        let named = alive.sorted { $0.key < $1.key }.map { "\($0.key) × \($0.value)" }
        #expect(alive.isEmpty, "still alive 5 s after the test: \(named.joined(separator: ", "))")
    }
}

// Checks each test once it is over, its suite and locals gone, for what it watched.
nonisolated struct ReleasesWhatItShows: TestTrait, SuiteTrait, TestScoping {
    var isRecursive: Bool { true }

    func scopeProvider(for test: Test, testCase: Test.Case?) -> Self? {
        testCase == nil ? nil : self
    }

    @concurrent func provideScope(
        for test: Test, testCase: Test.Case?, performing function: @concurrent @Sendable () async throws -> Void
    ) async throws {
        let releases = await Releases()
        try await ReleasesScope.$current.withValue(releases) {
            try await function()
        }
        try await releases.expectReleased()
    }
}

extension Trait where Self == ReleasesWhatItShows {
    static var releasesWhatItShows: Self { Self() }
}

// ⌘P under sheets the session doesn't know of: the New Thread form's question (its view's own
// state) and a link's confirmation (AppKit's). The test host can't bind PinsCommands to a
// session, so a main-menu item asks PinsCommands' own check and action.
@MainActor
struct PinsShortcutUnderSheetsTests {
    final class PinsItem: NSObject, NSMenuItemValidation {
        let session: SessionModel

        init(session: SessionModel) {
            self.session = session
        }

        func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
            PinsCommands.enabled(session)
        }

        @objc func toggle(_ sender: Any?) {
            PinsCommands.toggle(session)
        }
    }

    // The host's own Show Pinned Messages, disabled without a session, would take ⌘P first. Its
    // activation policy stays accessory: going back to it from regular makes an active app resign.
    final class Shortcut {
        let item: PinsItem
        private let menu: NSMenu
        private let own: NSMenuItem
        private let holder = NSMenuItem(title: "Pins", action: nil, keyEquivalent: "")
        // Resigning takes the key from other suites' windows, so an app that was active stays so.
        private let wasActive: Bool

        init(session: SessionModel) throws {
            wasActive = NSApp.isActive
            item = PinsItem(session: session)
            menu = try #require(NSApp.mainMenu)
            own = try #require(
                menu.items.compactMap(\.submenu).flatMap(\.items).first { $0.title == "Show Pinned Messages" })
            let toggle = NSMenuItem(title: "Pins", action: #selector(PinsItem.toggle(_:)), keyEquivalent: "p")
            toggle.target = item
            holder.submenu = NSMenu(title: "Pins")
            holder.submenu?.addItem(toggle)
            menu.insertItem(holder, at: 1)
            own.keyEquivalent = ""
        }

        func restore() {
            own.keyEquivalent = "p"
            menu.removeItem(holder)
            if !wasActive {
                NSApp.deactivate()
            }
        }
    }

    let fake = FakeBrowserStore()
    let session: SessionModel
    let view: ShownView

    init() {
        fake.lines = true
        fake.pinsLines = true
        fake.creation = ThreadCreation(public: true, private: true)
        session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        // The app's key, which ⌘P goes to; another suite's window taking it closes no popout here.
        view = ShownView(
            SessionScreen(session: session, splitWidth: SplitWidth())
                .environment(
                    \.windowFocus,
                    WindowFocus(keyWindow: { nil }, notifications: NotificationCenter())),
            size: NSSize(width: 1100, height: 700))
    }

    func activate() async throws {
        NSApp.activate(ignoringOtherApps: true)
        for _ in 0..<40 where !NSApp.isActive {
            try await Task.sleep(for: .milliseconds(50))
        }
        view.window.makeKeyAndOrderFront(nil)
        try await view.waitUntil("the window key") { NSApp.keyWindow === view.window }
    }

    func commandP() throws -> NSEvent {
        let window = try #require(NSApp.keyWindow)
        return try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: .command,
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, characters: "p", charactersIgnoringModifiers: "p", isARepeat: false,
                keyCode: 35))
    }

    // The form's ✕, in the split's card at the window's right.
    func formsCross() -> NSRect? {
        let size = HeaderIconButton.size
        return view.hands()
            .filter { $0.width == size && $0.height == size && $0.minX > view.window.frame.width / 2 }
            .max { $0.maxX < $1.maxX }
    }

    // A name typed, then the ✕: the question is a sheet on the session's window.
    func askToCloseTheForm() async throws -> NSWindow {
        session.openThreadForm(in: FakeBrowserStore.parent, location: .threadBrowserToolbar)
        session.threadForm?.name = "kept"
        try await view.waitUntil("the form's ✕") { formsCross() != nil }
        let cross = try #require(formsCross())
        try await view.click(at: NSPoint(x: cross.midX, y: cross.midY)) { view.window.attachedSheet != nil }
        let sheet = try #require(view.window.attachedSheet)
        try await view.waitUntil("the question key") { NSApp.keyWindow === sheet }
        return sheet
    }

    static func buttons(in view: NSView) -> [NSButton] {
        ((view as? NSButton).map { [$0] } ?? []) + view.subviews.flatMap { buttons(in: $0) }
    }

    func press(_ title: String, in sheet: NSWindow) throws {
        let all = Self.buttons(in: try #require(sheet.contentView))
        try #require(all.first { $0.title == title }, "\(all.map(\.title))").performClick(nil)
    }

    @Test(.tags(.onScreen), .enabled(if: TestWindow.screenTests))
    func commandPLeavesThePopoutShutUnderTheFormsQuestionAndALinksConfirmation() async throws {
        let shortcut = try Shortcut(session: session)
        defer { shortcut.restore() }
        try await activate()
        NSApp.sendEvent(try commandP())
        #expect(session.pins != nil, "the shortcut, nothing over the window")
        try await view.waitUntil("the popout key") { NSApp.keyWindow is ContainerPanel }
        NSApp.sendEvent(try commandP())
        #expect(session.pins == nil, "⌘P closes the popout from its own key panel")
        try await view.waitUntil("the popout shut") { NSApp.keyWindow === view.window }

        let question = try await askToCloseTheForm()
        NSApp.sendEvent(try commandP())
        #expect(session.pins == nil, "under the New Thread form's question")
        #expect(view.window.attachedSheet === question)
        session.closePins()
        try press("Back to editing", in: question)
        try await view.waitUntil("the question answered") { view.window.attachedSheet == nil }

        let back = LinkConfirmation.ask(try #require(URL(string: "https://example.com/a")), in: view.window) { _ in }
        try await view.waitUntil("the confirmation") { view.window.attachedSheet != nil }
        let confirmation = try #require(view.window.attachedSheet)
        try await view.waitUntil("the confirmation key") { NSApp.keyWindow === confirmation }
        NSApp.sendEvent(try commandP())
        #expect(session.pins == nil, "under a link's confirmation")
        session.closePins()
        back()
        try await view.waitUntil("the confirmation gone") { view.window.attachedSheet == nil }
        session.close()
        view.close()
    }
}

@MainActor
struct PinsCommandsTests {
    @Test
    func enabledRequiresASessionWithAnUnblockedPinsChannelAndNoModal() async throws {
        #expect(!PinsCommands.enabled(nil))

        var forumFakes = ForumFakes()
        let forumSession = forumFakes.session()
        forumSession.open(channel: ForumFakes.forum)
        #expect(forumSession.pinsChannel == nil)
        #expect(!PinsCommands.enabled(forumSession))

        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        let session = fake.session()
        defer { session.close() }

        session.open(channel: FakeBrowserStore.parent)
        #expect(session.pinsChannel == FakeBrowserStore.parent)
        #expect(!session.pinsDisabled)
        #expect(!session.showsModal)
        #expect(PinsCommands.enabled(session))

        session.togglePins()
        let pins = try #require(session.pins)
        await pins.open()
        let first = try #require(pins.rows.first)
        pins.unpin(first, shift: false)
        #expect(session.showsModal)
        #expect(!PinsCommands.enabled(session))
        session.answerPinQuestion(false)
        #expect(!session.showsModal)
        #expect(PinsCommands.enabled(session))

        let gatedFake = FakeBrowserStore()
        gatedFake.ageGated = true
        let gatedSession = gatedFake.session()
        defer { gatedSession.close() }
        gatedSession.open(channel: FakeBrowserStore.parent)
        #expect(gatedSession.pinsChannel == FakeBrowserStore.parent)
        #expect(gatedSession.pinsDisabled)
        #expect(!PinsCommands.enabled(gatedSession))
    }

    @Test
    func enabledAndToggleAreBlockedWhileMediaViewerIsOpen() throws {
        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        let session = fake.session()
        defer { session.close() }
        session.open(channel: FakeBrowserStore.parent)
        let list = try #require(session.messages)
        #expect(PinsCommands.enabled(session))

        let window = TestWindow.hide(
            ViewerTests.KeyWindow(
                contentRect: NSRect(x: 0, y: 0, width: 640, height: 480), styleMask: [.titled],
                backing: .buffered, defer: false))
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        window.contentView = NSView()
        let viewer = MediaViewer()
        viewer.reducesMotion = { true }
        viewer.focus = WindowFocus(makeKey: { _ in }, notifications: NotificationCenter())
        viewer.onOpenChange = { open in list.setMediaViewerOpen(open) }
        defer {
            viewer.close()
            window.close()
        }
        let item = ViewerModel.Item(
            AkariFFI.Attachment(
                id: AttachmentId(rawValue: 1), filename: "a.png", title: nil, description: nil,
                contentType: nil, size: 100, kind: .image, width: 100, height: 100,
                placeholder: nil, spoiler: false, animated: false,
                key: .attachment(
                    channelId: FakeBrowserStore.parent, messageId: MessageId(rawValue: 1),
                    attachmentId: AttachmentId(rawValue: 1)),
                display: .media, cover: nil))
        let model = try #require(
            ViewerModel(
                items: [item], index: 0, author: author(2, "Ray"), authorName: "Ray",
                timestamp: Date(), hidesDownloads: false, account: ViewerAccount()))

        viewer.open(model, in: window, images: nil)
        #expect(session.showsModal)
        #expect(!PinsCommands.enabled(session))
        PinsCommands.toggle(session)
        #expect(session.pins == nil)

        viewer.close()
        #expect(!session.showsModal)
        #expect(PinsCommands.enabled(session))
    }

    @Test
    func tableControllerBridgeForwardsMediaViewerOpenAndBlocksPins() throws {
        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        let session = fake.session()
        defer { session.close() }
        session.open(channel: FakeBrowserStore.parent)
        let list = try #require(session.messages)

        let controller = MessageTableController(onScreen: { _ in false })
        let bridge = MessageListBridge(
            messages: list, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in },
            markServerRead: {})
        controller.actions = bridge

        let window = TestWindow.hide(
            ViewerTests.KeyWindow(
                contentRect: NSRect(x: 0, y: 0, width: 640, height: 480), styleMask: [.titled],
                backing: .buffered, defer: false))
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        window.contentView = NSView()
        controller.viewer.reducesMotion = { true }
        controller.viewer.focus = WindowFocus(makeKey: { _ in }, notifications: NotificationCenter())
        defer {
            controller.viewer.close()
            window.close()
        }
        let item = ViewerModel.Item(
            AkariFFI.Attachment(
                id: AttachmentId(rawValue: 1), filename: "a.png", title: nil, description: nil,
                contentType: nil, size: 100, kind: .image, width: 100, height: 100,
                placeholder: nil, spoiler: false, animated: false,
                key: .attachment(
                    channelId: FakeBrowserStore.parent, messageId: MessageId(rawValue: 1),
                    attachmentId: AttachmentId(rawValue: 1)),
                display: .media, cover: nil))
        let model = try #require(
            ViewerModel(
                items: [item], index: 0, author: author(2, "Ray"), authorName: "Ray",
                timestamp: Date(), hidesDownloads: false, account: ViewerAccount()))

        controller.viewer.open(model, in: window, images: nil)
        #expect(list.mediaViewerOpen)
        #expect(session.showsModal)
        #expect(!PinsCommands.enabled(session))
        PinsCommands.toggle(session)
        #expect(session.pins == nil)

        controller.viewer.close()
        #expect(!list.mediaViewerOpen)
        #expect(!session.showsModal)
        #expect(PinsCommands.enabled(session))
        withExtendedLifetime(bridge) {}
    }

    @Test
    func toggleIgnoresViewerKeyWindowEvenWhenSessionFlagIsClear() throws {
        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        let session = fake.session()
        defer { session.close() }
        session.open(channel: FakeBrowserStore.parent)
        let list = try #require(session.messages)
        #expect(!list.mediaViewerOpen)
        #expect(!session.showsModal)

        let item = ViewerModel.Item(
            AkariFFI.Attachment(
                id: AttachmentId(rawValue: 1), filename: "a.png", title: nil, description: nil,
                contentType: nil, size: 100, kind: .image, width: 100, height: 100,
                placeholder: nil, spoiler: false, animated: false,
                key: .attachment(
                    channelId: FakeBrowserStore.parent, messageId: MessageId(rawValue: 1),
                    attachmentId: AttachmentId(rawValue: 1)),
                display: .media, cover: nil))
        let model = try #require(
            ViewerModel(
                items: [item], index: 0, author: author(2, "Ray"), authorName: "Ray",
                timestamp: Date(), hidesDownloads: false, account: ViewerAccount()))
        let viewerActions = ViewerActions(
            model: model, pasteboard: .general, openURL: { _ in },
            chooseSaveURL: { _ in nil }, onFailure: { _ in })
        let viewerView = ViewerView(
            model: model, images: nil, placeholders: nil, actions: viewerActions)
        let viewerWindow = TestWindow.make(size: NSSize(width: 640, height: 480), style: [.borderless])
        viewerWindow.contentView = viewerView
        defer { viewerWindow.close() }

        PinsCommands.toggle(session, keyWindow: { viewerWindow })
        #expect(session.pins == nil)

        PinsCommands.toggle(session, keyWindow: { nil })
        #expect(session.pins != nil)
    }

    @Test
    func threadCommandsRespectModalsSheetsAndViewerKeyWindow() throws {
        #expect(!ThreadCommands.enabled(nil))

        let fake = FakeBrowserStore()
        fake.lines = true
        fake.pins = 1
        fake.creation = ThreadCreation(public: true, private: true)
        let session = fake.session()
        defer { session.close() }
        session.open(channel: FakeBrowserStore.parent)
        #expect(session.canCreateThreadHere)
        #expect(!session.showsModal)
        #expect(ThreadCommands.enabled(session))

        session.openThreadBrowser(of: FakeBrowserStore.parent, as: .modal)
        #expect(session.showsModal)
        #expect(!ThreadCommands.enabled(session))
        ThreadCommands.create(session, keyWindow: { nil })
        #expect(session.threadForm == nil)
        session.closeThreadBrowser()
        #expect(ThreadCommands.enabled(session))

        let item = ViewerModel.Item(
            AkariFFI.Attachment(
                id: AttachmentId(rawValue: 1), filename: "a.png", title: nil, description: nil,
                contentType: nil, size: 100, kind: .image, width: 100, height: 100,
                placeholder: nil, spoiler: false, animated: false,
                key: .attachment(
                    channelId: FakeBrowserStore.parent, messageId: MessageId(rawValue: 1),
                    attachmentId: AttachmentId(rawValue: 1)),
                display: .media, cover: nil))
        let model = try #require(
            ViewerModel(
                items: [item], index: 0, author: author(2, "Ray"), authorName: "Ray",
                timestamp: Date(), hidesDownloads: false, account: ViewerAccount()))
        let viewerActions = ViewerActions(
            model: model, pasteboard: .general, openURL: { _ in },
            chooseSaveURL: { _ in nil }, onFailure: { _ in })
        let viewerView = ViewerView(
            model: model, images: nil, placeholders: nil, actions: viewerActions)
        let viewerWindow = TestWindow.make(size: NSSize(width: 640, height: 480), style: [.borderless])
        viewerWindow.contentView = viewerView
        defer { viewerWindow.close() }

        ThreadCommands.create(session, keyWindow: { viewerWindow })
        #expect(session.threadForm == nil)

        ThreadCommands.create(session, keyWindow: { nil })
        #expect(session.threadForm?.parentId == FakeBrowserStore.parent)
    }
}
