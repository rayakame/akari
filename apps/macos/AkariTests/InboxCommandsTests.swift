import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// Discord's ⌘I toggles the inbox popout; the checks are ⌘P's.
@MainActor
struct InboxCommandsTests {
    // Says a sheet is attached without one on screen.
    final class SheetHolder: OutOfSightWindow {
        var held: NSWindow?
        override var attachedSheet: NSWindow? { held }
    }

    func session() -> SessionModel {
        let fake = FakeBrowserStore()
        fake.lines = true
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        return session
    }

    // Other suites' sheets and modal windows stay out of it: the app's own are passed.
    func toggle(
        _ session: SessionModel, keyWindow: NSWindow? = nil, windows: [NSWindow] = [], modal: NSWindow? = nil,
        shown: Bool = true
    ) {
        InboxCommands.toggle(
            session, keyWindow: { keyWindow }, windows: { windows }, modalWindow: { modal },
            mainWindowShown: { shown })
    }

    @Test
    func cmdITogglesTheInboxAndDoesNothingUnderAModal() throws {
        #expect(!InboxCommands.enabled(nil))
        let session = session()
        defer { session.close() }
        #expect(InboxCommands.enabled(session))

        toggle(session)
        #expect(session.inbox != nil)
        toggle(session)
        #expect(session.inbox == nil)

        let list = try #require(session.messages)
        list.setMediaViewerOpen(true)
        #expect(!InboxCommands.enabled(session))
        toggle(session)
        #expect(session.inbox == nil)
        list.setMediaViewerOpen(false)
        #expect(InboxCommands.enabled(session))
    }

    // The View menu's item carries ⌘I; the test host has no session, so it's disabled.
    @Test
    func theViewMenuHasShowInboxOnCmdI() throws {
        let menu = try #require(NSApp.mainMenu)
        let item = try #require(menu.items.compactMap(\.submenu).flatMap(\.items).first { $0.title == "Show Inbox" })

        #expect(item.keyEquivalent == "i")
        #expect(item.keyEquivalentModifierMask == .command)
    }

    // The official client's shortcuts reach only a window that shows; a minimized one doesn't.
    @Test
    func cmdIDoesNothingWhileTheMainWindowIsInTheDock() {
        let session = session()
        defer { session.close() }

        toggle(session, shown: false)

        #expect(session.inbox == nil)
    }

    // AppKit still hands ⌘I to the menu under a sheet or a modal window the session doesn't know.
    @Test
    func cmdIDoesNothingUnderAnotherSheetOrModalWindow() {
        let session = session()
        defer { session.close() }
        let holder = TestWindow.hide(
            SheetHolder(contentRect: NSRect(x: 0, y: 0, width: 64, height: 48), styleMask: [.titled], backing: .buffered, defer: false))
        let sheet = TestWindow.make(size: NSSize(width: 32, height: 24))
        let plain = TestWindow.make(size: NSSize(width: 32, height: 24))
        holder.held = sheet
        // The app's windows list it too: no other suite may find its sheet after this test.
        defer {
            holder.held = nil
            for window in [holder, sheet, plain] {
                window.close()
            }
        }

        toggle(session, windows: [holder])
        #expect(session.inbox == nil)
        toggle(session, modal: sheet)
        #expect(session.inbox == nil)
        toggle(session, windows: [plain])
        #expect(session.inbox != nil, "a window without a sheet")
        toggle(session, windows: [holder])
        toggle(session, modal: sheet)

        #expect(session.inbox != nil, "nor closes under them")
    }

    @Test
    func cmdIDoesNothingOverTheMediaViewer() throws {
        let session = session()
        defer { session.close() }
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
        let viewerWindow = TestWindow.make(size: NSSize(width: 64, height: 48), style: [.borderless])
        viewerWindow.contentView = ViewerView(
            model: model, images: nil, placeholders: nil,
            actions: ViewerActions(
                model: model, pasteboard: .general, openURL: { _ in }, chooseSaveURL: { _ in nil },
                onFailure: { _ in }))
        defer { viewerWindow.close() }

        toggle(session, keyWindow: viewerWindow)
        #expect(session.inbox == nil)
        toggle(session)
        #expect(session.inbox != nil)
    }
}
