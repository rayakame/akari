import AppKit
import ObjectiveC

/// The main window's close as the official client's on macOS (main 70527): it leaves full screen,
/// else hides Akari as ⌘H does; the window itself never closes.
final class MainWindowClose: NSObject, NSWindowDelegate {
    var hide: @MainActor () -> Void = { NSApp.hide(nil) }
    /// Whether the window was in full screen, which it then leaves.
    var leaveFullScreen: @MainActor (NSWindow) -> Bool = MainWindowClose.leaveFullScreen
    // SwiftUI's window controller, which hears everything else.
    nonisolated(unsafe) private weak var swiftUI: NSWindowDelegate?

    private static let key = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)

    private init(swiftUI: NSWindowDelegate?) {
        self.swiftUI = swiftUI
    }

    /// Puts the close in front of the window's delegate, once.
    static func install(on window: NSWindow) {
        guard !(window.delegate is MainWindowClose) else {
            return
        }
        let close = MainWindowClose(swiftUI: window.delegate)
        // The window holds its delegate weakly.
        objc_setAssociatedObject(window, key, close, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        window.delegate = close
    }

    func windowShouldClose(_ window: NSWindow) -> Bool {
        if let key = NSApp.keyWindow, key !== window, key.sheetParent != nil,
            key.isFamily(of: window)
        {
            return false
        }
        if !leaveFullScreen(window) {
            hide()
        }
        return false
    }

    /// Whether the main window is among `windows` and on screen, not hidden or minimized.
    static func shows(_ windows: [NSWindow]) -> Bool {
        windows.contains {
            $0.identifier?.rawValue == "main" && $0.isVisible && !$0.isMiniaturized
        }
    }

    static func leaveFullScreen(_ window: NSWindow) -> Bool {
        guard window.styleMask.contains(.fullScreen) else {
            return false
        }
        window.toggleFullScreen(nil)
        return true
    }

    nonisolated override func responds(to selector: Selector!) -> Bool {
        super.responds(to: selector) || swiftUI?.responds(to: selector) == true
    }

    nonisolated override func forwardingTarget(for selector: Selector!) -> Any? {
        swiftUI
    }
}
