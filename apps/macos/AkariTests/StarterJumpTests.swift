import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// A thread's starter row draws the message the thread started from; its one control is "Jump",
// to that message where it lives (the official client's, module 875282).
@MainActor
struct StarterJumpTests {
    let list = BarList()
    let ray = author(2, "Ray")

    // The thread's first message, then Ray's reply a minute later; no row has a hover bar.
    func show(_ starter: MessageListModel.Row.Starter) {
        let first = row(31, by: ray, at: list.noon, kind: .threadStarterMessage, content: "")
        list.show(
            [
                MessageListModel.Row(id: first.id, message: first.message, starter: starter),
                row(32, by: ray, at: list.noon + 60, content: "hhh"),
            ], bars: false)
    }

    func original() -> Message {
        row(20, by: ray, at: list.noon - 600, content: "the original").message
    }

    func shownJumps() -> [StarterJumpButton] {
        func jumps(in view: NSView) -> [StarterJumpButton] {
            ((view as? StarterJumpButton).map { [$0] } ?? []) + view.subviews.flatMap { jumps(in: $0) }
        }
        return jumps(in: list.table).filter { !$0.isHiddenOrHasHiddenAncestor }
    }

    func label(_ text: String, in view: NSView) -> NSTextField? {
        if let field = view as? NSTextField, field.stringValue == text {
            return field
        }
        return view.subviews.lazy.compactMap { self.label(text, in: $0) }.first
    }

    func center(of view: NSView) -> NSPoint {
        view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
    }

    @Test
    func aLoadedStarterRowShowsJumpWhileThePointerIsOnIt() throws {
        show(.loaded(original()))
        #expect(shownJumps().isEmpty)

        try list.hover(31)

        let cell = try #require(try list.cell(of: 31) as? MessageCell)
        let jump = try #require(shownJumps().first)
        #expect(shownJumps().count == 1)
        #expect(jump.superview === cell)
        #expect(jump.attributedTitle.string == "Jump")
        // Where the hover bar's right edge is on other rows, on the name's line.
        let name = try #require(label("Ray", in: cell))
        let line = name.convert(name.bounds, to: cell)
        #expect(abs(jump.frame.maxX - (cell.box.maxX - MessageHoverBar.trailing)) <= 0.5)
        #expect(abs(jump.frame.midY - line.midY) <= 0.5)
        #expect(cell.box.contains(jump.frame))

        try list.hover(32)
        #expect(shownJumps().isEmpty, "another row hovered")

        try list.hover(31)
        #expect(shownJumps() == [jump])

        list.pointer.location = nil
        list.controller.pointerMoved()
        #expect(shownJumps().isEmpty, "the pointer gone")
    }

    // The official client draws a starter it can't load as a header and a system line, nothing
    // to offer; one being fetched has no row; the thread's other messages have no Jump.
    @Test
    func aStarterWhoseOriginalIsntLoadedOffersNoJump() throws {
        show(.unavailable)
        #expect(try list.cell(of: 31) is NoticeCell)
        try list.hover(31)
        #expect(shownJumps().isEmpty, "the line that it couldn't be loaded")

        show(.loading)
        #expect(list.index(of: 31) == -1)
        try list.hover(32)
        #expect(shownJumps().isEmpty, "while it's fetched")

        show(.loaded(original()))
        try list.hover(32)
        #expect(shownJumps().isEmpty, "the thread's other messages")
    }

    // docs/ui/cursors.md: the list's tracking shows the hand over what clicks; the Jump sets no
    // cursor and tracks no pointer itself, and the row beside it keeps the arrow.
    @Test
    func theListShowsThePointingHandOverJump() throws {
        show(.loaded(original()))
        try list.hover(31)
        let jump = try #require(shownJumps().first)
        let point = center(of: jump)
        let beside = NSPoint(x: point.x - jump.bounds.width, y: point.y)

        #expect(list.controller.cursor(at: point) == .pointingHand)
        #expect(list.controller.cursor(at: beside) == .arrow)
        #expect(jump.trackingAreas.isEmpty)

        NSCursor.arrow.set()
        list.pointer.location = point
        list.controller.pointerMoved()
        #expect(NSCursor.current == .pointingHand)
        #expect(jump.isHovered)

        list.pointer.location = beside
        list.controller.pointerMoved()
        #expect(NSCursor.current == .arrow)
        #expect(!jump.isHovered)
        #expect(!jump.isHidden, "still on its row")
    }

    @Test
    func aClickOnJumpAsksForTheOriginalOfItsRow() throws {
        show(.loaded(original()))
        try list.hover(31)
        list.actions.calls = []

        try #require(shownJumps().first).performClick(nil)

        #expect(list.actions.calls == ["jump to original of 31"])
    }
}

// Through the app's screen: the thread beside its parent, started from the parent's fifth
// message, far above what the parent's list shows.
@MainActor
struct StarterJumpScreenTests {
    let screens = SessionScreenTests()
    let account = FormattedAccount(contents: ["test"], thread: true)
    let original = MessageId(rawValue: FormattedStore.channelIds[0].rawValue * 1000 + 5)
    let starter = MessageId(rawValue: FormattedStore.threadId.rawValue * 1000 + 1)

    init() {
        account.formattedStore.starter.withLock { $0 = 5 }
    }

    func cell(_ id: MessageId, in table: MessageTableView) throws -> MessageCell {
        let controller = try #require(table.delegate as? MessageTableController)
        let index = try #require(controller.timeline.items.firstIndex { $0.id == .message(id) })
        let cell = try #require(table.view(atColumn: 0, row: index, makeIfNecessary: true) as? MessageCell)
        cell.layoutSubtreeIfNeeded()
        return cell
    }

    func offCenter(_ id: MessageId, in table: MessageTableView) throws -> CGFloat {
        let controller = try #require(table.delegate as? MessageTableController)
        let row = try #require(controller.timeline.items.firstIndex { $0.id == .message(id) })
        let scroll = try #require(table.enclosingScrollView)
        let clip = scroll.contentView
        return table.rect(ofRow: row).midY
            - (clip.bounds.minY + (clip.bounds.height - scroll.contentInsets.bottom) / 2)
    }

    @Test
    func aClickOnJumpLandsOnTheOriginalInTheParentAndFlashesIt() async throws {
        let session = await screens.splitSession(account)
        let host = NSHostingView(rootView: SessionScreen(session: session))
        let window = screens.shownWindow(host)
        defer { window.orderOut(nil) }
        try await screens.waitUntil(host) {
            let tables = screens.tables(in: host)
            return tables.count == 2 && (try? self.cell(starter, in: tables[1])) != nil
        }
        let tables = screens.tables(in: host)
        let (parent, thread) = (tables[0], tables[1])
        let starterCell = try cell(starter, in: thread)
        #expect(starterCell.jump?.isHidden != false, "not hovered")
        #expect(try offCenter(original, in: parent) < -100, "the original is far above")

        starterCell.isHovered = true
        let jump = try #require(starterCell.jump)
        #expect(!jump.isHidden)
        jump.performClick(nil)

        try await screens.waitUntil(host) { abs(try offCenter(original, in: parent)) <= 0.5 }
        #expect(session.messages?.messageJump?.messageId == original)
        #expect(try cell(original, in: parent).flashAnimation != nil)
        #expect(session.split?.channelId == FormattedStore.threadId, "the thread stays beside it")
        #expect(session.split?.messageJump == nil)
    }
}
