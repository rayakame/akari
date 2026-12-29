import AkariKit
import AppKit
import SwiftUI

// Discord's ⌘I toggles the inbox popout.
struct InboxCommands: Commands {
    let app: AppModel?

    private var session: SessionModel? {
        if case .session(let session) = app?.screen {
            return session
        }
        return nil
    }

    var body: some Commands {
        CommandGroup(before: .toolbar) {
            Button(session?.inbox == nil ? "Show Inbox" : "Hide Inbox") {
                Self.toggle(session)
            }
            .keyboardShortcut("i", modifiers: .command)
            .disabled(!Self.enabled(session))
        }
    }

    static func enabled(_ session: SessionModel?) -> Bool {
        guard let session else {
            return false
        }
        return !session.showsModal
    }

    // AppKit still hands ⌘I to the menu under a sheet the session doesn't know of and with the
    // window in the Dock, where the client's shortcuts do nothing.
    static func toggle(
        _ session: SessionModel?,
        keyWindow: () -> NSWindow? = { NSApp.keyWindow },
        windows: () -> [NSWindow] = { NSApp.windows },
        modalWindow: () -> NSWindow? = { NSApp.modalWindow },
        mainWindowShown: () -> Bool = { MainWindowClose.shows(NSApp.windows) }
    ) {
        guard mainWindowShown(), modalWindow() == nil,
            !windows().contains(where: { $0.attachedSheet != nil }),
            !(keyWindow()?.contentView is ViewerView)
        else {
            return
        }
        session?.toggleInbox()
    }
}
