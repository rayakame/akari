import Foundation
import Observation

/// A channel's pinned messages as the popout under the header's pins button shows them: the
/// newest pin first, 25 a page, kept current by the core.
@MainActor @Observable
public final class PinsModel {
    /// What the popout shows.
    public enum Phase: Equatable, Sendable {
        /// The first page is on its way.
        case loading
        /// *Akari:* the first page didn't come; `retry()` asks again. The official client shows
        /// a failed first page as an empty channel.
        case failed
        /// The channel has no pins.
        case empty
        case list
    }

    public static let title = "Pinned Messages"
    public static let jump = "Jump"
    public static let unpin = "Unpin Message"
    public static let loadMore = "Load more messages"
    public static let protipLabel = "Protip:"
    public static let failedText = "Akari couldn't load the pinned messages."
    public static let retry = "Try Again"

    public let channelId: ChannelId
    /// A DM or a group DM, whose words speak of a direct message.
    public private(set) var isPrivate = false
    /// The pinned messages, the newest pin first; each row's actions and reactions read by its
    /// IDs, as a list's do.
    public private(set) var rows: [MessageListModel.Row] = []
    public private(set) var phase = Phase.loading
    /// Discord has pins after `rows`.
    public private(set) var hasMore = false
    /// A later page is on its way: the spinner under the rows.
    public private(set) var loadingMore = false
    /// Messages whose unpin waits for Discord's answer: their ✕ is busy.
    public private(set) var unpinning: Set<MessageId> = []

    /// "Load more messages" under the rows: while Discord has more and nothing loads, also after a
    /// later page failed (*Akari:* the official client offers nothing then).
    public var offersMore: Bool {
        phase == .list && hasMore && !loadingMore
    }
    /// *Akari:* `failedText` and "Try Again" under the rows: a first page or a reload failed while
    /// rows show and Discord has no more to load by "Load more messages".
    public private(set) var offersRetry = false

    /// The empty state's words, with the official client's line break.
    public var emptyText: String {
        isPrivate
            ? "This direct message doesn't have\nany pinned messages... yet."
            : "This channel doesn't have any\npinned messages... yet."
    }

    /// The protip under the empty state, after `protipLabel`.
    public var protip: String {
        isPrivate
            ? "You can pin a message from its context menu."
            : "Users with the 'Pin Messages' permission can pin a message from its context menu."
    }

    @ObservationIgnored private let store: Store
    @ObservationIgnored private let account: Account
    @ObservationIgnored private var guildId: GuildId?
    @ObservationIgnored private var parentId: ChannelId?
    @ObservationIgnored private var placed = false
    private var permissions = 0
    @ObservationIgnored private let jumpTo: (MessageId, Bool) -> Void
    @ObservationIgnored private let ask: (MessageActionsModel.PinQuestion) -> Void
    @ObservationIgnored private let confirm: (MessageActionsModel.Confirmation) -> Void
    @ObservationIgnored private let failed: (MessageActionsModel.Failure) -> Void
    @ObservationIgnored private var state = PinsState.notLoaded
    @ObservationIgnored private var opened = false
    @ObservationIgnored private var asking = false
    @ObservationIgnored private var askAgain = false
    @ObservationIgnored private var retired = false
    // The view reports the end on every update: after a page that moved no row, only the button asks.
    @ObservationIgnored private var endSpent = false

    // `jump`'s second argument is Shift, which keeps the popout open.
    init(
        channelId: ChannelId, store: Store, account: Account,
        jump: @escaping (MessageId, Bool) -> Void,
        ask: @escaping (MessageActionsModel.PinQuestion) -> Void,
        confirm: @escaping (MessageActionsModel.Confirmation) -> Void,
        failed: @escaping (MessageActionsModel.Failure) -> Void
    ) {
        self.channelId = channelId
        self.store = store
        self.account = account
        jumpTo = jump
        self.ask = ask
        self.confirm = confirm
        self.failed = failed
        _ = placeChannel()
        reread()
    }

    @discardableResult
    private func placeChannel() -> Bool {
        guard !placed, let channel = store.channel(id: channelId) else {
            return false
        }
        guildId = channel.guildId
        parentId = channel.parentId
        isPrivate = channel.kind == .dm || channel.kind == .groupDm
        placed = true
        return true
    }

    func retire() {
        retired = true
        askAgain = false
    }

    /// The popout shows: the core asks Discord for the first page when its list needs one, and
    /// the user has seen the channel's pins.
    public func open() async {
        guard !retired else {
            return
        }
        opened = true
        account.ackPins(channelId: channelId)
        await load()
    }

    /// The list's end came near: the next page, while Discord has more and the last page came.
    public func reachedEnd() async {
        guard !retired, state == .loaded, !endSpent else {
            return
        }
        await loadMore()
    }

    /// "Load more messages".
    public func loadMore() async {
        guard !retired, hasMore, state != .loading, !asking else {
            return
        }
        let shown = rows.map(\.id)
        state = .loading
        loadingMore = true
        asking = true
        defer { asking = false }
        try? await account.loadMorePins(channelId: channelId)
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
    public func retry() async {
        guard !retired else {
            return
        }
        if offersRetry {
            offersRetry = false
            loadingMore = true
        }
        await load()
    }

    /// The row's ✕: where the core allows the unpin.
    public func canUnpin(_ row: MessageListModel.Row) -> Bool {
        _ = permissions
        return store.messageActions(channelId: row.message.channelId, messageId: row.message.id).unpin
    }

    /// "Jump": to the message in the channel's list; the popout closes unless Shift is held.
    public func jump(to row: MessageListModel.Row, shift: Bool) {
        jumpTo(row.message.id, shift)
    }

    /// The row's ✕: unpins after the official question, at once with Shift.
    public func unpin(_ row: MessageListModel.Row, shift: Bool) {
        let message = row.message.id
        guard !retired, canUnpin(row), !unpinning.contains(message) else {
            return
        }
        MessageActionsModel.pin(
            row, pins: false, shift: shift, store: store, account: account, ask: ask,
            confirm: confirm, failed: failed
        ) { [weak self] busy in
            if busy {
                self?.unpinning.insert(message)
            } else {
                self?.unpinning.remove(message)
            }
        }
    }

    func apply(_ batch: EventBatch) {
        guard !retired else {
            return
        }
        let justPlaced = placeChannel()
        let changed = batch.channelsChanged[guildId]
        let channelChanged =
            changed?.contains(channelId) == true
            || parentId.map({ changed?.contains($0) == true }) == true
        if justPlaced || batch.everythingChanged || batch.currentUserChanged || channelChanged
            || guildId.map({ batch.guildsChanged.contains($0) || batch.membersChanged.contains($0) })
                == true
        {
            permissions += 1
        }
        let replyChanged = rows.contains { row in
            row.reply.map { batch.replyTargetsChanged[$0.channelId]?.contains($0.messageId) == true } ?? false
        }
        if justPlaced || batch.everythingChanged || batch.pinsChanged.contains(channelId)
            || batch.displaySettingsChanged || namesChanged(batch) || replyChanged
        {
            reread()
        }
        guard opened else {
            return
        }
        // A new pin: the core asks for the list when the gateway couldn't place it. A new session
        // leaves the list shown but not loaded.
        let pinned = batch.everythingChanged || batch.pinsUnreadChanged.contains(channelId)
        let unreadChanged =
            batch.guildSettingsChanged.contains(guildId)
            || batch.channelsChanged[guildId]?.contains(channelId) == true
        if pinned || (unreadChanged && store.pinsUnread(channelId: channelId)) {
            account.ackPins(channelId: channelId)
        }
        if pinned || state == .notLoaded {
            Task { [weak self] in await self?.load() }
        }
    }

    private func namesChanged(_ batch: EventBatch) -> Bool {
        if batch.currentUserChanged || !batch.usersChanged.isEmpty {
            return true
        }
        guard let guildId else {
            return false
        }
        return batch.guildsChanged.contains(guildId)
            || batch.membersChanged.contains(guildId)
            || batch.channelsChanged[guildId] != nil
    }

    // A call while a page loads asks once more after it: the core takes none then, and a new
    // session drops the one loading.
    private func load() async {
        guard !retired else {
            return
        }
        guard !asking else {
            askAgain = true
            return
        }
        asking = true
        defer { asking = false }
        repeat {
            askAgain = false
            try? await account.loadPins(channelId: channelId)
            guard !retired, !Task.isCancelled else {
                return
            }
            reread()
            endSpent = false
        } while askAgain && !retired && !Task.isCancelled
    }

    private func reread() {
        let page = store.pins(channelId: channelId)
        state = page.state
        let replies = ReplyLine.batch(for: page.items.map(\.message), in: store)
        let rows = page.items.enumerated().map { index, item in
            MessageListModel.Row(
                id: item.message.id, message: item.message, reply: replies[index])
        }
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
}
