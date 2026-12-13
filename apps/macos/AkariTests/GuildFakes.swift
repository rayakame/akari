import AkariKit
import Foundation
import os

// One server with one text channel (11), and no messages.
nonisolated final class GuildAccount: Account, @unchecked Sendable {
    override func requestImage(request: ImageRequest) -> PendingImage { UnavailableImage() }

    // Holding loads keeps the channel unloaded: its first page never lands.
    init(holdsLoads: Bool = false) {
        self.holdsLoads = holdsLoads
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    let loads = OSAllocatedUnfairLock(initialState: 0)
    private let holdsLoads: Bool

    override func store() -> Store {
        GuildStore()
    }

    override func loadMessages(channelId: ChannelId, load: MessageLoad, placing: UInt64?)
        async throws -> LoadReport?
    {
        loads.withLock { $0 += 1 }
        if holdsLoads {
            try await Task.sleep(for: .seconds(60))
        }
        return nil
    }

    let markedRead = OSAllocatedUnfairLock<[ChannelId]>(initialState: [])
    let markedGuildsRead = OSAllocatedUnfairLock<[[GuildId]]>(initialState: [])

    override func reservePlacing() -> UInt64 { 0 }
    override func viewChannel(channelId: ChannelId) {}
    override func supersedeAroundLoads(channelId: ChannelId) {}
    override func setReading(channelIds: [ChannelId]) {}

    override func setOpenChannels(channelIds: [ChannelId]) {}
    override func close() {}

    override func markRead(channelId: ChannelId) {
        markedRead.withLock { $0.append(channelId) }
    }

    override func markGuildsRead(guildIds: [GuildId]) {
        markedGuildsRead.withLock { $0.append(guildIds) }
    }
}

// One server with one text channel, and no messages.
nonisolated final class GuildStore: Store, @unchecked Sendable {
    override func displaySettings() -> DisplaySettings { displayDefaults() }
    override func reactions(channelId: ChannelId, messageId: MessageId) -> [Reaction] { [] }
    override func messageReactions(channelId: ChannelId, messageIds: [MessageId]) -> [MessageReactions] { [] }
    override func ageGate(channelId: ChannelId) -> AgeGate { .open }

    private let channel = Channel(
        id: ChannelId(rawValue: 11), kind: .guildText, guildId: GuildId(rawValue: 1),
        parentId: nil, name: "general", position: 0, topic: nil, nsfw: false,
        rateLimitPerUser: 0, recipientIds: [], thread: nil)

    init() {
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

    override func channelList(guildId: GuildId) -> [ChannelId] {
        [channel.id]
    }

    override func channels(ids: [ChannelId]) -> [Channel] {
        ids.contains(channel.id) ? [channel] : []
    }

    override func channel(id: ChannelId) -> Channel? {
        id == channel.id ? channel : nil
    }

    override func guildSettings(guildId: GuildId?) -> GuildSettings {
        GuildSettings(
            muted: false, muteEndsAt: nil, suppressEveryone: false, suppressRoles: false,
            hideMutedChannels: false)
    }

    override func mutedChannels(ids: [ChannelId]) -> [ChannelId] {
        []
    }

    override func permissions(channelId: ChannelId) -> Permissions? {
        nil
    }

    override func window(channelId: ChannelId) -> MessageWindow? {
        nil
    }

    override func messageLengthLimit() -> UInt32 {
        2000
    }

    override func slowmode(channelId: ChannelId) -> Slowmode? {
        nil
    }

    override func channelBadges(ids: [ChannelId]) -> [ChannelBadge] {
        ids.map { ChannelBadge(channelId: $0, badge: Badge(unread: false, mentions: 0)) }
    }

    override func guildBadges(ids: [GuildId]) -> [GuildBadge] {
        ids.map { GuildBadge(guildId: $0, badge: Badge(unread: false, mentions: 0)) }
    }

    override func unreadPrivateChannels() -> [ChannelId] {
        []
    }

    override func readState(channelId: ChannelId) -> ReadState? {
        nil
    }
}
