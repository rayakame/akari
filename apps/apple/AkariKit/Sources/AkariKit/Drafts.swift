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
    var edits: [ChannelId: EditDraft] = [:]
    // By the save that waits, so an earlier save's answer leaves a later one's alone.
    var unansweredSaves: [MessageId: Int] = [:]
    var saves = 0
    // Refused before asking, so the core keeps no record: they wait for the editor here.
    var thrownRefusals: [MessageId: (text: String, error: EditError)] = [:]
    // The channel's list now, which a switch may have made since the save.
    var refusalWaits: ((ChannelId) -> Void)?
    // Refusals an editor took or a newer save replaced, by the message Discord edits: a row read
    // before the core forgot them still shows them, in this list or another that shows the message.
    var takenRefusals: Set<MessageId> = []
    // The channel each message was last saved from: its refusal opens there, not in another
    // list that shows the message too (a parent's row and a thread's starter row).
    var savedIn: [MessageId: ChannelId] = [:]
    var editOpenings = 0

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

    // Deletes the open lists didn't see end their channels' edits too.
    func forget(_ deleted: [ChannelId: Set<MessageId>]) {
        for (channel, messages) in deleted {
            if let edit = edits[channel], messages.contains(edit.messageId) {
                edits[channel] = nil
            }
            for message in messages {
                thrownRefusals[message] = nil
            }
        }
    }

    // After what's there, a line each.
    func append(_ lines: [String], to channel: ChannelId) {
        self[channel] = ([self[channel]] + lines).filter { !$0.isEmpty }.joined(separator: "\n")
    }
}

struct EditDraft {
    let messageId: MessageId
    var text: String
    var problem: EditProblem?
}
