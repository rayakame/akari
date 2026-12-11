/// What the line over a reply shows of the message it answers.
public struct ReplyLine: Equatable, Sendable {
    public enum Content: Equatable, Sendable {
        /// The message's text on one line; `edited` appends "(edited)".
        case text(RichText, edited: Bool)
        /// The official client's words where there is no text to show, in italics.
        case placeholder(String)
    }

    public static let deleted = "Original message was deleted"
    public static let notLoaded = "Message could not be loaded"

    /// The answered message's own channel: a thread's first row answers in the parent channel.
    public let channelId: ChannelId
    public let messageId: MessageId
    public let target: ReplyTarget
    /// The reply mentions the answered message's author: the name gets its "@".
    public let mentionsAuthor: Bool
    /// The author's name by the rule the list names people with; `nil` unless loaded.
    public let authorName: String?
    /// The store has the answered message's channel: a failed reply outlives a removed one.
    public let channelKnown: Bool

    public init(
        channelId: ChannelId, messageId: MessageId, target: ReplyTarget, mentionsAuthor: Bool,
        authorName: String?, channelKnown: Bool = true
    ) {
        self.channelKnown = channelKnown
        self.channelId = channelId
        self.messageId = messageId
        self.target = target
        self.mentionsAuthor = mentionsAuthor
        self.authorName = authorName
    }

    /// The line over `message`, with what the store has of the message it answers; `nil` for a
    /// message that answers none.
    @MainActor
    public static func of(_ message: Message, in store: Store) -> ReplyLine? {
        batch(for: [message], in: store)[0]
    }

    static func of(_ answered: RepliedTo, target: ReplyTarget, channelKnown: Bool) -> ReplyLine {
        var authorName: String?
        if case .loaded(let preview) = target {
            authorName = preview.author.displayName
        }
        return ReplyLine(
            channelId: answered.channelId, messageId: answered.messageId, target: target,
            mentionsAuthor: answered.mentionsAuthor, authorName: authorName,
            channelKnown: channelKnown)
    }

    @MainActor
    static func batch(for messages: [Message], in store: Store) -> [ReplyLine?] {
        var idsByChannel: [ChannelId: [MessageId]] = [:]
        var seenByChannel: [ChannelId: Set<MessageId>] = [:]
        for message in messages {
            guard let answered = message.repliedTo else {
                continue
            }
            if seenByChannel[answered.channelId, default: []].insert(answered.messageId).inserted {
                idsByChannel[answered.channelId, default: []].append(answered.messageId)
            }
        }
        guard !idsByChannel.isEmpty else {
            return Array(repeating: nil, count: messages.count)
        }
        var targets: [ChannelId: [MessageId: ReplyTarget]] = [:]
        var known: [ChannelId: Bool] = [:]
        for (channelId, targetIds) in idsByChannel {
            let fetched = store.replyTargets(channelId: channelId, targetIds: targetIds)
            var byId: [MessageId: ReplyTarget] = [:]
            byId.reserveCapacity(targetIds.count)
            for (targetId, target) in zip(targetIds, fetched) {
                byId[targetId] = target
            }
            targets[channelId] = byId
            known[channelId] = store.channel(id: channelId) != nil
        }
        return messages.map { message in
            guard let answered = message.repliedTo else {
                return nil
            }
            let target = targets[answered.channelId]?[answered.messageId] ?? .notLoaded
            return of(answered, target: target, channelKnown: known[answered.channelId] ?? false)
        }
    }

    private var preview: ReplyPreview? {
        if case .loaded(let preview) = target { preview } else { nil }
    }

    /// Whose avatar the line shows; a deleted or not loaded message shows a badge instead.
    public var author: User? {
        preview?.author
    }

    /// The name as shown, with "@" when the reply mentions them.
    public var name: String? {
        guard preview != nil, let authorName else {
            return nil
        }
        return (mentionsAuthor ? "@" : "") + authorName
    }

    /// A click on the line goes to the message; not once it is deleted, nor into a channel that
    /// is gone.
    public var jumps: Bool {
        target != .deleted && channelKnown
    }

    public var content: Content {
        switch target {
        case .deleted: return .placeholder(Self.deleted)
        case .notLoaded: return .placeholder(Self.notLoaded)
        case .loaded(let preview):
            if preview.kind == .channelPinnedMessage {
                return .placeholder("Message pinned.")
            }
            if let text = preview.formatted {
                return .text(text, edited: preview.edited)
            }
            let words =
                switch Self.media(of: preview) {
                case .sticker: "Click to see sticker"
                case .command: "Click to see command"
                case .voice: "Click to see voice message"
                case .attachment: preview.componentsV2 ? "Click to see message" : "Click to see attachment"
                case nil: Self.isPlain(preview) ? "Click to see attachment" : "Click to see message"
                }
            return .placeholder(words)
        }
    }

    /// An SF Symbol before the content: a forward's arrow.
    public var leadingSymbol: String? {
        preview?.forwarded == true ? "arrowshape.turn.up.right" : nil
    }

    /// An SF Symbol after the content, for what the message has besides its text.
    public var trailingSymbol: String? {
        guard let preview, preview.kind != .channelPinnedMessage else {
            return nil
        }
        switch Self.media(of: preview) {
        case .sticker: return "face.smiling"
        case .command: return "terminal"
        case .voice: return "mic.fill"
        case .attachment: return "photo"
        case nil: return preview.formatted == nil && Self.isPlain(preview) ? "photo" : nil
        }
    }

    /// The line for VoiceOver, using `spokenText` when already rendered (e.g. hidden spoilers).
    public func accessibilityLabel(for spokenText: String) -> String {
        authorName.map { "Replying to \($0): \(spokenText)" } ?? spokenText
    }

    /// The line for VoiceOver.
    public var accessibilityLabel: String {
        let text =
            switch content {
            case .text(let text, _): text.text
            case .placeholder(let words): words
            }
        return accessibilityLabel(for: text)
    }

    private enum Media {
        case sticker, command, voice, attachment
    }

    // The official client's order: the first that applies.
    private static func media(of preview: ReplyPreview) -> Media? {
        if preview.hasSticker {
            .sticker
        } else if preview.kind == .chatInputCommand || preview.kind == .contextMenuCommand {
            .command
        } else if preview.voiceMessage {
            .voice
        } else if (preview.hasAttachments || preview.hasEmbeds) && preview.kind != .pollResult {
            .attachment
        } else {
            nil
        }
    }

    private static func isPlain(_ preview: ReplyPreview) -> Bool {
        (preview.kind == .default || preview.kind == .reply) && !preview.componentsV2
    }
}
