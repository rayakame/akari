import AkariKit
import Foundation

func id<Marker>(_ raw: UInt64) -> Snowflake<Marker> {
    Snowflake(rawValue: raw)
}

func user(_ raw: UInt64, name: String = "someone") -> User {
    User(
        id: id(raw), username: name, globalName: nil, displayName: name, bot: false,
        system: false, avatar: .defaultAvatar(index: UInt8(raw % 6))
    )
}

func guild(_ raw: UInt64, name: String? = nil) -> Guild {
    Guild(id: id(raw), name: name ?? "Guild \(raw)")
}

func channel(
    _ raw: UInt64, guild: UInt64? = 1, kind: ChannelType = .guildText, name: String? = nil,
    parent: UInt64? = nil
) -> Channel {
    Channel(
        id: id(raw), kind: kind, guildId: guild.map(id), parentId: parent.map(id),
        name: name ?? (guild == nil ? nil : "channel-\(raw)"), position: 0, topic: nil,
        nsfw: false, rateLimitPerUser: 0, recipientIds: [], thread: nil
    )
}

func thread(_ raw: UInt64, in parent: UInt64, guild: UInt64 = 1, name: String? = nil) -> Channel {
    var thread = channel(raw, guild: guild, kind: .publicThread, name: name, parent: parent)
    thread.thread = ThreadInfo(
        joined: true, archived: false, locked: false, private: false, messageCount: nil,
        ownerId: nil, lastMessageId: nil, createdAt: nil, memberCount: nil, memberIdsPreview: [],
        archivedAt: Date(timeIntervalSince1970: 1_700_000_000))
    return thread
}

func settings(
    muted: Bool = false, suppressEveryone: Bool = false, hideMutedChannels: Bool = false
) -> GuildSettings {
    GuildSettings(
        muted: muted, muteEndsAt: nil, suppressEveryone: suppressEveryone, suppressRoles: false,
        hideMutedChannels: hideMutedChannels
    )
}

/// Discord's defaults, as the core gives them without the field.
func displayDefaults() -> DisplaySettings {
    DisplaySettings(
        renderSpoilers: .onClick, viewImageDescriptions: false, inlineAttachmentMedia: true,
        inlineEmbedMedia: true, gifAutoPlay: true, renderEmbeds: true, renderReactions: true, animateEmoji: true,
        animateStickers: .always, explicitContentFilter: .nonFriends,
        explicitContent: .init(guilds: .unset, friendDm: .unset, nonFriendDm: .unset),
        gore: .init(guilds: .unset, friendDm: .unset, nonFriendDm: .unset),
        selfHarm: .init(guilds: .unset, friendDm: .unset, nonFriendDm: .unset))
}

func folder(_ raw: Int64, _ guilds: [UInt64], name: String? = nil) -> ServerListItem {
    .folder(folder: Folder(id: raw, name: name, color: nil, guildIds: guilds.map(id)))
}

func dm(_ raw: UInt64, with recipient: UInt64) -> Channel {
    Channel(
        id: id(raw), kind: .dm, guildId: nil, parentId: nil, name: nil, position: 0, topic: nil,
        nsfw: false, rateLimitPerUser: 0, recipientIds: [id(recipient)], thread: nil
    )
}

func group(_ raw: UInt64, name: String? = nil, with recipients: [UInt64]) -> Channel {
    Channel(
        id: id(raw), kind: .groupDm, guildId: nil, parentId: nil, name: name, position: 0,
        topic: nil, nsfw: false, rateLimitPerUser: 0, recipientIds: recipients.map(id), thread: nil
    )
}

func message(
    _ raw: UInt64, in channelRaw: UInt64 = 10, by author: User = user(1),
    content: String? = nil, delivery: Delivery = .sent, kind: MessageType = .default,
    reference: MessageReference? = nil, mentions: [User] = [], call: MessageCall? = nil,
    fields: [EmbedField] = [], hasThread: Bool = false
) -> Message {
    let content = content ?? "message \(raw)"
    return Message(
        id: id(raw), channelId: id(channelRaw), kind: kind, author: author,
        fromWebhook: false, content: content,
        timestamp: Date(timeIntervalSince1970: 1_700_000_000 + Double(raw)),
        editedTimestamp: nil, pinned: false, mentionEveryone: false, attachments: [],
        embeds: [], stickers: [], componentsV2: false, delivery: delivery,
        formatted: formattedText(content: content), mentionsMe: false, reference: reference,
        hasThread: hasThread, mentions: mentions, call: call,
        roleSubscription: nil, purchasedProduct: nil, actor: nil, applicationName: nil,
        embedFields: fields
    )
}

func window(
    _ ids: [UInt64], pending: [UInt64] = [], latest: Bool = true, oldest: Bool = false,
    stale: Bool = false
) -> MessageWindow {
    MessageWindow(
        messageIds: ids.map(id), pendingIds: pending.map(id), latest: latest, oldest: oldest,
        stale: stale
    )
}

func success(_ raw: UInt64, token: String = "new.token") -> LoginSuccess {
    LoginSuccess(userId: id(raw), token: FakeToken(token), passwordUpdateRequired: false)
}

func mfa(_ methods: [MfaMethod], smsSentTo: String? = nil) -> MfaChallenge {
    MfaChallenge(methods: methods, webauthnOptions: nil, smsSentTo: smsSentTo)
}

let captcha = CaptchaChallenge(
    service: "hcaptcha", sitekey: "site-key", rqdata: nil, rqtoken: nil, sessionId: nil,
    shouldServeInvisible: false
)

func loadReport(
    headers: TimeInterval = 0.182, newConnection: Bool = false, received: UInt16 = 50,
    remaining: UInt32? = 4, resetAfter: TimeInterval? = 1.2, parse: TimeInterval = 0.0004,
    parsed: UInt32 = 50
) -> LoadReport {
    LoadReport(
        outcome: .applied, queued: 0, limited: 0.0004, headers: headers,
        newConnection: newConnection, body: 0.012,
        bytes: 48_213, decode: 0.0021, store: 0.0004, received: received, retries: 0,
        remaining: remaining, resetAfter: resetAfter, parse: parse, parsed: parsed
    )
}

let noBadge = Badge(unread: false, mentions: 0)

let allMentions = MentionsFilter(everyone: true, roles: true, guildId: nil)

/// The inbox's list as the core gives it, the newest first.
func mentioned(
    _ messages: [Message], more: Bool = false, state: MentionsState = .loaded,
    filter: MentionsFilter = allMentions
) -> MentionsPage {
    MentionsPage(items: messages, hasMore: more, state: state, filter: filter)
}

func badge(unread: Bool = true, mentions: UInt32 = 0) -> Badge {
    Badge(unread: unread, mentions: mentions)
}

/// A loaded reply target as the store gives it; `formatted` as the core parses its content.
func preview(
    by author: User = user(2, name: "Ray"), content: String = "the original",
    kind: MessageType = .default, edited: Bool = false, webhook: Bool = false,
    voice: Bool = false, attachments: Bool = false, embeds: Bool = false, sticker: Bool = false,
    forwarded: Bool = false, components: Bool = false
) -> ReplyTarget {
    .loaded(
        preview: ReplyPreview(
            kind: kind, author: author, fromWebhook: webhook, content: content, edited: edited,
            voiceMessage: voice, componentsV2: components, hasAttachments: attachments,
            hasEmbeds: embeds, hasSticker: sticker, forwarded: forwarded,
            formatted: content.isEmpty
                ? nil : RichText(text: content, formatted: formattedText(content: content))))
}

/// A reply to `target` in the same channel.
func reply(
    _ raw: UInt64, to target: UInt64, in channelRaw: UInt64 = 10, by author: User = user(1),
    mentionsAuthor: Bool = false, kind: MessageType = .reply, delivery: Delivery = .sent,
    targetChannel: UInt64? = nil
) -> Message {
    var reply = message(raw, in: channelRaw, by: author, delivery: delivery, kind: kind)
    reply.repliedTo = RepliedTo(
        channelId: id(targetChannel ?? channelRaw), messageId: id(target),
        mentionsAuthor: mentionsAuthor)
    return reply
}

/// A notification as the core keeps it, of Ray's message in channel 10 of guild 1 unless told.
func notification(
    _ raw: UInt64, in channelRaw: UInt64 = 10, guild: UInt64? = 1, body: NotificationBody? = nil,
    by author: User = user(2, name: "Ray"), of shown: Message? = nil,
    kind: NotificationKind = .message
) -> NotificationRecord {
    let row = shown ?? message(raw, in: channelRaw, by: author)
    let rule = body ?? .content(text: RichText(text: row.content, formatted: row.formatted))
    return NotificationRecord(
        channelId: id(channelRaw), messageId: id(raw), guildId: guild.map(id), kind: kind,
        title: "\u{2068}\(author.displayName)\u{2069}", body: rule, author: author, message: row)
}

// A session on its own defaults: UserDefaults.standard would carry one test's place into the next.
@MainActor
func testSession(
    userId: UserId = id(1),
    account: Account,
    memory: AccountMemory = AccountMemory(defaults: MemoryDefaults()),
    onClosed: @escaping @MainActor (GatewayError?) -> Void = { _ in }
) -> SessionModel {
    SessionModel(userId: userId, account: account, memory: memory, onClosed: onClosed)
}
