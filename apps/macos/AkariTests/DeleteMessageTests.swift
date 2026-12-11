import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// The delete question: the official words, the message in its box, the Shift tip from the menu,
// Cancel and Delete; and the preview that shows the message outside the list.
@MainActor
struct DeleteMessageTests {
    let noon = berlinTime(2026, 10, 10, 12, 0)

    func question(
        _ row: MessageListModel.Row, tip: Bool, run: @escaping @MainActor () -> Void = {}
    ) -> MessageActionsModel.DeleteQuestion {
        MessageActionsModel.DeleteQuestion(row: row, showsTip: tip, run: run)
    }

    func shown(_ view: NSView, width: CGFloat = 440, height: CGFloat = 600) -> NSWindow {
        let window = TestWindow.make(size: NSSize(width: width, height: height))
        view.frame = NSRect(x: 0, y: 0, width: width, height: height)
        window.contentView?.addSubview(view)
        window.layoutIfNeeded()
        view.layoutSubtreeIfNeeded()
        return window
    }

    func descendants(of view: NSView) -> [NSView] {
        view.subviews + view.subviews.flatMap(descendants)
    }

    @Test
    func aPreviewOutsideTheListTakesNoPointerAndHasNoMenu() throws {
        let box = MessagePreviewBox()
        let message = row(1, at: noon, content: "goodbye")
        box.show(message, images: nil)
        let window = shown(box, height: MessagePreviewBox.height(of: message, width: 440))
        let text = try #require(descendants(of: box).compactMap { $0 as? MessageTextView }.first { !$0.isHidden })
        let point = text.convert(NSPoint(x: 5, y: text.bounds.midY), to: nil)

        #expect(text.string == "goodbye")
        #expect(window.contentView?.hitTest(point) !== text)
        #expect(box.preview.hitTest(box.preview.convert(point, from: nil)) == nil)
        #expect(box.preview.cursor(at: point) == nil)
        #expect(box.preview.cell.menuItems().isEmpty)
    }

    @Test
    func theThreadFormsPreviewKeepsItsTextSelectable() throws {
        let preview = MessagePreviewView()
        MessagePreview.configure(preview.cell, with: row(1, at: noon, content: "hello").message, now: noon)
        _ = shown(preview, height: 80)
        let text = try #require(descendants(of: preview).compactMap { $0 as? MessageTextView }.first { !$0.isHidden })
        let point = text.convert(NSPoint(x: 5, y: text.bounds.midY), to: preview.superview)

        #expect(preview.hitTest(point) === text)
        #expect(!preview.cell.menuItems().isEmpty)
    }

    // 10 above and below the row, which keeps its own insets (the text at 72) and has no group space.
    @Test
    func theBoxHoldsTheRowTenInWithItsInsets() throws {
        let box = MessagePreviewBox()
        let message = row(1, at: noon, content: "goodbye")
        box.show(message, images: nil)
        let height = MessagePreviewBox.height(of: message, width: 440)
        _ = shown(box, height: height)

        #expect(height == 20 + MessagePreview.height(of: message.message, spaced: false, width: 440))
        #expect(
            height == 20 + MessagePreview.height(of: message.message, width: 440) - 16,
            "no space before the group inside the box")
        let frame = box.convert(box.preview.bounds, from: box.preview)
        #expect(frame.minY == 10)
        #expect(frame.height == height - 20)
        let text = try #require(descendants(of: box).compactMap { $0 as? MessageTextView }.first { !$0.isHidden })
        #expect(box.convert(text.bounds, from: text).minX == 72)
        let name = message.message.author.displayName
        let header = try #require(descendants(of: box).compactMap { $0 as? NSTextField }.first { $0.stringValue == name })
        #expect(
            box.preview.bounds.insetBy(dx: -0.5, dy: -0.5).contains(box.preview.convert(header.bounds, from: header)),
            "the header inside the row's room: no group's space above it")
    }

    @Test
    func theBoxShowsTheListsNameTheReplyLineAndTheSessionsImages() throws {
        let box = MessagePreviewBox()
        let base = replyRow(2, at: noon, content: "goodbye", to: 1, target())
        let message = MessageListModel.Row(
            id: base.id, message: base.message, authorName: "Nick", reply: base.reply)
        let images = ImageCache(source: FakeImageSource.serving(URL(filePath: "/nonexistent"), pixels: 1))
        box.show(message, images: images)
        _ = shown(box, height: MessagePreviewBox.height(of: message, width: 440))

        #expect(box.preview.cell.images === images)
        #expect(!box.preview.cell.replyLine.isHiddenOrHasHiddenAncestor)
        let names = descendants(of: box).compactMap { $0 as? NSTextField }.map(\.stringValue)
            + descendants(of: box).compactMap { $0 as? NSTextView }.map(\.string)
        #expect(names.contains { $0.contains("Nick") })
    }

    @Test
    func aTallMessageScrollsInsideTheBox() throws {
        let long = row(1, at: noon, content: String(repeating: "a long message that wraps ", count: 120))
        let view = MessageQuestionView()
        let question = question(long, tip: false)
        let height = view.height(for: question, width: 440, maxHeight: 400)
        view.show(question, images: nil, maxHeight: 400)
        _ = shown(view, height: height)

        #expect(height <= 400)
        #expect(view.box.frame.height < MessagePreviewBox.height(of: long, width: 392))
        #expect(view.box.frame.height >= MessageQuestionLayout.minimumBox)
        let scroll = try #require(view.box.subviews.first as? NSScrollView)
        #expect(try #require(scroll.documentView).frame.height > scroll.contentSize.height)
        #expect(
            try #require(scroll.documentView).frame.height
                == MessagePreviewBox.height(of: long, width: scroll.contentSize.width),
            "the row and its 10 above and below")
    }

    @Test
    func aTallMessageRefitsToTheLegacyScrollbarsContentWidth() throws {
        let long = row(1, at: noon, content: String(repeating: "a long message that wraps ", count: 120))
        let view = MessageQuestionView()
        let question = question(long, tip: false)
        let height = view.height(for: question, width: 440, maxHeight: 400)
        view.show(question, images: nil, maxHeight: 400)
        let scroll = try #require(view.box.subviews.first as? NSScrollView)
        scroll.scrollerStyle = .legacy
        _ = shown(view, height: height)

        let document = try #require(scroll.documentView)
        #expect(scroll.contentSize.width < view.box.bounds.width)
        #expect(document.frame.width == scroll.contentSize.width)
        #expect(view.box.preview.frame.width == scroll.contentSize.width)
        #expect(
            document.frame.height
                == MessagePreviewBox.height(of: long, width: scroll.contentSize.width))
    }

    @Test
    func theQuestionHasTheOfficialWordsAndTheTipOnlyFromTheMenu() throws {
        let message = row(1, at: noon, content: "goodbye")
        let view = MessageQuestionView()
        let withTip = view.height(for: question(message, tip: true), width: 440, maxHeight: 800)
        let without = view.height(for: question(message, tip: false), width: 440, maxHeight: 800)
        view.show(question(message, tip: true), images: nil, maxHeight: 800)
        _ = shown(view, height: withTip)

        #expect(view.title.stringValue == "Delete Message")
        #expect(view.message.stringValue == "Are you sure you want to delete this message?")
        #expect(!view.tip.isHidden)
        #expect(
            view.tip.stringValue
                == "Protip: You can hold down shift when clicking delete message to bypass this "
                + "confirmation entirely.")
        let tip = view.tip.attributedStringValue
        let words = tip.string as NSString
        let protip = words.range(of: "Protip:")
        let bold = words.range(of: "delete message")
        let plain = words.range(of: "You can").location
        let weight = { (index: Int) in
            ((tip.attribute(.font, at: index, effectiveRange: nil) as? NSFont)?.fontDescriptor
                .object(forKey: .traits) as? [NSFontDescriptor.TraitKey: Any])?[.weight] as? CGFloat ?? 0
        }
        #expect(protip.location == 0, "the official modal's Protip block")
        #expect(tip.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor == Palette.statusPositive)
        #expect(weight(0) > weight(plain), "\"Protip:\" semibold")
        #expect(weight(bold.location) > weight(plain), "\"delete message\" in bold")
        #expect(without < withTip)
        #expect([view.cancel.title, view.confirm.title] == ["Cancel", "Delete"])
        #expect(view.box.frame.minY == view.message.frame.maxY + 20)
        #expect(view.tip.frame.minY == view.box.frame.maxY + 20)

        view.show(question(message, tip: false), images: nil, maxHeight: 800)
        #expect(view.tip.isHidden, "the bar's question has no tip")
    }

    @Test
    func theButtonsAreTheOfficialModalsAndTheQuestionHasItsVoiceOverLabel() throws {
        let message = row(1, at: noon, content: "goodbye")
        let view = MessageQuestionView()
        let height = view.height(for: question(message, tip: false), width: 440, maxHeight: 800)
        view.show(question(message, tip: false), images: nil, maxHeight: 800)
        _ = shown(view, height: height)
        func fill(_ button: PanelButton) -> CGColor? {
            button.displayIfNeeded()
            return button.layer?.backgroundColor
        }
        func resolved(_ color: NSColor, in button: NSView) -> CGColor? {
            var cg: CGColor?
            button.effectiveAppearance.performAsCurrentDrawingAppearance { cg = color.cgColor }
            return cg
        }

        #expect(fill(view.confirm) == resolved(Palette.danger, in: view.confirm))
        #expect(fill(view.cancel) == resolved(Palette.backgroundModNormal, in: view.cancel))
        let title = view.confirm.attributedTitle.attribute(.foregroundColor, at: 0, effectiveRange: nil)
        #expect(title as? NSColor == .white)
        #expect(view.cancel.frame.width >= 100 && view.confirm.frame.width >= 100)
        #expect(view.cancel.frame.maxX == view.confirm.frame.minX - 12)
        #expect(view.accessibilityLabel() == "Delete Message")

        let event = try #require(NSEvent.mouseEvent(
            with: .mouseMoved, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, eventNumber: 0, clickCount: 0, pressure: 0))
        view.confirm.mouseEntered(with: event)
        #expect(fill(view.confirm) == resolved(Palette.dangerHover, in: view.confirm))
        view.confirm.mouseExited(with: event)
        #expect(fill(view.confirm) == resolved(Palette.danger, in: view.confirm))

        view.confirm.updateTrackingAreas()
        let tracking = try #require(view.confirm.trackingAreas.first { $0.owner === view.confirm })
        #expect(tracking.options.contains(.activeInKeyWindow))
        #expect(!tracking.options.contains(.activeAlways))
    }

    @Test
    func aTallMessagesQuestionKeepsToTheWindowWithTheTipAndShowsAtLeast80OfIt() throws {
        let long = row(1, at: noon, content: String(repeating: "a long message that wraps ", count: 120))
        let view = MessageQuestionView()

        #expect(view.height(for: question(long, tip: true), width: 440, maxHeight: 400) <= 400)
        #expect(MessageQuestionLayout.frame(for: question(long, tip: true), in: CGSize(width: 1200, height: 600)).height <= 520)
        view.show(question(long, tip: false), images: nil, maxHeight: 200)
        _ = shown(view, height: view.height(for: question(long, tip: false), width: 440, maxHeight: 200))
        #expect(view.box.frame.height == MessageQuestionLayout.minimumBox)
    }

    @Test
    func deleteAnswersYesReturnDeletesAndCancelAndEscapeDont() throws {
        let view = MessageQuestionView()
        view.show(question(row(1, at: noon, content: "goodbye"), tip: false), images: nil, maxHeight: 800)
        var answers: [Bool] = []
        view.answer = { answers.append($0) }

        view.confirm.performClick(nil)
        view.cancel.performClick(nil)

        #expect(answers == [true, false])
        #expect(view.confirm.keyEquivalent == "\r")
        #expect(view.cancel.keyEquivalent == "\u{1b}")
        #expect(view.confirm.hasDestructiveAction)
    }

    // Hosted as the session hosts it: SwiftUI in a key panel over the dimmed window.
    @Test
    func returnInThePanelDeletesAndEscapeClosesIt() throws {
        let window = TestWindow.make(size: NSSize(width: 800, height: 600))
        let windows = ChildWindows(keyable: true)
        let notifications = NotificationCenter()
        windows.focus = WindowFocus(makeKey: { _ in }, notifications: notifications)
        windows.closesOnDeactivate = false
        var answers: [Bool] = []
        windows.onClose = { answers.append(false) }
        let question = question(row(1, at: noon, content: "goodbye"), tip: true)
        let frame = MessageQuestionLayout.frame(for: question, in: window.frame.size)
            .offsetBy(dx: window.frame.minX, dy: window.frame.minY)
        windows.show(
            AnyView(
                MessageQuestionPanel(question: question, size: frame.size, maxHeight: 520) {
                    answers.append($0)
                }), at: frame, in: window, dimmed: true)
        let panel = try #require(windows.panel)
        panel.layoutIfNeeded()
        func key(_ characters: String, _ code: UInt16) throws -> NSEvent {
            try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: panel.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
        }

        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)
        #expect(windows.panel != nil, "it stays while another app is active, as the official modal")
        #expect(answers.isEmpty)

        panel.sendEvent(try key("\r", 36))
        #expect(answers == [true])
        panel.sendEvent(try key("\u{1b}", 53))
        #expect(answers == [true, false])
        windows.tearDown(refocus: false)
        window.close()
    }

    @Test
    func aModalTearDownDoesNotStealFocusWhenAppIsInactiveOrAnotherWindowIsKey() throws {
        let window = TestWindow.make(size: NSSize(width: 900, height: 700))
        let other = TestWindow.make(size: NSSize(width: 900, height: 700))
        window.orderFrontRegardless()
        other.orderFrontRegardless()
        defer {
            window.close()
            other.close()
        }
        let windows = ChildWindows(keyable: true)
        let notifications = NotificationCenter()
        var madeKey: [NSWindow] = []
        var activeKey: NSWindow?
        windows.focus = WindowFocus(
            makeKey: { madeKey.append($0) },
            keyWindow: { activeKey },
            notifications: notifications)
        windows.closesOnDeactivate = false
        let question = question(row(1, at: noon, content: "goodbye"), tip: true)
        let frame = MessageQuestionLayout.frame(for: question, in: window.frame.size)
            .offsetBy(dx: window.frame.minX, dy: window.frame.minY)
        let showModal = {
            windows.show(
                AnyView(MessageQuestionPanel(question: question, size: frame.size, maxHeight: 520) { _ in }),
                at: frame, in: window, dimmed: true)
            madeKey.removeAll()
        }

        // Case 1: app resigned active while modal stayed open.
        showModal()
        activeKey = windows.panel
        notifications.post(name: NSApplication.didResignActiveNotification, object: NSApp)
        windows.tearDown(refocus: true)
        #expect(madeKey.isEmpty, "inactive app must not steal key focus back to parent")

        // Case 2: another Akari window became key while modal stayed open.
        showModal()
        activeKey = other
        windows.tearDown(refocus: true)
        #expect(madeKey.isEmpty, "another Akari window holding key must keep it")

        // Case 3: panel itself is key in the active app — parent regains key on dismiss.
        showModal()
        activeKey = windows.panel
        windows.tearDown(refocus: true)
        #expect(madeKey == [window])
    }

    @Test
    func thePanelIsCenteredAndAsTallAsItsContent() {
        let question = question(row(1, at: noon, content: "goodbye"), tip: true)

        let frame = MessageQuestionLayout.frame(for: question, in: CGSize(width: 1200, height: 800))

        #expect(frame.width == 440)
        #expect(frame.midX == 600)
        #expect(abs(frame.midY - 400) <= 0.5)
        #expect(frame.height == MessageQuestionView.sizing.height(for: question, width: 440, maxHeight: 720))
        #expect(MessageQuestionLayout.frame(for: question, in: CGSize(width: 400, height: 800)).width == 320)
    }

    @Test
    func theBarsDeleteSaysItCameFromTheBarAndTheMenusFromTheMenu() throws {
        let list = BarList()
        list.actions.bars[1] = ([.more], [.copyLink, .delete])
        list.show([row(1, at: list.noon, content: "first")], bars: false)
        list.shift = true
        try list.hover(1)
        #expect(list.bar.items.map(\.action) == [.copyLink, .delete])

        try #require(list.bar.button(.delete)).performClick(nil)
        #expect(list.actions.calls.last == "delete 1 shift")
        #expect(list.actions.surfaces.last == .bar)

        list.shift = false
        list.actions.marksUnread = [1]
        let cell = try list.cell(of: 1)
        let point = cell.convert(NSPoint(x: cell.box.minX + 20, y: cell.box.midY), to: nil)
        let click = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: point, modifierFlags: [], timestamp: 0,
                windowNumber: list.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                pressure: 1))
        let menu = try #require(cell.menu(for: click))
        menu.performActionForItem(at: 0)
        #expect(list.actions.surfaces.last == .menu)
    }

    @Test
    func theBoxShowsADeletableNoticeAsANoticeRow() throws {
        let box = MessagePreviewBox()
        let notice = row(1, by: author(2, "Ray"), at: noon, kind: .channelPinnedMessage, content: "")
        #expect(notice.noticeParts != nil)
        box.show(notice, images: nil)
        _ = shown(box, height: MessagePreviewBox.height(of: notice, width: 440))

        let visibleTexts = descendants(of: box)
            .compactMap { $0 as? MessageTextView }
            .filter { !$0.isHiddenOrHasHiddenAncestor }
            .map(\.string)
        #expect(
            visibleTexts.contains { $0.contains("pinned a message") },
            "expected notice text in delete preview, got \(visibleTexts)")
    }

    @Test
    func repeatedShowWithSameQuestionSkipsRelayoutAndUpdatesWhenInputsChange() {
        let first = row(1, at: noon, content: "hello")
        let q = question(first, tip: true)
        let cache = ImageCache(source: FakeImageSource.stalling())
        let view = MessageQuestionView()
        let initialHeight = view.height(for: q, width: 440, maxHeight: 600)
        view.show(q, images: cache, maxHeight: 600)
        let window = shown(view, height: initialHeight)
        defer { window.close() }
        #expect(!view.needsLayout)
        #expect(!view.box.needsLayout)

        view.show(q, images: cache, maxHeight: 600)
        #expect(!view.needsLayout, "unchanged question should not dirty MessageQuestionView layout")
        #expect(!view.box.needsLayout, "unchanged row and images should not dirty MessagePreviewBox")

        let otherCache = ImageCache(source: FakeImageSource.stalling())
        view.show(q, images: otherCache, maxHeight: 600)
        #expect(view.box.needsLayout, "changed image cache must reconfigure MessagePreviewBox")
        #expect(view.box.preview.cell.images === otherCache)
        window.layoutIfNeeded()

        let updated = question(row(1, at: noon, content: "longer\nsecond line\nthird line"), tip: true)
        view.show(updated, images: otherCache, maxHeight: 600)
        #expect(view.needsLayout)
        #expect(view.box.needsLayout)

        // Sizing cache returns identical heights and invalidates across row, tip, width, and maxHeight.
        let h1 = view.height(for: q, width: 440, maxHeight: 600)
        let h2 = view.height(for: q, width: 440, maxHeight: 600)
        #expect(h1 == initialHeight)
        #expect(h2 == initialHeight)
        #expect(view.height(for: question(first, tip: false), width: 440, maxHeight: 600) < h1)
        #expect(view.height(for: updated, width: 440, maxHeight: 600) > h1)
    }
}
