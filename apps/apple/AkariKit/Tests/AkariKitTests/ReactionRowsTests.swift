import Foundation
import Testing

@testable import AkariKit

// Channel 10 in guild 1 with messages 1 to 3, each allowing reactions.
@MainActor @Suite(.timeLimit(.minutes(1)))
struct ReactionRowsTests {
    let store = FakeStore()
    let account: FakeAccount
    let here: ChannelId = id(10)
    let noon = berlinTime(2026, 10, 10, 12, 0)

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(10)], in: 1)
            state.show(message(1), message(2), message(3))
            state.windows[id(10)] = window([1, 2, 3])
            for raw in UInt64(1)...3 {
                state.allow(reacting(), message: raw, in: 10)
            }
            state.reactions[id(2)] = [reaction("👍", 2), reaction("🎉", 1, me: true)]
        }
    }

    func list(_ channel: UInt64 = 10) -> MessageListModel {
        MessageListModel(channelId: id(channel), userId: id(1), account: account, store: store)
    }

    @Test
    func aListsEmojiPickerHearsTheListsEvents() throws {
        let list = list()
        let picker = try #require(list.reactions.openPicker(for: list.rows[1], from: .picker))

        list.apply(EventBatch([.messageDeleted(channelId: here, messageId: id(2))]))

        #expect(!picker.isOpen)
        #expect(list.reactions.picker == nil)
    }

    func pills(_ list: MessageListModel) -> [[String]?] {
        list.rows.map { $0.reactions?.pills.map { "\($0.emoji.name ?? "") \($0.count)\($0.mine ? " mine" : "")" } }
    }

    @Test
    func rowsCarryTheirReactions() {
        let list = list()

        #expect(pills(list) == [nil, ["👍 2", "🎉 1 mine"], nil])
        #expect(list.rows[1].reactions?.adds == true)
        #expect(list.rows[1].reactions?.toggles == true)
    }

    @Test
    func aReactionChangeRereadsTheRowsPillsAndNothingElseOfIt() {
        let list = list()
        store.update { $0.reactions[id(2)] = [reaction("👍", 3, me: true)] }
        store.log.forget()

        list.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(2))]))

        #expect(pills(list) == [nil, ["👍 3 mine"], nil])
        #expect(
            store.reads == [
                .messageReactions(here, [id(2)]), .messageActions(here, id(2)),
            ])
    }

    @Test
    func theLastReactionGoneLeavesNoRow() {
        let list = list()
        store.update { $0.reactions[id(2)] = [] }

        list.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(2))]))

        #expect(pills(list) == [nil, nil, nil])
    }

    @Test
    func aChangeForAMessageThatIsntLoadedReadsNothing() {
        let list = list()
        store.log.forget()

        list.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(9))]))

        #expect(store.reads.isEmpty)
    }

    @Test
    func anEditedMessageKeepsReadingItsReactions() {
        let list = list()
        store.update { state in
            state.show(message(2, content: "edited"))
            state.reactions[id(2)] = [reaction("👍", 5)]
        }

        list.apply(EventBatch([.messageUpdated(channelId: here, messageId: id(2))]))

        #expect(pills(list) == [nil, ["👍 5"], nil])
    }

    @Test
    func whatTheUserMayDoComesFromTheCore() {
        store.update { $0.allow(reacting(react: false, toggle: false), message: 2, in: 10) }

        let row = list().rows[1].reactions

        #expect(row?.adds == false)
        #expect(row?.toggles == false)
    }

    @Test
    func withTheSettingOffRowsHaveNoReactionsUntilItIsTurnedOn() {
        store.update { $0.displaySettings.renderReactions = false }
        let list = list()
        #expect(pills(list) == [nil, nil, nil])

        store.update { $0.displaySettings.renderReactions = true }
        list.apply(EventBatch([.displaySettingsChanged]))
        #expect(pills(list) == [nil, ["👍 2", "🎉 1 mine"], nil])

        store.update { $0.displaySettings.renderReactions = false }
        list.apply(EventBatch([.displaySettingsChanged]))
        #expect(pills(list) == [nil, nil, nil])
    }

    // The official client draws a thread's starter row without reactions: the core reads none
    // for the row's own IDs, and a change of the original's names only the original.
    @Test
    func aStarterRowShowsNoReactions() {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 10)
            state.show(message(31, in: 31, kind: .threadStarterMessage))
            state.windows[id(31)] = window([31], oldest: true)
            state.starters[id(31)] = .loaded(message: message(7, in: 10))
            state.reactions[id(7)] = [reaction("👀", 1)]
        }
        let list = list(31)
        #expect(pills(list) == [nil])

        store.update { $0.reactions[id(7)] = [reaction("👀", 2)] }
        store.log.forget()
        list.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(7))]))

        #expect(pills(list) == [nil])
        #expect(store.reads.isEmpty)
    }

    @Test
    func aReactionChangeKeepsEverythingElseOfTheRow() {
        let row = MessageListModel.Row(
            id: id(99), message: message(31, in: 31, kind: .threadStarterMessage),
            starter: .loaded(message(7, in: 10)), threadLinked: false,
            noticeContext: .init(currentUserId: id(1), place: .thread), authorName: "Renamed",
            threadBox: ThreadBox(
                threadId: id(31), name: "t1", link: "See Thread ›", bottom: .noMessages, time: noon),
            reply: ReplyLine(
                channelId: here, messageId: id(5), target: preview(), mentionsAuthor: true,
                authorName: "Ray"),
            replyRefused: true,
            reactions: ReactionRow(pills: [ReactionPill(reaction("👍", 1))], adds: true, toggles: true))
        let other = ReactionRow(
            pills: [ReactionPill(reaction("👍", 2, me: true))], adds: false, toggles: true)

        let reacted = row.reacting(other)

        #expect(reacted.reactions == other)
        #expect(reacted.id == row.id)
        #expect(reacted.message == row.message)
        #expect(reacted.starter == row.starter)
        #expect(!reacted.threadLinked)
        #expect(reacted.noticeContext == row.noticeContext)
        #expect(reacted.authorName == "Renamed")
        #expect(reacted.threadBox == row.threadBox)
        #expect(reacted.reply == row.reply)
        #expect(reacted.replyRefused)
    }

    @Test
    func aReactionChangeKeepsTheRowsThreadBoxAndReplyLine() throws {
        var answering = reply(2, to: 1, by: user(2, name: "Ray"))
        answering.hasThread = true
        store.update { state in
            state.show(answering)
            state.answer(preview(), message: 1, in: 10)
            state.channels[id(2)] = thread(2, in: 10, name: "t1")
        }
        let list = list()
        let before = list.rows[1]
        #expect(before.threadBox?.name == "t1")
        #expect(before.reply?.messageId == id(1))
        store.update { $0.reactions[id(2)] = [reaction("👍", 3, me: true)] }

        list.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(2))]))

        #expect(pills(list) == [nil, ["👍 3 mine"], nil])
        #expect(list.rows[1].threadBox == before.threadBox)
        #expect(list.rows[1].reply == before.reply)
        #expect(list.rows[1].authorName == before.authorName)
    }

    // MARK: A forum post

    // `hidden`: a custom default the core leaves out, as the user may not use it.
    func post(
        defaultReaction: TagEmoji? = nil, hidden: EmojiId? = nil,
        first: MessageActions? = reacting()
    ) {
        var forum = channel(13, kind: .guildForum, name: "ideas")
        forum.forum = ForumSettings(
            tags: [], defaultReaction: defaultReaction, defaultReactionId: hidden,
            sort: .latestActivity, layout: .list, tagMatching: .some, postSlowmode: 0,
            template: nil)
        store.update { state in
            state.list([forum], in: 1)
            state.channels[id(41)] = thread(41, in: 13, name: "A post")
            state.permissions[id(41)] = [.viewChannel, .sendMessages]
            state.windows[id(41)] = window([41, 50], oldest: true)
            state.show(message(41, in: 41, by: user(2)), message(50, in: 41, by: user(2)))
            state.allow(first, message: 41, in: 41)
            state.allow(reacting(), message: 50, in: 41)
        }
    }

    @Test
    func aPostsFirstMessageHasItsReactionsInTheBar() {
        post()
        store.update { state in
            state.reactions[id(41)] = [reaction("👍", 2), reaction("🎉", 4, me: true)]
            state.reactions[id(50)] = [reaction("👀", 1)]
        }

        let list = list(41)

        #expect(pills(list) == [nil, ["👀 1"]])
        #expect(list.postBar?.reactions.map(\.emoji.name) == ["👍", "🎉"])
        #expect(list.postBar?.reacts == true)
        #expect(list.postBar?.toggles == true)
        #expect(list.postBar?.defaultReaction == nil)
    }

    // A launch opens the list before the cache brings its channel.
    @Test
    func aPostTheStoreLearnsOfLaterHasItsFirstMessagesReactionsInTheBarAlone() {
        post()
        let (forum, post) = (store.channel(id: id(13)), store.channel(id: id(41)))
        store.update { state in
            state.reactions[id(41)] = [reaction("👍", 2)]
            state.channels[id(13)] = nil
            state.channels[id(41)] = nil
        }
        let list = list(41)
        #expect(pills(list) == [["👍 2"], nil])

        store.update { state in
            state.channels[id(13)] = forum
            state.channels[id(41)] = post
        }
        list.apply(EventBatch([.restored]))

        #expect(pills(list) == [nil, nil])
        #expect(list.postBar?.reactions.map(\.emoji.name) == ["👍"])
    }

    @Test
    func theBarFollowsItsMessagesReactions() {
        post()
        let list = list(41)
        #expect(list.postBar?.reactions.isEmpty == true)

        store.update { $0.reactions[id(41)] = [reaction("👍", 1)] }
        list.apply(EventBatch([.messageReactionsChanged(channelId: id(41), messageId: id(41))]))

        #expect(list.postBar?.reactions.map(\.count) == [1])
        #expect(pills(list) == [nil, nil])
    }

    @Test
    func theForumsDefaultReactionIsOfferedWhereTheUserMayReact() {
        post(defaultReaction: .unicode(emoji: "🔥"))
        #expect(list(41).postBar?.defaultReaction == .unicode("🔥"))

        post(defaultReaction: .unicode(emoji: "🔥"), first: reacting(react: false))
        let readOnly = list(41).postBar
        #expect(readOnly?.defaultReaction == nil)
        #expect(readOnly?.reacts == false)
    }

    @Test
    func aBarWithoutItsFirstMessageHasNoReactions() {
        post(defaultReaction: .unicode(emoji: "🔥"))
        store.update { state in
            state.reactions[id(41)] = [reaction("👍", 2)]
            state.windows[id(41)] = window([50], oldest: true)
        }
        let gone = list(41).postBar
        #expect(gone?.reactions.isEmpty == true)
        #expect(gone?.defaultReaction == nil)
    }

    // In the official client the setting takes the rows' pills, not a post's bar.
    @Test
    func aBarKeepsItsReactionsWithTheSettingOff() {
        post(defaultReaction: .unicode(emoji: "🔥"))
        store.update { state in
            state.reactions[id(41)] = [reaction("👍", 2)]
            state.reactions[id(50)] = [reaction("👀", 1)]
            state.displaySettings.renderReactions = false
        }
        let list = list(41)

        #expect(pills(list) == [nil, nil])
        #expect(list.postBar?.reactions.map(\.emoji.name) == ["👍"])
        #expect(list.postBar?.defaultReaction == .unicode("🔥"))
        #expect(list.postBar?.reacts == true)
        #expect(list.postBar?.toggles == true)
    }

    @Test(arguments: [
        StoreEvent.guildEmojisChanged(guildId: id(2)),
        .guildAdded(guildId: id(2)),
        .currentMemberUpdated(guildId: id(2)),
    ])
    func postBarRefreshesWhenHiddenCustomDefaultReactionBecomesUsable(event: StoreEvent) {
        post(defaultReaction: nil, hidden: id(9))
        let list = list(41)
        #expect(list.postBar?.defaultReaction == nil)

        let key = ImageKey.emoji(emojiId: id(9), animated: true)
        store.update { state in
            state.channels[id(13)]?.forum?.defaultReaction = .custom(
                id: id(9), name: "party", animated: true, key: key)
        }
        list.apply(EventBatch([event]))

        #expect(list.postBar?.defaultReaction?.id == id(9))
        #expect(list.postBar?.defaultReaction?.name == "party")
        #expect(list.postBar?.defaultReaction?.animated == true)
    }

    @Test(arguments: [
        StoreEvent.guildEmojisChanged(guildId: id(2)),
        .guildAdded(guildId: id(2)),
        .currentMemberUpdated(guildId: id(2)),
        .guildUpdated(guildId: id(2)),
    ])
    func aPostWithoutACustomDefaultReactionIgnoresOtherServersEmojiAndRoles(event: StoreEvent) {
        for offered in [nil, TagEmoji.unicode(emoji: "🔥")] {
            post(defaultReaction: offered)
            let list = list(41)
            store.log.forget()

            list.apply(EventBatch([event]))

            #expect(!store.log.reads.contains(.channel(id(13))))
        }
    }

    // MARK: The timeline's changes

    func items(_ rows: [MessageListModel.Row]) -> [MessageTimeline.Item] {
        MessageTimeline(rows: rows, calendar: berlin).items
    }

    @Test
    func aRowWhoseReactionsAloneChangedIsntReloaded() {
        let rows = [row(1, at: noon), row(2, at: noon + 60)]
        let reacted = ReactionRow(
            pills: [ReactionPill(reaction("👍", 1))], adds: true, toggles: true)

        let changes = TimelineChanges(
            from: items(rows), to: items([rows[0], rows[1].reacting(reacted)]))

        #expect(changes.reacted == [2])
        #expect(changes.reloaded.isEmpty)
        #expect(!changes.isEmpty)
    }

    @Test
    func aRowThatChangedBesidesItsReactionsIsReloaded() {
        let before = row(2, at: noon)
        let reacted = ReactionRow(
            pills: [ReactionPill(reaction("👍", 1))], adds: true, toggles: true)
        let after = MessageListModel.Row(
            id: before.id, message: before.message, authorName: "Renamed", reactions: reacted)

        let changes = TimelineChanges(from: items([before]), to: items([after]))

        #expect(changes.reloaded == [1])
        #expect(changes.reacted.isEmpty)
    }

    @Test
    func aRowThatMovedUnderTheLineIsReloadedWhateverItsReactions() {
        let rows = [row(1, at: noon), row(2, at: noon + 60)]
        let reacted = ReactionRow(
            pills: [ReactionPill(reaction("👍", 1))], adds: true, toggles: true)
        let old = MessageTimeline(rows: rows, calendar: berlin).items
        let new = MessageTimeline(
            rows: [rows[0], rows[1].reacting(reacted)], calendar: berlin, newMessages: id(2)
        ).items

        let changes = TimelineChanges(from: old, to: new)

        #expect(changes.reacted.isEmpty)
        #expect(changes.reloaded.contains(3))
    }
}
