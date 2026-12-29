/// The app icon's badge: `NSApp.dockTile` in the macOS app, nothing in tests.
@MainActor public protocol DockTile: AnyObject {
    var badgeLabel: String? { get set }
}
