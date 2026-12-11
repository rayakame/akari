import Testing

@testable import AkariKit

@MainActor @Suite(.timeLimit(.minutes(1)))
struct NewMessagesLineTests {
    let store = FakeStore()
    let account: FakeAccount
    let here: ChannelId = id(10)
    let me = user(1)
    let mira = user(2, name: "mira")

    init() {
        account = FakeAccount(store: store)
        store.update { [mira] state in
            state.currentUser = user(1)
            state.channels[id(10)] = channel(10, guild: 1)
            state.permissions[id(10)] = [.viewChannel, .sendMessages]
            for raw in UInt64(1)...8 {
                state.show(message(raw, by: mira))
            }
        }
    }

    func makeModel() -> MessageListModel {
        MessageListModel(channelId: here, userId: id(1), account: account, store: store)
    }

    func readState(_ acked: UInt64?) -> ReadState {
        ReadState(acked: acked.map { id($0) }, mentions: 0, estimated: false)
    }

    func shown(_ ids: [UInt64], readUpTo acked: UInt64?) {
        store.update { [here] state in
            state.windows[here] = window(ids)
            state.readStates[here] = readState(acked)
        }
    }

    // A live message as the store adds it; the core reads it at once while the user reads.
    func arrive(_ raw: UInt64, in model: MessageListModel, by author: User? = nil) {
        store.update { [here, mira] state in
            state.show(message(raw, by: author ?? mira))
            let ids = (state.windows[here]?.messageIds.map(\.rawValue) ?? []) + [raw]
            state.windows[here] = window(ids)
            state.readStates[here] = readState(raw)
        }
        model.apply(
            EventBatch([
                .messageInserted(channelId: here, messageId: id(raw)),
                .badgeChanged(channelId: here, guildId: id(1)),
            ]))
    }

    func timeline(_ model: MessageListModel) -> MessageTimeline {
        MessageTimeline(rows: model.rows, calendar: berlin, newMessages: model.newMessagesLine)
    }

    @Test
    func theLineSitsBeforeTheFirstUnreadMessageAtOpen() {
        shown([1, 2, 3, 4], readUpTo: 2)

        let model = makeModel()

        #expect(model.newMessagesLine == id(3))
        #expect(timeline(model).shape == ["day", "+1", "2", "new", "3", "4"])
    }

    // Mark Unread: the line stands over the chosen message at once, the user's own too.
    @Test
    func aMarkPutsTheLineOverTheChosenMessage() {
        store.update { [me] in $0.show(message(3, by: me)) }
        shown([1, 2, 3, 4], readUpTo: 4)
        let model = makeModel()
        #expect(model.newMessagesLine == nil)

        _ = model.markUnread(from: id(2))
        #expect(model.newMessagesLine == id(2))
        #expect(timeline(model).shape == ["day", "+1", "new", "2", "+3", "+4"])

        _ = model.markUnread(from: id(3))
        #expect(model.newMessagesLine == id(3))

        model.endNewMessagesLine()
        #expect(model.newMessagesLine == nil)
    }

    @Test
    func aRefusedMarkPutsTheLineBack() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        #expect(model.newMessagesLine == id(3))

        let answer = model.markUnread(from: id(1))
        #expect(model.newMessagesLine == id(1))
        answer(false)
        #expect(model.newMessagesLine == id(3))

        // A second mark since isn't undone by the first one's refusal.
        let first = model.markUnread(from: id(1))
        _ = model.markUnread(from: id(4))
        first(false)
        #expect(model.newMessagesLine == id(4))
    }

    @Test
    func aMarkDiscordTookKeepsItsLine() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()

        model.markUnread(from: id(1))(true)

        #expect(model.newMessagesLine == id(1))
    }

    @Test
    func aRefusalAfterMarkingReadChangesNothing() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()

        let answer = model.markUnread(from: id(1))
        model.endNewMessagesLine()
        answer(false)

        #expect(model.newMessagesLine == nil)
    }

    @Test
    func anAnswerAfterMarkingReadChangesNothing() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()

        let first = model.markUnread(from: id(1))
        let second = model.markUnread(from: id(2))
        second(false)
        model.endNewMessagesLine()
        first(true)

        #expect(model.newMessagesLine == nil)
    }

    // The first mark stood over the user's own message, where no line starts by itself.
    @Test
    func aRefusedSecondMarkGoesBackToTheFirstOverAnOwnMessage() {
        store.update { [me] in $0.show(message(3, by: me)) }
        shown([1, 2, 3, 4], readUpTo: 4)
        let model = makeModel()
        model.markUnread(from: id(3))(true)

        model.markUnread(from: id(2))(false)

        #expect(model.newMessagesLine == id(3))
    }

    // Discord never had the first mark: the line it has is the one from before both.
    @Test(arguments: [[1, 2], [2, 1]])
    func aRefusedSecondMarkGoesBackToBeforeAFirstDiscordDidntTake(order: [Int]) {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        let answers = [1: model.markUnread(from: id(1)), 2: model.markUnread(from: id(2))]
        #expect(model.newMessagesLine == id(2))

        for mark in order {
            answers[mark]?(false)
        }

        #expect(model.newMessagesLine == id(3))
    }

    @Test(arguments: [[1, 2], [2, 1]])
    func aRefusedSecondMarkGoesBackToAFirstDiscordTook(order: [Int]) {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        let answers = [1: model.markUnread(from: id(1)), 2: model.markUnread(from: id(2))]

        for mark in order {
            answers[mark]?(mark == 1)
        }

        #expect(model.newMessagesLine == id(1))
    }

    @Test(arguments: [[1, 2], [2, 1]])
    func aSecondMarkDiscordTookKeepsItsLineWhateverTheFirstsAnswer(order: [Int]) {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        let answers = [1: model.markUnread(from: id(1)), 2: model.markUnread(from: id(4))]

        for mark in order {
            answers[mark]?(true)
            #expect(model.newMessagesLine == id(4), "after mark \(mark)'s answer")
        }
    }

    // Three marks: the third's refusal goes back to the second, the newest Discord took.
    @Test
    func aRefusalGoesBackToTheNewestMarkDiscordTook() {
        shown([1, 2, 3, 4], readUpTo: 4)
        let model = makeModel()
        let first = model.markUnread(from: id(1))
        let second = model.markUnread(from: id(2))
        let third = model.markUnread(from: id(3))

        second(true)
        first(true)
        third(false)

        #expect(model.newMessagesLine == id(2))
    }

    @Test
    func aMarkAfterARefusedOneIsTakenBackToBeforeBoth() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        model.markUnread(from: id(1))(false)

        model.markUnread(from: id(2))(false)

        #expect(model.newMessagesLine == id(3))
    }

    // Read on another device up to the marked message: the next line isn't over an own message.
    @Test
    func afterAMarkTheLineStillSkipsOtherOwnMessages() {
        store.update { [me] in $0.show(message(3, by: me)) }
        shown([1, 2, 3, 4], readUpTo: 4)
        let model = makeModel()
        model.markUnread(from: id(2))(true)

        store.update { [here] in $0.readStates[here] = readState(2) }
        model.newSession()

        #expect(model.newMessagesLine == id(4))
    }

    // The list opened before the store had a read state; the cache brings one after the mark.
    @Test
    func aRestoredBatchAfterAMarkKeepsTheLine() {
        store.update { [here] in $0.windows[here] = window([1, 2, 3, 4]) }
        let model = makeModel()
        _ = model.markUnread(from: id(2))

        store.update { [here] in $0.readStates[here] = readState(4) }
        model.apply(EventBatch([.restored, .messagesRefreshed(channelId: here)]))

        #expect(model.newMessagesLine == id(2))
    }

    @Test
    func theLineUsesTheReadPositionFromBeforeTheAck() async {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        // The core acks the channel as soon as the session sets it as being read.
        store.update { [here] in $0.readStates[here] = readState(4) }

        await model.open()
        model.apply(
            EventBatch([
                .badgeChanged(channelId: here, guildId: id(1)),
                .messagesRefreshed(channelId: here),
            ]))

        #expect(model.newMessagesLine == id(3))
    }

    @Test
    func ownMessagesDontStartALine() {
        store.update { [me] in $0.show(message(5, by: me), message(6, by: me)) }
        shown([1, 2, 3, 4, 5, 6], readUpTo: 4)
        let model = makeModel()
        #expect(model.newMessagesLine == nil)

        arrive(7, in: model, by: me)
        #expect(model.newMessagesLine == nil)

        arrive(8, in: model)
        #expect(model.newMessagesLine == id(8))
    }

    @Test
    func noLineWithoutUnreadMessages() {
        shown([1, 2, 3, 4], readUpTo: 4)
        #expect(makeModel().newMessagesLine == nil)

        // Without a read position, what the list first shows counts as read.
        store.update { [here] in $0.readStates[here] = nil }
        #expect(makeModel().newMessagesLine == nil)

        store.update { [here] in $0.windows[here] = nil }
        #expect(makeModel().newMessagesLine == nil)
    }

    @Test
    func aMessageArrivingWithoutALineStartsOne() {
        shown([1, 2], readUpTo: 2)
        let model = makeModel()
        #expect(model.newMessagesLine == nil)
        #expect(model.atPresentBottom, "the user reads at the bottom")

        arrive(3, in: model)

        #expect(model.newMessagesLine == id(3))
    }

    @Test
    func aSecondMessageDoesntMoveTheLine() {
        shown([1, 2], readUpTo: 2)
        let model = makeModel()

        arrive(3, in: model)
        arrive(4, in: model)

        #expect(model.newMessagesLine == id(3))
        #expect(timeline(model).shape == ["day", "+1", "2", "new", "3", "4"])
    }

    @Test
    func theLineStaysAfterTheAck() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()

        store.update { [here] in $0.readStates[here] = readState(4) }
        model.apply(EventBatch([.badgeChanged(channelId: here, guildId: id(1))]))
        model.setAtBottom(false)
        model.setAtBottom(true)
        // A reconnect: a new session, then the refreshed window.
        model.apply(EventBatch([.ready, .messagesStale(channelId: here)]))
        model.apply(EventBatch([.messagesRefreshed(channelId: here)]))

        #expect(model.newMessagesLine == id(3))
    }

    @Test
    func sendingAMessageRemovesTheLine() async {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        #expect(model.newMessagesLine == id(3))

        model.composer.draft = "hi"
        await model.composer.submit()
        #expect(model.newMessagesLine == nil)

        arrive(5, in: model)
        #expect(model.newMessagesLine == id(5), "a later message starts a new one")
    }

    @Test
    func escapeRemovesTheLine() async {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        #expect(model.newMessagesLine == id(3))

        await model.escape()

        #expect(account.markedRead.current == [here])
        #expect(model.newMessagesLine == nil)
    }

    // Marking read acks up to the channel's newest message, also one the list hasn't loaded.
    @Test
    func escapeAwayFromThePresentLeavesNoLineInTheLatestPage() async {
        store.update { [here] in $0.windows[here] = window([1, 2, 3, 4], latest: false) }
        store.update { [here] in $0.readStates[here] = readState(2) }
        account.readStateAfterMarkRead.withLock { $0 = readState(8) }
        account.windowAfterLoad.withLock { $0 = window([5, 6, 7, 8]) }
        let model = makeModel()
        #expect(model.newMessagesLine == id(3))

        await model.escape()

        #expect(model.rows.map(\.id) == [5, 6, 7, 8].map { id($0) })
        #expect(model.newMessagesLine == nil)
    }

    @Test
    func markingTheChannelOrItsServerReadRemovesTheLine() throws {
        store.update { state in
            state.add(guild(1), guild(2))
            state.list([channel(10)], in: 1)
        }
        shown([1, 2, 3, 4], readUpTo: 2)
        let session = SessionModel(
            userId: id(1), account: account, memory: AccountMemory(defaults: MemoryDefaults())
        ) { _ in }
        session.start()
        session.open(.guild(id(1)))
        let list = try #require(session.messages)
        #expect(list.newMessagesLine == id(3))

        session.markRead(channel: id(11))
        session.markRead(guild: id(2))
        #expect(list.newMessagesLine == id(3), "another channel or server")

        session.markRead(channel: here)
        #expect(list.newMessagesLine == nil)

        arrive(5, in: list)
        #expect(list.newMessagesLine == id(5))
        session.markServerRead()
        #expect(list.newMessagesLine == nil)
        session.close()
    }

    // The store had no read state when the list opened, and the cache brings one before READY.
    @Test
    func aCacheRestoredAfterTheListOpenedGivesTheReadPosition() {
        store.update { [here] in $0.windows[here] = window([1, 2, 3, 4]) }
        let model = makeModel()
        #expect(model.newMessagesLine == nil)

        store.update { [here] in $0.readStates[here] = readState(2) }
        model.apply(EventBatch([.restored, .messagesRefreshed(channelId: here)]))

        #expect(model.newMessagesLine == id(3))
    }

    // The latest page may not reach back to the first unread message; an older one can.
    @Test
    func anOlderPageWithEarlierUnreadMessagesMovesTheLineUp() async {
        store.update { [here] in $0.windows[here] = window([4, 5, 6]) }
        store.update { [here] in $0.readStates[here] = readState(2) }
        account.windowAfterLoad.withLock { $0 = window([1, 2, 3, 4, 5, 6]) }
        let model = makeModel()
        #expect(model.newMessagesLine == id(4))

        await model.loadOlder()

        #expect(model.newMessagesLine == id(3))
    }

    // Guild 1 with this channel, opened from the cache while the gateway connects, in an
    // active key window.
    func connectingSession() throws -> (SessionModel, MessageListModel) {
        store.update { state in
            state.connection = .connecting
            state.add(guild(1))
            state.list([channel(10)], in: 1)
        }
        let session = SessionModel(
            userId: id(1), account: account, memory: AccountMemory(defaults: MemoryDefaults())
        ) { _ in }
        session.start()
        session.open(.guild(id(1)))
        session.setAppActive(true)
        session.setWindowKey(true)
        session.setWindowVisible(true)
        return (session, try #require(session.messages))
    }

    // Read on another device while Akari was closed: READY has a newer position than the cache.
    @Test
    func aReadyWithANewerReadPositionMovesTheLineDown() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 2)
        let (session, list) = try connectingSession()
        #expect(list.newMessagesLine == id(3))

        store.update { [here] in $0.readStates[here] = readState(4) }
        session.apply(EventBatch([.ready]))
        #expect(list.newMessagesLine == id(5))

        store.update { [here] in $0.readStates[here] = readState(6) }
        session.apply(EventBatch([.ready]))
        #expect(list.newMessagesLine == nil, "past every loaded message")
        session.close()
    }

    // The core acks the channel as soon as it's set as being read, here in READY's own batch.
    @Test
    func aReadyMovesTheLineBeforeTheChannelIsRead() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 2)
        account.readStateAfterReading.withLock { $0 = readState(6) }
        let (session, list) = try connectingSession()

        store.update { [here] in $0.readStates[here] = readState(4) }
        session.apply(EventBatch([.ready, .connection(state: .online)]))

        #expect(account.readingCalls.current == [[here]])
        #expect(list.newMessagesLine == id(5))
        session.close()
    }

    @Test
    func aReadyNeverMovesTheLineUp() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 4)
        let (session, list) = try connectingSession()

        store.update { [here] in $0.readStates[here] = readState(2) }
        session.apply(EventBatch([.ready]))

        #expect(list.newMessagesLine == id(5))
        session.close()
    }

    // After Akari read the channel, READY's position is Akari's own ack.
    @Test
    func aReconnectAfterReadingKeepsTheLine() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 2)
        account.readStateAfterReading.withLock { $0 = readState(6) }
        let (session, list) = try connectingSession()
        session.apply(EventBatch([.ready, .connection(state: .online)]))
        #expect(account.readingCalls.current == [[here]])

        session.apply(EventBatch([.connection(state: .connecting)]))
        session.apply(EventBatch([.ready]))
        session.apply(EventBatch([.connection(state: .online)]))

        #expect(list.newMessagesLine == id(3))
        session.close()
    }

    @Test
    func aReplacedMarkAfterReadyDoesNotUndoReadysNewerPosition() {
        shown([1, 2, 3, 4], readUpTo: 2)
        let model = makeModel()
        let answer = model.markUnread(from: id(1))
        #expect(model.newMessagesLine == id(1))

        store.update { [here] in $0.readStates[here] = readState(4) }
        model.newSession()
        #expect(model.newMessagesLine == id(1), "the answer settles it")

        answer(false)
        #expect(model.newMessagesLine == nil)
    }

    @Test
    func aReadyAfterConfirmedMarkUnreadMovesTheLineEvenAfterReadingHere() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 2)
        account.readStateAfterReading.withLock { $0 = readState(6) }
        let (session, list) = try connectingSession()
        session.apply(EventBatch([.ready, .connection(state: .online)]))
        #expect(account.readingCalls.current == [[here]])

        list.markUnread(from: id(2))(true)
        #expect(list.newMessagesLine == id(2))
        // Online events while the mark stands (like the mark's own badge change) don't re-arm readHere.
        session.apply(EventBatch([.badgeChanged(channelId: here, guildId: id(1))]))

        store.update { [here] in $0.readStates[here] = readState(6) }
        session.apply(EventBatch([.connection(state: .connecting)]))
        session.apply(EventBatch([.ready]))

        #expect(list.newMessagesLine == nil)
        session.close()
    }

    @Test
    func aReadyWithNewerPositionSupersedesAPendingMarkAfterReadingHere() throws {
        shown([1, 2, 3, 4, 5, 6], readUpTo: 2)
        account.readStateAfterReading.withLock { $0 = readState(6) }
        let (session, list) = try connectingSession()
        session.apply(EventBatch([.ready, .connection(state: .online)]))
        #expect(account.readingCalls.current == [[here]])

        let answer = list.markUnread(from: id(2))
        #expect(list.newMessagesLine == id(2))

        // A READY still carrying our pre-mark auto-ack keeps the pending mark.
        session.apply(EventBatch([.connection(state: .connecting)]))
        session.apply(EventBatch([.ready]))
        #expect(list.newMessagesLine == id(2))

        // A READY carrying a newer read position from another device: the core replaces the mark.
        store.update { [here] in $0.readStates[here] = readState(7) }
        session.apply(EventBatch([.ready]))
        #expect(list.newMessagesLine == id(2))

        answer(false)
        #expect(list.newMessagesLine == nil)
        session.close()
    }

    @Test
    func aReadyCarryingConfirmedFirstMarkAckKeepsPendingSecondMarkWithRealSnowflakes() {
        store.update { [mira] state in
            for raw in [UInt64(10), 20, 30] {
                state.show(message(raw, by: mira))
            }
        }
        shown([10, 20, 30], readUpTo: 30)
        let model = makeModel()

        let first = model.markUnread(from: id(30))
        let second = model.markUnread(from: id(10))
        first(true)

        // READY carries Discord's actual acked position for Mark #1 (the previous loaded message, 20).
        store.update { [here] in $0.readStates[here] = readState(20) }
        model.newSession()

        #expect(model.newMessagesLine == id(10))
        second(true)
        #expect(model.newMessagesLine == id(10))
    }

    @Test
    func aReadyThatHasAPendingMarkKeepsItsLineOverTheUsersOwnMessage() {
        store.update { [me, mira] state in
            state.show(message(10, by: mira))
            state.show(message(20, by: mira))
            state.show(message(30, by: me))
        }
        shown([10, 20, 30], readUpTo: 30)
        let model = makeModel()
        model.noteReading()

        let answer = model.markUnread(from: id(30))
        #expect(model.newMessagesLine == id(30))

        // Discord took the mark before READY was made: the core answers that it took it.
        store.update { [here] in $0.readStates[here] = readState(20) }
        model.newSession()
        #expect(model.newMessagesLine == id(30))

        answer(true)
        #expect(model.newMessagesLine == id(30))

        // A taken mark ends reading here: a later READY moves the line, as Discord's client does.
        store.update { [here] in $0.readStates[here] = readState(30) }
        model.newSession()
        #expect(model.newMessagesLine == nil)
    }

    @Test
    func aReadyBehindAPendingMarkMovesNothing() {
        store.update { [mira] state in
            for raw in [UInt64(10), 20, 30] {
                state.show(message(raw, by: mira))
            }
        }
        shown([10, 20, 30], readUpTo: 30)
        let model = makeModel()

        let answer = model.markUnread(from: id(30))
        #expect(model.newMessagesLine == id(30))

        // Another device marked unread at 20 (acked=10) before reconnect: the core replaces the mark.
        store.update { [here] in $0.readStates[here] = readState(10) }
        model.newSession()
        #expect(model.newMessagesLine == id(30))

        answer(false)
        #expect(model.newMessagesLine == nil, "never back")
    }
}
