import AkariKit
import AppKit
import SwiftUI

// Discord's "Create a thread" shortcut: the open channel's form, or the open thread's parent's.
struct ThreadCommands: Commands {
    let app: AppModel?

    private var session: SessionModel? {
        if case .session(let session) = app?.screen {
            return session
        }
        return nil
    }

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("Create Thread") {
                Self.create(session)
            }
            .keyboardShortcut("n", modifiers: [.command, .shift, .option])
            .disabled(!Self.enabled(session))
        }
    }

    static func enabled(_ session: SessionModel?) -> Bool {
        guard let session else {
            return false
        }
        return session.canCreateThreadHere && !session.showsModal
    }

    // AppKit still hands ⌘⇧⌥N to the menu under a sheet or media viewer, and with the window in
    // the Dock, where the client's shortcuts do nothing.
    static func create(
        _ session: SessionModel?,
        keyWindow: () -> NSWindow? = { NSApp.keyWindow },
        mainWindowShown: () -> Bool = { MainWindowClose.shows(NSApp.windows) }
    ) {
        guard mainWindowShown(), NSApp.modalWindow == nil,
            !NSApp.windows.contains(where: { $0.attachedSheet != nil }),
            !(keyWindow()?.contentView is ViewerView)
        else {
            return
        }
        session?.openThreadFormHere()
    }
}
