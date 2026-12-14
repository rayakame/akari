/// The official client's notification settings that it keeps on the device, all on by default
/// (`AccountMemory.notificationPreferences`).
public struct NotificationPreferences: Equatable, Sendable {
    /// "Enable Desktop Notifications".
    public var desktopNotifications: Bool
    /// The notifications' sound.
    public var sounds: Bool
    /// "Enable Unread Message Badge": the Dock's dot; its number shows either way.
    public var unreadBadge: Bool

    public init(desktopNotifications: Bool = true, sounds: Bool = true, unreadBadge: Bool = true) {
        self.desktopNotifications = desktopNotifications
        self.sounds = sounds
        self.unreadBadge = unreadBadge
    }
}
