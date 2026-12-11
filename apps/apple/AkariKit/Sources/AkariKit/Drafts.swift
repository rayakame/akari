// What the user typed per channel, kept for the session and handed on by a reconnect.
@MainActor
final class Drafts {
    private var texts: [ChannelId: String] = [:]
    var forms: [ChannelId: ThreadFormDraft] = [:]
    var posts: [ChannelId: PostFormDraft] = [:]
    var replies: [ChannelId: PendingReply] = [:]
    // Failed replies Discord refused because the message they answer was deleted.
    var refusedReplies: Set<MessageId> = []
    // Each list of the channel still there, also one made after the send started; false once gone.
    private var refusalReaders: [ChannelId: [(MessageId?) -> Bool]] = [:]
    static let refusalLimit = 16

    struct UnansweredSave {
        let channelId: ChannelId
        let guildId: GuildId?
        let token: Int
    }

    struct ThrownRefusal {
        let channelId: ChannelId
        let guildId: GuildId?
        let text: String
        // `nil` once a reconnect made a closed connection no reason.
        var error: EditError?
    }

    struct TakenRefusal {
        let channelId: ChannelId
        let guildId: GuildId?
    }

    struct BoundedMap<Key: Hashable, Value> {
        let limit: Int
        private var values: [Key: Value] = [:]
        private var order: [Key] = []

        init(limit: Int) {
            self.limit = limit
        }

        subscript(key: Key) -> Value? {
            values[key]
        }

        var count: Int { values.count }
        var isEmpty: Bool { values.isEmpty }

        mutating func set(_ value: Value, for key: Key) {
            if values[key] != nil {
                order.removeAll { $0 == key }
            }
            values[key] = value
            order.append(key)
            while order.count > limit {
                let evicted = order.removeFirst()
                values[evicted] = nil
            }
        }

        mutating func remove(_ key: Key) {
            if values.removeValue(forKey: key) != nil {
                order.removeAll { $0 == key }
            }
        }

        mutating func removeAll() {
            values.removeAll()
            order.removeAll()
        }

        mutating func keep(_ predicate: (Value) -> Bool) {
            values = values.filter { predicate($0.value) }
            order.removeAll { values[$0] == nil }
        }
    }

    var edits: [ChannelId: EditDraft] = [:]
    // By the save that waits, so an earlier save's answer leaves a later one's alone.
    var unansweredSaves: [MessageId: UnansweredSave] = [:]
    var saves = 0
    // The newest save of a session a reconnect replaced.
    private var replacedSaves = 0
    // Refused before asking, so the core keeps no record: they wait for the editor here.
    private(set) var thrownRefusals: [MessageId: ThrownRefusal] = [:]
    // The channel's list now, which a switch may have made since the save.
    var refusalWaits: ((ChannelId) -> Void)?
    // Refusals an editor took or a newer save replaced, by the message Discord edits: a row read
    // before the core forgot them still shows them, in this list or another that shows the message.
    private(set) var takenRefusals = BoundedMap<MessageId, TakenRefusal>(limit: refusalLimit)
    var editOpenings = 0
    private var deletes = 0
    private(set) var deleting: [MessageId: Int] = [:]

    func beginDelete(_ message: MessageId) -> (() -> Void)? {
        guard deleting[message] == nil else {
            return nil
        }
        deletes += 1
        let token = deletes
        deleting[message] = token
        return { [weak self] in
            if self?.deleting[message] == token {
                self?.deleting[message] = nil
            }
        }
    }

    subscript(channel: ChannelId) -> String {
        get { texts[channel] ?? "" }
        set { texts[channel] = newValue.isEmpty ? nil : newValue }
    }

    func recordThrownRefusal(
        _ message: MessageId, channel: ChannelId, guild: GuildId?, text: String, error: EditError?
    ) {
        thrownRefusals[message] = ThrownRefusal(
            channelId: channel, guildId: guild, text: text, error: error)
    }

    func removeThrownRefusal(_ message: MessageId) {
        thrownRefusals[message] = nil
    }

    func takeRefusal(_ message: MessageId, channel: ChannelId, guild: GuildId?) {
        takenRefusals.set(TakenRefusal(channelId: channel, guildId: guild), for: message)
    }

    func untakeRefusal(_ message: MessageId) {
        takenRefusals.remove(message)
    }

    func hasTakenRefusal(_ message: MessageId) -> Bool {
        takenRefusals[message] != nil
    }

    // The old session's saves still get Discord's answers and open their refusals in the new one.
    func clearSessionEditState() {
        replacedSaves = saves
        deleting.removeAll()
        takenRefusals.removeAll()
        refusalWaits = nil
        for (message, var refusal) in thrownRefusals where refusal.error.map(Self.closed) == true {
            refusal.error = nil
            thrownRefusals[message] = refusal
        }
        for (channel, var edit) in edits {
            if case .refused(.Request(.Closed)) = edit.problem {
                edit.problem = nil
                edits[channel] = edit
            }
        }
    }

    func reason(_ error: EditError, ofSave token: Int) -> EditError? {
        token <= replacedSaves && Self.closed(error) ? nil : error
    }

    private static func closed(_ error: EditError) -> Bool {
        if case .Request(.Closed) = error { true } else { false }
    }

    // A reader asked without a message reads nothing: it only says whether its list is there.
    func readRefusals(in channel: ChannelId, with reader: @escaping (MessageId?) -> Bool) {
        refusalReaders = refusalReaders.compactMapValues { readers in
            let there = readers.filter { $0(nil) }
            return there.isEmpty ? nil : there
        }
        refusalReaders[channel, default: []].append(reader)
    }

    func refusalChanged(_ pending: MessageId, in channel: ChannelId) {
        refusalReaders[channel] = refusalReaders[channel]?.filter { $0(pending) }
    }

    // Deletes the open lists didn't see end their channels' edits too.
    func forget(_ deleted: [ChannelId: Set<MessageId>]) {
        for (channel, messages) in deleted {
            if let edit = edits[channel], messages.contains(edit.messageId) {
                edits[channel] = nil
            }
            for message in messages {
                unansweredSaves[message] = nil
                deleting[message] = nil
                removeThrownRefusal(message)
                untakeRefusal(message)
            }
        }
    }

    private func keepEditState(_ keep: (ChannelId, GuildId?) -> Bool) {
        edits = edits.filter { keep($0.key, $0.value.guildId) }
        unansweredSaves = unansweredSaves.filter { keep($0.value.channelId, $0.value.guildId) }
        thrownRefusals = thrownRefusals.filter { keep($0.value.channelId, $0.value.guildId) }
        takenRefusals.keep { keep($0.channelId, $0.guildId) }
    }

    func forgetChannels(_ channels: Set<ChannelId>) {
        guard !channels.isEmpty else {
            return
        }
        keepEditState { channel, _ in !channels.contains(channel) }
    }

    func forgetGuilds(_ guilds: Set<GuildId>) {
        guard !guilds.isEmpty else {
            return
        }
        keepEditState { _, guild in guild.map { !guilds.contains($0) } ?? true }
    }

    // READY drops channels that disappeared outside a temporary guild outage.
    func pruneAfterReady(store: Store) {
        let down = Set(store.unavailableGuildIds())
        keepEditState { channel, guild in
            store.channel(id: channel) != nil || guild.map(down.contains) == true
        }
    }

    // After what's there, a line each.
    func append(_ lines: [String], to channel: ChannelId) {
        self[channel] = ([self[channel]] + lines).filter { !$0.isEmpty }.joined(separator: "\n")
    }
}

struct EditDraft {
    let messageId: MessageId
    let guildId: GuildId?
    var text: String
    var problem: EditProblem?
}
