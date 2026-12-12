@testable import AkariKit
import AppKit
import Testing

@testable import Akari

// A child panel holding an AppKit view, as the emoji picker's.
@MainActor
struct ChildWindowsViewTests {
    @Test
    func aPanelHoldsAnAppKitViewOverItsShieldAndGoesWithTearDown() throws {
        let window = TestWindow.make(size: NSSize(width: 600, height: 400))
        let windows = ChildWindows(keyable: true)
        defer {
            windows.tearDown(refocus: false)
            window.close()
        }
        var keyed: [NSWindow] = []
        windows.focus = WindowFocus(
            makeKey: { keyed.append($0) }, keyWindow: { keyed.last }, notifications: NotificationCenter())
        let view = NSView()
        let frame = NSRect(x: window.frame.minX + 20, y: window.frame.minY + 20, width: 200, height: 100)

        windows.show(view, at: frame, in: window, dimmed: false)

        let panel = try #require(windows.panel)
        #expect(panel.contentView === view)
        #expect(panel.frame == frame)
        #expect(windows.shield?.frame == window.frame)
        #expect(keyed == [panel])

        windows.show(view, at: frame.offsetBy(dx: 10, dy: 0), in: window, dimmed: false)
        #expect(windows.panel === panel)
        #expect(panel.frame.minX == frame.minX + 10)
        let other = NSView()
        windows.show(other, at: frame, in: window, dimmed: false)
        #expect(panel.contentView === other)
        #expect(keyed.count == 1, "the panel took the key once")

        windows.tearDown(refocus: false)
        #expect(windows.panel == nil)
        #expect(window.childWindows?.isEmpty != false)
    }

    @Test(arguments: [NSAppearance.Name.aqua, .darkAqua])
    func aPanelLooksAsItsWindow(_ name: NSAppearance.Name) throws {
        let window = TestWindow.make(size: NSSize(width: 600, height: 400))
        window.appearance = NSAppearance(named: name)
        let windows = ChildWindows(keyable: true)
        defer {
            windows.tearDown(refocus: false)
            window.close()
        }
        windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        let frame = NSRect(x: window.frame.minX + 20, y: window.frame.minY + 20, width: 200, height: 100)

        windows.show(NSView(), at: frame, in: window, dimmed: false)

        #expect(windows.panel?.effectiveAppearance.name == name)
    }

    @Test
    func shownInAnotherWindowThePanelMovesThere() throws {
        let first = TestWindow.make(size: NSSize(width: 600, height: 400))
        let second = TestWindow.make(size: NSSize(width: 600, height: 400), at: NSPoint(x: 700, y: 0))
        let windows = ChildWindows(keyable: true)
        defer {
            windows.tearDown(refocus: false)
            first.close()
            second.close()
        }
        windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        let view = NSView()
        let frame = NSRect(x: first.frame.minX + 20, y: first.frame.minY + 20, width: 200, height: 100)
        windows.show(view, at: frame, in: first, dimmed: false)
        let panel = try #require(windows.panel)

        windows.show(view, at: frame.offsetBy(dx: 700, dy: 0), in: second, dimmed: false)

        #expect(windows.panel !== panel)
        #expect(first.childWindows?.isEmpty != false)
        #expect(windows.shield?.frame == second.frame)
        #expect(second.childWindows?.contains { $0 === windows.shield } == true)
    }
}

// A picker on message 2 in an out-of-sight window: eleven faces used lately, Home's three emoji
// (one animated, one unavailable), Other's two (one needing Nitro), then Unicode's groups.
@MainActor
final class PickerHarness {
    static let faces = ["😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "🙃", "😉"]
    static let faceEmojis = faces.map(pickerEmoji)

    static func makeModel(
        found: [String: [PickerEmoji]] = [:], icons: [GuildId: ImageKey] = [:], tone: SkinTone = .default
    ) throws -> (account: ReactionsAccount, reactions: ReactionsModel, model: EmojiPickerModel) {
        let account = ReactionsAccount([], people: [:])
        let faces = Self.faceEmojis
        account.reactionsStore.picker.withLock { picker in
            picker.tone = tone
            picker.recent = faces
            picker.servers = [
                EmojiSection(
                    guildId: GuildId(rawValue: 1),
                    emojis: [
                        pickerCustom(7, "wave"), pickerCustom(8, "cat", animated: true),
                        pickerCustom(9, "gone", access: .unavailable),
                    ]),
                EmojiSection(
                    guildId: GuildId(rawValue: 2),
                    emojis: [
                        pickerCustom(20, "blob", in: 2, access: .nitroLocked), pickerCustom(21, "ok", in: 2),
                    ]),
            ]
            picker.names = [GuildId(rawValue: 1): "Home", GuildId(rawValue: 2): "Other"]
            picker.found = found
            picker.icons = icons
        }
        let reactions = ReactionsModel(store: account.reactionsStore, account: account)
        let model = try #require(
            reactions.openPicker(
                for: row(2, at: berlinTime(2026, 10, 10, 12, 0)), from: .picker))
        return (account, reactions, model)
    }

    let account: ReactionsAccount
    let reactions: ReactionsModel
    let model: EmojiPickerModel
    let view: EmojiPickerView
    let window: NSWindow
    let notifications = NotificationCenter()
    /// Another window a test keeps alive with the picker.
    var extra: NSWindow?

    init(
        found: [String: [PickerEmoji]] = [:], icons: [GuildId: ImageKey] = [:], tone: SkinTone = .default
    ) throws {
        let made = try Self.makeModel(found: found, icons: icons, tone: tone)
        account = made.account
        reactions = made.reactions
        model = made.model
        view = EmojiPickerView(model: model, notifications: notifications)
        view.refuse = {}
        window = TestWindow.make(size: EmojiPickerView.size)
        window.contentView = view
        window.layoutIfNeeded()
    }

    deinit {
        nonisolated(unsafe) let window = window
        nonisolated(unsafe) let extra = extra
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                extra?.contentView = nil
                extra?.close()
                window.contentView = nil
                window.close()
            }
        }
    }

    var grid: EmojiGridView { view.grid }
    var clip: NSClipView { view.scrollView.contentView }

    func at(_ section: Int, _ item: Int) -> EmojiPickerModel.Position {
        EmojiPickerModel.Position(section: section, item: item)
    }

    func middle(of position: EmojiPickerModel.Position) -> NSPoint {
        let rect = grid.layout.rect(of: position)
        return NSPoint(x: rect.midX, y: rect.midY)
    }

    /// A key's command reaching the search field.
    @discardableResult
    func command(_ selector: Selector) -> Bool {
        view.field.control(view.field.text, textView: NSTextView(), doCommandBy: selector)
    }

    func mouse(_ type: NSEvent.EventType, at point: NSPoint, shift: Bool = false) throws -> NSEvent {
        try #require(
            NSEvent.mouseEvent(
                with: type, location: grid.convert(point, to: nil), modifierFlags: shift ? .shift : [],
                timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                pressure: 1))
    }

    func type(_ text: String) {
        view.field.text.stringValue = text
        view.field.controlTextDidChange(
            Notification(name: NSControl.textDidChangeNotification, object: view.field.text))
    }

    /// The sections a picker opened now reads, after the test changed the store.
    func sectionsNow() throws -> [EmojiPickerModel.Section] {
        let reactions = ReactionsModel(store: account.reactionsStore, account: account)
        return try #require(
            reactions.openPicker(for: row(2, at: berlinTime(2026, 10, 10, 12, 0)), from: .picker)
        ).sections
    }

    var made: [String] { account.made.withLock { $0 } }
}

// The picker's panel: its parts, the grid, the keys through the field, picks and search.
@MainActor
struct EmojiPickerViewTests {
    let picker: PickerHarness

    init() throws {
        picker = try PickerHarness()
    }

    @Test
    func theSearchFieldIsOnTopTheStripOnTheLeftTheGridAndItsFooterBeside() {
        let view = picker.view

        #expect(view.frame.size == NSSize(width: 432, height: 440))
        #expect(view.field.frame == NSRect(x: 12, y: 10, width: 368, height: 32))
        #expect(view.toneButton.frame == NSRect(x: 388, y: 10, width: 32, height: 32))
        #expect(view.strip.frame == NSRect(x: 0, y: 52, width: 48, height: 388))
        #expect(view.scrollView.frame == NSRect(x: 48, y: 52, width: 384, height: 340))
        #expect(view.footerView.frame.minX == 48)
        #expect(view.footerView.frame.maxY == 440)
        #expect(view.footerView.frame.height == 47)
        #expect(view.field.text.placeholderAttributedString?.string == "Find the perfect reaction")
        #expect(view.field.text.accessibilityLabel() == "Search emoji")
        #expect(view.accessibilityLabel() == "Reaction Picker")
    }

    @Test
    func theGridHasNineColumnsOfFortyUnderEachSectionsHeader() {
        let layout = picker.grid.layout

        #expect(layout.rect(of: picker.at(0, 0)) == NSRect(x: 12, y: 32, width: 40, height: 40))
        #expect(layout.rect(of: picker.at(0, 8)) == NSRect(x: 332, y: 32, width: 40, height: 40))
        #expect(layout.rect(of: picker.at(0, 9)) == NSRect(x: 12, y: 72, width: 40, height: 40))
        // Eleven faces make two rows; Home's header follows them.
        #expect(layout.sections[1].top == 112)
        #expect(layout.rect(of: picker.at(1, 0)).minY == 144)
        #expect(layout.position(at: NSPoint(x: 70, y: 50)) == picker.at(0, 1))
        #expect(layout.position(at: NSPoint(x: 70, y: 120)) == nil, "a header")
        #expect(layout.position(at: NSPoint(x: 140, y: 90)) == nil, "past the last face")
        #expect(layout.position(at: NSPoint(x: 8, y: 50)) == nil)
        #expect(picker.grid.headers[0]?.stringValue == "Frequently Used")
        #expect(picker.grid.headers[0]?.frame.minX == 16, "where the first emoji's box starts")
    }

    @Test
    func onlyTheCellsThatShowHaveViewsCustomEmojiFromTheImageTier() throws {
        let grid = picker.grid
        let shown = picker.clip.bounds.insetBy(dx: 0, dy: -40)

        #expect(!grid.cells.isEmpty)
        // Nine columns over the 340 that show and a row more on each side.
        #expect(grid.cells.count <= 9 * 11)
        #expect(grid.cells.allSatisfy { shown.intersects($0.value.frame) })
        let wave = try #require(grid.cells[picker.at(1, 0)])
        #expect(wave.picture.content?.key == .emoji(emojiId: EmojiId(rawValue: 7), animated: false))
        #expect(wave.glyph.isHidden)
        #expect(wave.picture.fallbackText == ":wave:")
        #expect(wave.picture.frame == NSRect(x: 4, y: 4, width: 32, height: 32))
        let face = try #require(grid.cells[picker.at(0, 0)])
        #expect(face.glyph.emoji == "😀")
        #expect(face.picture.isHidden)

        grid.scroll(to: 2000)

        #expect(grid.cells[picker.at(0, 0)] == nil, "scrolled away")
        #expect(grid.cells.count <= 9 * 11)
        #expect(grid.cells.values.allSatisfy { picker.clip.bounds.insetBy(dx: 0, dy: -40).intersects($0.frame) })
    }

    // The wheel, the trackpad and the scroller move the clip, not the grid.
    @Test
    func scrollingTheClipShowsItsCellsAndHeader() throws {
        let grid = picker.grid

        picker.clip.scroll(to: NSPoint(x: 0, y: 2000))
        picker.view.scrollView.reflectScrolledClipView(picker.clip)

        #expect(grid.cells[picker.at(0, 0)] == nil)
        #expect(!grid.cells.isEmpty)
        #expect(grid.cells.values.allSatisfy { picker.clip.bounds.insetBy(dx: 0, dy: -40).intersects($0.frame) })
        let top = try #require(grid.layout.section(at: 2000))
        #expect(picker.view.stickyTitle.stringValue == grid.sections[top].title)
    }

    @Test
    func aLockedEmojiIsDimmedWithTheNotAllowedCursor() throws {
        let grid = picker.grid
        let gone = try #require(grid.cells[picker.at(1, 2)])

        #expect(gone.alphaValue == 0.35)
        #expect(grid.cells[picker.at(1, 0)]?.alphaValue == 1)
        #expect(grid.cursor(at: picker.middle(of: picker.at(1, 2))) == .operationNotAllowed)
        #expect(grid.cursor(at: picker.middle(of: picker.at(1, 0))) == .pointingHand)
        #expect(grid.cursor(at: NSPoint(x: 70, y: 120)) == .arrow)
    }

    @Test
    func scrollingAndEmptySearchRefreshCursorUnderStationaryPointer() async throws {
        let grid = picker.grid
        var cursors: [NSCursor] = []
        grid.setCursor = { cursors.append($0) }
        // Rest the pointer on an unlocked emoji cell (section 0, item 0).
        let spot = picker.middle(of: picker.at(0, 0))
        grid.mouseMoved(with: try picker.mouse(.mouseMoved, at: spot))
        #expect(cursors.last == .pointingHand)
        let selectedBefore = picker.model.selection

        // Scroll so Home's section header (y = 112..144) slides under the stationary pointer.
        let delta = 120 - spot.y
        picker.clip.scroll(to: NSPoint(x: 0, y: delta))
        picker.view.scrollView.reflectScrolledClipView(picker.clip)
        #expect(cursors.last == .arrow)
        #expect(picker.model.selection == selectedBefore, "scrolling must not hijack selection")

        // Scroll back to top and rest on the unlocked emoji again.
        picker.clip.scroll(to: .zero)
        picker.view.scrollView.reflectScrolledClipView(picker.clip)
        grid.mouseMoved(with: try picker.mouse(.mouseMoved, at: spot))
        #expect(cursors.last == .pointingHand)

        // Filtering to empty results shrinks the grid under the stationary pointer: cursor resets.
        picker.type("zzz")
        try await eventually { picker.model.foundNothing }
        #expect(cursors.last == .arrow)
    }

    @Test
    func detachingHoveredGridResetsCursorAndClippedPointerSkipsRefresh() throws {
        let grid = picker.grid
        var cursors: [NSCursor] = []
        grid.setCursor = { cursors.append($0) }

        // A pointer recorded outside the scroll view's clip bounds must not change the cursor on tile.
        let outside = NSPoint(x: 20, y: -20)
        grid.mouseMoved(with: try picker.mouse(.mouseMoved, at: outside))
        cursors.removeAll()
        grid.tile()
        #expect(cursors.isEmpty)

        // Detaching a hovered grid from its window resets the cursor to arrow and clears hover state.
        let spot = picker.middle(of: picker.at(0, 0))
        grid.mouseMoved(with: try picker.mouse(.mouseMoved, at: spot))
        #expect(cursors.last == .pointingHand)
        cursors.removeAll()
        picker.window.contentView = NSView()
        #expect(cursors == [.arrow])
        cursors.removeAll()
        grid.tile()
        #expect(cursors.isEmpty)
    }

    @Test
    func theFirstEmojiIsLitAndTheFooterNamesIt() {
        let grid = picker.grid

        #expect(!grid.selectionView.isHidden)
        #expect(grid.selectionView.frame == grid.layout.rect(of: picker.at(0, 0)))
        #expect(picker.view.footerView.name.stringValue == ":grinning:")
        #expect(picker.view.footerView.detail.isHidden)
        #expect(picker.view.footerView.glyph.emoji == "😀")
    }

    @Test
    func thePointerSelectsWithoutScrollingAndTheFooterSaysTheServer() throws {
        let before = picker.clip.bounds.origin

        picker.grid.mouseMoved(with: try picker.mouse(.mouseMoved, at: picker.middle(of: picker.at(1, 0))))

        #expect(picker.model.selection == picker.at(1, 0))
        #expect(picker.grid.selectionView.frame == picker.grid.layout.rect(of: picker.at(1, 0)))
        #expect(picker.clip.bounds.origin == before)
        let footer = picker.view.footerView
        #expect(footer.name.stringValue == ":wave:")
        #expect(footer.detail.stringValue == "Home")
        #expect(!footer.picture.isHidden)
        #expect(footer.glyph.isHidden, "😀's glyph went")
        #expect(footer.picture.content?.key == .emoji(emojiId: EmojiId(rawValue: 7), animated: false))

        picker.grid.pointerMoved(to: picker.middle(of: picker.at(1, 2)))
        #expect(footer.detail.stringValue == "Unavailable: its server lost the boosts it needs")
    }

    @Test
    func theArrowKeysInTheFieldMoveTheSelection() {
        #expect(picker.command(#selector(NSResponder.moveRight(_:))))
        #expect(picker.model.selection == picker.at(0, 1))
        picker.command(#selector(NSResponder.moveDown(_:)))
        #expect(picker.model.selection == picker.at(0, 10))
        picker.command(#selector(NSResponder.moveLeft(_:)))
        #expect(picker.model.selection == picker.at(0, 9))
        picker.command(#selector(NSResponder.moveUp(_:)))
        #expect(picker.model.selection == picker.at(0, 0))
        #expect(!picker.command(#selector(NSResponder.selectAll(_:))), "the field's own")
    }

    @Test
    func shiftArrowKeysInTheFieldMoveTheSelection() {
        #expect(picker.command(#selector(NSResponder.moveRightAndModifySelection(_:))))
        #expect(picker.model.selection == picker.at(0, 1))
        #expect(picker.command(#selector(NSResponder.moveDownAndModifySelection(_:))))
        #expect(picker.model.selection == picker.at(0, 10))
        #expect(picker.command(#selector(NSResponder.moveLeftAndModifySelection(_:))))
        #expect(picker.model.selection == picker.at(0, 9))
        #expect(picker.command(#selector(NSResponder.moveUpAndModifySelection(_:))))
        #expect(picker.model.selection == picker.at(0, 0))
        #expect(!picker.command(#selector(NSResponder.selectAll(_:))), "the field's own")
    }

    @Test
    func aKeyMoveScrollsTheSelectionIntoViewBelowTheStickyHeader() {
        for _ in 0..<12 {
            picker.command(#selector(NSResponder.moveDown(_:)))
        }
        let selected = picker.grid.layout.rect(of: picker.model.selection!)
        let shown = picker.clip.bounds
        #expect(picker.clip.bounds.minY > 0, "it scrolled")
        #expect(selected.maxY <= shown.maxY)

        for _ in 0..<6 {
            picker.command(#selector(NSResponder.moveUp(_:)))
        }
        let up = picker.grid.layout.rect(of: picker.model.selection!)
        #expect(up.minY >= picker.clip.bounds.minY + EmojiGridLayout.header - 0.5)
        #expect(up.maxY <= picker.clip.bounds.maxY)
    }

    // The row above starts out of view: the move brings it out from under the pinned header.
    @Test
    func aKeyMoveUpRevealsTheRowBelowThePinnedHeader() {
        let grid = picker.grid
        grid.scroll(to: grid.layout.rect(of: picker.at(3, 9)).minY - 5)
        picker.model.select(picker.at(3, 9))

        picker.command(#selector(NSResponder.moveUp(_:)))

        #expect(picker.model.selection == picker.at(3, 0))
        #expect(grid.layout.rect(of: picker.at(3, 0)).minY == picker.clip.bounds.minY + EmojiGridLayout.header)
    }

    @Test
    func enterPicksTheSelectionAndCloses() async throws {
        picker.command(#selector(NSResponder.moveRight(_:)))

        #expect(picker.command(#selector(NSResponder.insertNewline(_:))))

        #expect(!picker.model.isOpen)
        try await eventually { picker.made == [":smiley: from picker"] }
    }

    @Test
    func shiftEnterPicksAndKeepsItOpen() async throws {
        picker.view.modifiers = { .shift }

        picker.command(#selector(NSResponder.insertNewline(_:)))

        #expect(picker.model.isOpen)
        try await eventually { picker.made == [":grinning: from picker"] }
    }

    @Test
    func aClickPicksAndClosesAndShiftKeepsItOpen() async throws {
        picker.grid.click(at: picker.middle(of: picker.at(1, 0)), shift: true)
        #expect(picker.model.isOpen)
        try await eventually { picker.made == [":wave: from picker"] }

        picker.grid.click(at: picker.middle(of: picker.at(0, 2)), shift: false)
        #expect(!picker.model.isOpen)
        try await eventually { picker.made == [":wave: from picker", ":smile: from picker"] }
    }

    // As a button: the release over the emoji pressed picks it, with Shift as it is then.
    @Test
    func aPickHappensOnTheReleaseOverTheEmojiPressed() async throws {
        let wave = picker.middle(of: picker.at(1, 0))

        picker.grid.mouseDown(with: try picker.mouse(.leftMouseDown, at: wave))
        #expect(picker.model.isOpen)
        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: wave, shift: true))
        #expect(picker.model.isOpen)
        try await eventually { picker.made == [":wave: from picker"] }

        picker.grid.mouseDown(with: try picker.mouse(.leftMouseDown, at: wave))
        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: wave))
        #expect(!picker.model.isOpen)
    }

    @Test
    func aPressDraggedOffItsEmojiPicksNothing() throws {
        picker.grid.mouseDown(with: try picker.mouse(.leftMouseDown, at: picker.middle(of: picker.at(1, 0))))
        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: picker.middle(of: picker.at(1, 1))))
        picker.grid.mouseDown(with: try picker.mouse(.leftMouseDown, at: picker.middle(of: picker.at(0, 0))))
        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: NSPoint(x: 70, y: 120)))
        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: picker.middle(of: picker.at(0, 0))))

        #expect(picker.model.isOpen, "a header, then a release without its press")
    }

    @Test
    func aReloadBetweenMouseDownAndMouseUpCancelsThePress() throws {
        let point = picker.middle(of: picker.at(1, 0))
        picker.grid.mouseDown(with: try picker.mouse(.leftMouseDown, at: point))
        picker.account.reactionsStore.picker.withLock { store in
            store.servers[0].emojis.insert(pickerCustom(6, "new"), at: 0)
        }
        picker.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 1))]))

        picker.grid.mouseUp(with: try picker.mouse(.leftMouseUp, at: point))

        #expect(picker.model.isOpen)
        #expect(picker.made.isEmpty)
    }

    @Test
    func returnOrAClickOnALockedEmojiSoundsTheRefusal() throws {
        var refused = 0
        picker.view.refuse = { refused += 1 }

        picker.grid.click(at: picker.middle(of: picker.at(1, 2)), shift: false)
        #expect(refused == 1)
        picker.command(#selector(NSResponder.insertNewline(_:)))
        #expect(refused == 2, "the locked one stays selected")
        picker.grid.click(at: picker.middle(of: picker.at(1, 0)), shift: true)

        #expect(refused == 2)
        #expect(picker.model.isOpen)
    }

    // A window hands a wheel event to the view its frame view finds under the pointer, which
    // passes it up its responders.
    @Test
    func theWheelOverThePinnedHeaderReachesTheGridsScrollView() throws {
        let view = picker.view
        #expect(!view.sticky.isHidden)
        let band = view.convert(NSPoint(x: view.sticky.frame.midX, y: view.sticky.frame.midY), to: nil)

        var responder: NSResponder? = try #require(picker.window.contentView?.superview?.hitTest(band))
        while let next = responder, next !== view.scrollView {
            responder = next.nextResponder
        }

        #expect(responder === view.scrollView)
    }

    // A pick without Shift closes at once, before its reaction goes out.
    @Test
    func aClickOnALockedEmojiOrAHeaderPicksNothing() async throws {
        picker.grid.click(at: picker.middle(of: picker.at(1, 2)), shift: false)
        picker.grid.click(at: NSPoint(x: 70, y: 120), shift: false)

        #expect(picker.model.isOpen)
        picker.grid.click(at: picker.middle(of: picker.at(1, 0)), shift: false)
        try await eventually { !picker.made.isEmpty }
        #expect(picker.made == [":wave: from picker"])
    }

    @Test
    func escapeOrCommandPeriodInTheFieldClosesIt() {
        #expect(picker.command(#selector(NSResponder.cancelOperation(_:))))

        #expect(!picker.model.isOpen)
    }

    @Test
    func theStripHasASectionsButtonsWithALineBeforeUnicodesGroups() throws {
        let strip = picker.view.strip
        let buttons = strip.buttons

        #expect(buttons.count == picker.model.sections.count)
        #expect(buttons[0].image != nil, "a symbol")
        #expect(buttons[1].icon == nil)
        #expect(buttons[1].initials.stringValue == "H")
        #expect(!buttons[1].initials.isHiddenOrHasHiddenAncestor)
        #expect(buttons.map(\.toolTip).prefix(4) == ["Frequently Used", "Home", "Other", "Smileys & Emotion"])
        #expect(buttons[0].frame == NSRect(x: 8, y: 8, width: 32, height: 32))
        #expect(!strip.line.isHidden)
        #expect(strip.line.frame.minY > buttons[2].frame.maxY)
        #expect(strip.line.frame.maxY < buttons[3].frame.minY)
        #expect(strip.lit == 0)
        #expect(buttons[0].isLit)
    }

    @Test
    func aStripButtonShowsItsSectionsTopAndLightsUp() throws {
        let strip = picker.view.strip

        strip.buttons[4].click()

        #expect(picker.model.selection == picker.at(4, 0))
        #expect(picker.clip.bounds.minY == picker.grid.layout.sections[4].top)
        #expect(strip.lit == 4)
        #expect(strip.buttons[4].isLit)
        #expect(!strip.buttons[0].isLit)
        #expect(picker.view.stickyTitle.stringValue == "People & Body")
        #expect(strip.buttons[4].layer?.backgroundColor == strip.buttons[4].resolved(Palette.selectedBackground))
        #expect(strip.buttons[0].layer?.backgroundColor == nil)
    }

    @Test
    func aStripButtonOutOfSightScrollsTheStripToIt() throws {
        let strip = picker.view.strip
        let flags = try #require(strip.buttons.last)
        #expect(!strip.scrollView.documentVisibleRect.contains(flags.frame), "below what the strip shows")

        flags.click()

        #expect(picker.model.selection == picker.at(picker.model.sections.count - 1, 0))
        #expect(strip.lit == strip.buttons.count - 1)
        #expect(strip.scrollView.documentVisibleRect.contains(flags.frame))
    }

    @Test
    func theGridScrollsToItsEndAtMost() {
        picker.grid.scroll(to: picker.grid.frame.height)

        #expect(picker.clip.bounds.maxY == picker.grid.frame.height)
    }

    // A server renamed while the picker is open.
    @Test
    func theStripTakesAServersNewName() throws {
        let strip = picker.view.strip
        picker.account.reactionsStore.picker.withLock { $0.names[GuildId(rawValue: 1)] = "Garden" }

        strip.show(try picker.sectionsNow())

        let home = strip.buttons[1]
        #expect(home.toolTip == "Garden")
        #expect(home.accessibilityLabel() == "Garden")
        #expect(home.initials.stringValue == "G")
    }

    // The grid's top lights its button again once the strip is built anew.
    @Test
    func theStripTakesAServersNewIconLit() throws {
        let strip = picker.view.strip
        let icon = ImageKey.guildIcon(guildId: GuildId(rawValue: 2), hash: "abc")
        picker.account.reactionsStore.picker.withLock { $0.icons[GuildId(rawValue: 2)] = icon }
        #expect(strip.buttons[0].isLit)

        strip.show(try picker.sectionsNow())
        picker.grid.tile()

        #expect(strip.buttons[2].icon == icon)
        #expect(strip.buttons[2].picture.content?.key == icon)
        #expect(strip.buttons[0].isLit)
    }

    @Test
    func aServersIconCoversItsInitialsUnlessItFails() async throws {
        let icon = ImageKey.guildIcon(guildId: GuildId(rawValue: 1), hash: "abc")
        let picker = try PickerHarness(icons: [GuildId(rawValue: 1): icon])
        let home = picker.view.strip.buttons[1]
        #expect(home.tile.isHidden)

        picker.view.images = ImageCache(source: FakeImageSource.failing())
        try await eventually { home.picture.failed }

        #expect(!home.tile.isHidden)
        #expect(home.initials.stringValue == "H")
        #expect(!home.initials.isHiddenOrHasHiddenAncestor)
    }

    // A server's icon is drawn alone, also while it loads: its transparent pixels show what's behind.
    @Test
    func aServersInitialsDontShowWhileItsIconLoadsOrUnderIt() async throws {
        let icon = ImageKey.guildIcon(guildId: GuildId(rawValue: 1), hash: "abc")
        let picker = try PickerHarness(icons: [GuildId(rawValue: 1): icon])
        let home = picker.view.strip.buttons[1]
        picker.view.images = ImageCache(source: FakeImageSource.stalling())
        #expect(home.picture.isLoading)
        #expect(home.initials.isHiddenOrHasHiddenAncestor)

        let files = TestImages()
        picker.view.images = ImageCache(
            source: FakeImageSource.serving(try files.png("icon", pixels: 48, color: [0, 0, 0, 0]), pixels: 48))
        try await eventually { home.picture.hasImage }

        #expect(home.initials.isHiddenOrHasHiddenAncestor)
        withExtendedLifetime(files) {}
    }

    @Test
    func theStickyHeaderNamesTheSectionAtTheTopAndTheNextPushesItUp() {
        let grid = picker.grid
        let next = grid.layout.sections[4].top

        grid.scroll(to: next - 50)
        #expect(picker.view.stickyTitle.stringValue == "Smileys & Emotion")
        #expect(picker.view.stickyBand(offset: 0))

        grid.scroll(to: next - 10)
        #expect(picker.view.stickyTitle.stringValue == "Smileys & Emotion")
        #expect(picker.view.stickyBand(offset: -22))
        #expect(picker.view.sticky.isFlipped)
        #expect(picker.view.convert(picker.view.stickyTitle.frame, from: picker.view.stickyTitle.superview).minY == 42, "12 into a band 22 above the grid's top")
        // What the header covers takes no pointer.
        #expect(grid.position(at: NSPoint(x: 70, y: grid.visibleRect.minY + 5)) == nil)
        #expect(picker.view.sticky.subviews.first?.layer?.backgroundColor == picker.view.layer?.backgroundColor)
        #expect(picker.view.layer?.backgroundColor != nil, "the band hides the emoji under it")
    }

    @Test
    func typingSearchesAndTheResultsHaveNoHeader() async throws {
        let found = try PickerHarness(found: ["o": [pickerEmoji("👌"), .custom(emoji: pickerCustom(21, "ok", in: 2))]])

        found.type("o")
        try await eventually { found.model.sections.first?.kind == .results }

        let grid = found.grid
        #expect(grid.headers.isEmpty)
        #expect(grid.layout.rect(of: found.at(0, 0)) == NSRect(x: 12, y: 12, width: 40, height: 40))
        #expect(found.view.sticky.isHidden)
        #expect(found.view.strip.lit == nil)
        #expect(!found.view.strip.buttons.isEmpty, "the strip stays")
        #expect(!found.view.field.clearButton.isHidden)
        #expect(found.view.empty.isHidden)
        #expect(found.view.footerView.name.stringValue == ":ok_hand:")
        // The cells and headers from before lie hidden for later.
        #expect(grid.subviews.filter { $0 is PickerEmojiCell && !$0.isHidden }.count == 2)
        #expect(!grid.subviews.contains { $0 is NSTextField && !$0.isHidden })
    }

    @Test
    func aNewSearchShowsItsResultsFromTheTop() async throws {
        let many = (0..<100).map { PickerEmoji.custom(emoji: pickerCustom(100 + UInt64($0), "a\($0)")) }
        let found = try PickerHarness(found: ["a": many])
        found.grid.scroll(to: 2000)

        found.type("a")
        try await eventually { found.model.sections.first?.kind == .results }

        #expect(found.clip.bounds.minY == 0)
        #expect(found.grid.cells[found.at(0, 0)] != nil)
    }

    // A server's emoji or what may be used changed: the lists are read again where the user is.
    @Test
    func aReReadKeepsTheScroll() {
        picker.grid.scroll(to: 1000)

        picker.model.onChange(.sections(fromTop: false))

        #expect(picker.clip.bounds.minY == 1000)
    }

    // A server's emoji come or go while the picker is open: rows more or fewer above the reader.
    @Test(arguments: [(3, 12), (12, 3), (3, 0)])
    func aReReadKeepsWhatShowsInPlaceWhenRowsAboveItChange(from: Int, to: Int) throws {
        let grid = picker.grid
        func home(_ count: Int) {
            picker.account.reactionsStore.picker.withLock { store in
                store.servers[0] = EmojiSection(
                    guildId: GuildId(rawValue: 1),
                    emojis: (0..<count).map { pickerCustom(40 + UInt64($0), "new\($0)") })
            }
            picker.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 1))]))
        }
        home(from)
        grid.scroll(to: 1000)
        let shown = picker.clip.bounds
        let seen = try #require(
            grid.cells.keys.sorted { ($0.section, $0.item) < ($1.section, $1.item) }
                .first { grid.layout.rect(of: $0).minY >= shown.minY + EmojiGridLayout.header })
        let section = picker.model.sections[seen.section]
        let emoji = section.items[seen.item].id
        let place = grid.layout.rect(of: seen).minY - shown.minY

        home(to)

        let index = try #require(picker.model.sections.firstIndex { $0.kind == section.kind })
        let item = try #require(picker.model.sections[index].items.firstIndex { $0.id == emoji })
        #expect(grid.layout.rect(of: picker.at(index, item)).minY - picker.clip.bounds.minY == place)
    }

    // Home's band is at the top with its one row under it; Home loses its emoji.
    @Test
    func aReReadWithoutTheSectionAtTheTopKeepsTheNextOnesEmojiInPlace() throws {
        let grid = picker.grid
        grid.scroll(to: grid.layout.sections[1].top)
        let place = grid.layout.rect(of: picker.at(2, 0)).minY - picker.clip.bounds.minY
        picker.account.reactionsStore.picker.withLock { $0.servers[0].emojis = [] }

        picker.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 1))]))

        #expect(picker.model.sections[1].kind == .server(GuildId(rawValue: 2)))
        #expect(grid.layout.rect(of: picker.at(1, 0)).minY - picker.clip.bounds.minY == place)
    }

    // Other's row lies under the pinned band and gets a second one below it. The first emoji that
    // show are the smileys', which are in Frequently Used too.
    @Test
    func aRowMoreUnderThePinnedBandLeavesWhatShowsInPlace() throws {
        let grid = picker.grid
        grid.scroll(to: grid.layout.rect(of: picker.at(2, 0)).minY)
        #expect(grid.covered == EmojiGridLayout.header)
        let place = grid.layout.rect(of: picker.at(3, 0)).minY - picker.clip.bounds.minY
        picker.account.reactionsStore.picker.withLock { store in
            store.servers[1].emojis += (0..<9).map { pickerCustom(50 + UInt64($0), "more\($0)", in: 2) }
        }

        picker.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 2))]))

        #expect(grid.layout.sections[2].count == 11)
        #expect(grid.layout.rect(of: picker.at(3, 0)).minY - picker.clip.bounds.minY == place)
    }

    @Test
    func aReReadReusesExistingCellsByItemIdentityWhenPositionsShift() throws {
        let waveCell = try #require(picker.grid.cells[picker.at(1, 0)])
        picker.account.reactionsStore.picker.withLock { store in
            store.servers[0].emojis.insert(pickerCustom(6, "new"), at: 0)
        }

        picker.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 1))]))

        #expect(picker.grid.cells[picker.at(1, 1)] === waveCell)
    }

    @Test
    func programmaticScrollReportsTheTopSectionOnce() {
        var topCalls = 0
        let previous = picker.grid.onTop
        picker.grid.onTop = { top in
            topCalls += 1
            previous(top)
        }

        picker.grid.scroll(to: 1000)

        #expect(topCalls == 1)
    }

    // The lists changed during a search: its answer comes again, a row of results fewer above.
    @Test
    func aSearchAskedAgainKeepsWhatShowsInPlace() async throws {
        let many = (0..<300).map { PickerEmoji.custom(emoji: pickerCustom(100 + UInt64($0), "a\($0)")) }
        let found = try PickerHarness(found: ["a": many])
        found.type("a")
        try await eventually { found.model.sections.first?.kind == .results }
        found.grid.scroll(to: 400)
        let place = found.grid.layout.rect(of: found.at(0, 90)).minY - found.clip.bounds.minY
        #expect(place == 12, "the first row that shows whole")
        found.account.reactionsStore.picker.withLock { store in
            store.found["a"] = Array(many.dropFirst(9))
            store.servers[0].emojis = []
        }

        found.reactions.apply(EventBatch([.guildEmojisChanged(guildId: GuildId(rawValue: 1))]))
        try await eventually { found.model.sections.first?.items.count == 291 }

        #expect(found.grid.layout.rect(of: found.at(0, 81)).minY - found.clip.bounds.minY == place)
    }

    @Test
    func stripAndFooterStayCurrentWhenServersChangeDuringSearch() async throws {
        let wave = PickerEmoji.custom(emoji: pickerCustom(7, "wave"))
        let found = try PickerHarness(found: ["wave": [wave]])
        found.type("wave")
        try await eventually { found.model.sections.first?.kind == .results }
        #expect(found.view.footerView.detail.stringValue == "Home")
        #expect(found.view.strip.buttons.map(\.kind).contains(.server(GuildId(rawValue: 2))))

        found.account.reactionsStore.picker.withLock { store in
            store.servers[1].emojis = []
            store.names[GuildId(rawValue: 1)] = "Renamed"
        }
        found.reactions.apply(
            EventBatch([
                .guildEmojisChanged(guildId: GuildId(rawValue: 2)),
                .guildUpdated(guildId: GuildId(rawValue: 1)),
            ]))
        try await eventually { found.model.answersHandled == 2 }

        #expect(!found.view.strip.buttons.map(\.kind).contains(.server(GuildId(rawValue: 2))))
        #expect(found.view.footerView.detail.stringValue == "Renamed")
    }

    @Test
    func stripAndFooterStayCurrentWhenAGuildRenamesDuringSearch() async throws {
        let wave = PickerEmoji.custom(emoji: pickerCustom(7, "wave"))
        let found = try PickerHarness(found: ["wave": [wave]])
        found.type("wave")
        try await eventually { found.model.sections.first?.kind == .results }
        let before = try #require(found.view.strip.buttons.first { $0.kind == .server(GuildId(rawValue: 1)) })
        #expect(before.name == "Home")
        #expect(found.view.footerView.detail.stringValue == "Home")

        found.account.reactionsStore.picker.withLock { store in
            store.names[GuildId(rawValue: 1)] = "Renamed"
        }
        found.reactions.apply(EventBatch([.guildUpdated(guildId: GuildId(rawValue: 1))]))
        try await eventually { found.model.answersHandled == 2 }

        let after = try #require(found.view.strip.buttons.first { $0.kind == .server(GuildId(rawValue: 1)) })
        #expect(after.name == "Renamed")
        #expect(after.toolTip == "Renamed")
        #expect(after.accessibilityLabel() == "Renamed")
        #expect(after.initials.stringValue == "R")
        #expect(found.view.footerView.detail.stringValue == "Renamed")
    }

    @Test
    func stripStaysCurrentWhenAGuildIconChangesDuringSearch() async throws {
        let oldIcon = ImageKey.guildIcon(guildId: GuildId(rawValue: 2), hash: "old")
        let newIcon = ImageKey.guildIcon(guildId: GuildId(rawValue: 2), hash: "new")
        let wave = PickerEmoji.custom(emoji: pickerCustom(7, "wave"))
        let found = try PickerHarness(found: ["wave": [wave]], icons: [GuildId(rawValue: 2): oldIcon])
        found.type("wave")
        try await eventually { found.model.sections.first?.kind == .results }
        let before = try #require(found.view.strip.buttons.first { $0.kind == .server(GuildId(rawValue: 2)) })
        #expect(before.icon == oldIcon)

        found.account.reactionsStore.picker.withLock { store in
            store.icons[GuildId(rawValue: 2)] = newIcon
        }
        found.reactions.apply(EventBatch([.guildUpdated(guildId: GuildId(rawValue: 2))]))
        try await eventually { found.model.answersHandled == 2 }

        let after = try #require(found.view.strip.buttons.first { $0.kind == .server(GuildId(rawValue: 2)) })
        #expect(after.icon == newIcon)
        #expect(after.picture.content?.key == newIcon)
    }

    @Test
    func aSearchThatFindsNothingSaysSo() async throws {
        picker.type("zzz")
        try await eventually { picker.model.foundNothing }

        #expect(!picker.view.empty.isHidden)
        #expect(picker.view.empty.stringValue == "No emoji match your search")
        #expect(picker.view.footerView.name.stringValue.isEmpty)
        #expect(picker.grid.selectionView.isHidden)
    }

    @Test
    func aStripButtonEndsASearchAndEmptiesTheField() async throws {
        picker.type("zzz")
        try await eventually { picker.model.foundNothing }

        picker.view.strip.buttons[1].click()

        #expect(picker.view.field.text.stringValue.isEmpty)
        #expect(picker.view.field.clearButton.isHidden)
        #expect(picker.model.selection == picker.at(1, 0))
        #expect(picker.view.empty.isHidden)
    }

    @Test
    func aStripButtonClearsABlankQueryInTheField() {
        picker.type(":")
        #expect(!picker.view.field.clearButton.isHidden)
        #expect(picker.model.query == ":")

        picker.view.strip.buttons[1].click()

        #expect(picker.model.query.isEmpty)
        #expect(picker.view.field.text.stringValue.isEmpty)
        #expect(picker.view.field.clearButton.isHidden)
        #expect(picker.model.selection == picker.at(1, 0))
    }

    @Test
    func aStripButtonClearsAnInFlightQueryInTheField() {
        picker.type("wa")
        #expect(!picker.view.field.clearButton.isHidden)

        picker.view.strip.buttons[1].click()

        #expect(picker.model.query.isEmpty)
        #expect(picker.view.field.text.stringValue.isEmpty)
        #expect(picker.view.field.clearButton.isHidden)
        #expect(picker.model.selection == picker.at(1, 0))
    }

    @Test
    func theClearButtonBrowsesAgain() async throws {
        picker.type("zzz")
        try await eventually { picker.model.foundNothing }

        picker.window.makeFirstResponder(nil)

        picker.view.field.clearButton.click()

        #expect(picker.model.query.isEmpty)
        #expect(picker.model.sections.first?.kind == .recent)
        #expect((picker.window.firstResponder as? NSTextView)?.delegate === picker.view.field.text)
    }

    @Test
    func voiceOverReadsEachEmojiAsAButtonAndPressesIt() async throws {
        let grid = picker.grid
        let face = try #require(grid.cells[picker.at(0, 0)])
        let gone = try #require(grid.cells[picker.at(1, 2)])

        #expect(face.accessibilityRole() == .button)
        #expect(face.accessibilityLabel() == "grinning")
        #expect(gone.accessibilityLabel() == "gone")
        #expect(gone.accessibilityHelp() == "Unavailable: its server lost the boosts it needs")
        #expect(!gone.isAccessibilityEnabled())
        #expect((grid.accessibilityChildren()?.first as? PickerEmojiCell) === face)

        #expect(face.accessibilityPerformPress())
        #expect(!picker.model.isOpen)
        try await eventually { picker.made == [":grinning: from picker"] }
    }

    @Test
    func anAnimatedEmojiPlaysOnlyInTheKeyWindowByTheSettingOrSelected() throws {
        let view = picker.view
        var key = false
        view.isKey = { key }
        view.motion = MotionPolicy(settings: displayDefaults(), reduceMotion: false)
        let cat = try #require(picker.grid.cells[picker.at(1, 1)])
        #expect(!cat.picture.animates, "not in the key window")

        key = true
        picker.notifications.post(name: NSWindow.didBecomeKeyNotification, object: picker.window)
        #expect(cat.picture.animates, "the setting plays every animated one that shows")
        key = false
        picker.notifications.post(name: NSWindow.didResignKeyNotification, object: picker.window)
        #expect(!cat.picture.animates)

        key = true
        view.motion = MotionPolicy(settings: displayDefaults(), reduceMotion: true)
        #expect(!cat.picture.animates, "reduced motion: only the selected one")
        picker.grid.pointerMoved(to: picker.middle(of: picker.at(1, 1)))
        #expect(cat.picture.animates)
        #expect(view.footerView.picture.animates)
    }

    @Test
    func movingPickerOutOfWindowDropsWindowKeyObservers() throws {
        let view = picker.view
        var key = false
        view.isKey = { key }
        view.motion = MotionPolicy(settings: displayDefaults(), reduceMotion: false)
        let cat = try #require(picker.grid.cells[picker.at(1, 1)])
        #expect(!cat.picture.animates)

        let oldWindow = picker.window
        oldWindow.contentView = NSView()
        key = true
        picker.notifications.post(name: NSWindow.didBecomeKeyNotification, object: oldWindow)
        #expect(!cat.picture.animates, "old window observer must be detached")
    }

    // Hidden cells kept for later play nothing.
    @Test
    func emojiOutOfSightStopPlaying() async throws {
        let party = (0..<100).map { PickerEmoji.custom(emoji: pickerCustom(100 + UInt64($0), "party", animated: true)) }
        let found = try PickerHarness(found: ["party": party])
        found.view.isKey = { true }
        found.view.motion = MotionPolicy(settings: displayDefaults(), reduceMotion: false)
        found.type("party")
        try await eventually { found.model.sections.first?.kind == .results }
        let grid = found.grid
        var spares: [PickerEmojiCell] { grid.subviews.compactMap { $0 as? PickerEmojiCell }.filter(\.isHidden) }
        #expect(grid.cells.values.allSatisfy { $0.picture.animates })

        grid.scroll(to: 2000)
        #expect(!spares.isEmpty, "the last row has one emoji: fewer cells show at the end")
        #expect(!spares.contains { $0.picture.animates })

        found.type("partyx")
        try await eventually { found.model.foundNothing }
        #expect(grid.cells.isEmpty)
        #expect(!spares.contains { $0.picture.animates })
    }

    @Test
    func retiredSpareCellsClearTheirItemAndImageState() async throws {
        let party = (0..<100).map { PickerEmoji.custom(emoji: pickerCustom(100 + UInt64($0), "party")) }
        let found = try PickerHarness(found: ["party": party])
        found.view.images = ImageCache(source: FakeImageSource.stalling())
        found.type("party")
        try await eventually { found.model.sections.first?.kind == .results }
        let grid = found.grid
        var spares: [PickerEmojiCell] { grid.subviews.compactMap { $0 as? PickerEmojiCell }.filter(\.isHidden) }
        #expect(grid.cells.values.allSatisfy { $0.picture.content != nil && $0.picture.isLoading })

        grid.scroll(to: 2000)
        #expect(!spares.isEmpty)
        #expect(spares.allSatisfy { $0.item == nil && $0.position == nil && $0.picture.content == nil && !$0.picture.hasImage && !$0.picture.isLoading })

        found.type("partyx")
        try await eventually { found.model.foundNothing }
        #expect(grid.cells.isEmpty)
        #expect(!spares.isEmpty)
        #expect(spares.allSatisfy { $0.item == nil && $0.position == nil && $0.picture.content == nil && !$0.picture.hasImage && !$0.picture.isLoading })
    }
}

extension EmojiPickerView {
    func stickyBand(offset: CGFloat) -> Bool {
        sticky.subviews.first?.frame.minY == offset
    }
}

extension NSView {
    /// `color` as the view's appearance draws it.
    func resolved(_ color: NSColor) -> CGColor {
        var drawn = color.cgColor
        effectiveAppearance.performAsCurrentDrawingAppearance { drawn = color.cgColor }
        return drawn
    }
}

// The hand right of the search field and the list of tones it opens over itself.
@MainActor
struct SkinToneSelectorTests {
    let picker: PickerHarness

    init() throws {
        picker = try PickerHarness(tone: .medium)
    }

    var list: SkinToneListView { picker.view.toneList }

    func open() {
        picker.view.toneButton.click()
    }

    @Test
    func theHandShowsTheToneAndNamesItForVoiceOver() {
        let button = picker.view.toneButton

        #expect(button.glyph.emoji == "👏🏽")
        #expect(button.accessibilityLabel() == "Select emoji skin tone, Medium skin tone")
        #expect(button.accessibilityRole() == .button)
        #expect(button.toolTip == nil)
        #expect(list.isHidden)
    }

    @Test
    func aClickOpensTheListOverTheHandWithTheToneFirst() {
        open()

        #expect(!list.isHidden)
        #expect(list.frame == NSRect(x: 387, y: 9, width: 34, height: 194))
        #expect(list.choices.map(\.glyph.emoji) == ["👏🏽", "👏", "👏🏻", "👏🏼", "👏🏾", "👏🏿"])
        #expect(
            list.choices.map { $0.accessibilityLabel() ?? "" } == [
                "Medium skin tone", "None", "Light skin tone", "Medium-light skin tone",
                "Medium dark skin tone", "Dark skin tone",
            ])
        #expect(list.choices.map(\.isLit) == [true, false, false, false, false, false])
        #expect(list.choices.map { $0.isAccessibilitySelected() } == [true, false, false, false, false, false])
        #expect(list.accessibilityRole() == .list)
        #expect(picker.view.subviews.last === list, "over everything")
    }

    @Test
    func aChoiceShowsEveryEmojiOfOnePersonInItsTone() throws {
        open()

        list.choices[5].click()

        #expect(list.isHidden)
        #expect(picker.account.reactionsStore.picker.withLock { $0.tone } == .dark)
        #expect(picker.view.toneButton.glyph.emoji == "👏🏿")
        picker.model.jump(to: .unicode(.peopleAndBody))
        let wave = try #require(picker.grid.cells.values.first { $0.item?.name == ":wave:" && $0.item?.key == nil })
        #expect(wave.glyph.emoji == "👋🏿")
        #expect(picker.view.footerView.name.stringValue == ":wave:")
    }

    @Test
    func upDownAndReturnChooseInTheListLeftAndRightDoNothing() {
        open()
        let selection = picker.model.selection

        #expect(picker.command(#selector(NSResponder.moveDown(_:))))
        #expect(picker.command(#selector(NSResponder.moveDownAndModifySelection(_:))))
        #expect(picker.command(#selector(NSResponder.moveLeft(_:))))
        #expect(picker.command(#selector(NSResponder.moveRight(_:))))
        #expect(list.choices.map(\.isLit) == [false, false, true, false, false, false])
        #expect(picker.model.selection == selection, "the grid stays")
        #expect(picker.command(#selector(NSResponder.insertNewline(_:))))

        #expect(list.isHidden)
        #expect(picker.model.skinTone == .light)
        #expect(picker.made.isEmpty, "Return chose a tone, not an emoji")
        #expect(picker.model.isOpen)
    }

    @Test
    func escapeClosesTheListThenThePicker() {
        open()

        #expect(picker.command(#selector(NSResponder.cancelOperation(_:))))
        #expect(list.isHidden)
        #expect(picker.model.isOpen)
        #expect(picker.command(#selector(NSResponder.cancelOperation(_:))))
        #expect(!picker.model.isOpen)
    }

    @Test
    func aPressElsewhereInThePickerClosesTheListAndPicksNothing() async throws {
        open()
        let point = picker.view.convert(picker.middle(of: picker.at(1, 0)), from: picker.grid)

        let hit = picker.view.hitTest(picker.view.convert(point, to: picker.view.superview))
        #expect(hit === picker.view.toneShield)
        picker.view.toneShield.mouseDown(with: try picker.mouse(.leftMouseDown, at: picker.middle(of: picker.at(1, 0))))

        #expect(list.isHidden)
        #expect(picker.model.isOpen)
        #expect(picker.made.isEmpty)
        #expect(picker.view.hitTest(picker.view.convert(point, to: picker.view.superview)) !== picker.view.toneShield)
    }

    @Test
    func typingClosesTheList() {
        open()

        picker.type("w")

        #expect(list.isHidden)
    }

    // The official picker's keys: without the list, every arrow moves the grid, with Shift too.
    @Test
    func afterTheListTheArrowsWithAndWithoutShiftMoveTheGridAgain() {
        open()
        picker.command(#selector(NSResponder.cancelOperation(_:)))

        picker.command(#selector(NSResponder.moveRight(_:)))
        #expect(picker.model.selection == picker.at(0, 1))
        picker.command(#selector(NSResponder.moveDownAndModifySelection(_:)))
        #expect(picker.model.selection == picker.at(0, 10))
        picker.command(#selector(NSResponder.moveLeftAndModifySelection(_:)))
        #expect(picker.model.selection == picker.at(0, 9))
        picker.command(#selector(NSResponder.moveUp(_:)))
        #expect(picker.model.selection == picker.at(0, 0))
        picker.command(#selector(NSResponder.moveRightAndModifySelection(_:)))
        #expect(picker.model.selection == picker.at(0, 1))
        #expect(picker.command(#selector(NSResponder.insertNewline(_:))))
        #expect(!picker.model.isOpen)
    }
}

// Where the picker stands and how it goes.
@MainActor
struct EmojiPickerPresenterTests {
    let window = NSRect(x: 0, y: 0, width: 1200, height: 800)
    let size = EmojiPickerView.size

    @Test
    func leftOfItsOpenerWithTheTopsAligned() {
        let anchor = NSRect(x: 700, y: 600, width: 150, height: 34)

        let frame = EmojiPickerPresenter.frame(beside: anchor, on: .left, size: size, in: window)

        #expect(frame.maxX == 692)
        #expect(frame.maxY == 634)
        #expect(frame.size == size)
    }

    @Test
    func rightOfItsOpenerWithTheTopsAligned() {
        let anchor = NSRect(x: 300, y: 600, width: 34, height: 30)

        let frame = EmojiPickerPresenter.frame(beside: anchor, on: .right, size: size, in: window)

        #expect(frame.minX == 342)
        #expect(frame.maxY == 630)
    }

    @Test
    func theOtherSideWhereThereIsNoRoomAndAlwaysInsideTheWindow() {
        let left = EmojiPickerPresenter.frame(
            beside: NSRect(x: 200, y: 600, width: 100, height: 34), on: .left, size: size, in: window)
        #expect(left.minX == 308, "no room on the left: right of it")

        let right = EmojiPickerPresenter.frame(
            beside: NSRect(x: 1000, y: 600, width: 34, height: 30), on: .right, size: size, in: window)
        #expect(right.maxX == 992, "no room on the right: left of it")

        let low = EmojiPickerPresenter.frame(
            beside: NSRect(x: 700, y: 100, width: 150, height: 34), on: .left, size: size, in: window)
        #expect(low.minY == 8, "pushed up from the window's bottom")

        let narrow = NSRect(x: 0, y: 0, width: 600, height: 800)
        let squeezed = EmojiPickerPresenter.frame(
            beside: NSRect(x: 300, y: 600, width: 150, height: 34), on: .left, size: size, in: narrow)
        #expect(squeezed.minX >= 8 && squeezed.maxX <= 592)
    }

    // Closed, it hands the key back to the session's window.
    @Test
    func thePanelIsAKeyDialogWithTheFieldFocusedAndEscapeClosesIt() throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        window.orderFront(nil)
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        var keyed: [NSWindow] = []
        presenter.windows.focus = WindowFocus(
            makeKey: { keyed.append($0) }, keyWindow: { keyed.last }, notifications: NotificationCenter())
        var closed = 0
        presenter.onClose = { closed += 1 }

        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)

        let panel = try #require(presenter.windows.panel)
        let view = try #require(presenter.view)
        #expect(panel.contentView === view)
        #expect(panel.accessibilitySubrole() == .dialog)
        #expect(panel.accessibilityLabel() == "Reaction Picker")
        #expect(keyed == [panel])
        #expect((panel.firstResponder as? NSTextView)?.delegate === view.field.text)
        #expect(presenter.windows.shield != nil, "a press outside closes it")

        let escape = try #require(escapeKey(windowNumber: panel.windowNumber))
        panel.sendEvent(escape)

        #expect(presenter.windows.panel == nil)
        #expect(!picker.model.isOpen)
        #expect(closed == 1)
        #expect(keyed == [panel, window])
    }

    @Test
    func aPressOnTheShieldClosesIt() throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        presenter.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let shield = try #require(presenter.windows.shield)

        shield.onPress()

        #expect(presenter.windows.panel == nil)
        #expect(!picker.model.isOpen)
    }

    // The session's window (after ⌘`, an alert on it) or another window taking the key closes it
    // and keeps the key; the panel taking it back, or another app coming forward, doesn't.
    @Test
    func anotherWindowTakingTheKeyClosesItAndKeepsTheKey() async throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        var keyed: [NSWindow] = []
        let notifications = NotificationCenter()
        presenter.windows.focus = WindowFocus(
            makeKey: { keyed.append($0) }, keyWindow: { keyed.last }, notifications: notifications)
        var closed = 0
        presenter.onClose = { closed += 1 }
        let take = { (key: NSWindow) in
            keyed.append(key)
            notifications.post(name: NSWindow.didBecomeKeyNotification, object: key)
        }
        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let panel = try #require(presenter.windows.panel)

        take(panel)
        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)
        await nextMainTurns(1)
        #expect(presenter.windows.panel === panel && picker.model.isOpen)
        notifications.post(name: NSApplication.didBecomeActiveNotification, object: NSApp)

        take(window)
        try await eventually { presenter.windows.panel == nil }
        #expect(!picker.model.isOpen)
        #expect(closed == 1)
        #expect(panel.parent == nil)
        #expect(keyed == [panel, panel, window], "nothing took the key from the session's window")

        let again = try PickerHarness.makeModel()
        presenter.show(
            again.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let reopened = try #require(presenter.windows.panel)
        let other = TestWindow.make(size: NSSize(width: 300, height: 200))
        defer { other.close() }
        take(other)
        try await eventually { presenter.windows.panel == nil }
        #expect(!again.model.isOpen)
        #expect(closed == 2)
        #expect(keyed == [panel, panel, window, reopened, other], "nothing took the key from the other")
    }

    // Zoom, Fill and the tile commands reach the session's window while the picker has the key.
    @Test
    func theShieldFollowsItsWindowsSize() throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        window.orderFront(nil)
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        presenter.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let shield = try #require(presenter.windows.shield)
        #expect(shield.frame == window.frame)

        window.setFrame(NSRect(origin: window.frame.origin, size: NSSize(width: 1300, height: 900)), display: true)
        #expect(shield.frame == window.frame, "grown")

        window.setFrame(NSRect(origin: window.frame.origin, size: NSSize(width: 800, height: 600)), display: true)
        #expect(shield.frame == window.frame, "shrunk")

        window.setFrame(window.frame.insetBy(dx: -120, dy: -80), display: true)
        #expect(shield.frame == window.frame, "grown on every side, as zoomed")
    }

    // A theme chosen in the View menu while the picker is open.
    @Test
    func thePanelTakesItsWindowsNewLook() throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        window.appearance = NSAppearance(named: .darkAqua)
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        presenter.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let panel = try #require(presenter.windows.panel)
        let view = try #require(presenter.view)
        #expect(panel.effectiveAppearance.name == .darkAqua)
        let dark = view.layer?.backgroundColor

        window.appearance = NSAppearance(named: .aqua)

        #expect(panel.effectiveAppearance.name == .aqua)
        #expect(presenter.windows.shield?.effectiveAppearance.name == .aqua)
        #expect(view.layer?.backgroundColor == view.resolved(Palette.surfaceHigh))
        #expect(view.layer?.backgroundColor != dark)
    }

    @Test
    func aPickThatClosesTakesThePanelAway() async throws {
        let picker = try PickerHarness.makeModel()
        let window = TestWindow.make(size: NSSize(width: 1000, height: 700))
        defer { window.close() }
        let presenter = EmojiPickerPresenter()
        defer { presenter.close() }
        presenter.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        var closed = 0
        presenter.onClose = { closed += 1 }
        presenter.show(
            picker.model, beside: NSRect(x: 600, y: 500, width: 100, height: 34), on: .left, in: window,
            images: nil, motion: .default)
        let view = try #require(presenter.view)

        view.grid.click(at: NSPoint(x: 32, y: 52), shift: false)

        #expect(presenter.windows.panel == nil)
        #expect(closed == 1)
        try await eventually { picker.account.made.withLock { $0 } == [":grinning: from picker"] }
    }
}

// The picker from the list: the bar's Add Reaction, a row's add button, the menu's "View More"
// and a post's React to Post.
@MainActor
struct EmojiPickerListTests {
    let list = BarList(width: 1000, height: 560)
    let account = ReactionsAccount([], people: [:])

    init() {
        list.actions.picking = ReactionsModel(store: account.reactionsStore, account: account)
        list.controller.emojiPicker.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
    }

    func show(_ second: ReactionRow? = nil) {
        list.actions.bars[2] = ([.addReaction, .more], [.copyLink, .addReaction, .more])
        list.show([
            row(1, by: author(2, "Ray"), at: list.noon, content: "first"),
            row(2, by: author(2, "Ray"), at: list.noon + 10, content: "second").reacting(second),
            row(3, by: author(2, "Ray"), at: list.noon + 20, content: "third"),
        ])
    }

    var presenter: EmojiPickerPresenter { list.controller.emojiPicker }

    func screen(_ view: NSView) -> NSRect {
        list.window.convertToScreen(view.convert(view.bounds, to: nil))
    }

    func escape() throws {
        let panel = try #require(presenter.windows.panel)
        panel.sendEvent(try #require(escapeKey(windowNumber: panel.windowNumber)))
    }

    // The list in a split's left pane: room for the picker on both sides of the bar.
    @Test
    func addReactionInTheBarOpensThePickerLeftOfTheBar() throws {
        list.window.setContentSize(NSSize(width: 1600, height: 560))
        let content = NSView(frame: NSRect(x: 0, y: 0, width: 1600, height: 560))
        list.window.contentView = content
        list.controller.scrollView.frame = NSRect(x: 0, y: 0, width: 800, height: 560)
        content.addSubview(list.controller.scrollView)
        list.actions.bars[2] = ([.addReaction, .more], [.copyLink, .addReaction, .more])
        showHigh(list)
        try list.hover(2)
        let bar = list.window.convertToScreen(list.bar.convert(list.bar.bounds, to: nil))
        #expect(bar.maxX + 8 + EmojiPickerView.size.width <= list.window.frame.maxX - 8)

        try #require(list.bar.button(.addReaction)).click()

        #expect(list.actions.calls.contains("picker for 2 from picker"))
        let panel = try #require(list.controller.emojiPicker.windows.panel)
        #expect(panel.frame.maxX == bar.minX - 8)
        #expect(panel.frame.maxY == bar.maxY)
        #expect(list.controller.emojiPicker.model?.location == .picker)
        list.controller.emojiPicker.close()
    }

    /// Message 2 at the top of what shows: room under it for the picker's top to be its opener's.
    func showHigh(_ list: BarList, _ second: ReactionRow? = nil) {
        list.show(
            [
                row(1, by: author(2, "Ray"), at: list.noon, content: "first"),
                row(2, by: author(2, "Ray"), at: list.noon + 10, content: "second").reacting(second),
            ] + (3...20).map { row($0, by: author(3), at: list.noon + Double($0) * 120, content: "later") })
        list.scroll(to: list.table.rect(ofRow: list.index(of: 2)).minY - 40)
    }

    @Test
    func closingWithThePointerStillOnItsRowUnlightsAddReaction() throws {
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()

        try escape()

        #expect(presenter.windows.panel == nil)
        #expect(!list.bar.isHidden)
        #expect(list.hovered == [2])
        #expect(list.bar.button(.addReaction)?.isSelected == false)
    }

    // The official bar draws the yellow emoji though it reacts with the toned one; Akari draws what
    // a click sends.
    @Test
    func theBarsQuickReactionsComeInTheUsersTone() throws {
        account.reactionsStore.picker.withLock { picker in
            picker.tone = .medium
            picker.quick = ["👍", "💯"].map(pickerEmoji)
        }
        let second = row(2, by: author(2, "Ray"), at: list.noon + 10, content: "second")
        list.actions.quick[2] = try #require(list.actions.picking).quick(for: second)
        show()

        try list.hover(2)

        let thumbs = try #require(list.bar.quickButtons.first)
        #expect(thumbs.glyph.emoji == "👍🏽")
        #expect(thumbs.toolTip == ":thumbsup::skin-tone-3:\nClick to react")
        #expect(thumbs.accessibilityLabel() == "Click to react with thumbsup")
        #expect(list.bar.quickButtons.last?.glyph.emoji == "💯")
    }

    // The user's own reaction changes the bar's quick reactions: its buttons are made anew.
    @Test
    func aChangeOfItsRowKeepsAddReactionLit() throws {
        list.actions.quick[2] = [QuickReaction(emoji: .unicode("💯"), mine: false)]
        show()
        try list.hover(2)
        let add = try #require(list.bar.button(.addReaction))
        add.click()

        list.actions.quick[2] = [QuickReaction(emoji: .unicode("💯"), mine: true)]
        show(reactions(pill("💯", mine: true)))

        #expect(list.bar.button(.addReaction) !== add)
        #expect(list.bar.button(.addReaction)?.isSelected == true)
    }

    @Test
    func whileItsOpenItsRowStaysLitWithItsBarAndOtherRowsDontHover() throws {
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()

        try list.hover(3)

        #expect(list.hovered == [2])
        #expect(!list.bar.isHidden)
        #expect(list.bar.button(.addReaction)?.isSelected == true)
        let bar = try list.box(of: 2)
        #expect(list.bar.frame.maxX <= bar.maxX)

        try escape()

        #expect(presenter.windows.panel == nil)
        #expect(list.bar.button(.addReaction)?.isSelected != true)
        #expect(list.hovered == [3], "the pointer's row again")
    }

    @Test
    func addReactionClickedWithShiftHeldCollapsesTheBarAsThePickerOpens() throws {
        show()
        list.shift = true
        try list.hover(2)
        #expect(list.bar.items.map(\.action) == [.copyLink, .addReaction, .more])

        let add = try #require(list.bar.button(.addReaction))
        list.bar.onPress(true)
        add.click()

        #expect(presenter.windows.panel != nil)
        #expect(list.bar.items.map(\.action) == [.addReaction, .more])
        list.bar.onPress(false)
        #expect(list.bar.items.map(\.action) == [.addReaction, .more])
        #expect(list.bar.button(.addReaction)?.isSelected == true)
        presenter.close()
    }

    @Test
    func theRowsAddButtonOpensThePickerRightOfItAndStaysLit() throws {
        // Room on both sides of the button.
        let pills = ["👍", "🎉", "🔥", "👀", "✅", "🚀", "😭"].map { pill($0) }
        showHigh(list, ReactionRow(pills: pills, adds: true, toggles: true))
        let cell = try #require(try list.cell(of: 2) as? MessageCell)
        let add = try #require(cell.reactions?.add)
        cell.reactions?.layoutSubtreeIfNeeded()
        let button = screen(add)
        #expect(button.minX - 8 - 432 >= list.window.frame.minX + 8)
        try list.hover(1)

        add.click()

        #expect(list.actions.calls.contains("picker for 2 from inlineButton"))
        let panel = try #require(presenter.windows.panel)
        #expect(panel.frame.minX == button.maxX + 8)
        #expect(panel.frame.maxY == button.maxY)
        #expect(add.isSelected)
        #expect(list.hovered == [2])
        #expect(presenter.model?.location == .inlineButton)

        presenter.close()
        #expect(!add.isSelected)
    }

    @Test
    func addReactionsSubmenuListsItsEmojiThenViewMoreWhichOpensThePicker() throws {
        list.actions.menuEmoji[2] = [
            QuickReaction(emoji: .unicode("💯"), mine: false), QuickReaction(emoji: .unicode("👍"), mine: true),
        ]
        show()
        let model = ReactionMenuActions(
            list.actions,
            groups: [[MessageTableTests.RecordingActions.item(.addReaction, "Add Reaction")]])
        list.controller.actions = model
        let cell = try #require(try list.cell(of: 2) as? MessageCell)
        let add = try #require(cell.menuItems().first { $0.title == "Add Reaction" }?.submenu)

        #expect(add.items.map(\.title) == [":100:", ":thumbsup:", "", "View More"])
        #expect(add.items[2].isSeparatorItem)
        add.performActionForItem(at: 0)
        #expect(list.actions.calls.last == "react :100: on 2 from contextMenu")

        add.performActionForItem(at: 3)
        list.notifications.post(name: NSMenu.didEndTrackingNotification, object: add)

        #expect(list.actions.calls.contains("picker for 2 from picker"))
        #expect(presenter.windows.panel != nil)
        #expect(presenter.model?.location == .picker)
        #expect(list.hovered == [2], "the menu's end leaves the picker's row lit")
    }

    @Test
    func viewMoreOnARowWithoutABarOpensThePickerWhereItsAddReactionWouldBe() throws {
        list.actions.menuEmoji[2] = [QuickReaction(emoji: .unicode("💯"), mine: false)]
        list.show(
            [
                row(1, by: author(2, "Ray"), at: list.noon, content: "first"),
                row(2, by: author(2, "Ray"), at: list.noon + 10, content: "second"),
            ], bars: false)
        list.controller.actions = ReactionMenuActions(
            list.actions, groups: [[MessageTableTests.RecordingActions.item(.addReaction, "Add Reaction")]])
        let cell = try #require(try list.cell(of: 2) as? MessageCell)
        let add = try #require(cell.menuItems().first { $0.title == "Add Reaction" }?.submenu)

        add.performActionForItem(at: add.items.count - 1)
        list.notifications.post(name: NSMenu.didEndTrackingNotification, object: add)

        let panel = try #require(presenter.windows.panel)
        #expect(list.bar.isHidden)
        let box = list.window.convertToScreen(cell.convert(cell.box, to: nil))
        #expect(panel.frame.maxX == box.maxX - MessageHoverBar.trailing - 8)
        presenter.close()
    }

    @Test
    func reactToPostOpensThePickerRightOfItsButtonWithoutLightingARow() throws {
        var state = MessageTableState(rows: [
            row(1, by: author(2, "Ray"), at: list.noon, content: "the post"),
            row(2, by: author(3), at: list.noon + 600, content: "an answer"),
        ])
        state.reachedOldest = true
        state.postBar = PostBar(
            post: MessageId(rawValue: 1), following: false, canFollow: true, invites: false,
            reactions: [], defaultReaction: nil, reacts: true, toggles: true)
        list.controller.show(state)
        list.window.layoutIfNeeded()
        let index = try #require(list.controller.timeline.items.firstIndex { $0.id == .postBar })
        let cell = try #require(list.table.view(atColumn: 0, row: index, makeIfNecessary: true) as? PostBarCell)
        cell.layoutSubtreeIfNeeded()
        let button = screen(cell.react)

        cell.react.click()

        #expect(list.actions.calls.contains("picker for 1 from forumToolbar"))
        let panel = try #require(presenter.windows.panel)
        #expect(panel.frame.minX == button.maxX + 8)
        #expect(list.hovered.isEmpty)
    }

    @Test
    func theOpenPickerTakesTheListsNewMotionPolicy() throws {
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()
        let view = try #require(presenter.view)
        var state = list.controller.state
        state.motion = MotionPolicy(settings: displayDefaults(), reduceMotion: true)
        #expect(view.motion != state.motion)

        list.controller.show(state)

        #expect(view.motion == state.motion)
        #expect(view.grid.motion == state.motion)
        presenter.close()
    }

    @Test
    func onlyTheButtonThatOpenedThePickerIsLit() throws {
        show(reactions(pill("👍")))
        try list.hover(2)
        let add = try #require((try list.cell(of: 2) as? MessageCell)?.reactions?.add)

        add.click()

        #expect(add.isSelected)
        #expect(!list.bar.isHidden)
        #expect(list.bar.button(.addReaction)?.isSelected != true)
        presenter.close()
        try list.hover(2)

        try #require(list.bar.button(.addReaction)).click()

        #expect(list.bar.button(.addReaction)?.isSelected == true)
        #expect(!add.isSelected)
    }

    // A table makes a row's view from those it kept for later; this one hands out the test's.
    final class HandingTable: MessageTableView {
        var handing: NSView?

        override func makeView(withIdentifier identifier: NSUserInterfaceItemIdentifier, owner: Any?) -> NSView? {
            if let view = handing, view.identifier == identifier {
                handing = nil
                return view
            }
            return super.makeView(withIdentifier: identifier, owner: owner)
        }
    }

    @Test
    func theLitAddButtonGoesWithItsMessageNotItsCell() throws {
        let table = HandingTable()
        let own = BarList(width: 1000, height: 560, table: table)
        own.actions.picking = ReactionsModel(store: account.reactionsStore, account: account)
        own.controller.emojiPicker.windows.focus = WindowFocus(makeKey: { _ in }, keyWindow: { nil }, notifications: NotificationCenter())
        let one = reactions(pill("👍"))
        own.show((1...3).map { row($0, by: author(2, "Ray"), at: own.noon + Double($0) * 10).reacting(one) })
        let cell = try #require(try own.cell(of: 2) as? MessageCell)
        try #require(cell.reactions?.add).click()
        #expect(cell.reactions?.add.isSelected == true)

        table.handing = cell
        table.reloadData(forRowIndexes: [own.index(of: 3)], columnIndexes: [0])

        #expect(try own.cell(of: 3) === cell, "message 3 has its cell now")
        #expect(cell.reactions?.add.isSelected == false)

        table.reloadData(forRowIndexes: [own.index(of: 2)], columnIndexes: [0])

        let now = try #require(try own.cell(of: 2) as? MessageCell)
        #expect(now !== cell)
        #expect(now.reactions?.add.isSelected == true)
        own.controller.emojiPicker.close()
    }

    @Test
    func theRowLeavingTheListClosesThePicker() throws {
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()
        let model = try #require(presenter.model)

        list.show([row(1, by: author(2, "Ray"), at: list.noon, content: "first")])

        #expect(presenter.windows.panel == nil)
        #expect(!model.isOpen)
    }

    @Test
    func theListGoingClosesThePicker() throws {
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()

        list.controller.dismantle()

        #expect(presenter.windows.panel == nil)
    }

    @Test
    func aPickReactsWithTheMessageAndLetsTheRowGo() async throws {
        account.reactionsStore.picker.withLock { $0.recent = [pickerEmoji("🔥")] }
        show()
        try list.hover(2)
        try #require(list.bar.button(.addReaction)).click()
        let view = try #require(presenter.view)
        try list.hover(3)

        view.grid.click(at: NSPoint(x: 32, y: 52), shift: false)

        #expect(presenter.windows.panel == nil)
        #expect(list.hovered == [3])
        try await eventually { account.made.withLock { $0 } == [":fire: from picker"] }
    }

    @Test
    func forumToolbarPickerStaysOpenWhenItsPostLeavesTheShownRows() throws {
        var state = MessageTableState(rows: [
            row(1, by: author(2, "Ray"), at: list.noon, content: "the post"),
            row(2, by: author(3), at: list.noon + 600, content: "an answer"),
        ])
        state.reachedOldest = true
        state.postBar = PostBar(
            post: MessageId(rawValue: 1), following: false, canFollow: true, invites: false,
            reactions: [], defaultReaction: nil, reacts: true, toggles: true)
        list.controller.show(state)
        list.window.layoutIfNeeded()
        let index = try #require(list.controller.timeline.items.firstIndex { $0.id == .postBar })
        let cell = try #require(list.table.view(atColumn: 0, row: index, makeIfNecessary: true) as? PostBarCell)
        cell.react.click()
        #expect(presenter.windows.panel != nil)
        #expect(presenter.model?.location == .forumToolbar)

        state.rows = [row(2, by: author(3), at: list.noon + 600, content: "an answer")]
        list.controller.show(state)

        #expect(presenter.windows.panel != nil)
        #expect(presenter.model?.isOpen == true)
        presenter.close()
    }

    @MainActor
    private final class NonClosingPickerActions: MessageListActions {
        let base: MessageTableTests.RecordingActions
        let store: Store

        init(_ base: MessageTableTests.RecordingActions, store: Store) {
            self.base = base
            self.store = store
        }

        func messageBar(for row: MessageListModel.Row, shift: Bool) -> [MessageActionItem] {
            base.messageBar(for: row, shift: shift)
        }

        func emojiPicker(for row: MessageListModel.Row, from location: ReactionLocation) -> EmojiPickerModel? {
            EmojiPickerModel(
                channelId: row.message.channelId, messageId: row.message.id, location: location, store: store
            ) { _, _ in }
        }

        func retry(_ message: MessageId) {}
        func delete(_ message: MessageId) {}
        func loadMore(_ edge: MessageTimeline.Edge) {}
        func jumpToLatest() {}
        func escape() {}
        func markServerRead() {}
        func jumpToUnread() {}
        func newMessagesLineOnScreen(_ onScreen: Bool, line: MessageId) {}
        func atBottomChanged(_ atBottom: Bool) {}
        func userScrolled(by distance: CGFloat, height: CGFloat) {}
        func reveal(_ spoiler: SpoilerKey) {}
        func openChannel(_ id: ChannelId) {}
        func openThread(_ id: ChannelId, from parent: ChannelId) {}
        func openThreads(of channel: ChannelId) {}
        func jump(to message: MessageId) {}
        func openGuild(_ id: GuildId) {}
        func openLink(_ url: URL, masked: Bool) {}
    }

    @Test
    func openingAPickerInPlaceClearsThePreviousOpenerSelection() throws {
        list.controller.actions = NonClosingPickerActions(list.actions, store: account.reactionsStore)
        let one = reactions(pill("👍"))
        list.show([
            row(1, by: author(2, "Ray"), at: list.noon, content: "first").reacting(one),
            row(2, by: author(2, "Ray"), at: list.noon + 10, content: "second").reacting(one),
        ])
        let add1 = try #require((try list.cell(of: 1) as? MessageCell)?.reactions?.add)
        let add2 = try #require((try list.cell(of: 2) as? MessageCell)?.reactions?.add)

        add2.click()
        #expect(add2.isSelected)
        #expect(!add1.isSelected)
        #expect(list.hovered == [2])

        add1.click()
        #expect(!add2.isSelected)
        #expect(add1.isSelected)
        #expect(list.hovered == [1])
        presenter.close()
    }
}
