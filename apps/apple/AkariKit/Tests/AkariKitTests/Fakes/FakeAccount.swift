import AkariKit
import Foundation

private let pageReport = loadReport()

final class FakeAccount: Account, @unchecked Sendable {
    let fakeStore: FakeStore
    let connectError = Locked<GatewayError?>(nil)
    // While set, each load waits for a reply: `nil` succeeds, an error fails it.
    let holdLoads = Locked(false)
    let loadReplies = AsyncQueue<RequestError?>()
    let loadError = Locked<RequestError?>(nil)
    // The window a successful load leaves in the store, as akari-core's load would.
    let windowAfterLoad = Locked<MessageWindow?>(nil)
    // Wins over `windowAfterLoad`: the window each load leaves; `nil` drops the page, as the
    // core does when the window was replaced meanwhile.
    let windowAfter = Locked<(@Sendable (MessageLoad) -> MessageWindow?)?>(nil)
    // What a successful load reports, its outcome set as the core would; `nil` is a load with
    // nothing to load.
    let loadReport = Locked<LoadReport?>(pageReport)
    // Like akari-core: latest and around loads and supersedes place a channel's window, in the
    // order of their placings. An around page that something placed after is dropped, and so is
    // a latest page that would replace the window when the newest placing is a later around load.
    private let placings = Locked<[ChannelId: (newest: UInt64, around: UInt64)]>([:])
    private let reserved = Locked<UInt64>(0)
    // Set: an around page counts as in the window before any later request, as when the core
    // applied it before the list heard.
    let aroundLandsFirst = Locked(false)
    // While set, each load waits here before its body runs, as on Akari's runtime.
    let holdLoadEntry = Locked(false)
    let loadEntries = AsyncQueue<Void>()
    // Fails sends and retries.
    let sendError = Locked<RequestError?>(nil)
    // While set, each send waits for a reply: `nil` succeeds, an error fails it.
    let holdSends = Locked(false)
    let sendReplies = AsyncQueue<RequestError?>()
    let readingCalls = Locked<[[ChannelId]]>([])
    let markedRead = Locked<[ChannelId]>([])
    let markedGuildsRead = Locked<[[GuildId]]>([])
    // The read state a mark as read leaves in the store, as akari-core's local ack would.
    let readStateAfterMarkRead = Locked<ReadState?>(nil)
    // The same for setting a channel as being read.
    let readStateAfterReading = Locked<ReadState?>(nil)

    init(store: FakeStore = FakeStore()) {
        fakeStore = store
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    var log: CallLog { fakeStore.log }

    override func store() -> Store {
        fakeStore
    }

    // Images: what each request gets; nothing by default, as offline.
    let imageAnswer = Locked<@Sendable (ImageRequest) async throws -> ImageFile>({ _ in
        throw ImageError.Unavailable
    })
    let imageRequests = Locked<[ImageRequest]>([])

    override func requestImage(request: ImageRequest) -> PendingImage {
        imageRequests.withLock { $0.append(request) }
        return FakePendingImage(request: request, answer: imageAnswer.current)
    }

    // What the core had heard of the window's focus when the session first connected.
    let focusBeforeConnect = Locked<[Bool]?>(nil)

    override func connect() throws {
        log.append(.connect)
        let told = focusCalls.current
        focusBeforeConnect.withLock { $0 = $0 ?? told }
        if let error = connectError.current {
            throw error
        }
    }

    override func disconnect() {
        log.append(.disconnect)
    }

    // Like akari-core: the closed state is the subscription's last event.
    override func close() {
        log.append(.close)
        fakeStore.subscription.send(.connection(state: .closed(error: nil)))
        fakeStore.subscription.end()
    }

    override func viewChannel(channelId: ChannelId) {
        log.append(.view(channelId))
    }

    let agreements = Locked<[GuildId]>([])

    // As the core: the server's asking gates open.
    // As the core: the store has it at once.
    override func setSkinTone(tone: SkinTone) {
        log.append(.setSkinTone(tone))
        fakeStore.update { $0.skinTone = tone }
    }

    override func agreeToAgeRestricted(guildId: GuildId) {
        agreements.withLock { $0.append(guildId) }
        fakeStore.update { store in
            for (channel, gate) in store.ageGates where store.channels[channel]?.guildId == guildId {
                if case .ask = gate {
                    store.ageGates[channel] = .open
                }
            }
        }
    }

    let originalLinks = Locked<[ImageKey: String]>([:])
    let saves = Locked<[(key: ImageKey, destination: String)]>([])

    override func saveOriginal(key: ImageKey, destination: String) -> PendingSave {
        saves.withLock { $0.append((key, destination)) }
        return FakeSave()
    }

    override func originalUrl(key: ImageKey) async throws -> String {
        guard let link = originalLinks.current[key] else {
            throw ImageError.Unavailable
        }
        return link
    }

    let openCalls = Locked<[[ChannelId]]>([])
    // Like akari-core: a channel marked unread while its list is open is held, and reading
    // doesn't read it, until it leaves the open ones or is marked read.
    let held = Locked<Set<ChannelId>>([])

    // "open" and "reading", in the order the session told them.
    let listCalls = Locked<[String]>([])

    override func setOpenChannels(channelIds: [ChannelId]) {
        listCalls.withLock { $0.append("open") }
        openCalls.withLock { $0.append(channelIds) }
        held.withLock { $0.formIntersection(channelIds) }
    }

    let focusCalls = Locked<[Bool]>([])

    override func setWindowFocused(focused: Bool) {
        focusCalls.withLock { $0.append(focused) }
    }

    override func setReading(channelIds: [ChannelId]) {
        listCalls.withLock { $0.append("reading") }
        readingCalls.withLock { $0.append(channelIds) }
        if let state = readStateAfterReading.current {
            let held = held.current
            fakeStore.update { store in
                for channelId in channelIds where !held.contains(channelId) {
                    store.readStates[channelId] = state
                }
            }
        }
    }

    override func markRead(channelId: ChannelId) {
        markedRead.withLock { $0.append(channelId) }
        held.withLock { _ = $0.remove(channelId) }
        if let state = readStateAfterMarkRead.current {
            fakeStore.update { $0.readStates[channelId] = state }
        }
    }

    let markUnreadError = Locked<RequestError?>(nil)
    let markUnreadOutcome = Locked(MarkOutcome.marked)

    private let heldMarks = Locked<[MessageId: AsyncQueue<Result<MarkOutcome, RequestError>>]>([:])

    // A mark from `message` waits for what is sent here.
    func holdMark(from message: MessageId) -> AsyncQueue<Result<MarkOutcome, RequestError>> {
        let answers = AsyncQueue<Result<MarkOutcome, RequestError>>()
        heldMarks.withLock { $0[message] = answers }
        return answers
    }

    override func markUnread(channelId: ChannelId, messageId: MessageId) async throws -> MarkOutcome {
        log.append(.markUnread(channelId, messageId))
        let answer = await heldMarks.current[messageId]?.next()
        if let error = markUnreadError.current, answer == nil {
            throw error
        }
        let outcome = try answer?.get() ?? markUnreadOutcome.current
        if outcome == .marked, openCalls.current.last?.contains(channelId) == true {
            held.withLock { _ = $0.insert(channelId) }
        }
        return outcome
    }

    override func markGuildsRead(guildIds: [GuildId]) {
        markedGuildsRead.withLock { $0.append(guildIds) }
    }

    override func loadMessages(channelId: ChannelId, load: MessageLoad, placing: UInt64?)
        async throws -> LoadReport?
    {
        log.append(.load(channelId, load))
        if holdLoadEntry.current {
            _ = await loadEntries.next()
        }
        let placing: UInt64? =
            switch load {
            case .latest: place(channelId, at: placing ?? reservePlacing())
            case .around: place(channelId, at: placing ?? reservePlacing(), around: true)
            default: nil
            }
        let error = holdLoads.current ? await loadReplies.next() ?? nil : loadError.current
        if let error {
            throw error
        }
        guard var report = loadReport.current else {
            return nil
        }
        let landedFirst: Bool =
            if case .around = load { aroundLandsFirst.current } else { false }
        if let placing, !landedFirst, overtaken(load, placing: placing, in: channelId) {
            report.outcome = .overtaken
            return report
        }
        report.outcome = .applied
        if let after = windowAfter.current {
            guard let window = after(load) else {
                report.outcome = .outdated
                return report
            }
            fakeStore.update { $0.windows[channelId] = window }
        } else if let window = windowAfterLoad.current {
            fakeStore.update { $0.windows[channelId] = window }
        }
        return report
    }

    override func supersedeAroundLoads(channelId: ChannelId) {
        log.append(.supersede(channelId))
        place(channelId, at: reservePlacing())
    }

    override func reservePlacing() -> UInt64 {
        reserved.withLock { reserved in
            reserved += 1
            return reserved
        }
    }

    private func overtaken(_ load: MessageLoad, placing: UInt64, in channel: ChannelId) -> Bool {
        let placed = placings.current[channel, default: (0, 0)]
        switch load {
        case .around:
            return placing < placed.newest
        case .latest:
            var replaces = false
            fakeStore.update { state in
                replaces = state.windows[channel].map { !$0.latest || $0.stale } ?? false
            }
            return replaces && placed.newest == placed.around && placed.around > placing
        default:
            return false
        }
    }

    @discardableResult
    private func place(_ channel: ChannelId, at placing: UInt64, around: Bool = false) -> UInt64 {
        placings.withLock { placings in
            var placed = placings[channel, default: (0, 0)]
            placed.newest = max(placed.newest, placing)
            if around {
                placed.around = max(placed.around, placing)
            }
            placings[channel] = placed
            return placing
        }
    }

    // Refuses queueing, as the core does before anything is queued.
    let queueError = Locked<RequestError?>(nil)
    // Runs inside queueMessage, so a test can look at the caller's state at that moment.
    let onQueue = Locked<(@Sendable () -> Void)?>(nil)

    // Like akari-core: the message each channel's pending reply answers, kept until a reply is
    // queued there or the hold is released.
    let heldReplies = Locked<[ChannelId: MessageId]>([:])
    // Every hold and release, in order; a release is `nil`.
    let replyHolds = Locked<[ReplyHold]>([])

    struct ReplyHold: Equatable {
        let channel: ChannelId
        let message: MessageId?
    }

    let refuseHold = Locked<Bool>(false)

    override func holdReply(channelId: ChannelId, messageId: MessageId) -> Bool {
        replyHolds.withLock { $0.append(ReplyHold(channel: channelId, message: messageId)) }
        if refuseHold.current {
            return false
        }
        heldReplies.withLock { $0[channelId] = messageId }
        return true
    }

    override func releaseReply(channelId: ChannelId) {
        replyHolds.withLock { $0.append(ReplyHold(channel: channelId, message: nil)) }
        heldReplies.withLock { $0[channelId] = nil }
    }

    // As the core: a reply's message is one the window has, or the one held for the channel.
    private func answerable(_ message: MessageId, in channel: ChannelId) -> Bool {
        var loaded = false
        fakeStore.update { state in
            loaded = state.windows[channel]?.messageIds.contains(message) ?? false
        }
        return loaded || heldReplies.current[channel] == message
    }

    override func queueMessage(channelId: ChannelId, content: String, reply: ReplyTo? = nil) throws
        -> MessageId
    {
        onQueue.current?()
        if let error = queueError.current {
            throw error
        }
        if let reply {
            guard answerable(reply.messageId, in: channelId) else {
                throw RequestError.InvalidRequest
            }
            heldReplies.withLock { $0[channelId] = nil }
            log.append(.reply(channelId, reply.messageId, mention: reply.mention))
        }
        log.append(.send(channelId, content))
        return id(900)
    }

    override func deliverMessage(channelId: ChannelId, pendingId: MessageId) async throws
        -> MessageId
    {
        log.append(.deliver(channelId, pendingId))
        let held = holdSends.current ? await sendReplies.next() ?? nil : nil
        if let error = held ?? sendError.current {
            throw error
        }
        return id(901)
    }

    override func sendMessage(channelId: ChannelId, content: String, reply: ReplyTo? = nil) async throws
        -> MessageId
    {
        if let reply {
            log.append(.reply(channelId, reply.messageId, mention: reply.mention))
        }
        log.append(.send(channelId, content))
        let held = holdSends.current ? await sendReplies.next() ?? nil : nil
        if let error = held ?? sendError.current {
            throw error
        }
        return id(900)
    }

    override func retryMessage(channelId: ChannelId, pendingId: MessageId) async throws
        -> MessageId
    {
        log.append(.retry(channelId, pendingId))
        if let error = sendError.current {
            throw error
        }
        return id(901)
    }

    override func discardMessage(channelId: ChannelId, pendingId: MessageId) {
        log.append(.discard(channelId, pendingId))
    }

    // Edits as the core does them: the saved text shows at once, pending; Discord's answer ends
    // that, a refusal puts the old text back and keeps the saved one with the reason.
    let editError = Locked<EditError?>(nil)
    // Refused before asking: nothing changes (held too while `holdEdits`).
    let editRefusedEarly = Locked<EditError?>(nil)
    // While set, each edit and delete waits for a reply before Discord's answer.
    let holdEdits = Locked(false)
    let editReplies = AsyncQueue<Void>()
    let deleteError = Locked<RequestError?>(nil)
    let holdDeletes = Locked(false)
    let deleteReplies = AsyncQueue<Void>()

    override func editMessage(channelId: ChannelId, messageId: MessageId, content: String) async throws {
        log.append(.edit(channelId, messageId, content))
        // As the core: the text the message shows changes nothing.
        if fakeStore.messages(channelId: channelId, ids: [messageId]).first?.content == content,
            editRefusedEarly.current == nil
        {
            return
        }
        if let error = editRefusedEarly.current {
            if holdEdits.current {
                _ = await editReplies.next()
            }
            throw error
        }
        var before = ""
        fakeStore.update { state in
            before = state.messages[messageId]?.content ?? ""
            state.messages[messageId]?.content = content
            state.messages[messageId]?.edit = .pending
        }
        if holdEdits.current {
            _ = await editReplies.next()
        }
        if let error = editError.current {
            fakeStore.update { state in
                state.messages[messageId]?.content = before
                state.messages[messageId]?.edit = .failed(content: content, error: error)
            }
            throw error
        }
        fakeStore.update { state in
            state.messages[messageId]?.edit = nil
            state.messages[messageId]?.editedTimestamp = Date(timeIntervalSince1970: 1_800_000_000)
        }
    }

    override func dismissEdit(channelId: ChannelId, messageId: MessageId) {
        log.append(.dismissEdit(channelId, messageId))
        fakeStore.update { state in
            if case .failed = state.messages[messageId]?.edit {
                state.messages[messageId]?.edit = nil
            }
        }
    }

    // As the core: dimmed until Discord answers, then gone; a refusal undims it.
    override func deleteMessage(channelId: ChannelId, messageId: MessageId) async throws {
        log.append(.delete(channelId, messageId))
        fakeStore.update { $0.messages[messageId]?.deleting = true }
        if holdDeletes.current {
            _ = await deleteReplies.next()
        }
        if let error = deleteError.current {
            fakeStore.update { $0.messages[messageId]?.deleting = false }
            throw error
        }
        fakeStore.update { state in
            state.messages[messageId] = nil
            if var window = state.windows[channelId] {
                window.messageIds.removeAll { $0 == messageId }
                state.windows[channelId] = window
            }
        }
    }

    // The threads a fetch or check finds, put into the store as akari-core would; Discord refuses
    // the rest, which also leave the store.
    let fetchedThreads = Locked<[ChannelId: Channel]>([:])
    // Found, but in a guild the store doesn't have: akari-core answers false without refusing.
    let unplacedThreads = Locked<Set<ChannelId>>([])
    let threadFetchError = Locked<RequestError?>(nil)
    // While set, each thread fetch or check waits for one value here.
    let holdThreadFetches = Locked(false)
    let threadFetches = AsyncQueue<Void>()

    override func fetchThread(parentId: ChannelId, threadId: ChannelId) async throws -> Bool {
        log.append(.fetchThread(parentId, threadId))
        return try await askForThread(threadId)
    }

    override func checkThread(parentId: ChannelId, threadId: ChannelId) async throws -> Bool {
        log.append(.checkThread(parentId, threadId))
        return try await askForThread(threadId)
    }

    private func askForThread(_ threadId: ChannelId) async throws -> Bool {
        if holdThreadFetches.current {
            _ = await threadFetches.next()
        }
        if let error = threadFetchError.current {
            throw error
        }
        if unplacedThreads.current.contains(threadId) {
            return false
        }
        guard let thread = fetchedThreads.current[threadId] else {
            fakeStore.update { state in
                state.unavailableThreads.insert(threadId)
                state.channels[threadId] = nil
            }
            return false
        }
        fakeStore.update { $0.channels[threadId] = thread }
        return true
    }

    // Thrown by the next joins and leaves; without one the store has the thread joined or left.
    // What a page of older threads leaves in the store, as akari-core would.
    let browserAfterOlderLoad = Locked<ThreadBrowser?>(nil)
    let olderLoadError = Locked<RequestError?>(nil)
    // A search's answer: Discord's IDs, `nil` while not indexed; an error fails it.
    let searchReply = Locked<Result<[ChannelId]?, RequestError>>(.success([]))
    // Answers for particular names, before `searchReply`.
    let searchReplies = Locked<[String: [ChannelId]]>([:])
    // While set, each search waits here before answering.
    let holdSearches = Locked(false)
    let searchEntries = AsyncQueue<Void>()

    override func loadOlderThreads(parentId: ChannelId) async throws {
        log.append(.loadOlderThreads(parentId))
        if let error = olderLoadError.current {
            throw error
        }
        if let browser = browserAfterOlderLoad.current {
            fakeStore.update { $0.threadBrowsers[parentId] = browser }
        }
    }

    override func searchThreads(parentId: ChannelId, name: String) async throws -> [ChannelId]? {
        log.append(.searchThreads(parentId, name))
        if holdSearches.current {
            _ = await searchEntries.next()
        }
        if let reply = searchReplies.current[name] {
            return reply
        }
        return try searchReply.current.get()
    }

    override func setBrowsing(parentId: ChannelId?) {
        log.append(.setBrowsing(parentId))
    }

    // What loading older posts leaves in the store, as akari-core would.
    let afterOlderPosts = Locked<(@Sendable (ForumView) -> Void)?>(nil)
    let olderPostsError = Locked<RequestError?>(nil)
    // A post search's answer: Discord's IDs, `nil` while not indexed; an error fails it.
    let postSearchReply = Locked<Result<[ChannelId]?, RequestError>>(.success([]))
    // While set, each post search waits here before answering.
    let holdPostSearches = Locked(false)
    let postSearchEntries = AsyncQueue<Void>()

    override func openForum(forumId: ChannelId?) {
        log.append(.openForum(forumId))
    }

    override func refreshForum(forumId: ChannelId) {
        log.append(.refreshForum(forumId))
    }

    override func loadOlderPosts(forumId: ChannelId, view: ForumView) async throws {
        log.append(.loadOlderPosts(forumId, view))
        if let error = olderPostsError.current {
            throw error
        }
        afterOlderPosts.current?(view)
    }

    override func searchPosts(forumId: ChannelId, name: String, view: ForumView) async throws
        -> [ChannelId]?
    {
        log.append(.searchPosts(forumId, name, view))
        // UniFFI's calls run on whatever happens to the task that awaits them.
        if holdPostSearches.current {
            _ = await Task { [postSearchEntries] in await postSearchEntries.next() }.value
        }
        return try postSearchReply.current.get()
    }

    override func requestPostPreviews(forumId: ChannelId, postIds: [ChannelId]) {
        log.append(.requestPostPreviews(forumId, postIds))
    }

    // Reactions, as the core does them: the store changes at once and goes back on a refusal.
    let reactionError = Locked<ReactionError?>(nil)
    // While set, each react, unreact and removal waits for a reply before it answers.
    let holdReactions = Locked(false)
    let reactionReplies = AsyncQueue<Void>()
    // Who reacted, by `reactorsKey`; a page is the users after `after`, up to `limit`.
    let reactorLists = Locked<[String: [User]]>([:])
    let reactorsError = Locked<RequestError?>(nil)
    let holdReactors = Locked(false)
    // Every page says Discord filled it, as when it skips entries it can't read.
    let reactorsFull = Locked(false)
    // The next pages asked after a user start from the first, as if Discord ignored `after`.
    let reactorsIgnoringAfter = Locked(0)
    let reactorReplies = AsyncQueue<Void>()

    static func path(_ emoji: ReactionEmoji) -> String {
        emoji.id.map { "\(emoji.name ?? "null"):\($0.rawValue)" } ?? emoji.name ?? ""
    }

    static func reactorsKey(_ emoji: ReactionEmoji, _ kind: ReactionKind) -> String {
        "\(path(emoji)) \(kind == .normal ? "normal" : "burst")"
    }

    private func setMine(_ mine: Bool, _ emoji: ReactionEmoji, on message: MessageId) {
        fakeStore.update { state in
            var reactions = state.reactions[message] ?? []
            let same = { (other: Reaction) in ReactionPill.ID(other.emoji) == ReactionPill.ID(emoji) }
            if let index = reactions.firstIndex(where: same) {
                var reaction = reactions[index]
                guard (reaction.me || reaction.meBurst) != mine else {
                    return
                }
                if mine {
                    reaction.me = true
                    reaction.normal += 1
                } else if reaction.me {
                    reaction.me = false
                    reaction.normal -= 1
                } else {
                    reaction.meBurst = false
                    reaction.burst -= 1
                }
                reactions[index] = reaction
                if reaction.normal + reaction.burst == 0 {
                    reactions.remove(at: index)
                }
            } else if mine {
                reactions.append(Reaction(emoji: emoji, normal: 1, burst: 0, me: true, meBurst: false))
            }
            state.reactions[message] = reactions
        }
    }

    private func settleReaction(undo: () -> Void) async throws {
        if holdReactions.current {
            _ = await reactionReplies.next()
        }
        if let error = reactionError.current {
            undo()
            throw error
        }
    }

    override func react(
        channelId: ChannelId, messageId: MessageId, emoji: ReactionEmoji, location: ReactionLocation
    ) async throws {
        log.append(.react(channelId, messageId, Self.path(emoji), location))
        let before = fakeStore.reactions(channelId: channelId, messageId: messageId)
        setMine(true, emoji, on: messageId)
        try await settleReaction { fakeStore.update { $0.reactions[messageId] = before } }
    }

    override func unreact(
        channelId: ChannelId, messageId: MessageId, emoji: ReactionEmoji, location: ReactionLocation
    ) async throws {
        log.append(.unreact(channelId, messageId, Self.path(emoji), location))
        let before = fakeStore.reactions(channelId: channelId, messageId: messageId)
        setMine(false, emoji, on: messageId)
        try await settleReaction { fakeStore.update { $0.reactions[messageId] = before } }
    }

    override func removeReaction(
        channelId: ChannelId, messageId: MessageId, emoji: ReactionEmoji, kind: ReactionKind,
        userId: UserId
    ) async throws {
        log.append(.removeReaction(channelId, messageId, Self.path(emoji), kind, userId))
        try await settleReaction {}
    }

    override func removeReactions(channelId: ChannelId, messageId: MessageId, emoji: ReactionEmoji?)
        async throws
    {
        log.append(.removeReactions(channelId, messageId, emoji.map(Self.path)))
        try await settleReaction {}
    }

    override func reactors(
        channelId: ChannelId, messageId: MessageId, emoji: ReactionEmoji, kind: ReactionKind,
        after: UserId?, limit: UInt8
    ) async throws -> ReactorsPage {
        log.append(
            .reactors(channelId, messageId, Self.path(emoji), kind, after: after, limit: limit))
        if holdReactors.current {
            // The bindings' async calls aren't cancelled with their task: the answer still comes.
            let replies = reactorReplies
            await Task { _ = await replies.next() }.value
        }
        if let error = reactorsError.current {
            throw error
        }
        let all = reactorLists.current[Self.reactorsKey(emoji, kind)] ?? []
        let ignored =
            after != nil
            && reactorsIgnoringAfter.withLock { left in
                guard left > 0 else {
                    return false
                }
                left -= 1
                return true
            }
        let rest = after.map { after in ignored ? all : all.filter { $0.id > after } } ?? all
        let page = Array(rest.prefix(Int(limit)))
        return ReactorsPage(users: page, hasMore: page.count == Int(limit) || reactorsFull.current)
    }

    let membershipError = Locked<RequestError?>(nil)

    override func joinThread(threadId: ChannelId, location: ThreadLocation) async throws {
        log.append(.joinThread(threadId, location))
        try changeMembership(threadId, joined: true)
    }

    override func leaveThread(threadId: ChannelId, location: ThreadLocation) async throws {
        log.append(.leaveThread(threadId, location))
        try changeMembership(threadId, joined: false)
    }

    private func changeMembership(_ thread: ChannelId, joined: Bool) throws {
        if let error = membershipError.current {
            throw error
        }
        fakeStore.update { $0.channels[thread]?.thread?.joined = joined }
    }

    // What a create answers: the new thread, which lands in the store as the core's answer would
    // put it, or an error. While `holdCreates` is set, each create waits for a reply first.
    let createReply = Locked<Result<Channel, CreateThreadError>?>(nil)
    let holdCreates = Locked(false)
    let createReplies = AsyncQueue<Void>()

    override func createThread(
        parentId: ChannelId, messageId: MessageId?, name: String, isPrivate: Bool,
        location: CreateThreadLocation
    ) async throws -> ChannelId {
        log.append(.createThread(parentId, messageId, name, isPrivate: isPrivate, location))
        if holdCreates.current {
            _ = await createReplies.next()
        }
        switch createReply.current {
        case .success(let thread):
            fakeStore.update { $0.channels[thread.id] = thread }
            return thread.id
        case .failure(let error):
            throw error
        case nil:
            throw CreateThreadError.Request(error: .InvalidRequest)
        }
    }

    override func createPost(forumId: ChannelId, name: String, tagIds: [TagId], content: String)
        async throws -> ChannelId
    {
        log.append(.createPost(forumId, name, tagIds, content))
        if holdCreates.current {
            _ = await createReplies.next()
        }
        switch createReply.current {
        case .success(let post):
            fakeStore.update { $0.channels[post.id] = post }
            return post.id
        case .failure(let error):
            throw error
        case nil:
            throw CreateThreadError.Request(error: .InvalidRequest)
        }
    }

    // As the core: nothing while a page loads, else `.loading` at once, then the page
    // `pinsAfterLoad` (`pinsAfterMore`) held as the call began, else the list as it was; `.failed`
    // with it after `pinLoadError`.
    let pinsAfterLoad = Locked<[ChannelId: PinsPage]>([:])
    let pinsAfterMore = Locked<[ChannelId: PinsPage]>([:])
    let pinLoadError = Locked<RequestError?>(nil)
    // While set, each pins load waits for a reply before its answer.
    let holdPinLoads = Locked(false)
    let pinLoadReplies = AsyncQueue<Void>()
    // Pin and unpin change nothing in the store, as the core's; Discord's answer is this.
    let pinError = Locked<PinError?>(nil)
    let holdPins = Locked(false)
    let pinReplies = AsyncQueue<Void>()

    override func loadPins(channelId: ChannelId) async throws {
        log.append(.loadPins(channelId))
        try await loadPinsPage(channelId, after: pinsAfterLoad.current[channelId])
    }

    override func loadMorePins(channelId: ChannelId) async throws {
        log.append(.loadMorePins(channelId))
        try await loadPinsPage(channelId, after: pinsAfterMore.current[channelId])
    }

    private func loadPinsPage(_ channel: ChannelId, after page: PinsPage?) async throws {
        var before = PinsPage(items: [], hasMore: false, state: .notLoaded)
        fakeStore.update { state in
            before = state.pins[channel] ?? before
            if before.state != .loading {
                state.pins[channel] = PinsPage(items: before.items, hasMore: before.hasMore, state: .loading)
            }
        }
        guard before.state != .loading else {
            return
        }
        if holdPinLoads.current {
            _ = await pinLoadReplies.next()
        }
        if let error = pinLoadError.current {
            fakeStore.update { state in
                let shown = state.pins[channel] ?? PinsPage(items: [], hasMore: false, state: .notLoaded)
                state.pins[channel] = PinsPage(items: shown.items, hasMore: shown.hasMore, state: .failed)
            }
            throw error
        }
        fakeStore.update { [before] in $0.pins[channel] = page ?? before }
    }

    override func pin(channelId: ChannelId, messageId: MessageId) async throws {
        log.append(.pin(channelId, messageId))
        try await answerPin()
    }

    override func unpin(channelId: ChannelId, messageId: MessageId) async throws {
        log.append(.unpin(channelId, messageId))
        try await answerPin()
    }

    private func answerPin() async throws {
        if holdPins.current {
            _ = await pinReplies.next()
        }
        if let error = pinError.current {
            throw error
        }
    }

    // As the core: the dot goes at once.
    override func ackPins(channelId: ChannelId) {
        log.append(.ackPins(channelId))
        fakeStore.update { _ = $0.unreadPins.remove(channelId) }
    }

    // As the core: a first page only while the list isn't loaded or its first page failed, none
    // while a page loads; `.loading` at once, then `mentionsAfterLoad` (`mentionsAfterMore`) as
    // held when the call began, under the list's filter, else the list as it was; `.failed` with
    // it after `mentionLoadError`. An answer after the list left `.loading` changes nothing, and
    // no later page while the inbox is closed.
    let mentionsAfterLoad = Locked<MentionsPage?>(nil)
    let mentionsAfterMore = Locked<MentionsPage?>(nil)
    let mentionLoadError = Locked<RequestError?>(nil)
    // While set, each mentions load waits for a reply before its answer.
    let holdMentionLoads = Locked(false)
    // While set, a load that asks nothing waits for a reply too, as the core's answer still crosses
    // Akari's runtime.
    let holdUnaskedMentionLoads = Locked(false)
    let mentionLoadReplies = AsyncQueue<Void>()
    // The ✓'s answer from Discord, after the row went.
    let mentionRemovalError = Locked<RequestError?>(nil)
    let holdMentionRemovals = Locked(false)
    let mentionRemovalReplies = AsyncQueue<Void>()
    private let firstMentionsFailed = Locked(false)
    private let mentionTicket = Locked(0)
    private let inboxOpen = Locked(false)

    override func setInboxOpen(open: Bool) {
        log.append(.setInboxOpen(open))
        inboxOpen.withLock { $0 = open }
        guard !open else {
            return
        }
        fakeStore.update { state in
            if state.mentions.items.count > 25 {
                state.mentions.items = Array(state.mentions.items.prefix(25))
                state.mentions.hasMore = true
            }
        }
    }

    // As the core: a server's filter takes out other places' rows at once.
    override func setMentionsFilter(filter: MentionsFilter) {
        log.append(.setMentionsFilter(filter))
        fakeStore.update { state in
            if state.mentions.filter != filter {
                if let guild = filter.guildId, guild != state.mentions.filter.guildId {
                    state.mentions.items.removeAll { state.channels[$0.channelId]?.guildId != guild }
                }
                state.mentions.filter = filter
                state.mentions.state = .notLoaded
            }
        }
    }

    override func loadMentions() async throws {
        log.append(.loadMentions)
        try await loadMentionsPage(first: true, after: mentionsAfterLoad.current)
    }

    override func loadMoreMentions() async throws {
        log.append(.loadMoreMentions)
        try await loadMentionsPage(first: false, after: mentionsAfterMore.current)
    }

    private func loadMentionsPage(first: Bool, after page: MentionsPage?) async throws {
        var before: MentionsPage?
        let failedFirst = firstMentionsFailed.current
        let open = inboxOpen.current
        fakeStore.update { state in
            let shown = state.mentions
            let asks =
                first
                ? shown.state == .notLoaded || (shown.state == .failed && failedFirst)
                : shown.hasMore && shown.state != .loading && open
            if asks {
                before = shown
                state.mentions.state = .loading
            }
        }
        guard let before else {
            if holdUnaskedMentionLoads.current {
                _ = await mentionLoadReplies.next()
            }
            return
        }
        let ticket = mentionTicket.withLock {
            $0 += 1
            return $0
        }
        if holdMentionLoads.current {
            _ = await mentionLoadReplies.next()
        }
        var stale = mentionTicket.current != ticket
        fakeStore.update { stale = stale || $0.mentions.state != .loading }
        if let error = mentionLoadError.current {
            if !stale {
                firstMentionsFailed.withLock { $0 = first }
                fakeStore.update { $0.mentions.state = .failed }
            }
            throw error
        }
        guard !stale else {
            return
        }
        firstMentionsFailed.withLock { $0 = false }
        fakeStore.update { state in
            var answer = page ?? before
            answer.filter = state.mentions.filter
            if page == nil {
                answer.state = .loaded
            }
            state.mentions = answer
        }
    }

    // As the core: the row goes at once, and a refusal brings nothing back.
    override func removeMention(messageId: MessageId) async throws {
        log.append(.removeMention(messageId))
        fakeStore.update { $0.mentions.items.removeAll { $0.id == messageId } }
        if holdMentionRemovals.current {
            _ = await mentionRemovalReplies.next()
        }
        if let error = mentionRemovalError.current {
            throw error
        }
    }

    // While set, each cache flush waits for one value here.
    let holdFlushes = Locked(false)
    let flushes = AsyncQueue<Void>()

    override func flushCache() async {
        log.append(.flushCache)
        if holdFlushes.current {
            _ = await flushes.next()
        }
    }

    override func flushSettings() async {
        log.append(.flushSettings)
    }
}

// A request's answer, computed when `result()` is awaited; `cancel()` cancels that work.
final class FakePendingImage: PendingImage, @unchecked Sendable {
    private let request: ImageRequest
    private let answer: @Sendable (ImageRequest) async throws -> ImageFile
    private let work = Locked<Task<ImageFile, Error>?>(nil)

    init(request: ImageRequest, answer: @escaping @Sendable (ImageRequest) async throws -> ImageFile) {
        self.request = request
        self.answer = answer
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func result() async throws -> ImageFile {
        let task = work.withLock { current -> Task<ImageFile, Error> in
            if let current {
                return current
            }
            let task = Task { [request, answer] in try await answer(request) }
            current = task
            return task
        }
        do {
            return try await task.value
        } catch is CancellationError {
            throw ImageError.Cancelled
        }
    }

    override func cancel() {
        work.current?.cancel()
    }
}

/// A save that wrote 7 bytes.
final class FakeSave: PendingSave, @unchecked Sendable {
    init() {
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a fake has no Rust object")
    }

    override func result() async throws -> UInt64 { 7 }
    override func cancel() {}
}
