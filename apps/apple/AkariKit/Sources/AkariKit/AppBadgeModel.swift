/// The Dock's badge: the core's number, else a dot while a server is unread and the unread badge
/// is on, else nothing.
@MainActor
public final class AppBadgeModel {
    private let store: Store
    private let tile: DockTile?
    private let preferences: () -> NotificationPreferences
    private var ended = false

    init(store: Store, tile: DockTile?, preferences: @escaping () -> NotificationPreferences) {
        self.store = store
        self.tile = tile
        self.preferences = preferences
    }

    /// Reads the badge again; without a tile or once ended there is nothing to show.
    func reload() {
        guard let tile, !ended else {
            return
        }
        let shown = Self.label(store.appBadge(), unreadBadge: preferences().unreadBadge)
        if tile.badgeLabel != shown {
            tile.badgeLabel = shown
        }
    }

    func apply(_ batch: EventBatch) {
        if batch.everythingChanged || batch.appBadgeChanged {
            reload()
        }
    }

    /// Clears the badge, as the official client does when its window goes.
    func end() {
        ended = true
        tile?.badgeLabel = nil
    }

    /// "N", "•" or nothing, as the official client sets the Dock.
    static func label(_ badge: AppBadge, unreadBadge: Bool) -> String? {
        if badge.count > 0 {
            return String(badge.count)
        }
        return badge.dot && unreadBadge ? "•" : nil
    }
}
