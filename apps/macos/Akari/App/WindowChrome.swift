import AppKit
import SwiftUI

// A transparent native title bar keeps dragging, zooming and the traffic lights native; the
// close button hides Akari as the official client's does.
struct WindowChrome: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        ChromeView()
    }

    func updateNSView(_ nsView: NSView, context: Context) {}

    private final class ChromeView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else {
                return
            }
            window.styleMask.insert(.fullSizeContentView)
            window.backgroundColor = Palette.frame
            // The session centers its own over the whole window (TitleBar).
            window.titleVisibility = .hidden
            MainWindowClose.install(on: window)
        }
    }
}
