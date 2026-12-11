import Foundation

/// A list's reactions: what a click on a pill or a quick reaction does, what a refusal shows,
/// and the names in a pill's tooltip. The core changes the store at once and takes the change
/// back itself when Discord refuses; nothing here waits for an answer before the pills change.
@MainActor
public final class ReactionsModel {
    /// The official client's defaults, until Akari reads the user's frequently used emoji.
    public static let quickDefaults = ["💯", "😆", "💖"]
    /// How long the pointer rests on a pill before its names are asked, as the official
    /// client's tooltip opens.
    public static let tooltipDelay = Duration.milliseconds(500)
    /// How many pills' names are kept: the ones asked longest ago go first.
    public static let namesKept = 64

    private struct NamesKey: Hashable {
        let message: MessageId
        let pill: ReactionPill.ID
    }

    private let store: Store
    private let account: Account
    private let delay: Duration
    /// "Show emoji reactions": off, no pill shows and only a forum post's bar and its cards
    /// offer a reaction.
    public private(set) var shows: Bool
    /// The one alert a refusal shows (too many reactions).
    var failed: (MessageActionsModel.Failure) -> Void = { _ in }
    /// Discord refused without words (blocked, not allowed): the host's stand-in for the
    /// official client's shake.
    public var refused: () -> Void = {}
    /// A pill's names arrived: its tooltip reads differently now.
    public var tooltipChanged: (MessageId, ReactionPill.ID) -> Void = { _, _ in }
    // With the number of the ask that brought them: the lowest goes first.
    private var names: [NamesKey: (names: [String], ask: Int)] = [:]
    private var asking: [NamesKey: Int] = [:]
    private var asks = 0
    private var resting: (key: NamesKey, task: Task<Void, Never>)?
    var wait: @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }

    public init(store: Store, account: Account, tooltipDelay: Duration = ReactionsModel.tooltipDelay) {
        self.store = store
        self.account = account
        delay = tooltipDelay
        shows = store.displaySettings().renderReactions
    }

    /// The reactions under the message asked for with a row's own IDs; `nil` without any, or
    /// while the setting hides them.
    public func row(channelId: ChannelId, messageId: MessageId) -> ReactionRow? {
        row(
            channelId: channelId, messageId: messageId,
            reactions: store.reactions(channelId: channelId, messageId: messageId))
    }

    func row(channelId: ChannelId, messageId: MessageId, reactions: [Reaction]) -> ReactionRow? {
        let pills = shows ? ReactionPill.merged(reactions) : []
        guard !pills.isEmpty else {
            return nil
        }
        let actions = store.messageActions(channelId: channelId, messageId: messageId)
        return ReactionRow(pills: pills, adds: actions.react, toggles: actions.toggleReaction)
    }

    /// The emoji the hover bar and the menus offer for one click; none where the user may not
    /// react with a new emoji, or with the setting off outside a forum post's bar.
    public func quick(
        for row: MessageListModel.Row, from location: ReactionLocation = .hoverBar
    ) -> [QuickReaction] {
        let own = row.message
        guard showsReactions(at: location), own.delivery == .sent else {
            return []
        }
        let actions = store.messageActions(channelId: own.channelId, messageId: own.id)
        guard actions.react else {
            return []
        }
        let pills = ReactionPill.merged(store.reactions(channelId: own.channelId, messageId: own.id))
        return quick(for: row, actions: actions, pills: pills, from: location)
    }

    func quick(
        for row: MessageListModel.Row, actions: MessageActions, pills: [ReactionPill],
        from location: ReactionLocation = .hoverBar
    ) -> [QuickReaction] {
        guard showsReactions(at: location), row.message.delivery == .sent, actions.react else {
            return []
        }
        let mine = Set(pills.filter(\.mine).map(\.id))
        return Self.quickDefaults.map { emoji in
            let emoji = ReactionEmoji.unicode(emoji)
            return QuickReaction(emoji: emoji, mine: mine.contains(ReactionPill.ID(emoji)))
        }
    }

    /// A click on a pill: takes the user's reaction back, or adds it. Nothing where the pills
    /// only show.
    public func toggle(
        _ pill: ReactionPill, on row: MessageListModel.Row,
        from location: ReactionLocation = .inlineButton
    ) async {
        await toggle(pill.emoji, on: row, from: location)
    }

    /// A click on an emoji (a quick reaction, a forum's default reaction): the user's reaction
    /// with it is added, or taken back when it is theirs already.
    public func toggle(
        _ emoji: ReactionEmoji, on row: MessageListModel.Row, from location: ReactionLocation
    ) async {
        await toggle(
            emoji, channelId: row.message.channelId, messageId: row.message.id, from: location)
    }

    public func toggle(
        _ emoji: ReactionEmoji, channelId: ChannelId, messageId: MessageId,
        from location: ReactionLocation
    ) async {
        guard showsReactions(at: location) else {
            return
        }
        let actions = store.messageActions(channelId: channelId, messageId: messageId)
        let current = ReactionPill.merged(store.reactions(channelId: channelId, messageId: messageId))
            .first { $0.id == ReactionPill.ID(emoji) }
        guard current == nil ? actions.react : actions.toggleReaction else {
            return
        }
        do {
            if current?.mine == true {
                try await account.unreact(
                    channelId: channelId, messageId: messageId, emoji: emoji, location: location)
            } else {
                try await account.react(
                    channelId: channelId, messageId: messageId, emoji: emoji, location: location)
            }
        } catch {
            show(error as? ReactionError ?? .Request(error: .UnexpectedResponse))
        }
    }

    // A forum post's bar and its cards keep their reactions whatever the setting, as in the
    // official client.
    private func showsReactions(at location: ReactionLocation) -> Bool {
        shows || location == .forumToolbar
    }

    // The store went back already; only what the official client shows is shown.
    private func show(_ error: ReactionError) {
        switch error {
        case .TooMany:
            failed(.init(title: ReactionWords.tooManyTitle, message: ReactionWords.tooManyText))
        case .Blocked, .Forbidden:
            refused()
        case .UnknownEmoji, .RateLimited, .Request:
            break
        }
    }

    /// A pill's tooltip as it reads now: with the names once they arrived, else how many
    /// people reacted.
    public func tooltip(of pill: ReactionPill, on row: MessageListModel.Row) -> String? {
        let known = names[NamesKey(message: row.message.id, pill: pill.id)]?.names ?? []
        return ReactionWords.tooltip(emoji: pill.name, names: known, count: pill.count)
    }

    /// The pointer rests on a pill: its first three names are asked once, after the tooltip's
    /// delay, and kept until the row's reactions change or the row leaves the list.
    public func pointerEntered(_ pill: ReactionPill, on row: MessageListModel.Row) {
        let key = NamesKey(message: row.message.id, pill: pill.id)
        guard resting?.key != key else {
            return
        }
        resting?.task.cancel()
        resting = nil
        guard names[key] == nil, asking[key] == nil else {
            return
        }
        let (channel, message) = (row.message.channelId, row.message.id)
        let task = Task { [weak self, delay, wait] in
            try? await wait(delay)
            guard !Task.isCancelled else {
                return
            }
            await self?.ask(key, pill, channelId: channel, messageId: message)
        }
        resting = (key, task)
    }

    public func pointerLeft() {
        resting?.task.cancel()
        resting = nil
    }

    private func ask(
        _ key: NamesKey, _ pill: ReactionPill, channelId: ChannelId, messageId: MessageId
    ) async {
        asks += 1
        let ask = asks
        asking[key] = ask
        var found: [String] = []
        var seen: Set<UserId> = []
        for kind in [ReactionKind.normal, .burst] where found.count < 3 {
            guard (kind == .normal ? pill.normal : pill.burst) > 0 else {
                continue
            }
            let page = try? await account.reactors(
                channelId: channelId, messageId: messageId, emoji: pill.emoji, kind: kind,
                after: nil, limit: 3)
            for user in page?.users ?? [] where seen.insert(user.id).inserted {
                found.append(user.displayName)
                if found.count == 3 {
                    break
                }
            }
        }
        // The reactions changed meanwhile: these names are of the ones before.
        guard asking[key] == ask else {
            return
        }
        asking[key] = nil
        guard !found.isEmpty else {
            return
        }
        names[key] = (Array(found.prefix(3)), ask)
        if names.count > Self.namesKept, let oldest = names.min(by: { $0.value.ask < $1.value.ask }) {
            names[oldest.key] = nil
        }
        tooltipChanged(key.message, key.pill)
    }

    // A message that leaves the list may come back with other reactions and no event of its own.
    func keepNames(of shown: Set<MessageId>) {
        let gone = { (key: NamesKey) in !shown.contains(key.message) }
        names = names.filter { !gone($0.key) }
        asking = asking.filter { !gone($0.key) }
        if let resting, gone(resting.key) {
            resting.task.cancel()
            self.resting = nil
        }
    }

    func apply(_ batch: EventBatch, channelId: ChannelId? = nil) {
        if batch.everythingChanged || batch.displaySettingsChanged {
            shows = store.displaySettings().renderReactions
        }
        guard !names.isEmpty || !asking.isEmpty || resting != nil else {
            return
        }
        if batch.everythingChanged {
            names.removeAll()
            asking.removeAll()
            if let resting {
                resting.task.cancel()
                self.resting = nil
            }
            return
        }
        let stale: (NamesKey) -> Bool
        if let channelId {
            let reacted = batch.reactionsChanged[channelId]
            let updated = batch.updatedMessages[channelId]
            guard reacted != nil || updated != nil else {
                return
            }
            stale = { key in
                reacted?.contains(key.message) == true || updated?.contains(key.message) == true
            }
        } else {
            guard !batch.reactionsChanged.isEmpty || !batch.updatedMessages.isEmpty else {
                return
            }
            stale = { key in
                batch.reactionsChanged.values.contains { $0.contains(key.message) }
                    || batch.updatedMessages.values.contains { $0.contains(key.message) }
            }
        }
        names = names.filter { !stale($0.key) }
        asking = asking.filter { !stale($0.key) }
        if let resting, stale(resting.key) {
            resting.task.cancel()
            self.resting = nil
        }
    }
}
