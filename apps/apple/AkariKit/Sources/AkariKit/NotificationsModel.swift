import CoreGraphics
import Foundation
import ImageIO
import Observation
import OSLog
import UniformTypeIdentifiers

/// The core's notifications on the system's centre: each posted once, in the core's order, and
/// taken back when the core no longer keeps it.
@MainActor @Observable
public final class NotificationsModel {
    /// What the system allows, as last read: `notDetermined` until the session first asks.
    public private(set) var authorization = NotificationAuthorization.notDetermined

    @ObservationIgnored private let accountId: UserId
    @ObservationIgnored private let store: Store
    @ObservationIgnored private let presenter: NotificationPresenter
    @ObservationIgnored private let preferences: () -> NotificationPreferences
    @ObservationIgnored private let avatar: @MainActor @Sendable (ImageKey) async -> URL?
    @ObservationIgnored private let avatarWait: Duration
    // What this session posted, per channel, in the core's order.
    @ObservationIgnored private var posted: [ChannelId: [MessageId]] = [:]
    // Never posted, also once the preference is back on: the official client shows nothing late.
    @ObservationIgnored private var passed: [ChannelId: Set<MessageId>] = [:]
    @ObservationIgnored private var asked = false
    @ObservationIgnored private var ended = false
    @ObservationIgnored private var toldDenied = false
    @ObservationIgnored private(set) var asking: Task<Void, Never>?
    // The last post: each waits for the one before, so banners come in the core's order.
    @ObservationIgnored private(set) var posting: Task<Void, Never>?

    private static let log = Logger(subsystem: "app.akari", category: "notifications")

    /// `avatar` gives the author's avatar as a file the presenter may take; a notification waits
    /// `avatarWait` for it at most, then posts without it.
    init(
        accountId: UserId, store: Store, presenter: NotificationPresenter,
        preferences: @escaping () -> NotificationPreferences,
        avatar: @escaping @MainActor @Sendable (ImageKey) async -> URL?,
        avatarWait: Duration = .seconds(5)
    ) {
        self.accountId = accountId
        self.store = store
        self.presenter = presenter
        self.preferences = preferences
        self.avatar = avatar
        self.avatarWait = avatarWait
    }

    /// Asks the user once, the first time the session is online, unless they already decided.
    func askPermissionOnce() {
        guard !asked else {
            return
        }
        asked = true
        asking = Task { [weak self, presenter] in
            var status = await presenter.authorization()
            if status == .notDetermined {
                status = await presenter.requestAuthorization()
            }
            self?.authorization = status
        }
    }

    func apply(_ batch: EventBatch) {
        // The batch that ended the session goes on after `end()`.
        guard !ended else {
            return
        }
        let new = batch.notificationChannels.flatMap(reconcile)
        for (record, body) in new.sorted(by: { $0.record.messageId < $1.record.messageId }) {
            post(record, body: body)
        }
    }

    /// Takes back what this session posted.
    func end() {
        ended = true
        let all = posted.values.flatMap { $0 }.map(\.description)
        posted = [:]
        passed = [:]
        if !all.isEmpty {
            presenter.remove(identifiers: all)
        }
    }

    // Read at batch time: a notification the same batch cleared is never posted.
    private func reconcile(_ channel: ChannelId) -> [(record: NotificationRecord, body: String)] {
        let ids = store.notificationIds(channelId: channel)
        let kept = Set(ids)
        let shown = posted[channel] ?? []
        let gone = shown.filter { !kept.contains($0) }
        if !gone.isEmpty {
            presenter.remove(identifiers: gone.map(\.description))
        }
        var stays = shown.filter(kept.contains)
        var skipped = passed[channel]?.intersection(kept) ?? []
        let posts = preferences().desktopNotifications
        var new: [(record: NotificationRecord, body: String)] = []
        for id in ids where !stays.contains(id) && !skipped.contains(id) {
            guard posts, let record = store.notification(channelId: channel, messageId: id),
                let body = NotificationText.body(of: record, context: context(of: record))
            else {
                skipped.insert(id)
                continue
            }
            stays.append(id)
            new.append((record, body))
        }
        posted[channel] = stays.isEmpty ? nil : stays
        passed[channel] = skipped.isEmpty ? nil : skipped
        return new
    }

    private func context(of record: NotificationRecord) -> Message.NoticeContext {
        guard case .system = record.body else {
            return Message.NoticeContext(currentUserId: accountId)
        }
        let channel = store.channel(id: record.channelId)
        var context = Message.NoticeContext.reading(
            record.message, by: accountId, in: .init(channel, in: store), guild: record.guildId,
            store: store, name: \.displayName)
        // The client's banner names the server where the list doesn't, and a starter's own thread.
        context.guildName = record.guildId.flatMap { store.guild(id: $0)?.name }
        if record.message.kind == .threadStarterMessage {
            context.threadName = channel?.name
        }
        return context
    }

    private func post(_ record: NotificationRecord, body: String) {
        let notification = PostedNotification(
            identifier: record.messageId.description,
            threadIdentifier: record.channelId.description, title: record.title, body: body,
            sound: preferences().sounds, avatar: nil,
            route: NotificationRoute(
                account: accountId, channel: record.channelId, guild: record.guildId,
                message: record.messageId))
        let author = record.author.avatar
        let (channel, message) = (record.channelId, record.messageId)
        // Its avatar comes at once; only the post waits for the one before.
        let prepared = Task { [weak self] in
            await self?.prepare(notification, author: author, channel: channel, message: message)
        }
        let previous = posting
        posting = Task { [weak self] in
            await previous?.value
            guard let ready = await prepared.value else {
                return
            }
            guard let self else {
                ready.avatar.map { try? FileManager.default.removeItem(at: $0) }
                return
            }
            await self.deliver(ready, channel: channel, message: message)
        }
    }

    private func isPosted(_ message: MessageId, in channel: ChannelId) -> Bool {
        posted[channel]?.contains(message) == true
    }

    // `nil` when it won't show: not allowed, or taken back before its avatar was asked for.
    private func prepare(
        _ notification: PostedNotification, author: ImageKey, channel: ChannelId,
        message: MessageId
    ) async -> PostedNotification? {
        // The centre refuses what comes while the prompt is up: it waits for the answer.
        await asking?.value
        let status = await presenter.authorization()
        if status != authorization {
            authorization = status
        }
        guard status != .denied else {
            if !toldDenied {
                toldDenied = true
                Self.log.info("Notifications are off for Akari in System Settings; none shows")
            }
            return nil
        }
        guard isPosted(message, in: channel) else {
            return nil
        }
        let file = await avatarFile(author)
        guard isPosted(message, in: channel) else {
            file.map { try? FileManager.default.removeItem(at: $0) }
            return nil
        }
        var notification = notification
        notification.avatar = file
        return notification
    }

    private func deliver(_ notification: PostedNotification, channel: ChannelId, message: MessageId)
        async
    {
        guard isPosted(message, in: channel) else {
            notification.avatar.map { try? FileManager.default.removeItem(at: $0) }
            return
        }
        do {
            try await presenter.post(notification)
        } catch {
            notification.avatar.map { try? FileManager.default.removeItem(at: $0) }
            Self.log.error(
                "A notification couldn't be shown: \(String(describing: error), privacy: .public)")
            return
        }
        // Taken back while the system was adding it.
        if !isPosted(message, in: channel) {
            presenter.remove(identifiers: [notification.identifier])
        }
    }

    private func avatarFile(_ key: ImageKey) async -> URL? {
        await withTaskGroup(of: URL?.self) { [avatar, avatarWait] group in
            group.addTask { await avatar(key) }
            group.addTask {
                try? await Task.sleep(for: avatarWait)
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            for await late in group {
                late.map { try? FileManager.default.removeItem(at: $0) }
            }
            return first
        }
    }
}

/// The author's avatar as the notification's image: a circle on transparency, in a PNG file.
enum NotificationAvatar {
    static let side = 128

    /// A new file in the temporary directory each time: the system moves what it attaches.
    @MainActor
    static func file(for key: ImageKey, in images: ImageCache) async -> URL? {
        guard let image = try? await images.image(ImageSpec(key: key, width: side, height: side))
        else {
            return nil
        }
        return await Task.detached(priority: .utility) { write(image) }.value
    }

    private static func write(_ image: CGImage) -> URL? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
            let context = CGContext(
                data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else {
            return nil
        }
        let box = CGRect(x: 0, y: 0, width: side, height: side)
        context.addEllipse(in: box)
        context.clip()
        context.draw(image, in: box)
        let url = FileManager.default.temporaryDirectory.appending(
            path: "akari-notification-\(UUID().uuidString).png")
        guard let circle = context.makeImage(),
            let destination = CGImageDestinationCreateWithURL(
                url as CFURL, UTType.png.identifier as CFString, 1, nil)
        else {
            return nil
        }
        CGImageDestinationAddImage(destination, circle, nil)
        return CGImageDestinationFinalize(destination) ? url : nil
    }
}
