import AkariKit
import AppKit
import Testing

@testable import Akari

@MainActor
final class TimeRefreshTests {
    final class Clock {
        var now = berlinTime(2026, 10, 10, 23, 59)
        var calendar = berlin
        var locale = Locale(identifier: "en_US")
    }

    // Timers that fire when the test says so.
    final class Timers {
        struct Entry {
            let date: Date
            let fire: @MainActor () -> Void
            var cancelled = false
        }

        var entries: [Entry] = []
        var active: [Entry] { entries.filter { !$0.cancelled } }

        func schedule(_ date: Date, _ fire: @escaping @MainActor () -> Void) -> () -> Void {
            let index = entries.count
            entries.append(Entry(date: date, fire: fire))
            return { [weak self] in self?.entries[index].cancelled = true }
        }

        func fire() {
            let due = active
            for index in entries.indices {
                entries[index].cancelled = true
            }
            for entry in due {
                entry.fire()
            }
        }
    }

    final class Screen {
        var shows = true
    }

    private struct WrappingKey: Hashable {
        let column: Int
        let dueOffset: Int64
        let fireOffset: Int
        let stillOffset: Int?
        let prefix: String
    }

    private static var cachedRewrapWindowWidth: [NSScroller.Style: Int] = [:]
    private static var cachedWrappingCount: [WrappingKey: Int] = [:]

    let clock = Clock()
    let center = NotificationCenter()
    let timers = Timers()
    let screen = Screen()
    let table = MessageTableTests.CountingTableView()
    let controller: MessageTableController
    let window: NSWindow
    private let windowLifetime: WindowLifetime

    init() {
        controller = MessageTableController(
            tableView: table, calendar: { [clock] in clock.calendar },
            locale: { [clock] in clock.locale }, now: { [clock] in clock.now },
            pointer: { nil }, notifications: center,
            schedule: { [timers] date, fire in timers.schedule(date, fire) },
            onScreen: { [screen] _ in screen.shows })
        controller.liveScrollQuiet = MessageTableTests.noQuietTime
        window = TestWindow.make(size: NSSize(width: 600, height: 400), style: [.titled, .resizable])
        windowLifetime = WindowLifetime(window)
        window.contentView = controller.scrollView
        window.layoutIfNeeded()
    }

    func show(_ rows: [MessageListModel.Row]) {
        controller.show(MessageTableState(rows: rows, reachedOldest: true))
        window.layoutIfNeeded()
        expectTheFixturesColumn()
    }

    var fixtureColumn: CGFloat?

    // The column as rows that fill the list leave it: a legacy scroller shows only then, and
    // takes its width from the column.
    func columnUnderRows() -> CGFloat {
        let scrollView = controller.scrollView
        scrollView.autohidesScrollers = false
        scrollView.tile()
        window.layoutIfNeeded()
        let width = table.tableColumns[0].width
        scrollView.autohidesScrollers = true
        scrollView.tile()
        window.layoutIfNeeded()
        fixtureColumn = width
        return width
    }

    func expectTheFixturesColumn() {
        guard let fixtureColumn else {
            return
        }
        let column = table.tableColumns[0].width
        #expect(
            column == fixtureColumn,
            "the fixture wrapped its text for a column of \(fixtureColumn), the rows show in \(column)")
    }

    func rowHeight(of raw: UInt64) -> CGFloat {
        table.rect(ofRow: index(of: raw)).height
    }

    func body(ofRow row: Int) -> String {
        guard let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true) else {
            return ""
        }
        return MessageListFixture.messageText(in: cell)?.string ?? ""
    }

    var visibleRows: Range<Int> {
        let rows = table.rows(in: table.visibleRect)
        return rows.location..<NSMaxRange(rows)
    }

    func seconds(_ date: Date) -> Int64 {
        Int64(date.timeIntervalSince1970)
    }

    // Every other row counts down to its own time, a few minutes apart.
    func relativeRows(_ count: Int) -> [MessageListModel.Row] {
        (1...count).map { raw in
            let at = berlinTime(2026, 10, 10, 23, 0) + Double(raw) * 30
            let content =
                raw % 2 == 0
                ? "due <t:\(seconds(clock.now) + Int64(raw) * 200 + 30):R>" : "plain \(raw)"
            return row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: at, content: content)
        }
    }

    @Test
    func oneTimerServesAllRelativeTimes() {
        let rows = relativeRows(40)
        show(rows)
        let visible = visibleRows
        let times = TimestampText(
            locale: clock.locale, timeZone: clock.calendar.timeZone, calendar: clock.calendar)
        let earliest = visible.compactMap { index -> Date? in
            guard case .message(let row, _) = controller.timeline.items[index],
                row.message.content.hasPrefix("due")
            else {
                return nil
            }
            return MessageText.build(row.message, revealed: [], now: clock.now, times: times)
                .nextChange
        }.min()

        #expect(timers.active.count == 1)
        #expect(timers.active.first?.date == earliest)

        table.forget()
        let before = visible.map(body(ofRow:))
        clock.now = earliest ?? clock.now
        timers.fire()
        window.layoutIfNeeded()

        let reloaded = table.reloaded.reduce(IndexSet()) { $0.union($1) }
        #expect(!reloaded.isEmpty)
        #expect(
            reloaded.allSatisfy { index in
                guard case .message(let row, _) = controller.timeline.items[index] else {
                    return false
                }
                return row.message.content.hasPrefix("due")
            })
        #expect(table.fullReloads == 0)
        #expect(visible.map(body(ofRow:)) != before)
        #expect(timers.active.count == 1)
    }

    // Text that wraps once its relative time turns from minutes to seconds, at `fire`, and is
    // as high at `still` as at `fire`.
    func wrapping(
        due: Int64, at fire: Date, still: Date? = nil, prefix: String = "x"
    ) throws -> String {
        let times = TimestampText(
            locale: clock.locale, timeZone: clock.calendar.timeZone, calendar: clock.calendar)
        let column = columnUnderRows()
        let width = column - 88
        let make = { (count: Int) in prefix + String(repeating: "a", count: count) + " <t:\(due):R>" }
        let heightAt = { (count: Int, now: Date) -> CGFloat in
            let message = row(1, at: self.clock.now, content: make(count)).message
            return TextMeasurer.shared.height(
                MessageText.build(message, revealed: [], now: now, times: times).text, width: width)
        }
        let matches = { (count: Int) -> Bool in
            let atFire = heightAt(count, fire)
            return heightAt(count, self.clock.now) < atFire && heightAt(count, still ?? fire) == atFire
        }
        let key = WrappingKey(
            column: Int((column * 2).rounded()),
            dueOffset: due - seconds(clock.now),
            fireOffset: Int((fire.timeIntervalSince(clock.now) * 1000).rounded()),
            stillOffset: still.map { Int(($0.timeIntervalSince(clock.now) * 1000).rounded()) },
            prefix: prefix)
        if let cached = Self.cachedWrappingCount[key], matches(cached) {
            return make(cached)
        }
        let oneLine = heightAt(1, fire)
        var lo = 1
        var hi = 160
        while lo < hi {
            let mid = (lo + hi) / 2
            if heightAt(mid, fire) > oneLine {
                hi = mid
            } else {
                lo = mid + 1
            }
        }
        let hit = try #require(
            (lo...160).first(where: matches) ?? (1..<lo).first(where: matches),
            "no text grows at \(fire) and stays so at \(still ?? fire) in a column of \(column)")
        Self.cachedWrappingCount[key] = hit
        return make(hit)
    }

    func scroll(toRowOf raw: UInt64) {
        let clip = controller.scrollView.contentView
        clip.scroll(to: NSPoint(x: 0, y: table.rect(ofRow: index(of: raw)).minY))
        controller.scrollView.reflectScrolledClipView(clip)
        window.layoutIfNeeded()
    }

    @Test
    func aRelativeTimeThatWrapsKeepsTheAnchor() throws {
        let due = seconds(clock.now) + 61
        let fire = clock.now + 2
        var rows = (1...60).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
        rows[19] = row(
            20, by: author(1), at: clock.now + 600, content: try wrapping(due: due, at: fire))
        rows[24] = row(25, by: author(2), at: clock.now + 750, content: "soon <t:\(due):R>")
        show(rows)
        scroll(toRowOf: 21)
        let clip = controller.scrollView.contentView
        let place = table.rect(ofRow: index(of: 21)).minY - clip.bounds.minY
        let height = table.rect(ofRow: index(of: 20)).height
        let before = MessageTableTests.visibleViews(in: controller)
        #expect(before[25] != nil)
        let actions = MessageTableTests.RecordingActions()
        controller.actions = actions
        let y = clip.bounds.minY

        clock.now = fire
        timers.fire()
        #expect(clip.bounds.minY != y, "the list moved itself to keep the place")
        #expect(actions.scrolls.isEmpty && actions.bottoms.isEmpty, "which is no scroll of the user's")

        // Before any layout: 25 has a new cell, the others keep theirs.
        MessageTableTests.expectTheSameViewsInPlace(
            before.filter { $0.key != 25 }, in: controller)
        MessageTableTests.expectTheSameViewsInPlace(before, in: controller, reloaded: true)
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
        window.layoutIfNeeded()

        #expect(table.rect(ofRow: index(of: 20)).height != height)
        #expect(table.rect(ofRow: index(of: 21)).minY - clip.bounds.minY == place)
    }

    // As a page that lands during a gesture at the bottom: pinning waits until the user lets go.
    @Test
    func aRelativeTimeDuringABouncePastTheBottomMovesNothing() throws {
        let due = seconds(clock.now) + 61
        var rows = (1...60).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
        rows[57] = row(58, by: author(2), at: clock.now + 1740, content: "soon <t:\(due):R>")
        show(rows)
        let clip = controller.scrollView.contentView
        let bottom = clip.bounds.origin
        let live = { (name: Notification.Name) in
            NotificationCenter.default.post(name: name, object: self.controller.scrollView)
        }

        live(NSScrollView.willStartLiveScrollNotification)
        clip.scroll(to: NSPoint(x: bottom.x, y: bottom.y + 40))
        live(NSScrollView.didLiveScrollNotification)
        let bounced = clip.bounds.origin
        #expect(bounced.y == bottom.y + 40)
        clock.now += 2
        timers.fire()

        #expect(clip.bounds.origin == bounced)
        #expect(body(ofRow: controller.timeline.items.firstIndex { $0.id == .message(MessageId(rawValue: 58)) } ?? 0).contains("in 59 seconds"))

        clip.scroll(to: bottom)
        live(NSScrollView.didEndLiveScrollNotification)
        window.layoutIfNeeded()
        #expect(controller.isPinnedToBottom)
        #expect(clip.bounds.origin == bottom)
    }

    @Test
    func refreshTimesDuringABouncePastTheBottomMovesNothing() throws {
        let due = seconds(clock.now) + 61
        var rows = (1...60).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
        rows[57] = row(58, by: author(2), at: clock.now + 1740, content: "soon <t:\(due):R>")
        show(rows)
        let clip = controller.scrollView.contentView
        let bottom = clip.bounds.origin
        let live = { (name: Notification.Name) in
            NotificationCenter.default.post(name: name, object: self.controller.scrollView)
        }

        live(NSScrollView.willStartLiveScrollNotification)
        clip.scroll(to: NSPoint(x: bottom.x, y: bottom.y + 40))
        live(NSScrollView.didLiveScrollNotification)
        let bounced = clip.bounds.origin
        #expect(bounced.y == bottom.y + 40)
        clock.now += 2
        controller.refreshTimes()

        #expect(clip.bounds.origin == bounced)

        clip.scroll(to: bottom)
        live(NSScrollView.didEndLiveScrollNotification)
        window.layoutIfNeeded()
        #expect(controller.isPinnedToBottom)
        #expect(clip.bounds.origin == bottom)
    }

    func plainRows(_ count: Int) -> [MessageListModel.Row] {
        (1...count).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
    }

    var gapBelowTheRows: CGFloat {
        controller.scrollView.contentView.bounds.maxY
            - (table.contentHeight + controller.scrollView.contentInsets.bottom)
    }

    @Test
    func aRelativeTimeThatRewrapsTheLastRowWhilePinnedStaysPinned() throws {
        let fire = clock.now + 2
        var rows = plainRows(60)
        rows[59] = row(
            60, by: author(1), at: clock.now + 1800,
            content: try wrapping(due: seconds(clock.now) + 61, at: fire))
        show(rows)
        #expect(controller.isPinnedToBottom && abs(gapBelowTheRows) <= 0.5)
        let height = table.rect(ofRow: index(of: 60)).height

        clock.now = fire
        timers.fire()

        #expect(table.rect(ofRow: index(of: 60)).height > height)
        #expect(controller.isPinnedToBottom)
        #expect(abs(gapBelowTheRows) <= 0.5, "a gap of \(gapBelowTheRows) below the rows")
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
    }

    @Test
    func aRevealThatGrowsARowWhilePinnedStaysPinned() throws {
        let fire = clock.now + 2
        var rows = plainRows(60)
        rows[58] = row(
            59, by: author(2), at: clock.now + 1770,
            content: try wrapping(due: seconds(clock.now) + 61, at: fire, prefix: "||x|| "))
        show(rows)
        #expect(controller.isPinnedToBottom && abs(gapBelowTheRows) <= 0.5)
        let height = table.rect(ofRow: index(of: 59)).height

        clock.now = fire
        controller.show(
            MessageTableState(
                rows: rows, reachedOldest: true,
                revealedSpoilers: [SpoilerKey(messageId: MessageId(rawValue: 59), index: 0)]))

        #expect(table.rect(ofRow: index(of: 59)).height > height)
        #expect(controller.isPinnedToBottom)
        #expect(abs(gapBelowTheRows) <= 0.5, "a gap of \(gapBelowTheRows) below the rows")
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
    }

    // Two rows grow during one gesture at the bottom: the list is measured from where its rows
    // ended when the first one grew, and follows the new end once the user lets go.
    @Test(arguments: [NSScroller.Style.overlay, .legacy])
    func rowsThatGrowDuringAGestureAtTheBottomArePinnedWhenItEnds(
        scrollers: NSScroller.Style
    ) throws {
        controller.scrollView.scrollerStyle = scrollers
        let start = clock.now
        let (first, second) = (start + 2, start + 4)
        var rows = plainRows(60)
        rows[58] = row(
            59, by: author(2), at: start + 1770,
            content: try wrapping(due: seconds(start) + 61, at: first, still: second))
        rows[59] = row(
            60, by: author(1), at: start + 1800,
            content: try wrapping(due: seconds(start) + 63, at: second, prefix: "y"))
        show(rows)
        let clip = controller.scrollView.contentView
        let bottom = clip.bounds.origin
        let ended = table.contentHeight
        let (upper, lower) = (rowHeight(of: 59), rowHeight(of: 60))
        let live = { (name: Notification.Name) in
            NotificationCenter.default.post(name: name, object: self.controller.scrollView)
        }

        live(NSScrollView.willStartLiveScrollNotification)
        live(NSScrollView.didLiveScrollNotification)
        clock.now = first
        timers.fire()
        let grown = table.contentHeight
        let taller = rowHeight(of: 59)
        #expect(
            taller > upper && rowHeight(of: 60) == lower,
            "59 from \(upper) to \(taller), 60 from \(lower) to \(rowHeight(of: 60))")
        #expect(grown == ended + taller - upper, "rows of \(ended), then \(grown)")
        #expect(clip.bounds.origin == bottom)
        clock.now = second
        timers.fire()
        let tallest = rowHeight(of: 60)
        #expect(
            tallest > lower && rowHeight(of: 59) == taller,
            "60 from \(lower) to \(tallest), 59 from \(taller) to \(rowHeight(of: 59))")
        #expect(
            table.contentHeight == grown + tallest - lower,
            "rows of \(grown), then \(table.contentHeight)")
        #expect(clip.bounds.origin == bottom)

        // A finger that slips a few points is still at the end the gesture began at.
        let slipped = NSPoint(x: bottom.x, y: bottom.y - 10)
        clip.scroll(to: slipped)
        live(NSScrollView.didLiveScrollNotification)
        #expect(clip.bounds.origin == slipped)

        live(NSScrollView.didEndLiveScrollNotification)
        window.layoutIfNeeded()
        #expect(controller.isPinnedToBottom)
        #expect(abs(gapBelowTheRows) <= 0.5, "a gap of \(gapBelowTheRows) below the rows")
    }

    // Jump to Present was asked for and its page hasn't landed: the list follows no bottom yet,
    // and the reader's place is kept as anywhere else.
    @Test
    func aRevealThatRewrapsAboveTheReaderOnTheWayToThePresentMovesNoViews() throws {
        let fire = clock.now + 2
        var rows = plainRows(60)
        rows[19] = row(
            20, by: author(1), at: clock.now + 600,
            content: try wrapping(due: seconds(clock.now) + 61, at: fire, prefix: "||x|| "))
        controller.show(MessageTableState(rows: rows, atPresent: false, reachedOldest: true))
        window.layoutIfNeeded()
        expectTheFixturesColumn()
        scroll(toRowOf: 21)
        controller.jumpToPresent(load: true)
        let height = table.rect(ofRow: index(of: 20)).height
        let before = MessageTableTests.visibleViews(in: controller)
        #expect(before[21] != nil && before[20] == nil)

        clock.now = fire
        controller.show(
            MessageTableState(
                rows: rows, atPresent: false, reachedOldest: true,
                revealedSpoilers: [SpoilerKey(messageId: MessageId(rawValue: 20), index: 0)]))

        #expect(table.rect(ofRow: index(of: 20)).height != height)
        MessageTableTests.expectTheSameViewsInPlace(before, in: controller)
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
    }

    // The timer is stopped while no relative time is on screen; a reveal builds the text anew.
    @Test
    func aRevealThatRewrapsARowAboveTheReaderMovesNoViews() throws {
        let due = seconds(clock.now) + 61
        let fire = clock.now + 2
        var rows = (1...60).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
        rows[19] = row(
            20, by: author(1), at: clock.now + 600,
            content: try wrapping(due: due, at: fire, prefix: "||x|| "))
        show(rows)
        scroll(toRowOf: 21)
        #expect(timers.active.isEmpty)
        let height = table.rect(ofRow: index(of: 20)).height
        let before = MessageTableTests.visibleViews(in: controller)
        #expect(!before.isEmpty)

        clock.now = fire
        controller.show(
            MessageTableState(
                rows: rows, reachedOldest: true,
                revealedSpoilers: [SpoilerKey(messageId: MessageId(rawValue: 20), index: 0)]))

        #expect(table.rect(ofRow: index(of: 20)).height != height)
        MessageTableTests.expectTheSameViewsInPlace(before, in: controller)
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
    }

    // A row's relative text can change while it's off screen, with the timer stopped.
    @Test
    func aRowWhoseTimeChangedOffScreenComesBackAtItsNewHeight() throws {
        let due = seconds(clock.now) + 61
        let times = TimestampText(
            locale: clock.locale, timeZone: clock.calendar.timeZone, calendar: clock.calendar)
        let width = columnUnderRows()
        let height = { (message: Message, now: Date) in
            MessageCell.height(
                message,
                body: MessageText.build(message, revealed: [], now: now, times: times).text,
                startsGroup: true, width: width)
        }
        let later = clock.now + 120
        let make = { (count: Int) in "x" + String(repeating: "a", count: count) + " <t:\(due):R>" }
        let heightAt = { (count: Int, now: Date) in
            height(row(1, at: self.clock.now, content: make(count)).message, now)
        }
        let differs = { (count: Int) in heightAt(count, self.clock.now) != heightAt(count, later) }
        let oneLine = heightAt(1, later)
        var lo = 1
        var hi = 160
        while lo < hi {
            let mid = (lo + hi) / 2
            if heightAt(mid, later) > oneLine {
                hi = mid
            } else {
                lo = mid + 1
            }
        }
        let wrappingCount = try #require(
            (lo...160).first(where: differs) ?? (1..<lo).first(where: differs),
            "no text is higher or lower at \(later) in a column of \(width)")
        let wrapping = make(wrappingCount)
        var rows = (1...80).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: clock.now + Double(raw) * 30)
        }
        rows[1] = row(2, by: author(2), at: clock.now + 60, content: wrapping)
        show(rows)
        table.scrollRowToVisible(table.numberOfRows - 1)
        window.layoutIfNeeded()
        #expect(timers.active.isEmpty)
        let before = rowHeight(of: 2)

        clock.now = later
        table.scrollRowToVisible(0)
        window.layoutIfNeeded()
        timers.fire()
        window.layoutIfNeeded()

        let shown = rowHeight(of: 2)
        #expect(shown != before, "\(before) before, \(shown) after")
        guard case .message(let edited, let startsGroup) = controller.timeline.items[index(of: 2)]
        else {
            Issue.record("not a message")
            return
        }
        // It's the first message after midnight, right below its day's divider.
        let followsDay =
            if case .day = controller.timeline.items[index(of: 2) - 1] { true } else { false }
        #expect(
            shown
                == MessageCell.height(
                    edited.message,
                    body: MessageText.build(edited.message, revealed: [], now: later, times: times)
                        .text,
                    startsGroup: startsGroup, followsDay: followsDay, width: width))
    }

    @Test
    func theTimerStopsWithoutRelativeTimesOnScreen() {
        var rows = relativeRows(6)
        rows += (7...80).map { raw in
            row(UInt64(raw), by: author(UInt64(raw % 2 + 1)), at: berlinTime(2026, 10, 10, 23, 30) + Double(raw) * 10)
        }
        show(rows)
        #expect(timers.active.isEmpty)

        table.scrollRowToVisible(0)
        window.layoutIfNeeded()
        #expect(timers.active.count == 1)

        table.scrollRowToVisible(table.numberOfRows - 1)
        window.layoutIfNeeded()
        #expect(timers.active.isEmpty)
    }

    @Test
    func theTimerWaitsWhileTheWindowIsHidden() {
        let rows = relativeRows(40)
        show(rows)
        let date = timers.active.first?.date
        #expect(timers.active.count == 1)

        for (hidden, shown) in [
            (NSWindow.didChangeOcclusionStateNotification, NSWindow.didChangeOcclusionStateNotification),
            (NSWindow.didMiniaturizeNotification, NSWindow.didDeminiaturizeNotification),
        ] {
            screen.shows = false
            center.post(name: hidden, object: window)
            #expect(timers.active.isEmpty, "\(hidden)")
            show(rows)
            #expect(timers.active.isEmpty, "\(hidden)")

            screen.shows = true
            center.post(name: shown, object: window)
            #expect(timers.active.map(\.date) == [date], "\(shown)")
        }
    }

    @Test
    func theTimerGoesWithTheList() {
        let timers = Timers()
        weak var gone: MessageTableController?
        autoreleasepool {
            let controller = MessageTableController(
                calendar: { [clock] in clock.calendar }, locale: { [clock] in clock.locale },
                now: { [clock] in clock.now }, pointer: { nil }, notifications: center,
                schedule: { date, fire in timers.schedule(date, fire) }, onScreen: { _ in true })
            let window = TestWindow.make(size: NSSize(width: 600, height: 400))
            window.contentView = controller.scrollView
            controller.show(MessageTableState(rows: relativeRows(10), reachedOldest: true))
            window.layoutIfNeeded()
            #expect(timers.active.count == 1)
            window.contentView = nil
            window.close()
            gone = controller
        }

        #expect(gone == nil)
        #expect(timers.active.isEmpty)
    }

    // The observers run on the main queue.
    func post(_ name: Notification.Name) async {
        center.post(name: name, object: nil)
        await quiet(for: .milliseconds(50))
        window.layoutIfNeeded()
    }

    func index(of raw: UInt64) -> Int {
        controller.timeline.items.firstIndex { $0.id == .message(MessageId(rawValue: raw)) } ?? -1
    }

    func texts(ofRow row: Int) -> [String] {
        guard let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true) else {
            return []
        }
        return texts(in: cell)
    }

    func texts(in cell: NSView) -> [String] {
        cell.layoutSubtreeIfNeeded()
        return descendantViews(NSTextField.self, in: cell)
            .filter { !$0.isHiddenOrHasHiddenAncestor }.map(\.stringValue)
    }

    var dividers: Int {
        controller.timeline.items.filter { if case .day = $0 { true } else { false } }.count
    }

    @Test
    func midnightTurnsTodayIntoYesterday() async {
        var rows = [row(1, at: berlinTime(2026, 10, 10, 23, 58))]
        show(rows)
        #expect(texts(ofRow: index(of: 1)).contains("11:58\u{202F}PM"))

        clock.now = berlinTime(2026, 10, 11, 0, 1)
        await post(.NSCalendarDayChanged)
        #expect(texts(ofRow: index(of: 1)).contains("Yesterday at 11:58\u{202F}PM"))

        rows.append(row(2, at: berlinTime(2026, 10, 11, 0, 2)))
        show(rows)
        #expect(dividers == 2)
    }

    // AppKit keeps row views ready beyond the visible rows; a slight scroll shows them as they are.
    @Test
    func midnightReachesRowViewsPreparedOutOfSight() async throws {
        let start = berlinTime(2026, 10, 10, 23, 58)
        // Every author change starts a group, so every row shows its time.
        show((1...60).map { row(UInt64($0), by: author(UInt64($0 % 2 + 1)), at: start + 1) })
        let first = index(of: 1)
        try #require(!table.visibleRect.intersects(table.rect(ofRow: first)))
        // As AppKit's overdraw does ahead of a scroll.
        let prepared = try #require(table.view(atColumn: 0, row: first, makeIfNecessary: true))
        window.layoutIfNeeded()
        try #require(table.view(atColumn: 0, row: first, makeIfNecessary: false) === prepared)
        #expect(texts(in: prepared).contains("11:58\u{202F}PM"))
        // An offscreen table drops it at its next tile, which the refresh brings; on screen it
        // stays. So it's read as the refresh reloads it.
        var shown: [String] = []
        table.afterReload = { [table] rows in
            if rows.contains(first),
                let cell = table.view(atColumn: 0, row: first, makeIfNecessary: false)
            {
                shown = self.texts(in: cell)
            }
        }

        clock.now = berlinTime(2026, 10, 11, 0, 1)
        await post(.NSCalendarDayChanged)

        #expect(shown.contains("Yesterday at 11:58\u{202F}PM"))
    }

    // A notice first in a list of 60 whose text wraps once its time reads "Yesterday at …", with
    // the reader at message 40; the notice's height then.
    func rewrappingNotice(scrollers: NSScroller.Style) throws -> CGFloat {
        controller.scrollView.scrollerStyle = scrollers
        let start = berlinTime(2026, 10, 10, 23, 58)
        let notice = row(1, by: author(1, "Mira Kowalczyk-Lindqvist"), at: start, kind: .userJoin)
        let rows = [notice] + (2...60).map { row(UInt64($0), at: start + Double($0)) }
        let message = notice.message
        let text = try #require(notice.noticeParts)
        let time = { (now: Date) in
            MessageFormat.groupTime(
                start, now: now, calendar: self.clock.calendar, locale: self.clock.locale)
        }
        let (today, yesterday) = (time(clock.now), time(midnightPassed))
        let height = { (time: String, width: CGFloat) in
            // The list's first message, right below its day's divider.
            NoticeCell.height(message, notice: text, time: time, followsDay: true, width: width)
        }
        // As `columnUnderRows`, at every width.
        controller.scrollView.autohidesScrollers = false
        var width: CGFloat = 0
        let tryWindowWidth = { (windowWidth: Int) -> CGFloat? in
            self.window.setContentSize(NSSize(width: CGFloat(windowWidth), height: 400))
            self.window.layoutIfNeeded()
            let column = self.table.tableColumns[0].width
            return height(today, column) < height(yesterday, column) ? column : nil
        }
        if let cached = Self.cachedRewrapWindowWidth[scrollers], let column = tryWindowWidth(cached) {
            width = column
        } else {
            window.setContentSize(NSSize(width: 300, height: 400))
            window.layoutIfNeeded()
            let inset = 300 - table.tableColumns[0].width
            if let windowWidth = stride(from: 300, through: 1000, by: 2).first(where: {
                let candidate = CGFloat($0) - inset
                return height(today, candidate) < height(yesterday, candidate)
            }), let column = tryWindowWidth(windowWidth) {
                Self.cachedRewrapWindowWidth[scrollers] = windowWidth
                width = column
            } else {
                for windowWidth in stride(from: 300, through: 1000, by: 2) {
                    if let column = tryWindowWidth(windowWidth) {
                        Self.cachedRewrapWindowWidth[scrollers] = windowWidth
                        width = column
                        break
                    }
                }
            }
        }
        controller.scrollView.autohidesScrollers = true
        try #require(
            width > 0,
            "no window from 300 to 1000 wide wraps the notice at \"\(yesterday)\" and not at \"\(today)\"")
        fixtureColumn = width
        show(rows)
        scroll(toRowOf: 40)
        let column = table.tableColumns[0].width
        let shown = rowHeight(of: 1)
        try #require(
            column == width && shown == height(today, width),
            """
            the notice is \(shown) high in a column of \(column); measured for \(width): \
            \(height(today, width)) at "\(today)", \(height(yesterday, width)) at "\(yesterday)"
            """)
        return height(yesterday, width)
    }

    var midnightPassed: Date { berlinTime(2026, 10, 11, 0, 1) }

    @Test(arguments: [NSScroller.Style.overlay, .legacy])
    func aNoticeRowTakesItsNewHeightWhenItsTimeChanges(scrollers: NSScroller.Style) async throws {
        let height = try rewrappingNotice(scrollers: scrollers)
        let clip = controller.scrollView.contentView
        let place = table.rect(ofRow: index(of: 40)).minY - clip.bounds.minY
        let before = rowHeight(of: 1)

        clock.now = midnightPassed
        await post(.NSCalendarDayChanged)

        #expect(rowHeight(of: 1) == height, "\(before) before, to be \(height)")
        #expect(abs(table.rect(ofRow: index(of: 40)).minY - clip.bounds.minY - place) <= 0.5)
    }

    @Test(arguments: [NSScroller.Style.overlay, .legacy])
    func aNoticeThatRewrapsAboveTheReaderMovesNoViews(scrollers: NSScroller.Style) throws {
        let height = try rewrappingNotice(scrollers: scrollers)
        let before = MessageTableTests.visibleViews(in: controller)
        #expect(!before.isEmpty)
        let short = rowHeight(of: 1)

        clock.now = midnightPassed
        controller.refreshTimes()

        #expect(rowHeight(of: 1) == height, "\(short) before, to be \(height)")
        MessageTableTests.expectTheSameViewsInPlace(before, in: controller, reloaded: true)
        MessageTableTests.expectRowViewsAtTheirRows(in: controller)
    }

    @Test
    func aTimeZoneChangeMovesDayDividers() async {
        show([
            row(1, at: berlinTime(2026, 10, 10, 23, 30)),
            row(2, by: author(2), at: berlinTime(2026, 10, 11, 0, 30)),
        ])
        #expect(dividers == 2)

        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(identifier: "UTC")!
        clock.calendar = utc
        await post(.NSSystemTimeZoneDidChange)

        #expect(dividers == 1)
        #expect(table.numberOfRows == controller.timeline.items.count)
        let shown = (0..<table.numberOfRows).map { row in
            (table.view(atColumn: 0, row: row, makeIfNecessary: true) as? NSTableCellView)?
                .objectValue as? MessageTimeline.ItemId
        }
        #expect(shown == controller.timeline.items.map(\.id))
    }

    @Test
    func aLocaleChangeReformatsTimes() async {
        clock.now = berlinTime(2026, 10, 10, 15, 0)
        show([row(1, at: berlinTime(2026, 10, 10, 14, 5))])
        #expect(texts(ofRow: index(of: 1)).contains("2:05\u{202F}PM"))

        clock.locale = Locale(identifier: "de_DE")
        await post(NSLocale.currentLocaleDidChangeNotification)

        #expect(texts(ofRow: index(of: 1)).contains("14:05"))
    }

    @Test
    func refreshingNeverReloadsTheWholeTable() async {
        show(
            (1...40).map { row(UInt64($0), at: berlinTime(2026, 10, 10, 23, 0) + Double($0) * 60) })
        clock.now = berlinTime(2026, 10, 11, 0, 1)
        await post(.NSCalendarDayChanged)
        await post(.NSSystemTimeZoneDidChange)

        #expect(table.fullReloads == 0)
    }

    // Review: a relative time in an embed counts down as the content's does.
    @Test
    func anEmbedsRelativeTimeCountsDown() throws {
        let due = seconds(clock.now) + 61
        show([row(1, at: clock.now, content: "x", embeds: [embed(description: "ends <t:\(due):R>")])])
        let text = { () -> String in
            let cells = (0..<self.table.numberOfRows).compactMap {
                self.table.view(atColumn: 0, row: $0, makeIfNecessary: true) as? MessageCell
            }
            let views = cells.first?.embeds?.views.first?.textViews ?? []
            return views.first { $0.string.hasPrefix("ends") }?.string ?? ""
        }
        let before = text()
        #expect(!before.isEmpty)
        let date = try #require(timers.active.map(\.date).min(), "a timer for the embed's time")

        clock.now = date
        timers.fire()
        window.layoutIfNeeded()

        #expect(text() != before, "\(before)")
    }
}
