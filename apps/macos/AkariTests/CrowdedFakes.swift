import AkariKit
import Foundation
import os

// An online account with more of everything than a window shows: 40 servers, 60 channels in
// server 1, 60 DMs, and 100 messages in each conversation.
nonisolated final class CrowdedAccount: Account, @unchecked Sendable {
    override func requestImage(request: ImageRequest) -> PendingImage { UnavailableImage() }

    private let unread: [ChannelId]

    // `unread`: DMs with mentions, as the rail lists them.
    init(unread: [ChannelId] = []) {
        self.unread = unread
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func store() -> Store {
        CrowdedStore(unread: unread)
    }

    override func connect() throws {}
    override func close() {}

    let cacheFlushes = OSAllocatedUnfairLock(initialState: 0)

    override func flushCache() async {
        cacheFlushes.withLock { $0 += 1 }
    }

    override func flushSettings() async {}

    override func loadMessages(channelId: ChannelId, load: MessageLoad, placing: UInt64?)
        async throws -> LoadReport?
    { nil }

    override func reservePlacing() -> UInt64 { 0 }
    override func viewChannel(channelId: ChannelId) {}
    override func supersedeAroundLoads(channelId: ChannelId) {}
    override func setReading(channelIds: [ChannelId]) {}

    let windowFocused = OSAllocatedUnfairLock(initialState: [Bool]())

    override func setWindowFocused(focused: Bool) {
        windowFocused.withLock { $0.append(focused) }
    }
    override func setOpenChannels(channelIds: [ChannelId]) {}
    override func markRead(channelId: ChannelId) {}
    override func markGuildsRead(guildIds: [GuildId]) {}
}

nonisolated final class CrowdedStore: Store, @unchecked Sendable {
    override func displaySettings() -> DisplaySettings { displayDefaults() }
    override func reactions(channelId: ChannelId, messageId: MessageId) -> [Reaction] { [] }
    override func messageReactions(channelId: ChannelId, messageIds: [MessageId]) -> [MessageReactions] { [] }
    override func ageGate(channelId: ChannelId) -> AgeGate { .open }

    static let guildIds = (1...40).map { GuildId(rawValue: $0) }
    static let channelIds = (1001...1060).map { ChannelId(rawValue: $0) }
    static let dmIds = (5001...5060).map { ChannelId(rawValue: $0) }
    private let unread: [ChannelId]

    init(unread: [ChannelId] = []) {
        self.unread = unread
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func hidesMediaDownloads(channelId: ChannelId) -> Bool { false }

    // Nothing to create here.
    override func threadCreation(parentId: ChannelId) -> ThreadCreation {
        ThreadCreation(public: false, private: false)
    }

    override func pinsUnread(channelId: ChannelId) -> Bool { false }

    override func messageActions(channelId: ChannelId, messageId: MessageId) -> MessageActions {
        testMessageActions(createThread: canStartThread(channelId: channelId, messageId: messageId))
    }

    override func canStartThread(channelId: ChannelId, messageId: MessageId) -> Bool { false }
    override func threadSlowmode(parentId: ChannelId) -> Slowmode? { nil }

    private func person(_ raw: UInt64) -> User {
        User(
            id: UserId(rawValue: raw), username: "user\(raw)", globalName: nil,
            displayName: "User \(raw)", bot: false, system: false,
            avatar: .defaultAvatar(index: UInt8(raw % 6)))
    }

    override func subscribe() -> StoreSubscription {
        IdleSubscription()
    }

    override func connection() -> ConnectionState {
        .online
    }

    override func currentUser() -> User? {
        person(1)
    }

    override func user(id: UserId) -> User? {
        person(id.rawValue)
    }

    override func guildIds() -> [GuildId] {
        Self.guildIds
    }

    override func serverList() -> [ServerListItem] {
        guildIds().map { .guild(guildId: $0) }
    }

    override func guildSettings(guildId: GuildId?) -> GuildSettings {
        GuildSettings(
            muted: false, muteEndsAt: nil, suppressEveryone: false, suppressRoles: false,
            hideMutedChannels: false)
    }

    override func mutedChannels(ids: [ChannelId]) -> [ChannelId] {
        []
    }

    override func guild(id: GuildId) -> Guild? {
        Self.guildIds.contains(id) ? Guild(id: id, name: "Server \(id.rawValue)") : nil
    }

    override func unavailableGuildIds() -> [GuildId] {
        []
    }

    override func channelList(guildId: GuildId) -> [ChannelId] {
        guildId.rawValue == 1 ? Self.channelIds : []
    }

    override func privateChannelList() -> [ChannelId] {
        Self.dmIds
    }

    override func channel(id: ChannelId) -> Channel? {
        if Self.channelIds.contains(id) {
            return Channel(
                id: id, kind: .guildText, guildId: GuildId(rawValue: 1), parentId: nil,
                name: "channel-\(id.rawValue)", position: Int32(id.rawValue), topic: nil,
                nsfw: false, rateLimitPerUser: 0, recipientIds: [], thread: nil)
        }
        if Self.dmIds.contains(id) {
            return Channel(
                id: id, kind: .dm, guildId: nil, parentId: nil, name: nil, position: 0,
                topic: nil, nsfw: false, rateLimitPerUser: 0,
                recipientIds: [UserId(rawValue: id.rawValue + 2000)], thread: nil)
        }
        return nil
    }

    override func channels(ids: [ChannelId]) -> [Channel] {
        ids.compactMap { channel(id: $0) }
    }

    override func permissions(channelId: ChannelId) -> Permissions? {
        nil
    }

    override func window(channelId: ChannelId) -> MessageWindow? {
        guard channel(id: channelId) != nil else {
            return nil
        }
        let base = channelId.rawValue * 1000
        return MessageWindow(
            messageIds: (1...100).map { MessageId(rawValue: base + $0) }, pendingIds: [],
            latest: true, oldest: true, stale: false)
    }

    override func messages(channelId: ChannelId, ids: [MessageId]) -> [Message] {
        ids.map { id in
            let content = "message \(id.rawValue)"
            return Message(
                id: id, channelId: channelId, kind: .default, author: person(2),
                fromWebhook: false, content: content,
                timestamp: Date(timeIntervalSince1970: 1_700_000_000 + Double(id.rawValue)),
                editedTimestamp: nil, pinned: false, mentionEveryone: false, attachments: [],
                embeds: [], stickers: [], componentsV2: false, delivery: .sent,
                formatted: cachedFormattedText(content), mentionsMe: false,
                reference: nil, hasThread: false, mentions: [],
                call: nil, roleSubscription: nil, purchasedProduct: nil, actor: nil,
                applicationName: nil, embedFields: [])
        }
    }

    override func messageLengthLimit() -> UInt32 {
        2000
    }

    override func slowmode(channelId: ChannelId) -> Slowmode? {
        nil
    }

    override func channelBadges(ids: [ChannelId]) -> [ChannelBadge] {
        ids.map { id in
            ChannelBadge(
                channelId: id,
                badge: Badge(unread: unread.contains(id), mentions: unread.contains(id) ? 2 : 0))
        }
    }

    override func guildBadges(ids: [GuildId]) -> [GuildBadge] {
        ids.map { GuildBadge(guildId: $0, badge: Badge(unread: false, mentions: 0)) }
    }

    override func unreadPrivateChannels() -> [ChannelId] {
        unread
    }

    override func readState(channelId: ChannelId) -> ReadState? {
        nil
    }
}

// Never delivers events; ends when the session closes it.
nonisolated final class IdleSubscription: StoreSubscription, @unchecked Sendable {
    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func next() async -> [StoreEvent]? {
        try? await Task.sleep(for: .seconds(3600))
        return nil
    }

    override func close() {}
}
