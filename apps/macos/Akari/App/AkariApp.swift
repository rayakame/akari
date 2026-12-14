import AppKit
import SwiftUI

@main
struct AkariApp: App {
    @State private var launch = Launch.start()
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    init() {
        NSApplication.shared.appearance = ThemeChoice.stored(in: .standard).appearance
    }

    var body: some Scene {
        Window("Akari", id: "main") {
            RootView(launch: launch)
                .background(WindowOpener { delegate.attach(launch.app, showWindow: $0) })
        }
        .defaultSize(width: 1280, height: 800)
        .windowResizability(.contentMinSize)
        // The session centers its own title (TitleBar); SwiftUI would show the window's title
        // again whenever a navigation title changes.
        .windowToolbarStyle(.unified(showsTitle: false))
        .commands {
            AccountCommands(app: launch.app)
            ThreadCommands(app: launch.app)
            PinsCommands(app: launch.app)
            ThemeCommands()
            FullScreenCommands()
        }
    }
}

// The window's own `openWindow` brings it forward, also out of the Dock when minimized.
private struct WindowOpener: View {
    let attach: (@escaping @MainActor () -> Void) -> Void
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Color.clear.onAppear {
            attach {
                AppDelegate.bringMainWindowForward { openWindow(id: "main") }
            }
        }
    }
}
