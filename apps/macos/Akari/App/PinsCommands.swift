import AkariKit
import AppKit
import SwiftUI

// Discord's ⌘P toggles the pins popout; Akari has nothing to print.
struct PinsCommands: Commands {
    let app: AppModel?

    private var session: SessionModel? {
        if case .session(let session) = app?.screen {
            return session
        }
        return nil
    }

    var body: some Commands {
        CommandGroup(replacing: .printItem) {}
        CommandGroup(before: .toolbar) {
            Button(session?.pins == nil ? "Show Pinned Messages" : "Hide Pinned Messages") {
                Self.toggle(session)
            }
            .keyboardShortcut("p", modifiers: .command)
            .disabled(!Self.enabled(session))
        }
    }

    static func enabled(_ session: SessionModel?) -> Bool {
        guard let session else {
            return false
        }
        return session.pinsChannel != nil && !session.pinsDisabled && !session.showsModal
    }

    // AppKit still hands ⌘P to the menu under a sheet the session doesn't know of (a form's
    // question, a link's confirmation) and with the window in the Dock, which the client's skips.
    static func toggle(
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
        session?.togglePins()
    }
}
