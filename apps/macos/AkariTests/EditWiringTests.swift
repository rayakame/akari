import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// The app's own wiring of an edit, past the models and the table: Up arrow in the composer, the
// list's state, and the bridge between the table's editor and `EditModel`.
@MainActor
struct EditWiringTests {
    let screens = SessionScreenTests()
    let account = FormattedAccount(contents: ["test"])
    let channel = FormattedStore.channelIds[0]

    init() {
        account.formattedStore.editable.withLock { $0 = true }
    }

    func bridge(_ session: SessionModel) throws -> (MessageListBridge, MessageListModel) {
        let messages = try #require(session.messages)
        let bridge = MessageListBridge(
            messages: messages, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in }, markServerRead: {},
            messageActions: session.messageActions(for: messages) { _ in })
        return (bridge, messages)
    }

    @Test
    func upArrowInTheComposerOpensTheEditorInTheNewestRowWithItsText() async throws {
        let session = screens.formattedSession(account)
        let host = NSHostingView(rootView: SessionScreen(session: session))
        let window = screens.shownWindow(host)
        defer { screens.close(window, session) }
        let newest = account.formattedStore.newest(of: channel)
        let table = try await screens.shown(newest, in: host)
        let controller = try #require(table.delegate as? MessageTableController)
        let composer = try #require(descendantViews(ComposerTextView.self, in: host).first)
        let list = try #require(session.messages)

        composer.doCommand(by: #selector(NSResponder.moveUp(_:)))

        #expect(list.editor.editing?.messageId == newest)
        try await screens.waitUntil(host) { controller.editor.superview != nil }
        let index = try #require(controller.timeline.items.firstIndex { $0.id == .message(newest) })
        let cell = try #require(table.view(atColumn: 0, row: index, makeIfNecessary: false) as? MessageCell)
        #expect(cell.editor === controller.editor)
        #expect(controller.editor.textView.string == list.rows.last?.shown.content)
        session.close()
    }

    // A table held past the top still shows the edit it had; typing, Return and Escape there
    // reach no other edit.
    @Test
    func theBridgeTakesTextReturnAndEscapeOnlyForTheEditItIsCurrent() throws {
        let session = screens.formattedSession(account)
        let (bridge, messages) = try bridge(session)
        let (first, second) = (try #require(messages.rows.first), try #require(messages.rows.last))
        try #require(first.id != second.id)
        messages.editor.start(first)
        let old = try #require(messages.editor.editing)
        messages.editor.cancel()
        messages.editor.start(second)

        bridge.editChanged("typed in the old one", in: old)
        bridge.saveEdit(old)
        bridge.cancelEdit(old)

        #expect(messages.editor.text == second.shown.content)
        #expect(messages.editor.editing?.messageId == second.message.id, "neither saved nor cancelled")
        session.close()
    }

    @Test
    func theBridgeCarriesTheEditorsTextCounterSaveCancelAndFocus() async throws {
        let session = screens.formattedSession(account)
        let (bridge, messages) = try bridge(session)
        let row = try #require(messages.rows.last)
        messages.editor.start(row)

        #expect(bridge.editText() == row.shown.content)
        let edit = try #require(messages.editor.editing)
        bridge.editChanged("changed", in: edit)
        #expect(messages.editor.text == "changed")
        #expect(bridge.editRemaining() == nil)
        bridge.editChanged(String(repeating: "a", count: 1850), in: edit)
        #expect(bridge.editRemaining() == 150)
        bridge.editFocused(true)
        #expect(messages.editor.editorFocused)

        bridge.editChanged("changed", in: edit)
        bridge.saveEdit(edit)
        #expect(messages.editor.editing == nil)
        try await screens.waitUntil(NSView()) { !account.editCalls.withLock { $0 }.isEmpty }
        #expect(account.editCalls.withLock { $0 } == ["edit \(row.message.id.rawValue): changed"])

        messages.editor.start(row)
        bridge.cancelEdit(try #require(messages.editor.editing))
        #expect(messages.editor.editing == nil)
        session.close()
    }

    @Test
    func theBarsDeleteAsksWithoutTheTipAndTheMenusWithIt() throws {
        let session = screens.formattedSession(account)
        let (bridge, messages) = try bridge(session)
        let row = try #require(messages.rows.last)

        bridge.perform(.delete, on: row, shift: false, from: .bar)
        #expect(session.deleteQuestion?.showsTip == false)
        session.answerDeleteQuestion(false)

        bridge.perform(.delete, on: row, shift: false, from: .menu)
        #expect(session.deleteQuestion?.showsTip == true)
        session.close()
    }
}

// Escape in a list of its own (no session's Escape behind it): an open edit takes the key.
@MainActor
struct EditEscapeBridgeTests {
    let list = MessageTableTests()
    let account = FormattedAccount(contents: ["test"])

    @Test
    func anOpenEditTakesEscapeAndNothingScrolls() async throws {
        account.formattedStore.editable.withLock { $0 = true }
        account.formattedStore.add(60, to: FormattedStore.channelIds[0])
        let session = SessionScreenTests().formattedSession(account)
        let messages = try #require(session.messages)
        let bridge = MessageListBridge(
            messages: messages, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in }, markServerRead: {})
        bridge.link.controller = list.controller
        list.controller.actions = bridge
        list.show(MessageTableState(rows: messages.rows))
        list.scroll(toRowOf: messages.rows[20].message.id.rawValue)
        let origin = list.clip.bounds.origin
        try #require(!list.controller.isPinnedToBottom)
        messages.editor.start(messages.rows[20])

        bridge.escape()
        try await SessionScreenTests().waitUntil(list.table) { messages.editor.editing == nil }

        #expect(list.clip.bounds.origin == origin, "the list stays where it is read")
        #expect(account.markedRead.withLock { $0 }.isEmpty)
        session.close()
    }

    // The key found nothing open: an edit that opens before the list's turn isn't its to end.
    @Test
    func anEscapeThatFoundNothingOpenLeavesAnEditThatOpensBeforeItsTurn() async throws {
        account.formattedStore.editable.withLock { $0 = true }
        let session = SessionScreenTests().formattedSession(account)
        let messages = try #require(session.messages)
        let bridge = MessageListBridge(
            messages: messages, link: MessageTableLink(),
            links: LinkFollower(trusted: session.trustedLinks()), go: { _ in }, markServerRead: {})
        let row = try #require(messages.rows.last)

        bridge.escape()
        messages.editor.start(row)
        try await SessionScreenTests().waitUntil(NSView()) {
            messages.editor.editing == nil || !account.markedRead.withLock { $0 }.isEmpty
        }

        #expect(messages.editor.editing?.messageId == row.message.id)
        #expect(account.markedRead.withLock { $0 } == [messages.channelId])
        session.close()
    }
}

// The delete question's window as the session shows it: over the dimmed session, Delete and
// Return delete, and no way of closing it does.
@MainActor
struct DeleteQuestionWindowTests {
    // What would bring Akari forward, counted: the test's app stays where it is.
    final class Activations {
        var count = 0
    }

    // The key is where the app last put it, as in a run whose app is active.
    final class Keys {
        var made: [NSWindow] = []
    }

    let account = FormattedAccount(contents: ["test"])
    let session: SessionModel
    let activations: Activations
    let keys: Keys
    let notifications = NotificationCenter()
    let view: ShownView

    init() {
        account.formattedStore.editable.withLock { $0 = true }
        session = SessionScreenTests().formattedSession(account)
        let activations = Activations()
        self.activations = activations
        let keys = Keys()
        self.keys = keys
        let focus = WindowFocus(
            makeKey: { window in
                keys.made.append(window)
                window.makeKey()
            },
            keyWindow: { keys.made.last }, activate: { activations.count += 1 },
            notifications: notifications)
        view = ShownView(
            SessionScreen(session: session, splitWidth: SplitWidth()).environment(\.windowFocus, focus),
            size: NSSize(width: 1100, height: 700))
    }

    var shield: ShieldWindow? {
        view.window.childWindows?.compactMap { $0 as? ShieldWindow }.first
    }

    var panel: ContainerPanel? {
        shield?.childWindows?.compactMap { $0 as? ContainerPanel }.first
    }

    func ask(_ row: MessageListModel.Row) async throws -> ContainerPanel {
        let list = try #require(session.messages)
        session.messageActions(for: list) { _ in }.perform(.delete, on: row, shift: false, from: .menu)
        try await view.waitUntil("the question") { panel != nil }
        return try #require(panel)
    }

    func rows() throws -> (MessageListModel.Row, MessageListModel.Row) {
        let rows = try #require(session.messages?.rows)
        return (try #require(rows.last), try #require(rows.dropLast().last))
    }

    func returnKey(in panel: NSWindow) throws -> NSEvent {
        try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: panel.windowNumber, context: nil, characters: "\r",
                charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36))
    }

    // Whatever an earlier answer started reaches the account before this delete does.
    func deleteAfterwards(_ row: MessageListModel.Row) async throws {
        let panel = try await ask(row)
        panel.sendEvent(try returnKey(in: panel))
        try await view.waitUntil("the delete") {
            account.editCalls.withLock { $0 }.contains("delete \(row.message.id.rawValue)")
        }
    }

    @Test
    func theQuestionShowsOverTheDimmedSessionAndReturnDeletes() async throws {
        defer {
            session.close()
            view.close()
        }
        let (row, _) = try rows()

        let panel = try await ask(row)
        #expect((shield?.backgroundColor.alphaComponent ?? 0) > 0.5)
        panel.sendEvent(try returnKey(in: panel))

        try await view.waitUntil("the delete") { !account.editCalls.withLock { $0 }.isEmpty }
        #expect(account.editCalls.withLock { $0 } == ["delete \(row.message.id.rawValue)"])
        #expect(session.deleteQuestion == nil)
    }

    @Test
    func cancelDeletesNothing() async throws {
        defer {
            session.close()
            view.close()
        }
        let (row, other) = try rows()
        let panel = try await ask(row)
        let content = try #require(panel.contentView)
        let question = try #require(descendantViews(MessageQuestionView.self, in: content).first)

        question.cancel.click()

        try await view.waitUntil("closed") { session.deleteQuestion == nil && self.panel == nil }
        try await deleteAfterwards(other)
        #expect(account.editCalls.withLock { $0 } == ["delete \(other.message.id.rawValue)"])
    }

    enum Closing: CaseIterable {
        case commandW, pressOutside, miniaturize
    }

    @Test(arguments: Closing.allCases)
    func closingTheWindowAnyWayDeletesNothing(_ closing: Closing) async throws {
        defer {
            session.close()
            view.close()
        }
        let (row, other) = try rows()
        let panel = try await ask(row)

        switch closing {
        case .commandW:
            panel.performClose(nil)
        case .pressOutside:
            try #require(shield).onPress()
        case .miniaturize:
            NotificationCenter.default.post(name: NSWindow.willMiniaturizeNotification, object: view.window)
        }

        try await view.waitUntil("closed") { session.deleteQuestion == nil && self.panel == nil }
        try await deleteAfterwards(other)
        #expect(account.editCalls.withLock { $0 } == ["delete \(other.message.id.rawValue)"])
    }

    // The official window takes no first click: the one that brings it back only activates it.
    @Test
    func thePressThatBringsAkariBackLeavesTheQuestion() async throws {
        defer {
            session.close()
            view.close()
        }
        let (row, _) = try rows()
        let panel = try await ask(row)
        let shield = try #require(self.shield)
        let corner = try #require(shield.contentView).convert(NSPoint(x: 20, y: 20), to: nil)
        func press() throws {
            shield.sendEvent(
                try #require(
                    NSEvent.mouseEvent(
                        with: .leftMouseDown, location: corner, modifierFlags: [], timestamp: 0,
                        windowNumber: shield.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                        pressure: 1)))
        }

        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)
        try press()

        try #require(session.deleteQuestion != nil, "the press only brought Akari back")
        #expect(self.panel === panel)
        #expect(activations.count == 1)
        notifications.post(name: NSApplication.didBecomeActiveNotification, object: NSApp)
        try press()
        try await view.waitUntil("closed") { session.deleteQuestion == nil && self.panel == nil }
        #expect(account.editCalls.withLock { $0 }.isEmpty, "a press outside deletes nothing")
        #expect(activations.count == 1)
    }

    // As while another app is active; a key panel would close here.
    @Test
    func theQuestionStaysWhenAnotherWindowOfAkariTakesTheKey() async throws {
        defer {
            session.close()
            view.close()
        }
        let (row, _) = try rows()
        let panel = try await ask(row)
        #expect(keys.made.last === panel)
        let other = TestWindow.make(size: NSSize(width: 400, height: 300))
        defer { other.close() }

        keys.made.append(other)
        notifications.post(name: NSWindow.didBecomeKeyNotification, object: other)
        // A key panel looks at the key a main queue turn after the notification.
        await nextMainTurns(1)

        #expect(session.deleteQuestion != nil)
        #expect(self.panel === panel && panel.isVisible)
        #expect(account.editCalls.withLock { $0 }.isEmpty)
    }
}
