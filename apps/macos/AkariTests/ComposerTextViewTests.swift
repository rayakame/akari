import AkariKit
import AppKit
import SwiftUI
import Testing
import os

@testable import Akari

@MainActor
final class ComposerTextViewTests {
    let scrollView: NSScrollView
    let textView: ComposerTextView
    let window: NSWindow
    private let windowLifetime: WindowLifetime
    var submits = 0
    var escapes = 0
    var serverReads = 0
    var editLast = 0
    var unreadJumps = 0
    var event: NSEvent?

    init() {
        (scrollView, textView) = ComposerTextView.scrollable()
        window = TestWindow.make(size: NSSize(width: 500, height: 400))
        windowLifetime = WindowLifetime(window)
        scrollView.frame = NSRect(x: 0, y: 0, width: 500, height: 56)
        window.contentView?.addSubview(scrollView)
        textView.onSubmit = { [weak self] in self?.submits += 1 }
        textView.onEscape = { [weak self] in self?.escapes += 1 }
        textView.onShiftEscape = { [weak self] in self?.serverReads += 1 }
        textView.onEditLastMessage = { [weak self] in self?.editLast += 1 }
        textView.onShiftPageUp = { [weak self] in self?.unreadJumps += 1 }
        textView.currentEvent = { [weak self] in self?.event }
        window.makeFirstResponder(textView)
    }

    func type(_ text: String) {
        textView.insertText(text, replacementRange: textView.selectedRange())
    }

    @Test
    func returnSubmitsAndShiftReturnAddsALine() {
        type("a")
        textView.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(submits == 1)
        #expect(textView.string == "a")

        event = keyDown("\r", keyCode: 36, modifiers: .shift)
        textView.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        #expect(submits == 1)
        #expect(textView.string == "a\n")
    }

    @Test(arguments: [("```\nlet a = 1", 13, false), ("```\na\n```", 9, true), ("```\na\n```", 5, false)])
    func returnInsideAnOpenCodeBlockAddsALine(text: String, caret: Int, sends: Bool) {
        type(text)
        textView.setSelectedRange(NSRange(location: caret, length: 0))

        textView.doCommand(by: #selector(NSResponder.insertNewline(_:)))

        #expect((submits == 1) == sends)
        let lined = (text as NSString).replacingCharacters(in: NSRange(location: caret, length: 0), with: "\n")
        #expect(textView.string == (sends ? text : lined))
    }

    @Test
    func controlReturnAddsAPlainNewline() {
        type("a")
        textView.doCommand(by: #selector(NSResponder.insertLineBreak(_:)))
        #expect(submits == 0)
        #expect(textView.string == "a\n")
    }

    @Test
    func optionReturnAddsALine() {
        type("a")
        textView.doCommand(by: #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)))
        #expect(submits == 0)
        #expect(textView.string == "a\n")
    }

    @Test
    func returnCommitsMarkedTextInsteadOfSending() {
        textView.setMarkedText(
            "にほん", selectedRange: NSRange(location: 3, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(textView.hasMarkedText())

        textView.doCommand(by: #selector(NSResponder.insertNewline(_:)))

        #expect(submits == 0)
    }

    @Test
    func upArrowInAnEmptyComposerEditsTheLastMessage() {
        textView.doCommand(by: #selector(NSResponder.moveUp(_:)))
        #expect(editLast == 1)

        type("a\nb")
        textView.doCommand(by: #selector(NSResponder.moveUp(_:)))
        #expect(editLast == 1)
        #expect(textView.selectedRange().location <= 1)
    }

    @Test
    func escapeJumpsInsteadOfCompleting() {
        type("ab")
        event = escapeKey()
        textView.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(escapes == 1)
        #expect(serverReads == 0)
        #expect(textView.string == "ab")
    }

    // AppKit's key bindings give Shift+Escape the same command as Escape.
    @Test
    func shiftEscapeMarksTheServerReadInstead() {
        event = escapeKey(.shift)
        textView.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(serverReads == 1)
        #expect(escapes == 0)
    }

    // Cmd+. does nothing in the composer, as in the official client.
    final class Recorder: NSResponder {
        var cancels = 0

        override func cancelOperation(_ sender: Any?) {
            cancels += 1
        }
    }

    // Passed on, the command would reach the responders past the composer.
    func recorder() -> Recorder {
        let recorder = Recorder()
        recorder.nextResponder = textView.nextResponder
        textView.nextResponder = recorder
        return recorder
    }

    @Test
    func cmdPeriodDoesntMarkRead() {
        let recorder = recorder()
        type("ab")
        event = periodKey(.command)
        textView.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(escapes == 0)
        #expect(recorder.cancels == 0)
        #expect(textView.string == "ab")
    }

    @Test
    func cmdShiftPeriodDoesntMarkTheServerRead() {
        let recorder = recorder()
        event = periodKey([.command, .shift])
        textView.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(serverReads == 0)
        #expect(recorder.cancels == 0)
    }

    // Shift+Fn+Up on a laptop; AppKit's key bindings make it a selection command.
    @Test
    func shiftPageUpJumpsToTheFirstUnreadInsteadOfSelecting() {
        type("ab\ncd")
        let selected = textView.selectedRange()

        textView.doCommand(by: #selector(NSResponder.pageUpAndModifySelection(_:)))

        #expect(unreadJumps == 1)
        #expect(textView.selectedRange() == selected)
    }

    @Test
    func pastedRichTextArrivesPlain() throws {
        let board = PrivatePasteboard()
        let pasteboard = board.pasteboard
        let rich = NSAttributedString(
            string: "bold red",
            attributes: [.font: NSFont.boldSystemFont(ofSize: 30), .foregroundColor: NSColor.red])
        let rtf = try rich.data(
            from: NSRange(location: 0, length: rich.length),
            documentAttributes: [.documentType: NSAttributedString.DocumentType.rtf])
        pasteboard.declareTypes([.rtf, .string], owner: nil)
        pasteboard.setData(rtf, forType: .rtf)
        pasteboard.setString("bold red", forType: .string)

        #expect(textView.readSelection(from: pasteboard))

        #expect(textView.string == "bold red")
        let font = textView.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
        #expect(font?.pointSize == 16)
        #expect(font?.fontDescriptor.symbolicTraits.contains(.bold) == false)
    }

    @Test
    func smartSubstitutionsAreOff() {
        #expect(!textView.isRichText)
        #expect(!textView.importsGraphics)
        #expect(!textView.isAutomaticQuoteSubstitutionEnabled)
        #expect(!textView.isAutomaticDashSubstitutionEnabled)
        #expect(!textView.isAutomaticTextReplacementEnabled)
        #expect(!textView.isAutomaticSpellingCorrectionEnabled)
        #expect(textView.isContinuousSpellCheckingEnabled)
    }

    @Test
    func theComposerGrowsToHalfTheAreaThenScrolls() {
        #expect(textView.fittingHeight(maxHeight: 300) == 56)
        type("one\ntwo\nthree")
        #expect(textView.fittingHeight(maxHeight: 300) == 100)
        type(String(repeating: "\nline", count: 60))
        #expect(textView.fittingHeight(maxHeight: 300) == 300)

        scrollView.frame.size.height = 300
        scrollView.layoutSubtreeIfNeeded()
        #expect(textView.frame.height > scrollView.contentView.bounds.height)
    }

    @Test
    func theHeightFollowsTheWidth() async {
        var text = "one\ntwo\nthree"
        var height: CGFloat = 56
        let field = ComposerField(
            text: Binding(get: { text }, set: { text = $0 }), enabled: true, maxHeight: 300,
            height: Binding(get: { height }, set: { height = $0 }), onSubmit: {}, onEscape: {})
        let coordinator = field.makeCoordinator()
        let (scroll, view) = ComposerTextView.scrollable()
        coordinator.attach(view)
        view.string = text
        scroll.frame = NSRect(x: 0, y: 0, width: 0, height: 56)

        coordinator.measure()
        await Task.yield()
        #expect(height == 56)

        scroll.frame.size.width = 400
        scroll.layoutSubtreeIfNeeded()
        for _ in 0..<3 {
            await Task.yield()
        }
        #expect(height == 100)
    }

    @Test
    func aComposerGoneBeforeItsWindowIsKeyLeavesNoObserver() {
        let center = CountingCenter()
        let field = ComposerField(
            text: .constant(""), enabled: true, maxHeight: 300, height: .constant(56),
            onSubmit: {}, onEscape: {})
        let (scroll, view) = ComposerTextView.scrollable()
        window.contentView?.addSubview(scroll)
        weak var gone: ComposerField.Coordinator?
        // AppKit autoreleases the coordinator while attaching it.
        autoreleasepool {
            let coordinator = ComposerField.Coordinator(field, notifications: center)
            coordinator.attach(view)
            gone = coordinator
            #expect(!window.isKeyWindow)
            #expect(center.registered == 1)
        }

        #expect(gone == nil)
        #expect(center.registered == 0)
    }

    func field() -> (ComposerField.Coordinator, ComposerTextView) {
        var current = ""
        let field = ComposerField(
            text: Binding(get: { current }, set: { current = $0 }), enabled: true,
            maxHeight: 300, height: .constant(56), onSubmit: {}, onEscape: {})
        let coordinator = field.makeCoordinator()
        let (scroll, view) = ComposerTextView.scrollable()
        scroll.frame = NSRect(x: 0, y: 0, width: 400, height: 56)
        window.contentView?.addSubview(scroll)
        coordinator.attach(view)
        return (coordinator, view)
    }

    // Typing groups undo by event; a turn of the run loop closes the group.
    func typeAndSettle(_ text: String, into view: ComposerTextView) {
        window.makeFirstResponder(view)
        view.insertText(text, replacementRange: view.selectedRange())
        pumpMainRunLoop()
    }

    @Test
    func sendingLeavesNothingToUndo() {
        let (coordinator, view) = field()
        typeAndSettle("hello", into: view)
        #expect(view.undoManager?.canUndo == true)

        coordinator.replaceText(with: "")

        #expect(view.undoManager?.canUndo == false)
        view.undoManager?.undo()
        #expect(view.string == "")
    }

    @Test
    func eachChannelHasItsOwnUndo() {
        let (first, firstView) = field()
        let (second, secondView) = field()
        typeAndSettle("abc", into: firstView)
        typeAndSettle("x", into: secondView)

        #expect(firstView.undoManager !== secondView.undoManager)
        secondView.undoManager?.undo()

        #expect(secondView.string == "")
        #expect(firstView.string == "abc")
        _ = (first, second)
    }

    @Test
    func theComposerTakesFocusOnceTheWindowIsKey() async throws {
        window.makeFirstResponder(nil)
        let (coordinator, view) = field()
        _ = coordinator

        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
        try await eventually { window.firstResponder === view }

        #expect(window.firstResponder === view)
    }

    @Test
    func takingFocusLeavesSelectedMessageTextAlone() {
        let (_, view) = field()
        let message = NSTextField(labelWithString: "a message")
        message.isSelectable = true
        window.contentView?.addSubview(message)
        message.selectText(nil)
        #expect((window.firstResponder as? NSTextView)?.isFieldEditor == true)

        view.takeFocus()
        #expect(window.firstResponder !== view)

        message.removeFromSuperview()
        view.takeFocus()
        #expect(window.firstResponder === view)
    }

    // A channel opened again with its edit: the editor has the focus and keeps it.
    @Test
    func aMessagesEditorKeepsTheComposerFromTakingFocus() {
        let (_, view) = field()
        let editor = MessageEditorView()
        editor.frame = NSRect(x: 0, y: 100, width: 300, height: 100)
        window.contentView?.addSubview(editor)
        window.makeFirstResponder(editor.textView)

        view.takeFocus()
        #expect(window.firstResponder === editor.textView)

        editor.removeFromSuperview()
        view.takeFocus()
        #expect(window.firstResponder === view)
    }

    @Test
    func replyTakesFocusFromAMessagesEditor() {
        let (_, view) = field()
        let editor = MessageEditorView()
        editor.frame = NSRect(x: 0, y: 100, width: 300, height: 100)
        window.contentView?.addSubview(editor)
        window.makeFirstResponder(editor.textView)

        view.takeFocus(overSelection: true)
        #expect(window.firstResponder === view)
    }

    @Test
    func aSelectionInAMessageKeepsTheComposerFromTakingFocus() {
        let (_, view) = field()
        let message = MessageTextView()
        message.textStorage?.setAttributedString(NSAttributedString(string: "a message"))
        message.frame = NSRect(x: 0, y: 0, width: 200, height: 22)
        window.contentView?.addSubview(message)
        window.makeFirstResponder(message)
        message.setSelectedRange(NSRange(location: 0, length: 3))

        view.takeFocus()
        #expect(window.firstResponder === message)

        message.removeFromSuperview()
        view.takeFocus()
        #expect(window.firstResponder === view)
    }
}

// Counts the block observers still registered with it.
nonisolated final class CountingCenter: NotificationCenter, @unchecked Sendable {
    private let tokens = OSAllocatedUnfairLock<Set<ObjectIdentifier>>(initialState: [])

    var registered: Int { tokens.withLock { $0.count } }

    override func addObserver(
        forName name: NSNotification.Name?, object obj: Any?, queue: OperationQueue?,
        using block: @escaping @Sendable (Notification) -> Void
    ) -> any NSObjectProtocol {
        let token = super.addObserver(forName: name, object: obj, queue: queue, using: block)
        let key = ObjectIdentifier(token)
        tokens.withLock { _ = $0.insert(key) }
        return token
    }

    override func removeObserver(_ observer: Any) {
        let key = ObjectIdentifier(observer as AnyObject)
        tokens.withLock { _ = $0.remove(key) }
        super.removeObserver(observer)
    }
}
