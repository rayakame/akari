import Foundation
import Observation

/// One spoiler of one message, revealed by a click.
public struct SpoilerKey: Hashable, Sendable {
    public let messageId: MessageId
    public let index: UInt16

    public init(messageId: MessageId, index: UInt16) {
        self.messageId = messageId
        self.index = index
    }
}

/// One attachment or one embed of one message: what a reveal or an eye button keys by.
public struct MediaKey: Hashable, Sendable {
    public enum Item: Hashable, Sendable {
        case attachment(AttachmentId)
        /// By its place among the message's embeds and its link, so an edit that brings another
        /// embed to that place doesn't inherit a reveal.
        case embed(UInt8, url: String?)
    }

    public let messageId: MessageId
    public let item: Item

    public init(messageId: MessageId, attachmentId: AttachmentId) {
        self.messageId = messageId
        item = .attachment(attachmentId)
    }

    public init(messageId: MessageId, embed: UInt8, url: String?) {
        self.messageId = messageId
        item = .embed(embed, url: url)
    }
}

/// A channel's messages, as the store's window holds them.
@MainActor @Observable
public final class MessageListModel {
    public enum Load: Hashable, Sendable {
        case latest
        case older
        case newer
        /// Around the read position, for the jump to the first unread message.
        case around
        /// Around a message, for a jump to it.
        case aroundMessage
    }

    /// Where a channel's first rows came from.
    public enum Origin: Sendable {
        /// A window the store already held.
        case window
        case disk
        case network
    }

    public struct Row: Identifiable, Equatable, Sendable {
        /// A thread's first message when it started from a message in its parent channel.
        public enum Starter: Equatable, Sendable {
            /// Being fetched; the row isn't shown yet.
            case loading
            /// The parent channel's message the thread started from.
            case loaded(Message)
            /// Deleted, or the user can't read it.
            case unavailable
            /// The fetch failed; the thread's next page asks again. Draws as `unavailable`.
            case failed
        }

        public static let unavailableStarter =
            "Sorry, we couldn't load the first message in this thread"

        /// Stable for the row's life: a sent message keeps its pending ID as its key.
        public let id: MessageId
        /// As the store holds it.
        public let message: Message
        /// Set for a thread's first message that points at its parent's.
        public let starter: Starter?
        /// Whether a "started a thread" message links its thread: not once Discord refused it or
        /// it's gone.
        public let threadLinked: Bool
        /// What a system message's line is worded for.
        public let noticeContext: Message.NoticeContext
        /// The header's name for `shown`'s author, by the rule system lines name people with:
        /// the global name, else the username.
        public let authorName: String
        /// The box of the thread started from this message, or that this line is about.
        public let threadBox: ThreadBox?
        /// The line over `shown` when it answers a message.
        public let reply: ReplyLine?
        /// A failed reply that Discord refused because the message it answers was deleted.
        public let replyRefused: Bool
        /// The reactions under `shown`; `nil` without any, while the setting hides them, and on
        /// a forum post's first message, whose reactions are in the post's bar.
        public let reactions: ReactionRow?

        public init(
            id: MessageId, message: Message, starter: Starter? = nil, threadLinked: Bool = true,
            noticeContext: Message.NoticeContext = .init(), authorName: String? = nil,
            threadBox: ThreadBox? = nil, reply: ReplyLine? = nil, replyRefused: Bool = false,
            reactions: ReactionRow? = nil
        ) {
            self.replyRefused = replyRefused
            self.reactions = reactions
            self.id = id
            self.message = message
            self.starter = starter
            self.threadLinked = threadLinked
            self.noticeContext = noticeContext
            self.threadBox = threadBox
            self.reply = reply
            let shown = if case .loaded(let original)? = starter { original } else { message }
            self.authorName = authorName ?? shown.author.displayName
        }

        /// What the row draws: a loaded starter draws the message the thread started from.
        public var shown: Message {
            if case .loaded(let original) = starter { original } else { message }
        }

        /// What the row says when it draws as a system message.
        public var notice: String? {
            starter == .unavailable || starter == .failed
                ? Self.unavailableStarter : shown.notice(in: noticeContext)
        }

        /// `notice` in parts; an unavailable thread isn't linked.
        public var noticeParts: [Message.NoticePart]? {
            if starter == .unavailable || starter == .failed {
                return [.text(Self.unavailableStarter)]
            }
            return shown.noticeParts(in: noticeContext)?.map { part in
                if case .thread(let name, _) = part, !threadLinked {
                    return .thread(name: name, id: nil)
                }
                return part
            }
        }

        /// A system message Discord shows no line for; the timeline leaves it out.
        public var isHidden: Bool {
            noticeParts?.isEmpty == true
        }

        /// The row with other reactions and nothing else changed.
        public func reacting(_ reactions: ReactionRow?) -> Row {
            Row(
                id: id, message: message, starter: starter, threadLinked: threadLinked,
                noticeContext: noticeContext, authorName: authorName, threadBox: threadBox,
                reply: reply, replyRefused: replyRefused, reactions: reactions)
        }
    }

    /// Over the list's top while the new messages line hasn't been on screen.
    public struct UnreadBar: Equatable, Sendable {
        /// The loaded messages from others from the line on.
        public let count: Int
        /// More are unread than are loaded: the read position is older than the loaded messages,
        /// or the list isn't at the present.
        public let more: Bool
        /// The first unread message's time, or the read position's when that isn't loaded.
        public let since: Date

        /// "3 new messages since 17:13", with `time` as the app shows message times.
        public func text(time: String) -> String {
            let number = count.formatted() + (more ? "+" : "")
            let messages = count == 1 && !more ? "message" : "messages"
            return "\(number) new \(messages) since \(time)"
        }
    }

    /// A jump to a message, such as a pin's: the view centers it, or the first message after it
    /// when it's gone.
    public struct MessageJump: Equatable, Sendable {
        public let messageId: MessageId
        /// Counts the jumps, so one to the same message again scrolls again.
        public let number: Int

        public init(messageId: MessageId, number: Int) {
            self.messageId = messageId
            self.number = number
        }
    }

    public let channelId: ChannelId
    /// Oldest first, then our pending and failed messages.
    public private(set) var rows: [Row] = [] {
        didSet {
            // A starter's row brings its parent's download option with it.
            if shownChannels != downloadsReadFor {
                readHiddenDownloads()
            }
        }
    }
    public private(set) var reachedOldest = false
    public private(set) var atPresent = true
    public private(set) var isStale = false
    public private(set) var loading: Load?
    /// Each kind of load's last failure, until that kind works; a latest page clears them all.
    public private(set) var failedLoads: [Load: RequestError] = [:]
    /// The channel's composer; created with the model.
    public let composer: ComposerModel
    /// What a click on a reaction does, and the names in a pill's tooltip.
    public let reactions: ReactionsModel
    /// The user's edit of one of their messages here, in its row's place.
    public let editor: EditModel
    /// The message the pending reply answers: its row is tinted meanwhile.
    public var replyingTo: MessageId? { composer.reply?.messageId }
    /// The last finished load; changes with the rows it brought.
    public private(set) var lastLoad: LoadTrace?
    /// When the session opened the channel, and where its first rows came from.
    public let openedAt = ContinuousClock.now
    public private(set) var openedFrom = Origin.network
    /// Revealed for as long as the model lives: through rereads and loads, not a channel switch.
    public private(set) var revealedSpoilers: Set<SpoilerKey> = []
    /// Spoilered media and embeds the user revealed, as long as the model lives (D143: no
    /// re-hiding).
    public private(set) var revealedMedia: Set<MediaKey> = []
    /// Sensitive media the user showed with its eye; a second click hides it again (D144).
    public private(set) var shownSensitive: Set<MediaKey> = []
    /// Of the channels its rows show messages from, those that hide downloads of their media
    /// (Discord's channel option): videos and audio from them offer no Download.
    public private(set) var channelsHidingDownloads: Set<ChannelId> = []
    /// Whether the view is scrolled to the bottom of its rows, as it reports; a list opens there.
    public private(set) var atBottom = true
    /// At the present, not stale, and scrolled to its bottom: where the user reads new messages.
    public var atPresentBottom: Bool { atPresent && atBottom && !isStale }
    /// The row the new messages line goes before: the first loaded message from someone else past
    /// the read position the list opened with, or the one a send, a mark as read or READY gave it.
    public private(set) var newMessagesLine: MessageId?
    /// Set once the view says the new messages line isn't on screen. It goes for good once the
    /// line has been on screen or jumped to, until a line for a later read position.
    public private(set) var unreadBar: UnreadBar?
    /// Counts the jumps to the first unread message; on each the view scrolls the line to its top.
    public private(set) var unreadJumps = 0
    /// Goes up with a batch that may change what the messages allow (their actions) or the quick
    /// reactions the bar offers (their servers, emoji and roles).
    public private(set) var actionsVersion = 0
    /// The last jump to a message that landed.
    public private(set) var messageJump: MessageJump?
    /// The reply whose line the list jumped from, while the list isn't at the present: the bar
    /// over its bottom offers the way back.
    public private(set) var replyReturn: MessageId?
    /// The last jump a view scrolled to: a view made later doesn't scroll to it again.
    @ObservationIgnored public var shownJump = 0
    /// Who started the thread, by name, if the store or the loaded messages know them.
    public private(set) var threadOwner: String?
    /// A forum post's action bar; `nil` in any other channel.
    public private(set) var postBar: PostBar?
    /// What a forum post's beginning shows; `nil` in any other channel.
    public private(set) var postStart: PostStart?
    /// Whether this list's media viewer panel is open.
    public private(set) var mediaViewerOpen = false
    /// What the post's "Copy Link" gives.
    public var postLink: String? {
        guard postBar != nil, let guildId else {
            return nil
        }
        return PostBar.link(guild: guildId, post: channelId)
    }

    private static let pageSize: UInt8 = 50
    // A trackpad's bounce or momentum at the bottom stays below it.
    private static let scrollAwayDistance = 48.0

    @ObservationIgnored private let account: Account
    @ObservationIgnored private let store: Store
    // The forum's default reaction is a custom emoji, offered or not.
    @ObservationIgnored private var customDefaultReaction = false
    @ObservationIgnored private let userId: UserId
    // Taken when the list opens: the core acks the open channel at once, which would leave
    // nothing new to mark.
    @ObservationIgnored private var readUpTo: MessageId?
    // Whether `readUpTo` came from the store or a mark as read, not from the first rows shown.
    @ObservationIgnored private var readUpToKnown = false
    // The message a Mark Unread named: the line may stand over the user's own.
    @ObservationIgnored private var markedFrom: MessageId?
    @ObservationIgnored private var marks = 0
    @ObservationIgnored private var pendingMarks: PendingMarks?
    // The read positions whose line the view said was out of sight, and on screen; the line of a
    // later position starts unplaced.
    @ObservationIgnored private var hiddenLineFrom: MessageId?
    @ObservationIgnored private var seenLineFrom: MessageId?
    // Set once the session has had the core read the channel: a READY then brings our own ack.
    @ObservationIgnored private var readHere = false
    // Mentions in this channel are named from its guild.
    @ObservationIgnored private var guildId: GuildId?
    // Read again while the store doesn't know the channel: a launch opens it before the cache.
    @ObservationIgnored private var place: Message.NoticeContext.Place
    @ObservationIgnored private var placed: Bool
    @ObservationIgnored private var ownerId: UserId?
    @ObservationIgnored private var storedOwner: String?
    @ObservationIgnored private var hasMessages = false
    // Rows the cache showed while the first page loaded; that page didn't bring them.
    @ObservationIgnored private var fromDisk: Set<MessageId> = []
    // Confirmed message ID → the pending ID its row keeps as key.
    @ObservationIgnored private var pendingKeys: [MessageId: MessageId] = [:]
    @ObservationIgnored private var loads = 0
    @ObservationIgnored private var activeLoads: [Int: Load] = [:]
    // For the session's reading signal; `true` when the user scrolled clearly away from the bottom.
    @ObservationIgnored var bottomChanged: ((_ scrolledAway: Bool) -> Void)?
    // The user's own scrolls since the bottom, not the distance to it: a message arriving during
    // a gesture moves the bottom away.
    @ObservationIgnored private var scrolledUp = 0.0
    // The load ticket of the last latest or around load or supersede: only it places the list.
    @ObservationIgnored private var lastPlacing = 0
    // A latest load a jump overtook, until a later page lands: should the jump not land, the
    // list still has to reach the present.
    @ObservationIgnored private var owedPresent: Int?
    @ObservationIgnored private var retired = false
    @ObservationIgnored private var downloadsReadFor: Set<ChannelId> = []
    @ObservationIgnored private var downloadsFollow: Set<ChannelId> = []
    @ObservationIgnored private var landed = 0
    @ObservationIgnored private var messageJumps = 0
    // The message the last jump that loaded goes to.
    @ObservationIgnored private var jumpingTo: MessageId?
    // A reply's target in another channel, or a starter row's original: the session opens it there.
    @ObservationIgnored var jumpElsewhere: ((ChannelId, MessageId) -> Void)?
    // The message a channel opened for a jump goes to.
    @ObservationIgnored var jumpOnOpen: MessageId?
    // The reply whose line asked for the jump still loading, and the message it answers.
    @ObservationIgnored private var wayBack: (reply: MessageId, target: MessageId)?

    init(
        channelId: ChannelId, userId: UserId, account: Account, store: Store,
        drafts: Drafts = Drafts()
    ) {
        self.channelId = channelId
        self.userId = userId
        self.account = account
        self.store = store
        let channel = store.channel(id: channelId)
        guildId = channel?.guildId
        place = Self.place(of: channel, in: store)
        placed = channel != nil
        ownerId = channel?.thread?.ownerId
        composer = ComposerModel(
            channelId: channelId, account: account, store: store, drafts: drafts)
        reactions = ReactionsModel(store: store, account: account)
        editor = EditModel(channelId: channelId, account: account, store: store, drafts: drafts)
        readStoredPosition()
        readOwner()
        readHiddenDownloads()
        reload(rereading: [])
        // A reply kept for the channel has the name from when it started.
        if let target = composer.reply?.messageId {
            nameReplyAuthor(of: target)
        }
        if hasMessages {
            openedFrom = .window
        }
        composer.onSend = { [weak self] in
            self?.endNewMessagesLine()
        }
        editor.row = { [weak self] message in
            self?.rows.first { $0.message.id == message }
        }
        editor.rows = { [weak self] in self?.rows ?? [] }
        editor.lost = { [weak self] message in self?.lost(message) ?? false }
        editor.ended = { [weak composer] in composer?.requestFocus() }
        editor.opened()
        drafts.readRefusals(in: channelId) { [weak self] pending in
            if let pending {
                self?.reread([pending])
            }
            return self != nil
        }
    }

    /// Views the channel; loads the latest page when it has no messages or is stale. Opened for
    /// a jump (`jumpOnOpen`), it loads around the message unless fresh rows reach it. A jump to
    /// unread an earlier list of the channel started doesn't land.
    public func open() async {
        if let target = jumpOnOpen {
            jumpOnOpen = nil
            account.viewChannel(channelId: channelId)
            endReplyReturn()
            await land(on: target)
            // A jump that didn't land leaves a list without rows nothing else would fill.
            if !hasMessages, !retired, activeLoads[lastPlacing] == nil {
                await load(.latest)
            }
        } else if activeLoads[lastPlacing] == .aroundMessage || activeLoads[lastPlacing] == .around {
            account.viewChannel(channelId: channelId)
        } else if hasMessages && !isStale {
            account.supersedeAroundLoads(channelId: channelId)
            account.viewChannel(channelId: channelId)
        } else {
            await load(.latest)
        }
    }

    public func loadOlder() async {
        guard !reachedOldest, loading == nil else {
            return
        }
        await load(.older)
    }

    public func loadNewer() async {
        guard !atPresent, loading == nil else {
            return
        }
        await load(.newer)
    }

    public func jumpToPresent() async {
        jumpOnOpen = nil
        wayBack = nil
        await load(.latest)
    }

    /// Ends an open edit, else cancels a pending reply; false when neither was open.
    @discardableResult
    public func cancelPendingInput(returnsFocus: Bool = true) -> Bool {
        if editor.editing != nil {
            editor.cancel(returnsFocus: returnsFocus)
            return true
        }
        if composer.reply != nil {
            composer.cancelReply()
            return true
        }
        return false
    }

    /// Escape: ends an open edit, else cancels a pending reply, and does nothing else; without
    /// either it is `escapeToPresent()`.
    public func escape() async {
        if !cancelPendingInput() {
            await escapeToPresent()
        }
    }

    /// Escape once the key found no edit and no pending reply to end: marks the channel read,
    /// ends the new messages line, and loads the present when the list shows older messages; an
    /// edit that opens before this runs stays. Scrolling to the bottom is the view's part.
    public func escapeToPresent() async {
        jumpOnOpen = nil
        account.markRead(channelId: channelId)
        endNewMessagesLine()
        // The core may hold a jump's page the list hasn't shown yet.
        if !atPresent || store.window(channelId: channelId)?.latest == false {
            await load(.latest)
        }
    }

    // Deleted, also where nothing said so: a window evicted meanwhile, a delete while offline.
    private func lost(_ message: MessageId) -> Bool {
        // Stale rows, the disk's among them, may predate the message; their refresh tells.
        guard !isStale else {
            return false
        }
        let sent = rows.filter { $0.message.delivery == .sent }
        guard let first = sent.first?.message.id, let last = sent.last?.message.id else {
            return reachedOldest && atPresent
        }
        return (reachedOldest || first <= message) && (atPresent || message <= last)
            && !rows.contains { $0.message.id == message }
    }

    /// Up arrow in an empty composer: edits the newest loaded message the user may edit, wherever
    /// the list is; `false` when there is none.
    @discardableResult public func editNewest() -> Bool {
        guard let newest = store.newestEditableMessage(channelId: channelId) else {
            return false
        }
        // The core may have a newer message than the rows until its batch arrives.
        guard
            let row = rows.last(where: { $0.starter == nil && $0.message.id == newest })
                ?? rows.last(where: {
                    $0.starter == nil && $0.message.delivery == .sent
                        && $0.message.author.id == userId
                        && store.messageActions(channelId: channelId, messageId: $0.message.id).edit
                })
        else {
            return false
        }
        editor.start(row)
        return editor.editing?.messageId == row.message.id
    }

    /// The unread bar and Shift+Page Up, when there is a line: loads the messages around the read
    /// position if the first unread message isn't loaded; a failed load leaves the bar. Escape,
    /// the jump to the present, marking read, sending and a channel switch meanwhile cancel the
    /// jump. Scrolling to the line is the view's part.
    public func jumpToUnread() async {
        guard newMessagesLine != nil, let readUpTo else {
            return
        }
        jumpOnOpen = nil
        endReplyReturn()
        // A channel never read has no position to load around; its line is among the loaded rows.
        // A jump to a message still loading would land after the scroll.
        if readUpTo.rawValue != 0,
            !readPositionLoaded(readUpTo) || activeLoads[lastPlacing] == .aroundMessage
        {
            // The running load jumps once its messages are in, if nothing placed the list since.
            guard activeLoads[lastPlacing] != .around else {
                return
            }
            // A failed load, or a page the core dropped for a newer request, leaves the bar.
            let (ticket, outcome) = await load(.around)
            guard outcome == .applied, ticket == lastPlacing else {
                // Unless a load placed the list since, nothing else takes it to the present.
                if !retired, owedPresent != nil, activeLoads[lastPlacing] == nil {
                    await load(.latest)
                }
                return
            }
        } else if activeLoads[lastPlacing] == .aroundMessage {
            supersedeJumps()
        }
        seenLineFrom = self.readUpTo
        updateUnreadBar()
        unreadJumps += 1
    }

    /// "a message" in a pin's line: loads the messages around it unless the loaded ones reach
    /// it, aren't stale and nothing else is placing the list; a failed load leaves the list where
    /// it is. What cancels the jump to unread cancels this one too, and so does either jump
    /// started after it. Scrolling is the view's part.
    public func jump(to messageId: MessageId) async {
        endReplyReturn()
        await land(on: messageId)
    }

    private func land(on messageId: MessageId) async {
        jumpOnOpen = nil
        let placing = activeLoads[lastPlacing]
        // The running load jumps once its messages are in.
        if placing == .aroundMessage, jumpingTo == messageId {
            return
        }
        // A load still placing the list would replace the rows the jump scrolls; stale rows may
        // be outdated.
        if placing != nil || isStale || !loadedRange(reaches: messageId) {
            jumpingTo = messageId
            let (ticket, outcome) = await load(.aroundMessage, around: messageId)
            guard outcome == .applied, ticket == lastPlacing else {
                if ticket == lastPlacing {
                    wayBack = nil
                }
                if !retired, owedPresent != nil, activeLoads[lastPlacing] == nil {
                    await load(.latest)
                }
                return
            }
        }
        messageJumps += 1
        messageJump = MessageJump(messageId: messageId, number: messageJumps)
        if let owner = wayBack, owner.target == messageId {
            wayBack = nil
            if !atPresent {
                replyReturn = owner.reply
            }
        }
    }

    /// A click on a reply's line: jumps to the message it answers, loading around it when it
    /// isn't among the loaded ones; a deleted one has no jump. Away from the present afterwards,
    /// the reply is the way back (`replyReturn`).
    public func jumpToTarget(of row: Row) async {
        guard let line = row.reply, line.jumps else {
            return
        }
        guard line.channelId == channelId else {
            jumpElsewhere?(line.channelId, line.messageId)
            return
        }
        endReplyReturn()
        if row.message.delivery == .sent, row.message.channelId == channelId {
            wayBack = (reply: row.message.id, target: line.messageId)
        }
        await land(on: line.messageId)
    }

    /// A thread's starter row's Jump: to the message the thread started from, where it lives in
    /// the parent channel. Only a loaded starter has one.
    public func jumpToOriginal(of row: Row) {
        guard case .loaded(let original)? = row.starter else {
            return
        }
        jumpElsewhere?(original.channelId, original.id)
    }

    /// "Jump To Original Message": back to the reply the list jumped from.
    public func returnToReply() async {
        guard let reply = replyReturn else {
            return
        }
        wayBack = nil
        let jumps = messageJumps
        await land(on: reply)
        // A load that failed leaves the way back to try again.
        if messageJumps > jumps, messageJump?.messageId == reply, replyReturn == reply {
            endReplyReturn()
        }
    }

    private func endReplyReturn() {
        wayBack = nil
        if replyReturn != nil {
            replyReturn = nil
        }
    }

    // The official client's Escape closes the split when neither list has any, scrolled up or
    // with a line too (amendment 248).
    var escapeHasWork: Bool {
        if !atPresent || store.window(channelId: channelId)?.latest == false {
            return true
        }
        let badge = store.channelBadges(ids: [channelId]).first?.badge
        return badge.map { $0.unread || $0.mentions > 0 } ?? false
    }

    public func setMediaViewerOpen(_ open: Bool) {
        if mediaViewerOpen != open {
            mediaViewerOpen = open
        }
    }

    // A jump landing after the user left would reopen the channel in history, without its scroll.
    func retire() {
        retired = true
        mediaViewerOpen = false
        reactions.picker?.close()
        reactions.pointerLeft()
        if aroundLoadRunning {
            account.supersedeAroundLoads(channelId: channelId)
        }
    }

    /// The view reports whether the new messages line is on screen.
    public func setNewMessagesLineOnScreen(_ onScreen: Bool) {
        guard newMessagesLine != nil, let readUpTo,
            readUpTo != (onScreen ? seenLineFrom : hiddenLineFrom)
        else {
            return
        }
        if onScreen {
            seenLineFrom = readUpTo
        } else {
            hiddenLineFrom = readUpTo
        }
        updateUnreadBar()
    }

    /// The view reports whether it's scrolled to the bottom, also after its own scrolls. Away
    /// from it reading pauses, and the user stays engaged.
    public func setAtBottom(_ atBottom: Bool) {
        guard atBottom != self.atBottom else {
            return
        }
        self.atBottom = atBottom
        if atBottom {
            scrolledUp = 0
        }
        bottomChanged?(false)
    }

    /// A scroll by the user, positive toward older messages, in a list `height` points high;
    /// after `setAtBottom` for the same move. One clearly away from the bottom ends engagement.
    public func userScrolled(by distance: Double, height: Double) {
        guard !atBottom else {
            return
        }
        let limit = max(Self.scrollAwayDistance, height / 4)
        let wasAway = scrolledUp > limit
        scrolledUp = max(0, scrolledUp + distance)
        if !wasAway, scrolledUp > limit {
            bottomChanged?(true)
        }
    }

    public func reveal(_ key: SpoilerKey) {
        revealedSpoilers.insert(key)
    }

    public func reveal(media key: MediaKey) {
        revealedMedia.insert(key)
    }

    public func toggleSensitive(_ key: MediaKey) {
        if shownSensitive.remove(key) == nil {
            shownSensitive.insert(key)
        }
    }

    /// A fresh link to the original, for the browser; `nil` when the core can't give one now.
    public func originalURL(_ key: ImageKey) async -> URL? {
        guard let link = try? await account.originalUrl(key: key) else {
            return nil
        }
        return URL(string: link)
    }

    /// Whether the shown message's channel hides downloads of its media (Discord's channel
    /// option): videos and audio lose their Download, files keep theirs.
    public func hidesDownloads(of row: Row) -> Bool {
        store.hidesMediaDownloads(channelId: row.shown.channelId)
    }

    // A thread's starter row shows its parent's message.
    private var shownChannels: Set<ChannelId> {
        Set(rows.map(\.shown.channelId)).union([channelId])
    }

    private func readHiddenDownloads() {
        downloadsReadFor = shownChannels
        // A post's option is its forum's: the forum's update is the one that says it changed.
        downloadsFollow = downloadsReadFor.union(
            downloadsReadFor.compactMap { store.channel(id: $0)?.parentId })
        let hiding = downloadsReadFor.filter { store.hidesMediaDownloads(channelId: $0) }
        if hiding != channelsHidingDownloads {
            channelsHidingDownloads = hiding
        }
    }

    /// Saves the original to `destination` (an attachment's Download); cancelling the task before
    /// the original is whole leaves the file as it was. Returns the bytes written.
    public func saveOriginal(_ key: ImageKey, to destination: URL) async throws -> UInt64 {
        try await account.saveOriginal(key, to: destination)
    }

    /// The viewer on `row`'s media from `index`, by its author at its time; the shown message's
    /// channel says whether downloads are offered.
    public func viewer(_ items: [ViewerModel.Item], at index: Int, of row: Row) -> ViewerModel? {
        let shown = row.shown
        return ViewerModel(
            items: items, index: index, author: shown.author, authorName: row.authorName,
            timestamp: shown.timestamp,
            hidesDownloads: store.hidesMediaDownloads(channelId: shown.channelId), account: account)
    }

    /// Mark Unread from `message` was asked: the new messages line stands over it at once, the
    /// user's own message too. What it returns takes Discord's answer, whether it took the mark:
    /// a mark it didn't take puts the line back where Discord has it.
    func markUnread(from message: MessageId) -> (_ taken: Bool) -> Void {
        marks += 1
        let mark = marks
        if var pending = pendingMarks {
            pending.unanswered.insert(mark)
            pending.shown = mark
            pendingMarks = pending
        } else {
            pendingMarks = PendingMarks(unanswered: [mark], shown: mark, trueLine: (mark - 1, linePosition))
        }
        let marked = LinePosition(
            readUpTo: MessageId(rawValue: message.rawValue == 0 ? 0 : message.rawValue - 1),
            known: true, markedFrom: message)
        linePosition = marked
        return { [weak self] taken in
            guard let self, var pending = pendingMarks, pending.unanswered.remove(mark) != nil
            else {
                return
            }
            var nextLine: LinePosition?
            if taken {
                if mark > pending.trueLine.mark {
                    pending.trueLine = (mark, marked)
                    readHere = false
                    if pending.shown == nil {
                        nextLine = marked
                    }
                }
            } else if pending.shown == mark {
                pending.shown = nil
                nextLine = pending.trueLine.line
            }
            pendingMarks = pending.unanswered.isEmpty ? nil : pending
            if let nextLine {
                linePosition = nextLine
            }
        }
    }

    private struct PendingMarks {
        var unanswered: Set<Int>
        // The mark whose line shows before Discord's answer to it.
        var shown: Int?
        // Where Discord has the line: before the unanswered marks, or at the newest one it took.
        var trueLine: (mark: Int, line: LinePosition)
    }

    private struct LinePosition {
        var readUpTo: MessageId?
        var known: Bool
        var markedFrom: MessageId?
    }

    private var linePosition: LinePosition {
        get { LinePosition(readUpTo: readUpTo, known: readUpToKnown, markedFrom: markedFrom) }
        set {
            (readUpTo, readUpToKnown, markedFrom) = (newValue.readUpTo, newValue.known, newValue.markedFrom)
            hiddenLineFrom = nil
            seenLineFrom = nil
            placeNewMessagesLine()
        }
    }

    // Called when the session tells the core this list is being read. A channel held by Mark
    // Unread is not auto-acked by the core, so `readHere` stays false while a mark stands.
    func noteReading() {
        if markedFrom == nil {
            readHere = true
        }
    }

    // Marked read or a send: only a message newer than what is known now starts the next line.
    func endNewMessagesLine() {
        jumpOnOpen = nil
        markedFrom = nil
        pendingMarks = nil
        hiddenLineFrom = nil
        seenLineFrom = nil
        // A latest load would overtake a running jump too, but at the present none runs.
        if aroundLoadRunning {
            supersedeJumps()
        }
        let newest = rows.last { $0.message.delivery == .sent }?.message.id
        // Marking read acks up to the channel's newest message, also one not loaded here.
        let acked = store.readState(channelId: channelId)?.acked
        if let position = [readUpTo, newest, acked].compactMap({ $0 }).max() {
            readUpTo = position
            readUpToKnown = true
        }
        placeNewMessagesLine()
    }

    // READY's position is Discord's, newer when the user read on another device meanwhile. Under
    // unanswered marks it moves where Discord has the line, and their answers settle what shows.
    func newSession() {
        guard !readHere || pendingMarks != nil, let state = store.readState(channelId: channelId) else {
            return
        }
        let position = state.acked ?? MessageId(rawValue: 0)
        if var pending = pendingMarks {
            if (pending.trueLine.line.readUpTo ?? MessageId(rawValue: 0)) < position {
                pending.trueLine.line = LinePosition(readUpTo: position, known: true, markedFrom: nil)
                pendingMarks = pending
            }
            return
        }
        if let readUpTo, readUpTo >= position {
            return
        }
        markedFrom = nil
        hiddenLineFrom = nil
        seenLineFrom = nil
        readUpTo = position
        readUpToKnown = true
        placeNewMessagesLine()
    }

    func apply(_ batch: EventBatch) {
        let wasPlaced = placed
        // Before the rows are read: their system lines and a post's first message depend on it.
        var justPlaced = false
        if !placed, let channel = store.channel(id: channelId) {
            guildId = channel.guildId
            ownerId = channel.thread?.ownerId
            place = Self.place(of: channel, in: store)
            placed = true
            justPlaced = true
        }
        // A cache restored after the list opened still has the read position from before this
        // session's acks, which only start with READY.
        if batch.restored, !readUpToKnown {
            readStoredPosition()
            placeNewMessagesLine()
        }
        pendingKeys.merge(batch.confirmed[channelId] ?? [:]) { _, confirmed in confirmed }
        if justPlaced || batch.everythingChanged || batch.currentUserChanged
            || ownerId.map(batch.usersChanged.contains) == true
        {
            readOwner()
        }
        let changedChannels = guildId.flatMap { batch.channelsChanged[$0] } ?? []
        if justPlaced || batch.everythingChanged || !changedChannels.isDisjoint(with: downloadsFollow) {
            readHiddenDownloads()
        }
        let updated = (batch.updatedMessages[channelId] ?? []).union(repliers(to: batch))
        let hadRows = hasMessages
        let guildDropped = guildId.map(batch.droppedGuilds.contains) == true
        reactions.apply(batch, channelId: channelId)
        // How attachments show and what covers them come with the records; a new session
        // brings new settings and conversations.
        let everyRow =
            justPlaced || batch.everythingChanged || namesChanged(batch) || batch.displaySettingsChanged
            || batch.clearedWindows.contains(channelId) || guildDropped
        if batch.windowsChanged.contains(channelId) || guildDropped {
            reload(rereading: everyRow ? Set(rows.map(\.message.id)) : updated)
        } else if everyRow {
            reread(Set(rows.map(\.message.id)))
        } else if !updated.isEmpty {
            reread(updated)
        }
        if justPlaced || batch.everythingChanged || namesChanged(batch) || guildDropped
            || batch.replyTargetsChanged[channelId] != nil
            || batch.pinsChanged.contains(channelId)
            || (guildId == nil && batch.channelsChanged[nil]?.contains(channelId) == true)
            || !batch.emojisChanged.isEmpty || batch.guildListChanged
            || !batch.membersChanged.isEmpty
        {
            actionsVersion += 1
        }
        if !everyRow, let reacted = batch.reactionsChanged[channelId] {
            rereadReactions(reacted)
        }
        // The cache's copy comes stale, before the page that refreshes it.
        if !hadRows, hasMessages, isStale, openedFrom == .network, lastLoad == nil {
            openedFrom = .disk
            fromDisk = Set(rows.map(\.message.id))
        }
        let composerState = (composer.canSend, composer.locked)
        composer.apply(batch)
        editor.apply(batch)
        if let target = composer.reply?.messageId,
            everyRow || updated.contains(target)
                || batch.replyTargetsChanged[channelId]?.contains(target) == true
        {
            nameReplyAuthor(of: target)
        }
        if place == .forumPost {
            let first = MessageId(rawValue: channelId.rawValue)
            let customDefaultChanged =
                customDefaultReaction
                && (!batch.emojisChanged.isEmpty || batch.guildListChanged
                    || !batch.membersChanged.isEmpty || !batch.guildsChanged.isEmpty)
            if !wasPlaced || postBar == nil || everyRow || customDefaultChanged
                || composerState != (composer.canSend, composer.locked)
                || batch.windowsChanged.contains(channelId)
                || updated.contains(first)
                || batch.reactionsChanged[channelId]?.contains(first) == true
            {
                readPost()
            }
        }
    }

    // The rows whose reply line shows a target that changed: the "@" is on the reply itself.
    private func repliers(to batch: EventBatch) -> Set<MessageId> {
        guard !batch.replyTargetsChanged.isEmpty else {
            return []
        }
        return Set(
            rows.filter { row in
                row.reply.map { batch.replyTargetsChanged[$0.channelId]?.contains($0.messageId) == true }
                    ?? false
            }.map(\.message.id))
    }

    // After the rows and the composer: the first message and who may answer come from them.
    private func readPost() {
        guard place == .forumPost, let post = store.channel(id: channelId),
            let info = post.thread
        else {
            return
        }
        let forum = post.parentId.flatMap { store.channel(id: $0) }
        customDefaultReaction = forum?.forum?.defaultReactionId != nil
        let first = MessageId(rawValue: channelId.rawValue)
        let loaded = rows.contains { $0.id == first }
        let allowed = loaded ? store.messageActions(channelId: channelId, messageId: first) : nil
        let bar = PostBar(
            post: first, following: info.joined,
            canFollow: !info.archived,
            invites: composer.canSend == true && !composer.locked && info.ownerId != userId,
            reactions: allowed == nil
                ? [] : ReactionPill.merged(store.reactions(channelId: channelId, messageId: first)),
            defaultReaction: allowed?.react == true
                ? forum?.forum?.defaultReaction.map(ReactionEmoji.init) : nil,
            reacts: allowed?.react ?? false, toggles: allowed?.toggleReaction ?? false)
        if bar != postBar {
            postBar = bar
        }
        let moderates =
            forum.flatMap { store.permissions(channelId: $0.id) }?.contains(.manageThreads) == true
        let available = forum?.forum?.tags ?? []
        let tags = info.appliedTags.compactMap { applied in
            available.first { $0.id == applied && (moderates || !$0.moderated) }
        }
        // The rows the timeline shows, as its bar's place.
        let hasFirst = rows.contains { $0.id == bar.post && $0.starter != .loading && !$0.isHidden }
        let start = PostStart(
            tags: tags, firstMessageDeleted: reachedOldest && !hasFirst,
            isMedia: forum?.kind == .guildMedia)
        if start != postStart {
            postStart = start
        }
    }

    // The message may have left the loaded ones; the core keeps its preview for the reply.
    private func nameReplyAuthor(of target: MessageId) {
        if let row = rows.first(where: { $0.message.id == target }) {
            composer.nameReplyAuthor(row.authorName)
        } else if case .loaded(let preview) = store.replyTarget(
            channelId: channelId, targetId: target)
        {
            composer.nameReplyAuthor(
                preview.fromWebhook ? preview.author.displayName : name(of: preview.author))
        }
    }

    // Mention names and the mentioned highlight come from these, not from the message.
    private func namesChanged(_ batch: EventBatch) -> Bool {
        if batch.currentUserChanged || !batch.usersChanged.isEmpty {
            return true
        }
        guard let guildId else {
            return false
        }
        return batch.guildsChanged.contains(guildId) || batch.membersChanged.contains(guildId)
            || batch.channelsChanged[guildId] != nil
    }

    // Drops the pages of the jumps still loading; what comes after places the list.
    private func supersedeJumps() {
        account.supersedeAroundLoads(channelId: channelId)
        wayBack = nil
        loads += 1
        lastPlacing = loads
    }

    private var aroundLoadRunning: Bool {
        activeLoads.values.contains { $0 == .around || $0 == .aroundMessage }
    }

    // The outcome is `nil` when it failed or there was nothing to load. `target` is the message
    // an `aroundMessage` load centers on.
    @discardableResult
    private func load(_ kind: Load, around target: MessageId? = nil) async -> (
        ticket: Int, outcome: PageOutcome?
    ) {
        loads += 1
        let ticket = loads
        activeLoads[ticket] = kind
        loading = kind
        defer {
            activeLoads[ticket] = nil
            // Loads can end out of order; show the newest one still running.
            loading = activeLoads.max { $0.key < $1.key }?.value
        }
        let request: MessageLoad =
            switch kind {
            case .latest: .latest(limit: Self.pageSize)
            case .older: .older(limit: Self.pageSize)
            case .newer: .newer(limit: Self.pageSize)
            case .around:
                .around(messageId: readUpTo ?? MessageId(rawValue: 0), limit: Self.pageSize)
            case .aroundMessage:
                .around(messageId: target ?? MessageId(rawValue: 0), limit: Self.pageSize)
            }
        // Taken now, in the order the user acted: the load begins later, on Akari's runtime.
        var placing: UInt64?
        if kind.places {
            placing = account.reservePlacing()
            lastPlacing = ticket
        }
        LaunchLog.mark("first message load started")
        let started = ContinuousClock.now
        let held = Set(rows.map(\.id))
        let oldest = rows.first?.id
        do {
            let report = try await account.loadMessages(
                channelId: channelId, load: request, placing: placing)
            LaunchLog.mark("first message load finished")
            if kind == .latest {
                failedLoads = [:]
            } else {
                failedLoads[kind] = nil
            }
            let reading = ContinuousClock.now
            // The batch with the loaded range may come later; the rows shouldn't lag `loading`.
            // An around page replaces the window and names none of the rows it brings again.
            let replaced = [.around, .aroundMessage].contains(kind) && report?.outcome == .applied
            reload(rereading: replaced ? Set(rows.map(\.message.id)) : [])
            // A page that changed nothing in the core's window comes with no batch at all; a list
            // the user left has no say over the channel's edit, which a newer list may hold.
            if !retired {
                editor.loaded()
            }
            let read = reading.duration(to: .now)
            // A live message that arrived meanwhile is new too, but below an older page.
            let page = rows.map(\.id).filter { id in
                !held.contains(id) && !fromDisk.contains(id)
                    && (kind != .older || oldest.map { id < $0 } ?? true)
            }
            lastLoad = LoadTrace(
                sequence: ticket, channelId: channelId, kind: kind, report: report,
                failure: nil, page: Set(page), read: read, started: started,
                duration: started.duration(to: .now))
            if kind.places {
                notePlaced(ticket, kind: kind, outcome: report?.outcome)
            }
            return (ticket, report?.outcome)
        } catch {
            let failure = error as? RequestError ?? .UnexpectedResponse
            failedLoads[kind] = failure
            lastLoad = LoadTrace(
                sequence: ticket, channelId: channelId, kind: kind, report: nil,
                failure: failure, read: .zero, started: started,
                duration: started.duration(to: .now))
            return (ticket, nil)
        }
    }

    private func notePlaced(_ ticket: Int, kind: Load, outcome: PageOutcome?) {
        switch outcome {
        case .applied?:
            landed = max(landed, ticket)
            if let owed = owedPresent, owed < ticket {
                owedPresent = nil
            }
        case .overtaken? where kind == .latest && ticket > landed:
            owedPresent = ticket
        default:
            break
        }
    }

    private func reload(rereading changed: Set<MessageId>) {
        let wasAtPresentBottom = atPresentBottom
        defer {
            if atPresentBottom != wasAtPresentBottom {
                bottomChanged?(false)
            }
        }
        guard let window = store.window(channelId: channelId) else {
            rows = []
            reactions.keepNames(of: [])
            pendingKeys = [:]
            hasMessages = false
            reachedOldest = false
            atPresent = true
            isStale = false
            if replyReturn != nil {
                replyReturn = nil
            }
            placeNewMessagesLine()
            readPost()
            return
        }
        let ids = window.messageIds + window.pendingIds
        var held = Dictionary(rows.map { ($0.message.id, $0) }) { first, _ in first }
        let unread = ids.filter { held[$0] == nil || changed.contains($0) }
        if !unread.isEmpty {
            let reacted = reactionRows(of: unread)
            for fresh in readRows(for: unread, reactions: reacted) {
                held[fresh.message.id] = fresh
            }
        }
        let shown = Set(ids)
        pendingKeys = pendingKeys.filter { shown.contains($0.key) }
        reactions.keepNames(of: shown)
        rows = ids.compactMap { id in
            held[id].map { row(pendingKeys[id] ?? id, $0.message, from: $0) }
        }
        nameOwner()
        hasMessages = !window.messageIds.isEmpty
        reachedOldest = window.oldest
        atPresent = window.latest
        isStale = window.stale
        // At the present there is no way back to offer; a line's jump still loading keeps its own.
        if atPresent, replyReturn != nil {
            replyReturn = nil
        }
        placeNewMessagesLine()
        readPost()
    }

    // Without a read state the channel counts as read; `acked` is nil while nothing is.
    private func readStoredPosition() {
        guard let state = store.readState(channelId: channelId) else {
            return
        }
        readUpTo = state.acked ?? MessageId(rawValue: 0)
        readUpToKnown = true
    }

    private func placeNewMessagesLine() {
        if readUpTo == nil {
            readUpTo = rows.last { $0.message.delivery == .sent }?.message.id
        }
        let line = readUpTo.flatMap { readUpTo in
            rows.first { row in
                row.message.id > readUpTo
                    && (row.message.author.id != userId || row.message.id == markedFrom)
                    && row.message.delivery == .sent
            }?.id
        }
        if line != newMessagesLine {
            newMessagesLine = line
        }
        updateUnreadBar()
    }

    private func updateUnreadBar() {
        let bar = currentUnreadBar()
        if bar != unreadBar {
            unreadBar = bar
        }
    }

    private func currentUnreadBar() -> UnreadBar? {
        guard let line = newMessagesLine, let readUpTo, readUpTo == hiddenLineFrom,
            readUpTo != seenLineFrom, let start = rows.firstIndex(where: { $0.id == line })
        else {
            return nil
        }
        let count = rows[start...].count { row in
            row.message.delivery == .sent
                && (row.message.author.id != userId || row.message.id == markedFrom)
        }
        let loaded = readPositionLoaded(readUpTo)
        // Nothing read yet has no time of its own.
        let since =
            loaded || readUpTo.rawValue == 0
            ? rows[start].message.timestamp : Self.time(of: readUpTo)
        return UnreadBar(count: count, more: !loaded || !atPresent, since: since)
    }

    // So it's among them, or was deleted from between them.
    private func loadedRange(reaches id: MessageId) -> Bool {
        let sent = { (row: Row) in row.message.delivery == .sent }
        guard let oldest = rows.first(where: sent)?.message.id,
            let newest = rows.last(where: sent)?.message.id
        else {
            return false
        }
        return (reachedOldest || oldest <= id) && (atPresent || id <= newest)
    }

    // Then the line stands right before the first unread message.
    private func readPositionLoaded(_ position: MessageId) -> Bool {
        guard !reachedOldest else {
            return true
        }
        let target = markedFrom ?? position
        let oldest = rows.first { $0.message.delivery == .sent }?.message.id
        return oldest.map { $0 <= target } ?? false
    }

    // Discord's IDs carry their time: milliseconds since 2015, above the low 22 bits.
    private static func time(of id: MessageId) -> Date {
        Date(timeIntervalSince1970: Double((id.rawValue >> 22) + 1_420_070_400_000) / 1000)
    }

    private func readRows(
        for ids: [MessageId], reactions: [MessageId: ReactionRow]? = nil
    ) -> [Row] {
        let fresh = store.messages(channelId: channelId, ids: ids)
        let resolved = fresh.map { message -> (Message, Row.Starter?, Message) in
            let starter = starter(of: message)
            // A loaded starter draws the original, which is worded for its own kind.
            let shown = if case .loaded(let original)? = starter { original } else { message }
            return (message, starter, shown)
        }
        let replies = ReplyLine.batch(for: resolved.map(\.2), in: store)
        let reacted = reactions ?? reactionRows(of: ids)
        return zip(resolved, replies).map { resolved, reply in
            let (message, starter, shown) = resolved
            return row(
                message.id, message, starter: starter, shown: shown, reply: reply,
                reactions: reacted[message.id])
        }
    }

    private func reread(_ changed: Set<MessageId>) {
        let ids = rows.map(\.message.id).filter(changed.contains)
        guard !ids.isEmpty else {
            return
        }
        let fresh = Dictionary(readRows(for: ids).map { ($0.message.id, $0) }) { first, _ in first }
        rows = rows.map { existing in
            fresh[existing.message.id].map { row(existing.id, $0.message, from: $0) } ?? existing
        }
        nameOwner()
    }

    // The reactions of the messages among `ids` that show some, asked with the rows' own IDs (a
    // thread's starter row shows none).
    private func reactionRows(of ids: [MessageId]) -> [MessageId: ReactionRow] {
        guard reactions.shows else {
            return [:]
        }
        var found: [MessageId: ReactionRow] = [:]
        for entry in store.messageReactions(channelId: channelId, messageIds: ids)
        where !isPostStart(entry.messageId) {
            found[entry.messageId] = reactions.row(
                channelId: channelId, messageId: entry.messageId, reactions: entry.reactions)
        }
        return found
    }

    // A forum post's first message has its post's ID; its reactions are the post bar's.
    private func isPostStart(_ message: MessageId) -> Bool {
        place == .forumPost && message.rawValue == channelId.rawValue
    }

    // A reaction changed and nothing else: the rows keep everything but their pills.
    private func rereadReactions(_ changed: Set<MessageId>) {
        let ids = rows.map(\.message.id).filter(changed.contains)
        guard !ids.isEmpty else {
            return
        }
        let reacted = reactionRows(of: ids)
        let touched = Set(ids)
        var next = rows
        var differs = false
        for index in next.indices where touched.contains(next[index].message.id) {
            let now = reacted[next[index].message.id]
            if next[index].reactions != now {
                next[index] = next[index].reacting(now)
                differs = true
            }
        }
        if differs {
            rows = next
        }
    }

    private func row(
        _ id: MessageId, _ message: Message, starter: Row.Starter?, shown: Message,
        reply: ReplyLine?, reactions: ReactionRow?
    ) -> Row {
        let thread = message.kind == .threadCreated ? message.reference?.channelId : nil
        return Row(
            id: id, message: message, starter: starter,
            threadLinked: thread.map {
                store.channel(id: $0) != nil || !store.threadUnavailable(threadId: $0)
            } ?? true,
            noticeContext: noticeContext(for: shown),
            authorName: shown.fromWebhook ? shown.author.displayName : name(of: shown.author),
            threadBox: ThreadBox.of(message, in: store, name: name(of:)),
            reply: reply,
            replyRefused: composer.replyWasRefused(message.id), reactions: reactions)
    }

    private func row(_ id: MessageId, _ message: Message, from held: Row) -> Row {
        Row(
            id: id, message: message, starter: held.starter, threadLinked: held.threadLinked,
            noticeContext: held.noticeContext, authorName: held.authorName,
            threadBox: held.threadBox, reply: held.reply, replyRefused: held.replyRefused,
            reactions: held.reactions)
    }

    // One rule for headers and system lines; server nicknames come with the member milestone.
    private func name(of user: User) -> String {
        user.displayName
    }

    // Reads only what the kind's line needs: most rows are people's messages.
    private func noticeContext(for message: Message) -> Message.NoticeContext {
        var context = Message.NoticeContext(currentUserId: userId, place: place)
        context.guildId = guildId
        if message.noticeParts(in: context) != nil {
            for user in [message.author] + message.mentions + [message.actor].compactMap({ $0 }) {
                context.names[user.id] = name(of: user)
            }
        }
        switch message.kind {
        case .premiumGuildSubscriptionTier1, .premiumGuildSubscriptionTier2,
            .premiumGuildSubscriptionTier3, .guildDiscoveryDisqualified,
            .guildDiscoveryGracePeriodInitialWarning, .guildDiscoveryGracePeriodFinalWarning,
            .roleSubscriptionPurchase, .guildIncidentReportRaid:
            context.guildName = guildId.flatMap { store.guild(id: $0)?.name }
        case .threadCreated:
            context.threadName = message.reference?.channelId.flatMap {
                store.channel(id: $0)?.name
            }
        case .autoModerationAction:
            let field = message.embedFields.first { $0.name == "channel_id" }
            if let alerted = field.flatMap({ UInt64($0.value) }).map(ChannelId.init(rawValue:)) {
                context.alertChannelName = store.channel(id: alerted)?.name
                // Discord links it only while the user can see it.
                if store.permissions(channelId: alerted)?.contains(.viewChannel) == true {
                    context.alertChannelId = alerted
                }
            }
        case .friendRequestAccepted:
            context.recipientName = store.channel(id: channelId)?.recipientIds.first.flatMap {
                store.user(id: $0)?.displayName
            }
        case .voiceSession:
            context.participantNames = (message.call?.participants ?? [])
                .filter { $0 != message.author.id }
                .compactMap { store.user(id: $0).map(name(of:)) }
        default:
            break
        }
        return context
    }

    private func starter(of message: Message) -> Row.Starter? {
        guard message.kind == .threadStarterMessage else {
            return nil
        }
        return switch store.starterMessage(threadId: channelId) {
        case .loaded(let original)?: .loaded(original)
        case .loading?: .loading
        case .unavailable?, nil: .unavailable
        case .failed?: .failed
        }
    }

    // The store's users are DM recipients; the user may not have posted in their own thread.
    private func readOwner() {
        storedOwner = ownerId.flatMap { owner in
            owner == userId
                ? store.currentUser()?.displayName : store.user(id: owner)?.displayName
        }
        nameOwner()
    }

    private func nameOwner() {
        guard let ownerId else {
            return
        }
        let owner =
            storedOwner
            ?? rows.lazy.flatMap { [$0.shown, $0.message] }
            .first { $0.author.id == ownerId }?.author.displayName
        if owner != threadOwner {
            threadOwner = owner
        }
    }
}

extension MessageListModel {
    fileprivate static func place(of channel: Channel?, in store: Store) -> Message.NoticeContext.Place
    {
        switch channel?.kind {
        case .dm?: return .dm
        case .groupDm?: return .groupDM
        case .publicThread?, .privateThread?, .newsThread?:
            let parent = channel?.parentId.flatMap { store.channel(id: $0)?.kind }
            return parent == .guildForum || parent == .guildMedia ? .forumPost : .thread
        default: return .channel
        }
    }
}

extension MessageListModel.Load {
    // Older and newer loads extend the list; the others put it where they load.
    fileprivate var places: Bool {
        self != .older && self != .newer
    }
}
