import AkariKit
import AppKit
import SwiftUI
import Testing

@testable import Akari

// Pictures to look at, not assertions: they run only with TEST_RUNNER_AKARI_RENDERS=1.
@MainActor @Suite(.enabled(if: ProcessInfo.processInfo.environment["AKARI_RENDERS"] != nil))
struct InboxRenders {
    let pictures = PinsRenders()

    func inbox(_ configure: (FakeBrowserStore) -> Void) async throws -> InboxModel {
        let fake = FakeBrowserStore()
        fake.lines = true
        configure(fake)
        let session = fake.session()
        session.open(channel: FakeBrowserStore.parent)
        session.toggleInbox()
        let inbox = try #require(session.inbox)
        await inbox.open()
        return inbox
    }

    func panel(_ inbox: InboxModel, window: CGFloat = 813) -> (some View, NSSize) {
        let height = InboxLayout.height(content: InboxLayout.contentHeight(inbox, upTo: window), window: window)
        let size = NSSize(width: InboxLayout.width, height: height)
        return (InboxPanel(inbox: inbox, size: size), size)
    }

    @Test(arguments: [NSAppearance.Name.darkAqua, .aqua])
    func popout(_ name: NSAppearance.Name) async throws {
        let theme = name == .darkAqua ? "dark" : "light"
        let cases: [(String, (FakeBrowserStore) -> Void)] = [
            ("1-inbox-mentions", { $0.mentions = 3 }),
            ("2-inbox-load-more", { $0.mentions = 2; $0.mentionsMore = true }),
            ("3-inbox-empty", { $0.mentions = 0 }),
            ("4-inbox-failed", { $0.mentions = 0; $0.mentionsState = .failed }),
        ]
        for (file, configure) in cases {
            let (view, size) = panel(try await inbox(configure))
            try pictures.save(
                try pictures.drawn(view, size: size, theme: name), file, theme: theme,
                notes: ["panel \(size.width) x \(size.height)"])
        }
    }
}
