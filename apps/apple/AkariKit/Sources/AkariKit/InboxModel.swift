import Foundation
import Observation

/// The inbox's filter menu, kept on the device for every account, as the official client keeps it.
public struct InboxFilter: Equatable, Sendable {
    /// "Include @everyone mentions".
    public var everyone: Bool
    /// "Include @role mentions".
    public var roles: Bool
    /// "Include all servers"; off, only the open server's mentions.
    public var allServers: Bool

    public init(everyone: Bool = true, roles: Bool = true, allServers: Bool = true) {
        self.everyone = everyone
        self.roles = roles
        self.allServers = allServers
    }
}

/// The inbox's Mentions tab as the popout under the title bar's Inbox button shows it: the user's
/// recent mentions, the newest first, 25 a page, kept current by the core. Mentions is the
/// inbox's only tab.
@MainActor @Observable
public final class InboxModel {
    /// What the popout shows.
    public enum Phase: Equatable, Sendable {
        /// The first page is on its way.
        case loading
        /// *Akari:* the first page didn't come; `retry()` asks again. The official client keeps
        /// its spinner.
        case failed
        /// No recent mentions.
        case empty
        case list
    }

    /// The channel a row's message is in, as the line over it names it.
    public struct Header: Equatable, Sendable {
        public enum Icon: Equatable, Sendable {
            /// The server's icon, or its initials without one.
            case server(name: String, icon: ImageKey?)
            /// A person's avatar.
            case avatar(ImageKey?)
            /// A group's icon; `nil` shows the group's symbol, as the DM list does.
            case group(ImageKey?)
        }

        public let channelId: ChannelId
        public let guildId: GuildId?
        public let kind: ChannelType
        /// The channel's or thread's name, the person's, or the group's.
        public let name: String
        /// Under the name: "Server › category" for a channel, "Server › parent" for a thread,
        /// "N Members" for a group; `nil` for a DM, whose activity Akari doesn't have.
        public let place: String?
        public let icon: Icon

        public init(
            channelId: ChannelId, guildId: GuildId?, kind: ChannelType, name: String, place: String?,
            icon: Icon
        ) {
            self.channelId = channelId
            self.guildId = guildId
            self.kind = kind
            self.name = name
            self.place = place
            self.icon = icon
        }
    }

    public struct Row: Identifiable, Equatable, Sendable {
        public var id: MessageId { row.id }
        /// The message as a list draws it; its reply line read as a list's.
        public let row: MessageListModel.Row
        public let header: Header
        /// Behind the age gate the user hasn't agreed to: the message's text alone, without its
        /// attachments, embeds and stickers.
        public let hidesAccessories: Bool

        public init(row: MessageListModel.Row, header: Header, hidesAccessories: Bool) {
            self.row = row
            self.header = header
            self.hidesAccessories = hidesAccessories
        }
    }

    public static let title = "Inbox"
    public static let mentionsTab = "Mentions"
    public static let emptyTitle = "You made it through everything!"
    public static let protipLabel = "Protip:"
    public static let protip = "Whenever someone mentions you it will be saved here for 7 days."
    public static let jump = "Jump to Message"
    public static let markRead = "Mark As Read"
    public static let loadMore = "Load more messages"
    public static let filterLabel = "Filter"
    public static let includeEveryone = "Include @everyone mentions"
    public static let includeRoles = "Include @role mentions"
    public static let includeAllServers = "Include all servers"
    public static let failedText = "Akari couldn't load your mentions."
    public static let retry = "Try Again"

    /// The recent mentions, the newest first; each row's actions and reactions read by its IDs.
    public private(set) var rows: [Row] = []
    public private(set) var phase = Phase.loading
    /// Discord has mentions after `rows`.
    public private(set) var hasMore = false
    /// A later page is on its way: the spinner under the rows.
    public private(set) var loadingMore = false
    public private(set) var filter: InboxFilter
    /// "Include all servers" is in the filter menu only while a server is open.
    public private(set) var offersServerFilter: Bool
    /// *Akari:* `failedText` and "Try Again" under the rows: a first page failed while rows show
    /// and Discord has no more to load by "Load more messages".
    public private(set) var offersRetry = false
    /// Rows the ✓ took, kept out until Discord answered.
    private(set) var removing: Set<MessageId> = []

    /// "Load more messages" under the rows: while Discord has more and nothing loads, also after a
    /// later page failed, which only the button asks again (*Akari:* the official scroll does too).
    public var offersMore: Bool {
        phase == .list && hasMore && !loadingMore
    }

    @ObservationIgnored private let userId: UserId
    @ObservationIgnored private let store: Store
    @ObservationIgnored private let account: Account
    @ObservationIgnored private let memory: AccountMemory
    @ObservationIgnored private let jumpTo: (MessageId, ChannelId, Bool) -> Void
    @ObservationIgnored private var guildId: GuildId?
    @ObservationIgnored private var state = MentionsState.notLoaded
    // The filter the core's list was asked or kept with.
    @ObservationIgnored private var listFilter: MentionsFilter?
    @ObservationIgnored private var opened = false
    @ObservationIgnored private var asking = false
    @ObservationIgnored private var askAgain = false
    @ObservationIgnored private var retired = false
    // What `rows` currently reads from the store: unrelated batches skip `reread()`.
    @ObservationIgnored private var watchedUsers: Set<UserId> = []
    @ObservationIgnored private var watchedChannels: Set<ChannelId> = []
    @ObservationIgnored private var watchedGuilds: Set<GuildId?> = []
    // The view reports the end on every update: after a page that moved no row, only the button asks.
    @ObservationIgnored private var endSpent = false
    // The load a filter, a server or a batch asked for last; tests wait on it.
    @ObservationIgnored private(set) var pendingLoad: Task<Void, Never>?

    // `guildId` is the open server's; `jump`'s last argument is Shift, which keeps the popout open.
    init(
        userId: UserId, guildId: GuildId?, store: Store, account: Account, memory: AccountMemory,
        jump: @escaping (MessageId, ChannelId, Bool) -> Void
    ) {
        self.userId = userId
        self.guildId = guildId
        self.store = store
        self.account = account
        self.memory = memory
        jumpTo = jump
        filter = memory.inboxFilter
        offersServerFilter = guildId != nil
        reread()
        // Before the first frame: in "this server" mode the last server's cards would show.
        if tellFilter() {
            reread()
        }
    }

    /// The group's member count in the official words.
    static func members(_ count: Int) -> String {
        switch count {
        case 0: "No Members"
        case 1: "1 Member"
        default: "\(count) Members"
        }
    }

    /// The popout shows: the core hears it and asks Discord for the first page when its list
    /// needs one.
    public func open() async {
        guard !retired else {
            return
        }
        opened = true
        account.setInboxOpen(open: true)
        if tellFilter() {
            reread()
        }
        await load()
    }

    // The popout closed: a page's worth of rows stays in the core.
    func close() {
        if opened, !retired {
            account.setInboxOpen(open: false)
        }
        retire()
    }

    func retire() {
        retired = true
        askAgain = false
    }

    /// The open server changed: "this server" follows it, and at home becomes all servers.
    func placeChanged(to guild: GuildId?) {
        guildId = guild
        if offersServerFilter != (guild != nil) {
            offersServerFilter = guild != nil
        }
        guard opened, !retired, tellFilter() else {
            return
        }
        reread()
        loadLater()
    }

    /// A filter from the menu: kept on the device, and the core asks for its first page.
    public func setFilter(_ filter: InboxFilter) {
        guard !retired, filter != self.filter else {
            return
        }
        self.filter = filter
        memory.inboxFilter = filter
        guard opened, tellFilter() else {
            return
        }
        reread()
        loadLater()
    }

    /// The list's end came near: the next page, while Discord has more and the last page came.
    public func reachedEnd() async {
        guard !retired, state == .loaded, !endSpent else {
            return
        }
        await loadMore()
    }

    /// "Load more messages"; nothing before `open()`, as the core takes no later page while closed.
    public func loadMore() async {
        guard opened, !retired, hasMore, state != .loading, !asking else {
            return
        }
        let shown = rows.map(\.id)
        state = .loading
        loadingMore = true
        asking = true
        defer {
            asking = false
            if askAgain, !retired {
                askAgain = false
                loadLater()
            }
        }
        try? await account.loadMoreMentions()
        guard !retired, !Task.isCancelled else {
            return
        }
        reread()
        endSpent = rows.map(\.id) == shown
        if askAgain, !retired, !Task.isCancelled {
            asking = false
            await load()
        }
    }

    /// "Try Again": the failed state's, or the one under the rows, whose place the spinner takes.
    /// While Discord has more, the next page: the core takes no first page after a later one failed.
    public func retry() async {
        guard !retired else {
            return
        }
        if hasMore {
            await loadMore()
            return
        }
        if offersRetry {
            offersRetry = false
            loadingMore = true
        }
        await load()
    }

    /// "Jump to Message": the message in its channel's list; the popout closes unless Shift is
    /// held. Nothing is marked read.
    public func jump(to row: Row, shift: Bool) {
        guard !retired else {
            return
        }
        jumpTo(row.row.message.id, row.row.message.channelId, shift)
    }

    /// The ✓: the row goes at once, and Discord forgets the mention; nothing is marked read.
    public func remove(_ row: Row) {
        let message = row.id
        guard !retired, !removing.contains(message) else {
            return
        }
        removing.insert(message)
        reread()
        Task { [weak self, account] in
            try? await account.removeMention(messageId: message)
            guard let self else {
                return
            }
            removing.remove(message)
            if !retired {
                reread()
            }
        }
    }

    func apply(_ batch: EventBatch) {
        guard !retired else {
            return
        }
        let replyChanged = rows.contains { row in
            row.row.reply.map { batch.replyTargetsChanged[$0.channelId]?.contains($0.messageId) == true }
                ?? false
        }
        // Covers and channel mentions change with the display settings and the user's roles.
        if batch.everythingChanged || batch.mentionsChanged || batch.ageGatesChanged
            || batch.displaySettingsChanged || headersChanged(batch) || replyChanged
        {
            reread()
        }
        if opened, state == .notLoaded {
            loadLater()
        }
    }

    private func headersChanged(_ batch: EventBatch) -> Bool {
        if batch.currentUserChanged || !batch.usersChanged.isDisjoint(with: watchedUsers) {
            return true
        }
        if batch.channelsChanged.values.contains(where: { !$0.isDisjoint(with: watchedChannels) }) {
            return true
        }
        return watchedGuilds.contains { guild in
            guild.map { batch.guildsChanged.contains($0) || batch.membersChanged.contains($0) } == true
        }
    }

    // Tells the core the filter for the open server; at home "this server" turns into all servers,
    // as in the official client. True when the core's list takes a new filter.
    private func tellFilter() -> Bool {
        if !filter.allServers, guildId == nil {
            filter.allServers = true
            memory.inboxFilter = filter
        }
        let wanted = MentionsFilter(
            everyone: filter.everyone, roles: filter.roles,
            guildId: filter.allServers ? nil : guildId)
        guard wanted != listFilter else {
            return false
        }
        account.setMentionsFilter(filter: wanted)
        listFilter = wanted
        return true
    }

    private func loadLater() {
        pendingLoad = Task { [weak self] in await self?.load() }
    }

    // A call while a page loads asks once more after it: the core takes none then, and a new
    // session or filter drops the one loading.
    private func load() async {
        guard !retired else {
            return
        }
        guard !asking else {
            askAgain = true
            return
        }
        asking = true
        defer {
            asking = false
            if askAgain, !retired {
                askAgain = false
                loadLater()
            }
        }
        repeat {
            askAgain = false
            // Until the core's word comes, other batches would read the list not loaded.
            state = .loading
            try? await account.loadMentions()
            guard !retired, !Task.isCancelled else {
                return
            }
            reread()
            endSpent = false
        } while askAgain && !retired && !Task.isCancelled
    }

    private func reread() {
        let page = store.mentions()
        state = page.state
        listFilter = page.filter
        let items = page.items.filter { !removing.contains($0.id) }
        let replies = ReplyLine.batch(for: items, in: store)
        var headers = Headers(store: store)
        var rows: [Row] = []
        var watchedUsers: Set<UserId> = []
        var watchedChannels: Set<ChannelId> = []
        var watchedGuilds: Set<GuildId?> = []
        for (index, message) in items.enumerated() {
            guard let channel = headers.channel(message.channelId) else {
                continue
            }
            let hides = channel.hidesAccessories
            var shown = message
            if hides {
                shown.attachments = []
                shown.thumbnail = nil
                shown.embeds = []
                // *Akari:* a link its embed stood for shows; the official client shows nothing.
                shown.hidesContent = false
                shown.stickers = []
            }
            let context = Message.NoticeContext.reading(
                shown, by: userId, in: channel.place, guild: channel.header.guildId, store: store,
                name: \.displayName)
            let reply = replies[index]
            watchedGuilds.insert(channel.header.guildId)
            watchedChannels.insert(message.channelId)
            if let parent = channel.parentId {
                watchedChannels.insert(parent)
            }
            if let ref = message.reference?.channelId {
                watchedChannels.insert(ref)
            }
            if let alert = context.alertChannelId {
                watchedChannels.insert(alert)
            }
            watchedUsers.formUnion(channel.recipientIds)
            watchedUsers.insert(message.author.id)
            for mentioned in message.mentions {
                watchedUsers.insert(mentioned.id)
            }
            if let actor = message.actor {
                watchedUsers.insert(actor.id)
            }
            if let participants = message.call?.participants {
                watchedUsers.formUnion(participants)
            }
            if let reply {
                watchedChannels.insert(reply.channelId)
                if let author = reply.author {
                    watchedUsers.insert(author.id)
                }
            }
            for block in shown.formatted.blocks {
                for span in block.spans {
                    switch span.kind {
                    case .user(let id, _): watchedUsers.insert(id)
                    case .channel(let id, _, _): watchedChannels.insert(id)
                    default: break
                    }
                }
            }
            rows.append(
                Row(
                    row: MessageListModel.Row(
                        id: message.id, message: shown, noticeContext: context, reply: reply),
                    header: channel.header, hidesAccessories: hides))
        }
        self.watchedUsers = watchedUsers
        self.watchedChannels = watchedChannels
        self.watchedGuilds = watchedGuilds
        if rows != self.rows {
            if rows.map(\.id) != self.rows.map(\.id) {
                endSpent = false
            }
            self.rows = rows
        }
        if page.hasMore != hasMore {
            hasMore = page.hasMore
        }
        let loadingMore = page.state == .loading && !rows.isEmpty
        if loadingMore != self.loadingMore {
            self.loadingMore = loadingMore
        }
        let offersRetry = page.state == .failed && !rows.isEmpty && !page.hasMore
        if offersRetry != self.offersRetry {
            self.offersRetry = offersRetry
        }
        let phase: Phase =
            if !rows.isEmpty || (page.hasMore && page.state == .loaded) {
                .list
            } else {
                switch page.state {
                case .loaded: .empty
                case .failed: .failed
                case .notLoaded, .loading: .loading
                }
            }
        if phase != self.phase {
            self.phase = phase
        }
    }

    // Each channel's header and the place its system lines are worded for, once per read of the list.
    @MainActor private struct Headers {
        struct Made {
            let header: Header
            let place: Message.NoticeContext.Place
            let hidesAccessories: Bool
            let parentId: ChannelId?
            let recipientIds: [UserId]
        }

        let store: Store
        private var made: [ChannelId: Made?] = [:]

        init(store: Store) {
            self.store = store
        }

        mutating func channel(_ id: ChannelId) -> Made? {
            if let known = made[id] {
                return known
            }
            let found = store.channel(id: id).map { channel in
                let hides = if case .ask = store.ageGate(channelId: channel.id) { true } else { false }
                return Made(
                    header: make(channel), place: .init(channel, in: store),
                    hidesAccessories: hides, parentId: channel.parentId,
                    recipientIds: channel.recipientIds)
            }
            made[id] = found
            return found
        }

        private func make(_ channel: Channel) -> Header {
            switch channel.kind {
            case .dm, .groupDm:
                let recipients = channel.recipientIds.compactMap { store.user(id: $0) }
                let group = channel.kind == .groupDm
                return Header(
                    channelId: channel.id, guildId: nil, kind: channel.kind,
                    name: DirectMessageListModel.name(channel, recipients),
                    place: group ? InboxModel.members(channel.recipientIds.count + 1) : nil,
                    icon: group ? .group(channel.icon) : .avatar(recipients.first?.avatar))
            default:
                let guild = channel.guildId.flatMap { store.guild(id: $0) }
                let parent = channel.parentId.flatMap { store.channel(id: $0) }?.name
                let place = [guild?.name, parent].compactMap { $0 }.filter { !$0.isEmpty }
                return Header(
                    channelId: channel.id, guildId: channel.guildId, kind: channel.kind,
                    name: channel.name ?? "",
                    place: place.isEmpty ? nil : place.joined(separator: " \u{203A} "),
                    icon: guild.map { .server(name: $0.name, icon: $0.icon) } ?? .avatar(nil))
            }
        }
    }
}
