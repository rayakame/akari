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

    // AppKit still hands ⌘P to the menu under a sheet, and the views' own sheets (a form's
    // question, a link's confirmation) are nothing the session knows of.
    static func toggle(
        _ session: SessionModel?,
        keyWindow: () -> NSWindow? = { NSApp.keyWindow }
    ) {
        guard NSApp.modalWindow == nil,
            !NSApp.windows.contains(where: { $0.attachedSheet != nil }),
            !(keyWindow()?.contentView is ViewerView)
        else {
            return
        }
        session?.togglePins()
    }
}
