import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// Discord's ⌘I toggles the inbox popout; the checks are ⌘P's.
@MainActor
struct InboxCommandsTests {
    func session() -> SessionModel {
        let fake = FakeBrowserStore()
        fake.lines = true
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        return session
    }

    @Test
    func cmdITogglesTheInboxAndDoesNothingUnderAModal() throws {
        #expect(!InboxCommands.enabled(nil))
        let session = session()
        defer { session.close() }
        #expect(InboxCommands.enabled(session))

        InboxCommands.toggle(session, keyWindow: { nil }, mainWindowShown: { true })
        #expect(session.inbox != nil)
        InboxCommands.toggle(session, keyWindow: { nil }, mainWindowShown: { true })
        #expect(session.inbox == nil)

        let list = try #require(session.messages)
        list.setMediaViewerOpen(true)
        #expect(!InboxCommands.enabled(session))
        InboxCommands.toggle(session, keyWindow: { nil }, mainWindowShown: { true })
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

        InboxCommands.toggle(session, keyWindow: { nil }, mainWindowShown: { false })

        #expect(session.inbox == nil)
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

        InboxCommands.toggle(session, keyWindow: { viewerWindow }, mainWindowShown: { true })
        #expect(session.inbox == nil)
        InboxCommands.toggle(session, keyWindow: { nil }, mainWindowShown: { true })
        #expect(session.inbox != nil)
    }
}
