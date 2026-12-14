import AkariKit
import AppKit

/// The app icon's badge in the Dock (D179).
final class AppDockTile: DockTile {
    private let tile: NSDockTile

    init(_ tile: NSDockTile = NSApplication.shared.dockTile) {
        self.tile = tile
    }

    var badgeLabel: String? {
        get { tile.badgeLabel }
        set { tile.badgeLabel = newValue }
    }
}
