import AkariKit
import AppKit
import Testing

@testable import Akari

// Discord's client highlights the message a jump lands on (its flash component and CSS, canary
// 671549): #5865F2 at 41/255 over the message, faded in over 0.2 s with CSS's ease, held to
// 2 s, faded out over 0.6 s; with reduced motion on and off at once.
@MainActor
struct JumpFlashTests {
    final class Clock {
        var now = berlinTime(2026, 10, 10, 15, 0)
    }

    let clock = Clock()
    let list: MessageTableTests

    init() {
        list = MessageTableTests(
            onScreen: MessageTableController.isOnScreen, now: { [clock] in clock.now },
            notifications: NotificationCenter())
        list.window.appearance = NSAppearance(named: .darkAqua)
        list.controller.reducesMotion = { false }
    }

    func jump(to raw: UInt64, _ number: Int) -> MessageListModel.MessageJump {
        MessageListModel.MessageJump(messageId: MessageId(rawValue: raw), number: number)
    }

    func flash(of raw: UInt64) throws -> CAAnimation? {
        try #require(try list.cell(of: raw) as? MessageCell).flashAnimation
    }

    func jumped(to raw: UInt64, rows: [MessageListModel.Row]? = nil) {
        let rows = rows ?? list.page
        list.show(MessageTableState(rows: rows))
        list.show(MessageTableState(rows: rows, messageJump: jump(to: raw, 1)))
    }

    @Test
    func aJumpFlashesTheMessageItLandsOn() throws {
        jumped(to: 120)

        let fade = try #require(try flash(of: 120) as? CAKeyframeAnimation)
        #expect(fade.keyPath == "opacity")
        #expect(fade.duration == 2.6)
        #expect(fade.values as? [Double] == [0, 1, 1, 0])
        #expect(fade.keyTimes?.map(\.doubleValue) == [0, 0.2 / 2.6, 2 / 2.6, 1])
        let ease = fade.timingFunctions?.map { function in
            (0..<4).map { index in
                var point: [Float] = [0, 0]
                function.getControlPoint(at: index, values: &point)
                return point
            }
        }
        // CSS's ease is cubic-bezier(0.25, 0.1, 0.25, 1).
        #expect(ease?.first == [[0, 0], [0.25, 0.1], [0.25, 1], [1, 1]])
        #expect(ease?.last == ease?.first)
        #expect(try flash(of: 121) == nil)
    }

    // The same in both themes.
    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func theFlashIsDiscordsBlurpleOverTheMessagesBox(appearance: NSAppearance.Name) throws {
        list.window.appearance = NSAppearance(named: appearance)
        jumped(to: 120)
        let cell = try #require(try list.cell(of: 120) as? MessageCell)

        let color = try #require(cell.flashLayer.backgroundColor.flatMap(NSColor.init(cgColor:)))
        let srgb = try #require(color.usingColorSpace(.sRGB))
        #expect(abs(srgb.redComponent * 255 - 88) < 0.5)
        #expect(abs(srgb.greenComponent * 255 - 101) < 0.5)
        #expect(abs(srgb.blueComponent * 255 - 242) < 0.5)
        #expect(abs(srgb.alphaComponent * 255 - 41) < 0.5)
        #expect(cell.flashFrame == cell.box, "\(cell.flashFrame) \(cell.box)")
        #expect(cell.flashLayer.cornerRadius == 4)
        #expect(cell.flashLayer.maskedCorners == [.layerMaxXMinYCorner, .layerMaxXMaxYCorner])
    }

    // A legacy scroller's gutter can come and go without resizing the cell (CI's Macs).
    @Test
    func theFlashFollowsALegacyScrollersGutter() throws {
        list.controller.scrollView.scrollerStyle = .legacy
        list.notifications.post(
            name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)

        jumped(to: 120)

        let cell = try #require(try list.cell(of: 120) as? MessageCell)
        #expect(cell.flashFrame == cell.box, "\(cell.flashFrame) \(cell.box)")
    }

    @Test
    func withReducedMotionItComesAndGoesAtOnce() throws {
        list.controller.reducesMotion = { true }

        jumped(to: 120)

        let hold = try #require(try flash(of: 120) as? CABasicAnimation)
        #expect(hold.fromValue as? Double == 1)
        #expect(hold.toValue as? Double == 1)
        #expect(hold.duration == 2)
    }

    // Discord flashes only the message itself.
    @Test
    func aJumpToAGoneMessageFlashesNothing() throws {
        jumped(to: 120, rows: list.page.filter { $0.id.rawValue != 120 })

        #expect(try flash(of: 121) == nil)
    }

    @Test
    func theUnreadBarsJumpDoesntFlash() throws {
        let line = MessageId(rawValue: 150)
        list.show(MessageTableState(rows: list.page, newMessages: line))
        list.show(MessageTableState(rows: list.page, newMessages: line, unreadJumps: 1))

        #expect(try flash(of: 150) == nil)
    }

    // A cell shown again mid-flash carries on, through the fade out too; one shown for another
    // message, or after the 2.6 s, doesn't.
    @Test
    func aCellShownAgainKeepsOnlyAFlashStillRunning() throws {
        jumped(to: 120)
        let cell = try #require(try list.cell(of: 120) as? MessageCell)

        cell.flash(elapsed: nil, reducesMotion: false)
        #expect(cell.flashAnimation == nil)
        clock.now += 1
        let before = cell.flashLayer.convertTime(CACurrentMediaTime(), from: nil)
        list.show(MessageTableState(rows: list.page + [row(201, at: list.noon)], messageJump: jump(to: 120, 1)))
        list.table.reloadData(forRowIndexes: [list.index(of: 120)], columnIndexes: [0])
        let shown = try #require(try list.cell(of: 120) as? MessageCell)
        let begin = try #require(shown.flashAnimation).beginTime
        let after = shown.flashLayer.convertTime(CACurrentMediaTime(), from: nil)
        #expect((before - 1...after - 1).contains(begin), "it carries on 1 s in")

        clock.now += 1.3
        list.table.reloadData(forRowIndexes: [list.index(of: 120)], columnIndexes: [0])
        #expect(try flash(of: 120) != nil, "2.3 s in it is fading out")

        clock.now += 0.4
        list.table.reloadData(forRowIndexes: [list.index(of: 120)], columnIndexes: [0])
        #expect(try flash(of: 120) == nil)
        #expect(try #require(try list.cell(of: 120) as? MessageCell).flashOverlayAnimation == nil)
    }

    // Discord has one flash at a time.
    @Test
    func aSecondJumpEndsTheFirstsFlash() throws {
        jumped(to: 121)

        list.show(MessageTableState(rows: list.page, messageJump: jump(to: 120, 2)))

        #expect(list.visibleRows.contains(list.index(of: 121)))
        #expect(try flash(of: 121) == nil)
        #expect(try flash(of: 120) != nil)
    }

    @Test
    func aCellReusedForAnotherRowCarriesNoFlash() throws {
        jumped(to: 120)

        list.scroll(toRowOf: 195)

        let flashing = list.visibleRows.filter { row in
            (list.table.view(atColumn: 0, row: row, makeIfNecessary: false) as? MessageCell)?
                .flashAnimation != nil
        }
        #expect(flashing.isEmpty)
    }

    @Test
    func jumpingAgainRestartsTheFlash() throws {
        jumped(to: 120)
        clock.now += 3

        list.show(MessageTableState(rows: list.page, messageJump: jump(to: 120, 2)))

        #expect(try flash(of: 120) != nil)
    }

    @Test
    func aJumpToAReplyableNoticeFlashesAndReloadsAndClearsIt() throws {
        var rows = list.page
        let targetIndex = try #require(rows.firstIndex { $0.id.rawValue == 120 })
        rows[targetIndex] = row(120, by: author(4, "Kim"), at: list.noon, kind: .userJoin)
        jumped(to: 120, rows: rows)

        let cell = try #require(try list.cell(of: 120) as? NoticeCell)
        #expect(cell.flashAnimation != nil)
        #expect(cell.flashOverlayAnimation != nil)
        #expect(cell.flashFrame == cell.box)
        #expect(cell.flashBar.frame == NSRect(x: 0, y: 0, width: 2, height: cell.box.height))
        #expect(cell.subviews.count >= 4)
        #expect(cell.subviews[0].hitTest(NSPoint(x: 10, y: 10)) == nil)
        #expect(cell.subviews[1].hitTest(NSPoint(x: 10, y: 10)) == nil)

        cell.flash(elapsed: nil, reducesMotion: false)
        clock.now += 1
        list.table.reloadData(forRowIndexes: [list.index(of: 120)], columnIndexes: [0])
        let reloaded = try #require(try list.cell(of: 120) as? NoticeCell)
        #expect(reloaded.flashAnimation != nil)
        #expect(reloaded.flashOverlayAnimation != nil)

        list.show(MessageTableState(rows: rows, messageJump: jump(to: 121, 2)))
        #expect(try #require(try list.cell(of: 120) as? NoticeCell).flashAnimation == nil)
        #expect(try flash(of: 121) != nil)

        list.show(MessageTableState(rows: rows, messageJump: jump(to: 120, 3)))
        #expect(try flash(of: 121) == nil)
        #expect(try #require(try list.cell(of: 120) as? NoticeCell).flashAnimation != nil)

        var manyNotices = rows
        let otherIndex = try #require(manyNotices.firstIndex { $0.id.rawValue == 195 })
        manyNotices[otherIndex] = row(195, by: author(4, "Kim"), at: list.noon + 900, kind: .userJoin)
        list.show(MessageTableState(rows: manyNotices, messageJump: jump(to: 120, 3)))
        list.scroll(toRowOf: 195)
        let flashing = list.visibleRows.filter { row in
            (list.table.view(atColumn: 0, row: row, makeIfNecessary: false) as? NoticeCell)?
                .flashAnimation != nil
        }
        #expect(flashing.isEmpty)
    }
}
