import Foundation
import Testing

@testable import AkariKit

// Message 100 in channel 11; the user is 1.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class ReactorsTests {
    let store = FakeStore()
    let account: FakeAccount
    let here: ChannelId = id(11)
    let it: MessageId = id(100)
    var refusals = 0

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.show(message(100, in: 11, by: user(2)))
            state.allow(reacting(), message: 100, in: 11)
        }
    }

    func react(_ reactions: Reaction...) {
        store.update { $0.reactions[id(100)] = reactions }
    }

    func people(_ ids: ClosedRange<UInt64>, emoji: String = "👍", kind: ReactionKind = .normal) {
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode(emoji), kind)] = ids.map { user($0, name: "user \($0)") }
        }
    }

    func window(on emoji: String? = nil) -> ReactorsModel {
        let model = ReactorsModel(
            channelId: here, messageId: it,
            emoji: emoji.map { ReactionPill.ID(.unicode($0)) }, userId: id(1), store: store,
            account: account)
        model.refused = { [unowned self] in refusals += 1 }
        return model
    }

    func changed() -> EventBatch {
        EventBatch([.messageReactionsChanged(channelId: here, messageId: it)])
    }

    var calls: [CallLog.Call] { store.log.actions }
    func ids(_ model: ReactorsModel) -> [UInt64] { model.reactors.map(\.id.rawValue) }

    @Test
    func theEmojiAreListedByCountAndTheFirstIsChosen() {
        react(reaction("👍", 1), reaction("🎉", 2, burst: 2), reaction("👀", 3))

        let model = window()

        #expect(model.tabs.map(\.emoji.name) == ["🎉", "👀", "👍"])
        #expect(model.tabs.map(\.count) == [4, 3, 1])
        #expect(model.selected == ReactionPill.ID(.unicode("🎉")))
        #expect(ReactionWords.tab(model.tabs[2]) == "thumbsup 1 reaction")
    }

    @Test
    func theWindowOpensOnTheEmojiItWasAskedFor() {
        react(reaction("👍", 1), reaction("🎉", 2))

        #expect(window(on: "👍").selected == ReactionPill.ID(.unicode("👍")))
        #expect(window(on: "🦊").selected == ReactionPill.ID(.unicode("🎉")))
    }

    @Test
    func openingLoadsTheFirstHundred() async {
        react(reaction("👍", 3))
        people(2...4)
        let model = window()

        await model.open()

        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 100)])
        #expect(ids(model) == [2, 3, 4])
        #expect(!model.hasMore)
        #expect(!model.loading)
    }

    @Test
    func openingAgainKeepsTheListAndAsksNothing() async {
        react(reaction("👍", 250))
        people(2...251)
        let model = window()
        await model.open()
        store.log.forget()

        await model.open()

        #expect(calls.isEmpty)
        #expect(ids(model) == Array(2...101))
    }

    @Test
    func morePagesAreAskedWhileDiscordHasMore() async {
        react(reaction("👍", 250))
        people(2...251)
        let model = window()

        await model.open()
        #expect(model.hasMore)
        await model.loadMore()
        await model.loadMore()
        await model.loadMore()

        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 100),
                .reactors(here, it, "👍", .normal, after: id(101), limit: 100),
                .reactors(here, it, "👍", .normal, after: id(201), limit: 100),
            ])
        #expect(ids(model) == Array(2...251))
        #expect(!model.hasMore)
    }

    @Test
    func superReactionsFollowThePlainOnes() async {
        react(reaction("👍", 2, burst: 2))
        people(2...3)
        people(3...5, kind: .burst)
        let model = window()

        await model.open()
        #expect(model.hasMore)
        await model.loadMore()

        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 100),
                .reactors(here, it, "👍", .burst, after: nil, limit: 100),
            ])
        #expect(ids(model) == [2, 3, 4, 5])
        #expect(model.reactors.map(\.kind) == [.normal, .normal, .burst, .burst])
        #expect(!model.hasMore)
    }

    @Test
    func anEmojiWithSuperReactionsOnlyAsksForThem() async {
        react(reaction("👍", 0, burst: 1))
        people(2...2, kind: .burst)
        let model = window()

        await model.open()

        #expect(calls == [.reactors(here, it, "👍", .burst, after: nil, limit: 100)])
        #expect(ids(model) == [2])
    }

    @Test
    func anotherEmojiLoadsItsOwnUsers() async {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        people(7...7, emoji: "🎉")
        let model = window()
        await model.open()

        await model.select(ReactionPill.ID(.unicode("🎉")))

        #expect(ids(model) == [7])
        #expect(model.selected == ReactionPill.ID(.unicode("🎉")))
    }

    @Test
    func anotherEmojiShowsNoneOfTheFirstOnesUsersWhileItsPageComes() async {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        people(7...7, emoji: "🎉")
        let model = window()
        await model.open()
        account.holdReactors.withLock { $0 = true }

        let chosen = Task { await model.select(ReactionPill.ID(.unicode("🎉"))) }
        await account.reactorReplies.pulled(1)
        #expect(model.reactors.isEmpty)
        #expect(model.loading)
        account.reactorReplies.send(())
        await chosen.value

        #expect(ids(model) == [7])
    }

    @Test
    func choosingTheChosenEmojiAgainAsksNothing() async {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        let model = window()
        await model.open()
        store.log.forget()

        await model.select(ReactionPill.ID(.unicode("👍")))

        #expect(calls.isEmpty)
        #expect(ids(model) == [2, 3])
    }

    @Test
    func anEmojiTheMessageDoesntHaveIsntChosen() async {
        react(reaction("👍", 2))
        people(2...3)
        let model = window()
        await model.open()
        store.log.forget()

        await model.select(ReactionPill.ID(.unicode("🦊")))

        #expect(model.selected == ReactionPill.ID(.unicode("👍")))
        #expect(calls.isEmpty)
        #expect(ids(model) == [2, 3])
    }

    @Test
    func aPageOfAnEmojiTheWindowLeftIsDropped() async {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        people(7...7, emoji: "🎉")
        account.holdReactors.withLock { $0 = true }
        let model = window()
        let first = Task { await model.open() }
        await account.reactorReplies.pulled(1)

        let second = Task { await model.select(ReactionPill.ID(.unicode("🎉"))) }
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())
        account.reactorReplies.send(())
        await first.value
        await second.value

        #expect(ids(model) == [7])
        #expect(!model.loading)
    }

    @Test
    func aFailedPageSaysSoAndIsAskedAgain() async {
        react(reaction("👍", 2))
        people(2...3)
        account.reactorsError.withLock { $0 = .Network(kind: .other) }
        let model = window()

        await model.open()
        #expect(model.failed)
        #expect(model.hasMore)
        #expect(model.reactors.isEmpty)

        account.reactorsError.withLock { $0 = nil }
        await model.loadMore()
        #expect(!model.failed)
        #expect(ids(model) == [2, 3])
    }

    @Test
    func theUsersOwnRowAlwaysHasItsRemoveAndOthersOnlyForModerators() async {
        react(reaction("👍", 2, me: true))
        people(1...2)
        let model = window()
        await model.open()
        #expect(model.reactors.map(\.removable) == [true, false])

        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let moderator = window()
        await moderator.open()
        #expect(moderator.reactors.map(\.removable) == [true, true])
    }

    @Test
    func removableUpdatesWhenPermissionsOrSessionChange() async {
        react(reaction("👍", 2))
        people(2...3)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        #expect(model.reactors.map(\.removable) == [true, true])

        store.update { $0.allow(reacting(remove: false), message: 100, in: 11) }
        model.apply(EventBatch([.currentMemberUpdated(guildId: id(1))]))
        #expect(model.reactors.map(\.removable) == [false, false])

        // Also test READY when permissions change while reactions are unchanged.
        let onReady = window()
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        await onReady.open()
        #expect(onReady.reactors.map(\.removable) == [true, true])

        store.update { $0.allow(reacting(remove: false), message: 100, in: 11) }
        onReady.apply(EventBatch([.ready]))
        #expect(onReady.reactors.map(\.removable) == [false, false])
    }

    @Test
    func ownRowKeepsItsRemoveWithoutToggleReactionAndOthersFollowAChannelChange() async {
        react(reaction("👍", 2, me: true))
        people(1...2)
        store.update { $0.allow(reacting(react: false, toggle: false, remove: false), message: 100, in: 11) }
        let model = window()
        await model.open()
        #expect(model.reactors.map(\.removable) == [true, false])

        store.update { $0.allow(reacting(react: true, toggle: true, remove: true), message: 100, in: 11) }
        model.apply(EventBatch([.channelUpdated(channelId: here, guildId: id(1))]))
        #expect(model.reactors.map(\.removable) == [true, true])
    }

    @Test
    func aRemovedRowGoesAtOnceAndNamesItsKind() async throws {
        react(reaction("👍", 1, burst: 1))
        people(2...2)
        people(3...3, kind: .burst)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        await model.loadMore()
        account.holdReactions.withLock { $0 = true }
        store.log.forget()

        let removal = Task { await model.remove(model.reactors[1]) }
        await account.reactionReplies.pulled(1)
        #expect(ids(model) == [2])
        account.reactionReplies.send(())
        await removal.value

        #expect(ids(model) == [2])
        await model.loadMore()
        #expect(calls == [.removeReaction(here, it, "👍", .burst, id(3))], "nothing asked again")
    }

    @Test
    func aRefusedRemovalPutsTheRowBack() async {
        react(reaction("👍", 2))
        people(2...3)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        account.reactionError.withLock { $0 = .Forbidden }

        await model.remove(model.reactors[0])

        #expect(ids(model) == [2, 3])
        #expect(refusals == 1)
    }

    @Test(arguments: [
        (ReactionError.Blocked, true), (.Forbidden, true), (.TooMany, false), (.UnknownEmoji, false),
        (.RateLimited(retryAfter: nil), false), (.Request(error: .Network(kind: .other)), false),
    ])
    func onlyARefusalWithoutWordsIsFeltWhenARemovalFails(error: ReactionError, felt: Bool) async {
        react(reaction("👍", 2))
        people(2...3)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        account.reactionError.withLock { $0 = error }

        await model.remove(model.reactors[0])

        #expect(ids(model) == [2, 3])
        #expect(refusals == (felt ? 1 : 0))
    }

    @Test
    func aRowThatMayNotBeRemovedAsksNothing() async {
        react(reaction("👍", 1))
        people(2...2)
        let model = window()
        await model.open()
        store.log.forget()

        await model.remove(model.reactors[0])

        #expect(calls.isEmpty)
    }

    @Test
    func aRowsRemoveClickedAgainBeforeTheAnswerAsksNothing() async {
        react(reaction("👍", 2))
        people(2...3)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        let row = model.reactors[0]
        account.holdReactions.withLock { $0 = true }
        store.log.forget()

        let removal = Task { await model.remove(row) }
        await account.reactionReplies.pulled(1)
        account.holdReactions.withLock { $0 = false }
        await model.remove(row)
        account.reactionReplies.send(())
        await removal.value

        #expect(calls == [.removeReaction(here, it, "👍", .normal, id(2))])
        #expect(ids(model) == [3])
    }

    @Test
    func aChangeAsksTheFirstPageAgainAndKeepsTheListMeanwhile() async throws {
        react(reaction("👍", 3))
        people(2...4)
        let model = window()
        await model.open()
        account.holdReactors.withLock { $0 = true }
        people(3...5)
        react(reaction("👍", 3, me: true))

        model.apply(changed())
        await account.reactorReplies.pulled(1)
        #expect(ids(model) == [2, 3, 4])
        account.reactorReplies.send(())

        try await eventually { self.ids(model) == [3, 4, 5] }
        #expect(model.tabs.map(\.mine) == [true])
    }

    // A new first page says nothing of who is past it.
    @Test
    func aRefreshAsksEveryLoadedPageAgain() async throws {
        react(reaction("👍", 250))
        people(2...251)
        let model = window()
        await model.open()
        await model.loadMore()
        #expect(model.reactors.count == 200)
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)]?.removeAll { $0.id == id(150) }
        }
        react(reaction("👍", 249))
        store.log.forget()

        model.apply(changed())

        try await eventually { !self.ids(model).contains(150) }
        #expect(ids(model) == Array(2...149) + Array(151...202))
        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 100),
                .reactors(here, it, "👍", .normal, after: id(101), limit: 100),
            ])
        #expect(model.hasMore)
    }

    @Test
    func aRefreshThatFailsKeepsTheList() async throws {
        react(reaction("👍", 3))
        people(2...4)
        let model = window()
        await model.open()
        account.reactorsError.withLock { $0 = .Network(kind: .other) }
        react(reaction("👍", 2))
        store.log.forget()

        model.apply(changed())

        try await eventually { self.calls.count == 1 && !model.loading }
        #expect(ids(model) == [2, 3, 4])
        #expect(!model.failed)
    }

    // Reaction events name no user: one leaving and one coming leave the count as it was.
    @Test
    func aReactionEventThatLeavesEveryCountAsksAgain() async throws {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        let model = window(on: "👍")
        await model.open()
        people(3...4)

        model.apply(changed())

        try await eventually { self.ids(model) == [3, 4] }
    }

    @Test
    func refreshingAfterRemovingTheLastLoadedReactorFetchesAgain() async throws {
        react(reaction("👍", 1, me: true))
        people(1...1)
        let model = window(on: "👍")
        await model.open()
        #expect(ids(model) == [1])
        #expect(!model.hasMore)

        await model.remove(model.reactors[0])
        #expect(ids(model).isEmpty)
        #expect(!model.hasMore)

        people(4...4)
        react(reaction("👍", 1))
        store.log.forget()
        model.apply(changed())

        for _ in 0..<5 {
            await Task.yield()
        }
        try await eventually { !model.loading }
        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 100)])
        #expect(ids(model) == [4])
        #expect(!model.hasMore)
    }

    @Test
    func aPageAskedForDuringARefreshIsLoadedAfterIt() async throws {
        react(reaction("👍", 150))
        people(2...151)
        let model = window()
        await model.open()
        account.holdReactors.withLock { $0 = true }
        react(reaction("👍", 151))
        people(2...152)

        model.apply(changed())
        await account.reactorReplies.pulled(1)
        await model.loadMore()
        #expect(model.reactors.count == 100)
        account.reactorReplies.send(())
        account.reactorReplies.send(())

        try await eventually { self.ids(model) == Array(2...152) }
        #expect(!model.hasMore)
        #expect(!model.loading)
    }

    // The first page's answer comes after the second asked: a page asked twice would show.
    @Test
    func morePagesAskedForWhileOneLoadsAskNothing() async throws {
        react(reaction("👍", 250))
        people(2...251)
        account.holdReactors.withLock { $0 = true }
        let model = window()
        let first = Task { await model.open() }
        await account.reactorReplies.pulled(1)

        let second = Task { await model.loadMore() }
        account.reactorReplies.send(())
        await first.value
        account.reactorReplies.send(())
        await second.value

        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 100)])
        #expect(ids(model) == Array(2...101))
    }

    @Test
    func aChangeDuringAPageIsAskedAfterIt() async throws {
        react(reaction("👍", 3))
        people(2...4)
        account.holdReactors.withLock { $0 = true }
        let model = window()
        let opening = Task { await model.open() }
        await account.reactorReplies.pulled(1)
        people(3...5)
        react(reaction("👍", 3, me: true))

        model.apply(changed())
        account.reactorReplies.send(())
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())
        await opening.value

        #expect(ids(model) == [3, 4, 5])
    }

    @Test
    func aRefreshOfAnEmojiTheWindowLeftIsDropped() async throws {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        people(7...7, emoji: "🎉")
        let model = window(on: "👍")
        await model.open()
        account.holdReactors.withLock { $0 = true }
        people(2...4)
        react(reaction("👍", 3), reaction("🎉", 1))

        model.apply(changed())
        await account.reactorReplies.pulled(1)
        let chosen = Task { await model.select(ReactionPill.ID(.unicode("🎉"))) }
        await account.reactorReplies.pulled(2)
        account.reactorReplies.send(())
        account.reactorReplies.send(())
        await chosen.value

        #expect(ids(model) == [7])
    }

    @Test
    func aKindWhoseCountWentIsDroppedByTheRefresh() async throws {
        react(reaction("👍", 1, burst: 1))
        people(2...2)
        people(3...3, kind: .burst)
        let model = window()
        await model.open()
        await model.loadMore()
        #expect(ids(model) == [2, 3])
        react(reaction("👍", 1))

        model.apply(changed())

        try await eventually { self.ids(model) == [2] }
    }

    @Test
    func aMessageThatArrivesWholeAgainRereadsTheTabs() {
        react(reaction("👍", 1))
        let model = window()
        react(reaction("👍", 1), reaction("🎉", 2))

        model.apply(EventBatch([.messageUpdated(channelId: here, messageId: it)]))

        #expect(model.tabs.map(\.name) == [":tada:", ":thumbsup:"])
    }

    @Test
    func aPinsChangeRereadsTheTabsAndRefreshesLoadedReactors() async throws {
        react(reaction("👍", 1))
        people(2...2)
        let model = window()
        await model.open()
        #expect(ids(model) == [2])

        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        model.apply(EventBatch([.pinsChanged(channelId: here)]))

        #expect(model.tabs.map(\.name) == [":thumbsup:", ":tada:"])
        try await eventually { self.ids(model) == [2, 3] }
    }

    @Test
    func removingLastReactionOnAnUnwindowedPinnedMessageClosesTheWindow() {
        store.update { state in
            state.messages[id(100)] = nil
            state.pins[here] = pinned([message(100, in: 11, by: user(2))])
        }
        react(reaction("👍", 1))
        let model = window()
        #expect(!model.isEmpty)

        react()
        model.apply(EventBatch([.pinsChanged(channelId: here)]))

        #expect(model.isEmpty)
    }

    @Test
    func sameCountPinsChangeOnAnUnwindowedPinnedMessageRefreshesLoadedReactors() async throws {
        store.update { state in
            state.messages[id(100)] = nil
            state.pins[here] = pinned([message(100, in: 11, by: user(2))])
        }
        react(reaction("👍", 1))
        people(2...2)
        let model = window()
        await model.open()
        #expect(ids(model) == [2])

        people(3...3)
        store.log.forget()
        model.apply(EventBatch([.pinsChanged(channelId: here)]))

        try await eventually { self.ids(model) == [3] }
    }

    @Test
    func aNewSessionRereadsTheTabs() {
        react(reaction("👍", 1))
        let model = window()
        react(reaction("👍", 1), reaction("🎉", 2))

        model.apply(EventBatch([.ready]))

        #expect(model.tabs.map(\.name) == [":tada:", ":thumbsup:"])
    }

    @Test
    func aPageThatShowsNoOneNewGoesOnToTheNext() async {
        react(reaction("👍", 100, burst: 2))
        people(2...101)
        people(200...201, kind: .burst)
        let model = window()
        await model.open()
        #expect(model.hasMore)

        await model.loadMore()

        #expect(ids(model) == Array(2...101) + [200, 201])
        #expect(!model.hasMore)
        #expect(
            calls.suffix(2) == [
                .reactors(here, it, "👍", .normal, after: id(101), limit: 100),
                .reactors(here, it, "👍", .burst, after: nil, limit: 100),
            ])
    }

    @Test
    func aFullPageWithNoOneOnItEndsTheList() async {
        react(reaction("👍", 2))
        people(2...3)
        account.reactorsFull.withLock { $0 = true }
        let model = window()
        await model.open()
        #expect(model.hasMore)
        store.log.forget()

        await model.loadMore()

        #expect(calls == [.reactors(here, it, "👍", .normal, after: id(3), limit: 100)])
        #expect(ids(model) == [2, 3])
        #expect(!model.hasMore)
        #expect(!model.loading)
    }

    // A Discord that answered every `after` with the first page would be asked forever.
    @Test
    func aPageThatEndsOnTheUserItWasAskedAfterEndsTheList() async {
        react(reaction("👍", 150))
        people(2...101)
        let model = window()
        await model.open()
        #expect(model.hasMore)
        account.reactorsIgnoringAfter.withLock { $0 = 1 }
        store.log.forget()

        await model.loadMore()

        #expect(calls == [.reactors(here, it, "👍", .normal, after: id(101), limit: 100)])
        #expect(ids(model) == Array(2...101))
        #expect(!model.hasMore)
        #expect(!model.loading)
    }

    @Test
    func aRefreshStopsAtAPageThatEndsOnTheUserItWasAskedAfter() async throws {
        react(reaction("👍", 150))
        people(2...151)
        let model = window()
        await model.open()
        await model.loadMore()
        account.reactorsIgnoringAfter.withLock { $0 = 1 }
        react(reaction("👍", 151))
        store.log.forget()

        model.apply(changed())

        try await eventually { self.calls.count >= 2 && !model.loading }
        #expect(
            calls == [
                .reactors(here, it, "👍", .normal, after: nil, limit: 100),
                .reactors(here, it, "👍", .normal, after: id(101), limit: 100),
            ])
    }

    // The user's own ✕ changes the store at once: the list is asked again before Discord has
    // removed anything.
    @Test
    func aRefreshAskedBeforeARemovalWasAnsweredNeverBringsTheRowBack() async throws {
        react(reaction("👍", 3, me: true))
        people(1...3)
        let model = window()
        await model.open()
        account.holdReactions.withLock { $0 = true }
        account.holdReactors.withLock { $0 = true }
        store.log.forget()

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        react(reaction("👍", 2))
        model.apply(changed())
        await account.reactorReplies.pulled(1)
        account.reactionReplies.send(())
        await removal.value
        account.reactorReplies.send(())

        await account.reactorReplies.pulled(2)
        #expect(ids(model) == [2, 3], "the list from before the removal, without its row")
        people(2...3)
        account.reactorReplies.send(())
        try await eventually { !model.loading }
        #expect(ids(model) == [2, 3])

        react(reaction("👍", 3, me: true))
        people(1...3)
        account.holdReactors.withLock { $0 = false }
        model.apply(changed())
        try await eventually { self.ids(model) == [1, 2, 3] }
    }

    @Test
    func aRemovedRowStaysOutWhileNoListAskedAfterTheAnswerHasCome() async throws {
        react(reaction("👍", 3, me: true))
        people(1...3)
        let model = window()
        await model.open()
        account.holdReactions.withLock { $0 = true }
        account.holdReactors.withLock { $0 = true }

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        react(reaction("👍", 2))
        model.apply(changed())
        await account.reactorReplies.pulled(1)
        account.reactionReplies.send(())
        await removal.value
        account.reactorReplies.send(())
        await account.reactorReplies.pulled(2)
        account.reactorsError.withLock { $0 = .Network(kind: .other) }
        account.reactorReplies.send(())

        try await eventually { !model.loading }
        #expect(ids(model) == [2, 3])
    }

    @Test
    func aSuccessfulRefreshClearsPriorFailure() async throws {
        react(reaction("👍", 150))
        people(2...151)
        let model = window()
        await model.open()
        #expect(model.reactors.count == 100)
        #expect(!model.failed)

        account.reactorsError.withLock { $0 = .Network(kind: .timeout) }
        await model.loadMore()
        #expect(model.failed)

        account.reactorsError.withLock { $0 = nil }
        react(reaction("👍", 151))
        people(2...152)
        model.apply(changed())
        try await eventually { !model.loading && self.calls.count >= 3 }

        #expect(!model.failed)
    }

    // The user reacted again meanwhile: Discord's list has them.
    @Test
    func aRemovalAnsweredDuringARefreshHidesNothingOnceTheEmojiIsChosenAgain() async throws {
        react(reaction("👍", 3, me: true), reaction("🎉", 1))
        people(1...3)
        people(7...7, emoji: "🎉")
        let model = window(on: "👍")
        await model.open()
        account.holdReactions.withLock { $0 = true }
        account.holdReactors.withLock { $0 = true }

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        model.apply(changed())
        await account.reactorReplies.pulled(1)
        account.reactionReplies.send(())
        await removal.value
        account.holdReactors.withLock { $0 = false }
        await model.select(ReactionPill.ID(.unicode("🎉")))
        account.reactorReplies.send(())
        await model.select(ReactionPill.ID(.unicode("👍")))

        #expect(ids(model) == [1, 2, 3])
    }

    @Test
    func aRemovalHidesItsRowUnderItsEmojiOnly() async throws {
        react(reaction("👍", 2, me: true), reaction("🎉", 2, me: true))
        people(1...2)
        people(1...1, emoji: "🎉")
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("🎉"), .normal)]?.append(user(3, name: "user 3"))
        }
        let model = window(on: "👍")
        await model.open()
        account.holdReactions.withLock { $0 = true }

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        await model.select(ReactionPill.ID(.unicode("🎉")))
        #expect(ids(model) == [1, 3])
        account.reactionReplies.send(())
        await removal.value

        #expect(ids(model) == [1, 3], "another emoji's list")
        await model.select(ReactionPill.ID(.unicode("👍")))
        #expect(ids(model) == [1, 2], "asked after the answer: as Discord has it")
    }

    @Test
    func aRowWhoseRemovalIsOnItsWayStaysOutWhenItsEmojiIsChosenAgain() async {
        react(reaction("👍", 2, me: true), reaction("🎉", 1))
        people(1...2)
        people(7...7, emoji: "🎉")
        let model = window(on: "👍")
        await model.open()
        account.holdReactions.withLock { $0 = true }

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        await model.select(ReactionPill.ID(.unicode("🎉")))
        await model.select(ReactionPill.ID(.unicode("👍")))
        #expect(ids(model) == [2])
        account.reactionReplies.send(())
        await removal.value

        #expect(ids(model) == [2])
    }

    @Test
    func aRemovalTakesOneKindAndLeavesTheUsersOther() async throws {
        react(reaction("👍", 2, burst: 1))
        people(2...3)
        people(2...2, kind: .burst)
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        let model = window()
        await model.open()
        await model.loadMore()
        #expect(ids(model) == [2, 3])
        account.holdReactions.withLock { $0 = true }

        let removal = Task { await model.remove(model.reactors[0]) }
        await account.reactionReplies.pulled(1)
        #expect(ids(model) == [3, 2], "the super reaction is theirs still")
        #expect(model.reactors.map(\.kind) == [.normal, .burst])
        account.reactionReplies.send(())
        await removal.value

        #expect(ids(model) == [3, 2])
        #expect(model.reactors.map(\.kind) == [.normal, .burst])
    }

    // In the official client View Reactions stays with the setting off, and its window ignores it.
    @Test
    func aWindowOpenedWithTheSettingOffListsTheEmoji() {
        react(reaction("👍", 1), reaction("🎉", 2))
        store.update { $0.displaySettings.renderReactions = false }

        #expect(window().tabs.map(\.emoji.name) == ["🎉", "👍"])
    }

    @Test
    func theSettingTurnedOffLeavesTheWindow() {
        react(reaction("👍", 1))
        let model = window()
        store.update { $0.displaySettings.renderReactions = false }

        model.apply(EventBatch([.displaySettingsChanged]))

        #expect(model.tabs.map(\.emoji.name) == ["👍"])
    }

    // A reload after a reconnect may let go of the message for a moment.
    @Test
    func aMessageTheStoreLetGoOfKeepsItsWindow() async throws {
        react(reaction("👍", 2), reaction("🎉", 1))
        people(2...3)
        let model = window()
        await model.open()
        let held = store.messages(channelId: here, ids: [it])
        store.update { state in
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }
        store.log.forget()

        model.apply(EventBatch([.ready]))

        #expect(model.tabs.map(\.emoji.name) == ["👍", "🎉"])
        #expect(ids(model) == [2, 3])
        #expect(calls.isEmpty)

        store.update { state in
            state.messages[id(100)] = held.first
            state.reactions[id(100)] = [reaction("👍", 3)]
        }
        people(2...4)
        model.apply(EventBatch([.messageInserted(channelId: here, messageId: it)]))

        #expect(model.tabs.map(\.count) == [3])
        try await eventually { self.ids(model) == [2, 3, 4] }
    }

    @Test
    func aMessageReturningAfterReconnectWithUnchangedCountRefreshesReactors() async throws {
        react(reaction("👍", 1))
        people(2...2)
        let model = window()
        await model.open()
        #expect(ids(model) == [2])
        let held = store.messages(channelId: here, ids: [it])
        store.update { state in
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }
        store.log.forget()

        model.apply(EventBatch([.ready]))
        #expect(calls.isEmpty)
        #expect(ids(model) == [2])

        store.update { state in
            state.messages[id(100)] = held.first
            state.reactions[id(100)] = [reaction("👍", 1)]
        }
        people(3...3)
        model.apply(EventBatch([.messagesLoaded(channelId: here, first: it, last: it)]))

        try await eventually { self.ids(model) == [3] }
    }

    @Test
    func aDeletedMessageEmptiesTheWindow() {
        react(reaction("👍", 2))
        let model = window()
        store.update { state in
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        model.apply(EventBatch([.messageDeleted(channelId: here, messageId: it)]))

        #expect(model.isEmpty)
    }

    @Test
    func anUnchangedEmojiAsksNothingWhenAnotherChanges() async {
        react(reaction("👍", 1), reaction("🎉", 5))
        people(2...2)
        let model = window(on: "👍")
        await model.open()
        store.log.forget()
        react(reaction("👍", 1), reaction("🎉", 2))

        model.apply(changed())
        #expect(model.tabs.map(\.count) == [2, 1])
        // A refresh the change had begun would be asked before this returns.
        people(7...8, emoji: "🎉")
        await model.select(ReactionPill.ID(.unicode("🎉")))

        #expect(calls == [.reactors(here, it, "🎉", .normal, after: nil, limit: 100)])
    }

    @Test
    func whenTheChosenEmojiLeavesTheFirstOneIsChosen() async throws {
        react(reaction("👍", 1), reaction("🎉", 5))
        people(2...2)
        people(7...8, emoji: "🎉")
        let model = window(on: "👍")
        await model.open()
        react(reaction("🎉", 5))

        model.apply(changed())

        #expect(model.selected == ReactionPill.ID(.unicode("🎉")))
        #expect(model.hasMore, "its users are still to come")
        try await eventually { self.ids(model) == [7, 8] }
    }

    @Test
    func theWindowIsEmptyOnceTheMessageHasNoReactions() {
        react(reaction("👍", 1))
        let model = window()
        #expect(!model.isEmpty)
        store.update { $0.reactions[id(100)] = [] }

        model.apply(changed())

        #expect(model.isEmpty)
        #expect(model.reactors.isEmpty)
    }

    @Test
    func eventsForOtherMessagesReadNothing() {
        react(reaction("👍", 1))
        let model = window()
        store.log.forget()

        model.apply(EventBatch([.messageReactionsChanged(channelId: here, messageId: id(7))]))

        #expect(store.reads.isEmpty)
        _ = model
    }

    @Test
    func aRefreshFetchesNewlyAppearedNormalReactorsForABurstOnlyEmoji() async throws {
        react(reaction("👍", 0, burst: 1))
        people(5...5, kind: .burst)
        let model = window()
        await model.open()
        #expect(ids(model) == [5])
        #expect(model.reactors.map(\.kind) == [.burst])

        react(reaction("👍", 1, burst: 1))
        people(2...2, kind: .normal)
        store.log.forget()
        model.apply(changed())

        try await eventually { !model.loading && self.ids(model) == [2, 5] }
        #expect(model.reactors.map(\.kind) == [.normal, .burst])
    }

    @Test
    func applyEmptiesItselfOnChannelRemovalServerRemovalReadyDeletionAndLostAccess() async {
        // Channel removal closes without fetching.
        react(reaction("👍", 2))
        let byChannel = window()
        store.log.forget()
        byChannel.apply(EventBatch([.channelRemoved(channelId: here, guildId: id(1))]))
        await Task.yield()
        #expect(byChannel.isEmpty)
        #expect(calls.isEmpty)

        // Server removal closes without fetching.
        let byGuild = window()
        store.log.forget()
        byGuild.apply(EventBatch([.guildRemoved(guildId: id(1))]))
        await Task.yield()
        #expect(byGuild.isEmpty)
        #expect(calls.isEmpty)

        // Live access loss closes without fetching.
        let byAccess = window()
        store.update { $0.permissions[here] = [] }
        store.log.forget()
        byAccess.apply(EventBatch([.channelUpdated(channelId: here, guildId: id(1))]))
        await Task.yield()
        #expect(byAccess.isEmpty)
        #expect(calls.isEmpty)

        // Offline channel deletion on READY closes without fetching.
        store.update { $0.permissions[here] = [.viewChannel] }
        let byReady = window()
        store.update { $0.channels[here] = nil }
        store.log.forget()
        byReady.apply(EventBatch([.ready]))
        await Task.yield()
        #expect(byReady.isEmpty)
        #expect(calls.isEmpty)
    }

    @Test
    func aRefreshFetchesNewlyAppearedBurstReactorsOnceNormalIsExhausted() async throws {
        react(reaction("👍", 1))
        people(2...2, kind: .normal)
        let model = window()
        await model.open()
        #expect(ids(model) == [2])
        #expect(!model.hasMore)

        react(reaction("👍", 1, burst: 1))
        people(5...5, kind: .burst)
        store.log.forget()
        model.apply(changed())

        try await eventually { !model.loading && self.ids(model) == [2, 5] }
        #expect(model.reactors.map(\.kind) == [.normal, .burst])
    }

    @Test
    func aRefreshSkipsNewlyAppearedBurstReactorsWhileNormalHasMorePages() async throws {
        react(reaction("👍", 200))
        people(2...101, kind: .normal)
        let model = window()
        await model.open()
        #expect(model.hasMore)

        react(reaction("👍", 200, burst: 1))
        people(500...500, kind: .burst)
        store.log.forget()
        model.apply(changed())

        try await eventually { !model.loading && !self.calls.isEmpty }
        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 100)])
    }

    @Test
    func intraPageDuplicatesDoNotInflateRefreshTargetAndRemovedUserCanReappear() async throws {
        react(reaction("👍", 3))
        store.update { $0.allow(reacting(remove: true), message: 100, in: 11) }
        account.reactorsFull.withLock { $0 = true }
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [
                user(2, name: "user 2"), user(2, name: "user 2"), user(3, name: "user 3"),
            ]
        }
        let model = window()
        await model.open()
        #expect(ids(model) == [2, 3])

        // Refresh returns the two unique users with hasMore=true; deduped paging target is 2,
        // so refresh must stop after a single page instead of chasing a ghost third user.
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [
                user(2, name: "user 2"), user(3, name: "user 3"),
            ]
        }
        store.log.forget()
        model.apply(changed())
        try await eventually { !model.loading && !self.calls.isEmpty }
        #expect(calls == [.reactors(here, it, "👍", .normal, after: nil, limit: 100)])

        // Removing a user drops them from the paging set so a later page can include them again.
        let removed = try #require(model.reactors.first { $0.id == id(2) })
        await model.remove(removed)
        #expect(ids(model) == [3])

        account.reactorsIgnoringAfter.withLock { $0 = 1 }
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [
                user(2, name: "user 2"), user(4, name: "user 4"),
            ]
        }
        await model.loadMore()
        #expect(ids(model) == [3, 2, 4])
    }
}

@MainActor @Suite(.timeLimit(.minutes(1)))
final class SessionReactionsTests {
    let store = FakeStore()
    let account: FakeAccount
    let session: SessionModel

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.show(message(100, in: 11, by: user(2)))
            state.windows[id(11)] = window([100])
            state.allow(reacting(remove: true), message: 100, in: 11)
            state.reactions[id(100)] = [reaction("👍", 2)]
        }
        session = SessionModel(userId: id(1), account: account) { _ in }
        session.start()
        session.open(.guild(id(1)))
        session.open(channel: id(11))
    }

    func row() throws -> MessageListModel.Row {
        try #require(session.messages?.rows.first)
    }

    @Test
    func viewReactionsOpensTheWindowAndClosingEndsIt() throws {
        let list = try #require(session.messages)

        session.messageActions(for: list) { _ in }.perform(.viewReactions, on: try row())
        #expect(session.reactors?.messageId == id(100))

        session.closeReactors()
        #expect(session.reactors == nil)
        session.close()
    }

    // The window raises no alert of its own, so nothing closes it before one: a refused removal
    // puts the row back, with the sound for a refusal without words.
    @Test(arguments: [
        (ReactionError.TooMany, false), (.Blocked, true), (.Forbidden, true), (.UnknownEmoji, false),
        (.RateLimited(retryAfter: nil), false), (.Request(error: .Network(kind: .other)), false),
    ])
    func aRefusedRemovalInTheWindowRaisesNoAlertAndLeavesItOpen(error: ReactionError, felt: Bool) async throws {
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [user(2, name: "Ray"), user(3, name: "Bo")]
        }
        session.viewReactions(of: try row())
        let window = try #require(session.reactors)
        await window.open()
        account.reactionError.withLock { $0 = error }

        await window.remove(window.reactors[0])

        #expect(window.reactors.map(\.id) == [id(2), id(3)])
        #expect(session.messageActionFailure == nil)
        #expect(session.reactors === window)
        #expect(session.refusedReactions == (felt ? 1 : 0))
        session.close()
    }

    @Test
    func theWindowClosesItselfWhenTheLastReactionGoes() throws {
        session.viewReactions(of: try row())
        store.update { $0.reactions[id(100)] = [] }

        session.apply(EventBatch([.messageReactionsChanged(channelId: id(11), messageId: id(100))]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowStaysOverAReconnect() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.ready]))
        #expect(session.reactors?.tabs.map(\.count) == [2])

        session.apply(EventBatch([.messageDeleted(channelId: id(11), messageId: id(100))]))
        #expect(session.reactors == nil)
        session.close()
    }

    // The core drops a removed channel's messages without a window event.
    @Test
    func theWindowClosesWhenItsChannelIsDeleted() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.channelLists[id(1)] = []
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.channelRemoved(channelId: id(11), guildId: id(1))]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowClosesWhenItsServerIsLeft() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.guildIds = []
            state.guilds[id(1)] = nil
            state.channelLists[id(1)] = nil
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.guildRemoved(guildId: id(1))]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowClosesWhenItsServerIsLeftWhileOfflineBeforeReady() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.guildIds = []
            state.guilds[id(1)] = nil
            state.channelLists[id(1)] = nil
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.ready]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowClosesWhenItsChannelIsDeletedWhileOfflineBeforeReady() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.channelLists[id(1)] = []
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.ready]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowStaysWhileItsServerIsDown() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.guildIds = []
            state.guilds[id(1)] = nil
            state.unavailableGuildIds = [id(1)]
            state.channelLists[id(1)] = nil
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }

        session.apply(EventBatch([.guildUnavailable(guildId: id(1))]))

        #expect(session.reactors?.tabs.map(\.count) == [2])
        session.close()
    }

    // The official client draws a thread's starter row without reactions: the core reads none
    // for the row's own IDs, whatever the message it shows has.
    @Test
    func aStarterRowOpensNoWindow() {
        let starter = MessageListModel.Row(
            id: id(31), message: message(31, in: 31, kind: .threadStarterMessage),
            starter: .loaded(message(100, in: 11)))

        session.viewReactions(of: starter)

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func aMessageWithoutReactionsOpensNoWindow() {
        session.viewReactions(channelId: id(11), messageId: id(101))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theQuestionIsAnsweredOnceAndYesRemoves() async throws {
        let list = try #require(session.messages)
        let model = session.messageActions(for: list) { _ in }

        let pill = try #require(try row().reactions?.pills.first)

        model.perform(.removeAllReactions, on: try row())
        #expect(session.messageConfirmation?.title == "Remove All Reactions")
        #expect(session.messageConfirmation?.destructive == true)
        session.answerMessageConfirmation(false)
        #expect(session.messageConfirmation == nil)

        // A removal "No" had begun would be asked before this one.
        model.removeReactions(of: pill, on: try row(), shift: false)
        #expect(session.messageConfirmation?.title == "Remove Reactions for Emoji")
        session.answerMessageConfirmation(true)
        try await eventually { self.removals.contains(.removeReactions(id(11), id(100), "👍")) }
        #expect(removals == [.removeReactions(id(11), id(100), "👍")])
        #expect(session.messageConfirmation == nil)
        session.close()
    }

    var removals: [CallLog.Call] {
        store.log.actions.filter { if case .removeReactions = $0 { true } else { false } }
    }

    @Test
    func aRefusedReactionAlertsOrIsCounted() async throws {
        let list = try #require(session.messages)
        account.reactionError.withLock { $0 = .TooMany }
        await list.reactions.toggle(.unicode("💯"), on: try row(), from: .hoverBar)
        #expect(session.messageActionFailure?.title == "We appreciate the enthusiasm, but...")

        account.reactionError.withLock { $0 = .Blocked }
        await list.reactions.toggle(.unicode("💯"), on: try row(), from: .hoverBar)
        #expect(session.refusedReactions == 1)
        session.close()
    }

    @Test
    func theWindowClosesWhenViewChannelIsLostLive() throws {
        session.viewReactions(of: try row())
        store.update { state in
            state.permissions[id(11)] = []
        }

        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func theWindowClosesWhenThreadParentLosesViewChannelOnReadyWithoutRefreshing() async throws {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 11, guild: 1)
            state.windows[id(31)] = window([200])
            state.show(message(200, in: 31, by: user(2)))
            state.reactions[id(200)] = [reaction("👍", 2)]
            state.permissions[id(11)] = [.viewChannel]
            state.permissions[id(31)] = [.viewChannel]
        }
        session.viewReactions(channelId: id(31), messageId: id(200))
        #expect(session.reactors != nil)
        let askedBefore = store.log.actions.count

        store.update { state in
            state.channels[id(31)] = nil
            state.permissions[id(31)] = nil
            state.permissions[id(11)] = []
        }
        session.apply(EventBatch([.ready]))
        await Task.yield()

        #expect(session.reactors == nil)
        let askedAfter = store.log.actions.dropFirst(askedBefore).filter {
            if case .reactors = $0 { true } else { false }
        }
        #expect(askedAfter.isEmpty)
        session.close()
    }

    @Test
    func theWindowClosesWhenUnjoinedThreadParentIsDeletedLive() throws {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 11, guild: 1)
            state.windows[id(31)] = window([200])
            state.show(message(200, in: 31, by: user(2)))
            state.reactions[id(200)] = [reaction("👍", 2)]
        }
        session.viewReactions(channelId: id(31), messageId: id(200))
        #expect(session.reactors != nil)

        session.apply(EventBatch([.channelRemoved(channelId: id(11), guildId: id(1))]))

        #expect(session.reactors == nil)
        session.close()
    }

    @Test
    func coldLaunchHydratesChannelMetadataForLivePermissionsAndClosing() async throws {
        // Channel metadata is absent when the window opens (cold launch before READY/Restored).
        store.update { state in
            state.channels[id(11)] = nil
            state.permissions[id(11)] = nil
            state.allow(reacting(remove: false), message: 100, in: 11)
        }
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [user(2, name: "Ray")]
        }
        let model = ReactorsModel(
            channelId: id(11), messageId: id(100), userId: id(1), store: store, account: account)
        await model.open()
        #expect(model.reactors.map(\.removable) == [false])

        // Channel arrives on READY/Restored; live member permission update then grants removeReactions.
        store.update { state in
            state.channels[id(11)] = channel(11, guild: 1)
            state.permissions[id(11)] = [.viewChannel]
        }
        model.apply(EventBatch([.restored]))
        #expect(!model.isEmpty)

        store.update { state in
            state.allow(reacting(remove: true), message: 100, in: 11)
        }
        model.apply(EventBatch([.currentMemberUpdated(guildId: id(1))]))
        #expect(model.reactors.map(\.removable) == [true])

        // Losing viewChannel closes the hydrated window.
        store.update { state in
            state.permissions[id(11)] = []
        }
        model.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))
        #expect(model.isEmpty)
        session.close()
    }

    @Test
    func unwindowedForumPostFirstMessageFollowsPostPreviewChangedAndClosesWhenEmptyOrDeleted() async throws {
        let post: ChannelId = id(41)
        let first: MessageId = id(41)
        let starter = message(41, in: 41, by: user(2))
        store.update { state in
            state.channels[post] = thread(41, in: 11, guild: 1)
            state.postPreviews[post] = .loaded(message: starter)
            state.reactions[first] = [reaction("👍", 2)]
        }
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [user(2, name: "Ray"), user(3, name: "Kai")]
        }
        let model = ReactorsModel(
            channelId: post, messageId: first, userId: id(1), store: store, account: account)
        await model.open()
        #expect(model.tabs.map(\.count) == [2])

        // 1. Live count change arriving only via postPreviewChanged updates tabs.
        store.update { $0.reactions[first] = [reaction("👍", 3)] }
        model.apply(EventBatch([.postPreviewChanged(postId: post)]))
        #expect(model.tabs.map(\.count) == [3])

        // 2. Same-count add+remove via postPreviewChanged still refreshes the reactors list.
        let asksBefore = store.log.actions.count
        model.apply(EventBatch([.postPreviewChanged(postId: post)]))
        try await eventually {
            store.log.actions.dropFirst(asksBefore).contains {
                if case .reactors = $0 { true } else { false }
            }
        }

        // 3. Last reaction removed with .loaded preview (still unwindowed) empties and closes.
        store.update { $0.reactions[first] = [] }
        model.apply(EventBatch([.postPreviewChanged(postId: post)]))
        #expect(model.isEmpty)

        // 4. First message deleted (.deleted preview, unwindowed) empties and closes.
        store.update {
            $0.postPreviews[post] = .loaded(message: starter)
            $0.reactions[first] = [reaction("👍", 1)]
        }
        let deletedModel = ReactorsModel(
            channelId: post, messageId: first, userId: id(1), store: store, account: account)
        #expect(!deletedModel.isEmpty)
        store.update {
            $0.postPreviews[post] = .deleted
            $0.reactions[first] = []
        }
        deletedModel.apply(EventBatch([.postPreviewChanged(postId: post)]))
        #expect(deletedModel.isEmpty)
        session.close()
    }

    @Test
    func theWindowClosesWhenChannelOrThreadParentWasDeletedDuringGuildOutage() throws {
        // 1. Plain channel deleted during outage closes on GuildAdded recovery.
        session.viewReactions(of: try row())
        store.update { state in
            state.guildIds = []
            state.guilds[id(1)] = nil
            state.unavailableGuildIds = [id(1)]
            state.channelLists[id(1)] = nil
            state.channels[id(11)] = nil
            state.windows[id(11)] = nil
            state.messages[id(100)] = nil
            state.reactions[id(100)] = nil
        }
        session.apply(EventBatch([.guildUnavailable(guildId: id(1))]))
        #expect(session.reactors != nil)

        store.update { state in
            state.unavailableGuildIds = []
            state.add(guild(1))
            // Channel 11 is absent from the recovered guild.
        }
        session.apply(EventBatch([.guildAdded(guildId: id(1))]))
        #expect(session.reactors == nil)

        // 2. Thread stays open on recovery when its parent survives (e.g. archived/unjoined thread),
        //    and closes when its parent was deleted during the outage.
        store.update { state in
            state.list([channel(11)], in: 1)
            state.channels[id(31)] = thread(31, in: 11, guild: 1)
            state.windows[id(31)] = window([200])
            state.show(message(200, in: 31, by: user(2)))
            state.reactions[id(200)] = [reaction("👍", 2)]
        }
        let threadModel = ReactorsModel(
            channelId: id(31), messageId: id(200), userId: id(1), store: store, account: account)
        store.update { state in
            state.channels[id(31)] = nil
            state.windows[id(31)] = nil
            state.messages[id(200)] = nil
            state.reactions[id(200)] = nil
        }
        threadModel.apply(EventBatch([.guildAdded(guildId: id(1))]))
        #expect(!threadModel.isEmpty, "archived thread whose parent survived stays open")

        store.update { state in
            state.channels[id(11)] = nil
        }
        threadModel.apply(EventBatch([.guildAdded(guildId: id(1))]))
        #expect(threadModel.isEmpty, "thread whose parent disappeared during outage closes")
        session.close()
    }

    @Test
    func closingOrReplacingReactorsRetiresInFlightWorkAndSessionCloseClearsReactors() async throws {
        account.reactorLists.withLock {
            $0[FakeAccount.reactorsKey(.unicode("👍"), .normal)] = [user(2, name: "Ray")]
        }
        session.viewReactions(of: try row())
        let model = try #require(session.reactors)
        await model.open()
        let reactor = try #require(model.reactors.first)

        // 1. An in-flight removal that gets Forbidden after `closeReactors()` must not bump `refusedReactions`.
        account.holdReactions.withLock { $0 = true }
        let removing = Task { await model.remove(reactor) }
        while !store.log.actions.contains(where: { if case .removeReaction = $0 { true } else { false } }) {
            await Task.yield()
        }
        session.closeReactors()
        account.reactionError.withLock { $0 = .Forbidden }
        account.reactionReplies.send(())
        await removing.value
        #expect(session.refusedReactions == 0)

        // 2. Subsequent calls on a retired model do no network work.
        let before = store.log.actions.count
        await model.open()
        await model.loadMore()
        #expect(store.log.actions.count == before)

        // 3. `session.close()` clears `session.reactors`, and `viewReactions` after close is a no-op.
        session.viewReactions(of: try row())
        #expect(session.reactors != nil)
        session.close()
        #expect(session.reactors == nil)
        session.viewReactions(of: try row())
        #expect(session.reactors == nil)
    }

    @Test
    func ageGateBlocksOpeningAndClosesOpenReactorsWindow() throws {
        // 1. Opening directly on an age-gated channel is blocked.
        store.update { $0.ageGates[id(11)] = .ask(server: false) }
        session.viewReactions(of: try row())
        #expect(session.reactors == nil)

        // 2. Direct ReactorsModel init on an age-gated channel is also empty.
        let blocked = ReactorsModel(
            channelId: id(11), messageId: id(100), userId: id(1), store: store, account: account)
        #expect(blocked.isEmpty)

        // 3. Opening while open succeeds, then live age-gate activation closes it.
        store.update { $0.ageGates[id(11)] = .open }
        session.viewReactions(of: try row())
        #expect(session.reactors != nil)

        store.update { $0.ageGates[id(11)] = .tooYoung(server: false) }
        session.apply(EventBatch([.ageGateChanged(guildId: id(1))]))
        #expect(session.reactors == nil)

        // 4. Thread reactors window closes when its parent channel becomes age-gated.
        store.update { state in
            state.ageGates[id(11)] = .open
            state.channels[id(31)] = thread(31, in: 11, guild: 1)
            state.windows[id(31)] = window([200])
            state.show(message(200, in: 31, by: user(2)))
            state.reactions[id(200)] = [reaction("👍", 2)]
        }
        session.viewReactions(channelId: id(31), messageId: id(200))
        #expect(session.reactors != nil)

        store.update { $0.ageGates[id(11)] = .ask(server: false) }
        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))
        #expect(session.reactors == nil)

        // 5. Opening on a thread whose parent is already age-gated is blocked.
        session.viewReactions(channelId: id(31), messageId: id(200))
        #expect(session.reactors == nil)
        session.close()
    }
}
