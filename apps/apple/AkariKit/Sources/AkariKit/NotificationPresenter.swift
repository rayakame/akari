import Foundation

/// The system's notification centre as Akari uses it: `UNUserNotificationCenter` in the app,
/// `SilentPresenter` by default and in tests, so nothing posts on CI.
public protocol NotificationPresenter: AnyObject, Sendable {
    func authorization() async -> NotificationAuthorization
    /// Asks the user, once; returns what they chose.
    func requestAuthorization() async -> NotificationAuthorization
    /// Shows the notification; the avatar's file is the presenter's from then on.
    func post(_ notification: PostedNotification) async throws
    func remove(identifiers: [String])
    func removeAll()
}

public enum NotificationAuthorization: Equatable, Sendable {
    case notDetermined, denied, authorized, provisional
}

/// A notification as the system shows it.
public struct PostedNotification: Equatable, Sendable {
    /// The message ID: the official client tags a notification with it.
    public var identifier: String
    /// The channel ID: Notification Center groups by it.
    public var threadIdentifier: String
    public var title: String
    public var body: String
    /// The system's default sound; the official client's own is a Discord asset.
    public var sound: Bool
    /// A circular PNG of the author's avatar in a file of its own, which the system moves into
    /// its store; a presenter that shows nothing deletes it.
    public var avatar: URL?
    public var route: NotificationRoute

    public init(
        identifier: String, threadIdentifier: String, title: String, body: String, sound: Bool,
        avatar: URL?, route: NotificationRoute
    ) {
        self.identifier = identifier
        self.threadIdentifier = threadIdentifier
        self.title = title
        self.body = body
        self.sound = sound
        self.avatar = avatar
        self.route = route
    }
}

/// Where a click goes; travels in the notification's `userInfo`.
public struct NotificationRoute: Equatable, Sendable {
    public var account: UserId
    public var channel: ChannelId
    public var guild: GuildId?
    public var message: MessageId

    public init(account: UserId, channel: ChannelId, guild: GuildId?, message: MessageId) {
        self.account = account
        self.channel = channel
        self.guild = guild
        self.message = message
    }

    public var userInfo: [String: String] {
        var info = [
            Self.accountKey: account.description, Self.channelKey: channel.description,
            Self.messageKey: message.description,
        ]
        info[Self.guildKey] = guild?.description
        return info
    }

    /// `nil` for a notification that isn't one of Akari's.
    public init?(userInfo: [AnyHashable: Any]) {
        let id = { (key: String) in (userInfo[key] as? String).flatMap(UInt64.init) }
        guard let account = id(Self.accountKey), let channel = id(Self.channelKey),
            let message = id(Self.messageKey)
        else {
            return nil
        }
        self.account = UserId(rawValue: account)
        self.channel = ChannelId(rawValue: channel)
        guild = id(Self.guildKey).map(GuildId.init(rawValue:))
        self.message = MessageId(rawValue: message)
    }

    private static let accountKey = "account"
    private static let channelKey = "channel"
    private static let guildKey = "guild"
    private static let messageKey = "message"
}

/// Posts nothing and is never allowed to: the default wherever no notification centre is wired.
public final class SilentPresenter: NotificationPresenter {
    public init() {}

    public func authorization() async -> NotificationAuthorization {
        .denied
    }

    public func requestAuthorization() async -> NotificationAuthorization {
        .denied
    }

    public func post(_ notification: PostedNotification) async throws {
        if let avatar = notification.avatar {
            try? FileManager.default.removeItem(at: avatar)
        }
    }

    public func remove(identifiers: [String]) {}

    public func removeAll() {}
}
