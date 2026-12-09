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

    subscript(channel: ChannelId) -> String {
        get { texts[channel] ?? "" }
        set { texts[channel] = newValue.isEmpty ? nil : newValue }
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

    // After what's there, a line each.
    func append(_ lines: [String], to channel: ChannelId) {
        self[channel] = ([self[channel]] + lines).filter { !$0.isEmpty }.joined(separator: "\n")
    }
}
