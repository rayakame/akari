import AkariFFI
import Foundation
import Testing

@testable import AkariKit

let inboxRay = user(2, name: "Ray")
let inboxGroupIcon = ImageKey.groupIcon(channelId: id(22), hash: "abc")

// Guild 1 "Akari Lab": #general (11) in the category "Text Channels" (5) with messages 1 and 2
// loaded, #random (12) without one, the thread "bugs" (31) under #general. Guild 2 "Elsewhere":
// #news (41). The DM 20 with Ray, the group DM "trio" (22) with Ray and Sam.
func stageInbox(_ store: FakeStore) {
    store.update { state in
        state.connection = .online
        state.currentUser = user(1, name: "me")
        state.add(guild(1, name: "Akari Lab"), guild(2, name: "Elsewhere"))
        state.list(
            [
                channel(5, kind: .guildCategory, name: "Text Channels"),
                channel(11, name: "general", parent: 5), channel(12, name: "random"),
                thread(31, in: 11, name: "bugs"),
            ], in: 1)
        state.list([channel(41, guild: 2, name: "news")], in: 2)
        var trio = group(22, name: "trio", with: [2, 3])
        trio.icon = inboxGroupIcon
        state.talk(dm(20, with: 2), trio, with: inboxRay, user(3, name: "Sam"))
        state.windows[id(11)] = window([1, 2])
        state.show(message(1, in: 11), message(2, in: 11))
    }
}

@MainActor @Suite(.timeLimit(.minutes(1)))
final class InboxModelTests {
    let store = FakeStore()
    let account: FakeAccount
    let defaults = MemoryDefaults()
    let memory: AccountMemory
    let ray = inboxRay
    let groupIcon = inboxGroupIcon
    var jumps: [Jump] = []

    struct Jump: Equatable {
        let message: MessageId
        let channel: ChannelId
        let shift: Bool
    }

    init() {
        account = FakeAccount(store: store)
        memory = AccountMemory(defaults: defaults)
        stageInbox(store)
    }

    func mention(_ raw: UInt64, in channel: UInt64 = 11) -> Message {
        message(raw, in: channel, by: ray)
    }

    func mentions(_ raws: [UInt64], in channel: UInt64 = 11, more: Bool = false, state: MentionsState = .loaded)
        -> MentionsPage
    {
        mentioned(raws.map { mention($0, in: channel) }, more: more, state: state)
    }

    // The model in guild 1 (`nil`: at home), as the session makes it; jumps go to `jumps`.
    func model(in guild: UInt64? = 1) -> InboxModel {
        InboxModel(userId: id(1), guildId: guild.map(id), store: store, account: account, memory: memory) {
            [weak self] message, channel, shift in
            self?.jumps.append(Jump(message: message, channel: channel, shift: shift))
        }
    }

    func opened(in guild: UInt64? = 1) async -> InboxModel {
        let inbox = model(in: guild)
        await inbox.open()
        return inbox
    }

    func shown(_ inbox: InboxModel) -> [UInt64] {
        inbox.rows.map(\.id.rawValue)
    }

    func count(_ call: CallLog.Call) -> Int {
        store.log.calls.filter { $0 == call }.count
    }

    // What the inbox asked the core, in order.
    var inboxCalls: [CallLog.Call] {
        store.log.actions.filter { call in
            switch call {
            case .setInboxOpen, .setMentionsFilter, .loadMentions, .loadMoreMentions, .removeMention: true
            default: false
            }
        }
    }

    // MARK: Loading

    @Test
    func openingAsksForTheFirstPageWithTheSpinnerMeanwhile() async throws {
        account.holdMentionLoads.withLock { $0 = true }
        account.mentionsAfterLoad.withLock { $0 = mentioned([self.mention(103), self.mention(102, in: 12)]) }
        let inbox = model()
        #expect(inboxCalls.isEmpty, "the view opens it as it shows")

        let opening = Task { await inbox.open() }
        try await eventually { self.store.log.calls.contains(.loadMentions) }
        // The core says so as the page is asked for.
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(inbox.phase == .loading)
        #expect(!inbox.loadingMore, "the first page's spinner, not the one under the rows")
        #expect(inbox.rows.isEmpty)
        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions], "open before the page")
        account.holdMentionLoads.withLock { $0 = false }
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(inbox.phase == .list)
        #expect(shown(inbox) == [103, 102])
        #expect(count(.loadMentions) == 1)
        inbox.close()
    }

    @Test
    func anEmptyInboxSaysSoInTheOfficialWords() async throws {
        account.mentionsAfterLoad.withLock { $0 = mentioned([]) }
        let inbox = await opened()

        #expect(inbox.phase == .empty)
        #expect(InboxModel.emptyTitle == "You made it through everything!")
        #expect(InboxModel.protipLabel == "Protip:")
        #expect(InboxModel.protip == "Whenever someone mentions you it will be saved here for 7 days.")
        inbox.close()
    }

    // Akari: the official client shows a failed first page as its spinner.
    @Test
    func aFailedFirstPageIsntAnEmptyInboxAndTriesAgain() async throws {
        account.mentionLoadError.withLock { $0 = .Network(kind: .connect) }
        let inbox = await opened()

        #expect(inbox.phase == .failed)
        #expect(InboxModel.failedText == "Akari couldn't load your mentions.")

        account.mentionLoadError.withLock { $0 = nil }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([103]) }
        await inbox.retry()

        #expect(count(.loadMentions) == 2)
        #expect(inbox.phase == .list)
        #expect(shown(inbox) == [103])
        inbox.close()
    }

    @Test
    func theEndOfTheListAndTheButtonLoadTheNextPage() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        account.holdMentionLoads.withLock { $0 = true }
        let inbox = await opened()
        #expect(inbox.hasMore && inbox.offersMore)

        account.mentionsAfterMore.withLock { $0 = self.mentions([125, 124, 123], more: true) }
        let paging = Task { await inbox.reachedEnd() }
        try await eventually { self.store.log.calls.contains(.loadMoreMentions) }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(inbox.loadingMore && !inbox.offersMore)
        await inbox.reachedEnd()
        account.mentionLoadReplies.send(())
        await paging.value
        #expect(count(.loadMoreMentions) == 1, "one at a time")
        #expect(shown(inbox) == [125, 124, 123])

        account.mentionsAfterMore.withLock { $0 = self.mentions([125, 124, 123, 122]) }
        let button = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 2 }
        account.mentionLoadReplies.send(())
        await button.value

        #expect(shown(inbox) == [125, 124, 123, 122])
        #expect(!inbox.hasMore && !inbox.loadingMore && !inbox.offersMore)
        await inbox.reachedEnd()
        #expect(count(.loadMoreMentions) == 2, "nothing more")
        inbox.close()
    }

    // The core's batch can bring the page before its call returns, and a click then would ask nothing.
    @Test
    func theButtonShowsOnlyOnceTheNextPagesCallReturned() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdMentionLoads.withLock { $0 = true }
        let paging = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 1 }

        store.update { $0.mentions = self.mentions([125, 124, 123], more: true) }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(shown(inbox) == [125, 124, 123])
        #expect(inbox.loadingMore && !inbox.offersMore)
        account.mentionLoadReplies.send(())
        await paging.value
        #expect(!inbox.loadingMore && inbox.offersMore)

        account.holdMentionLoads.withLock { $0 = false }
        account.mentionsAfterMore.withLock { $0 = self.mentions([125, 124, 123, 122]) }
        await inbox.loadMore()

        #expect(count(.loadMoreMentions) == 2)
        #expect(shown(inbox) == [125, 124, 123, 122])
        inbox.close()
    }

    // An earlier session's cards: their first page is on its way from the start, until its call returned.
    @Test
    func cardsWaitingForTheirFirstPageShowTheSpinnerUntilItsCallReturned() async throws {
        store.update { $0.mentions = self.mentions([103], more: true, state: .notLoaded) }
        account.holdMentionLoads.withLock { $0 = true }
        let inbox = model()
        #expect(inbox.loadingMore && !inbox.offersMore)

        let opening = Task { await inbox.open() }
        try await eventually { self.count(.loadMentions) == 1 }
        store.update { $0.mentions = self.mentions([104, 103], more: true) }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(shown(inbox) == [104, 103])
        #expect(inbox.loadingMore && !inbox.offersMore)
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(!inbox.loadingMore && inbox.offersMore)
        inbox.close()
    }

    // Every card ✓'d: Try Again asks for the next page, which it can't while the failed one's call is out.
    @Test
    func aFailedLaterPageWithoutCardsOffersTryAgainOnlyOnceItsCallReturned() async throws {
        store.update { $0.mentions = self.mentions([], more: true) }
        let inbox = await opened()
        #expect(inbox.phase == .list && inbox.offersMore)
        account.holdMentionLoads.withLock { $0 = true }
        account.mentionLoadError.withLock { $0 = .Network(kind: .connect) }
        let paging = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 1 }

        store.update { $0.mentions.state = .failed }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(inbox.phase == .loading)
        account.mentionLoadReplies.send(())
        await paging.value
        #expect(inbox.phase == .failed)

        account.holdMentionLoads.withLock { $0 = false }
        account.mentionLoadError.withLock { $0 = nil }
        account.mentionsAfterMore.withLock { $0 = self.mentions([123]) }
        await inbox.retry()

        #expect(count(.loadMoreMentions) == 2)
        #expect(shown(inbox) == [123])
        inbox.close()
    }

    // Opening over a loaded list asks the core for nothing, but the call is out a moment while Load
    // more shows; its click or the list's end then is asked for once the call returned, as nothing
    // changed for the view to report again.
    @Test(arguments: [false, true])
    func theNextPageAskedForWhileTheFirstPagesCallIsOutIsAskedOnceItReturned(click: Bool) async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdUnaskedMentionLoads.withLock { $0 = true }
        let opening = Task { await inbox.open() }
        try await eventually { self.count(.loadMentions) == 2 }
        #expect(inbox.offersMore)

        if click {
            await inbox.loadMore()
        } else {
            await inbox.reachedEnd()
        }
        #expect(count(.loadMoreMentions) == 0)
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(count(.loadMoreMentions) == 1)
        inbox.close()
    }

    // Cards that changed meanwhile are the view's to measure again.
    @Test
    func theListsEndReportedBeforeTheCardsChangedAsksNothingOnceTheCallReturned() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdUnaskedMentionLoads.withLock { $0 = true }
        let opening = Task { await inbox.open() }
        try await eventually { self.count(.loadMentions) == 2 }
        await inbox.reachedEnd()

        store.update { $0.mentions = self.mentions([126, 125, 124], more: true) }
        inbox.apply(EventBatch([.mentionsChanged]))
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(shown(inbox) == [126, 125, 124])
        #expect(count(.loadMoreMentions) == 0)
        inbox.close()
    }

    // The view can report the end before the popout's opening reached the core.
    @Test
    func pagingBeforeOpeningAsksNothing() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = model()

        await inbox.reachedEnd()
        await inbox.loadMore()
        #expect(inboxCalls.isEmpty)
        account.mentionsAfterMore.withLock { $0 = self.mentions([125, 124, 123]) }
        await inbox.open()
        await inbox.reachedEnd()

        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions, .loadMoreMentions])
        #expect(shown(inbox) == [125, 124, 123])
        inbox.close()
    }

    // Akari: the official client's scroll asks again after a failed later page.
    @Test
    func aFailedLaterPageKeepsTheRowsAndLeavesTheNextTryToTheButton() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.mentionLoadError.withLock { $0 = .ServerError(status: 502) }

        await inbox.reachedEnd()
        #expect(inbox.phase == .list)
        #expect(shown(inbox) == [125, 124])
        #expect(inbox.offersMore && !inbox.offersRetry)
        await inbox.reachedEnd()
        #expect(count(.loadMoreMentions) == 1, "no retry by scrolling")

        account.mentionLoadError.withLock { $0 = nil }
        account.mentionsAfterMore.withLock { $0 = self.mentions([125, 124, 123]) }
        await inbox.loadMore()

        #expect(count(.loadMoreMentions) == 2)
        #expect(shown(inbox) == [125, 124, 123])
        inbox.close()
    }

    // Batches before the core's word that the page is on its way: a dead network costs one timeout.
    @Test
    func otherBatchesWhileTheFirstPageLoadsAskForNothingMore() async throws {
        account.holdMentionLoads.withLock { $0 = true }
        account.mentionLoadError.withLock { $0 = .Network(kind: .timeout) }
        let inbox = model()
        let opening = Task { await inbox.open() }
        try await eventually { self.count(.loadMentions) == 1 }

        inbox.apply(EventBatch([.pinsChanged(channelId: id(11))]))
        await finished(inbox.pendingLoad)
        account.holdMentionLoads.withLock { $0 = false }
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(count(.loadMentions) == 1)
        #expect(inbox.phase == .failed)
        inbox.close()
    }

    // Every card ✓'d, then the next page failed: the core takes no first page again, only that one.
    @Test
    func tryAgainAfterALaterPageFailedAsksForThatPage() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        inbox.remove(inbox.rows[0])
        inbox.remove(inbox.rows[0])
        try await eventually { inbox.removing.isEmpty }
        #expect(inbox.phase == .list && inbox.offersMore, "Load more messages alone")
        account.mentionLoadError.withLock { $0 = .Network(kind: .connect) }
        await inbox.loadMore()
        #expect(inbox.phase == .failed)

        account.mentionLoadError.withLock { $0 = nil }
        account.mentionsAfterMore.withLock { $0 = self.mentions([123]) }
        await inbox.retry()

        #expect(count(.loadMoreMentions) == 2)
        #expect(inbox.phase == .list)
        #expect(shown(inbox) == [123])
        inbox.close()
    }

    // A new session leaves the rows shown but not loaded: the core asks for the first page again.
    @Test
    func aListThatIsntLoadedAnyMoreIsAskedForAgain() async throws {
        store.update { $0.mentions = self.mentions([103]) }
        let inbox = await opened()
        #expect(count(.loadMentions) == 1, "the core decides whether Discord is asked")
        account.holdMentionLoads.withLock { $0 = true }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([104, 103]) }

        store.update { $0.mentions = self.mentions([103], state: .notLoaded) }
        inbox.apply(EventBatch([.ready]))

        try await eventually { self.count(.loadMentions) == 2 }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(shown(inbox) == [103], "an earlier connection's rows show meanwhile")
        #expect(inbox.loadingMore, "its spinner under them")
        account.mentionLoadReplies.send(())
        try await eventually { self.store.mentions().state == .loaded }
        inbox.apply(EventBatch([.mentionsChanged]))

        #expect(shown(inbox) == [104, 103])
        inbox.close()
    }

    // The core takes no page while one loads, and drops the one loading for the new filter's.
    @Test
    func aFilterChangeWhileTheFirstPageLoadsAsksForItsPageAfter() async throws {
        account.holdMentionLoads.withLock { $0 = true }
        let inbox = model()
        let opening = Task { await inbox.open() }
        try await eventually { self.count(.loadMentions) == 1 }

        inbox.setFilter(InboxFilter(everyone: false))
        await finished(inbox.pendingLoad)
        #expect(count(.loadMentions) == 1, "none while the first loads")
        account.holdMentionLoads.withLock { $0 = false }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([103]) }
        account.mentionLoadReplies.send(())
        await opening.value

        #expect(
            inboxCalls == [
                .setInboxOpen(true), .loadMentions,
                .setMentionsFilter(MentionsFilter(everyone: false, roles: true, guildId: nil)), .loadMentions,
            ])
        #expect(shown(inbox) == [103])
        inbox.close()
    }

    @Test
    func aNewSessionWhileALaterPageLoadsAsksForTheFirstPageAfter() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdMentionLoads.withLock { $0 = true }
        let paging = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 1 }

        store.update { $0.mentions = self.mentions([125, 124], more: true, state: .notLoaded) }
        inbox.apply(EventBatch([.ready]))
        await finished(inbox.pendingLoad)
        #expect(count(.loadMentions) == 1, "none while the later page loads")
        account.holdMentionLoads.withLock { $0 = false }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([126, 125]) }
        account.mentionLoadReplies.send(())
        await paging.value

        #expect(count(.loadMentions) == 2)
        #expect(shown(inbox) == [126, 125])
        inbox.close()
    }

    // Cancelling an in-flight later page after a filter change still runs the queued first page.
    @Test
    func cancellingALaterPageAfterAFilterChangeStillLoadsTheFirstPage() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdMentionLoads.withLock { $0 = true }
        let paging = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 1 }

        inbox.setFilter(InboxFilter(everyone: false))
        await finished(inbox.pendingLoad)
        #expect(count(.loadMentions) == 1, "waits for the later page to end")

        account.holdMentionLoads.withLock { $0 = false }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([126]) }
        paging.cancel()
        account.mentionLoadReplies.send(())
        await paging.value
        await finished(inbox.pendingLoad)

        #expect(count(.loadMentions) == 2)
        #expect(shown(inbox) == [126])
        inbox.close()
    }

    // A batch during the call kept the spinner for it.
    @Test
    func aCancelledLaterPageLeavesNoSpinner() async throws {
        store.update { $0.mentions = self.mentions([125, 124], more: true) }
        let inbox = await opened()
        account.holdMentionLoads.withLock { $0 = true }
        let paging = Task { await inbox.loadMore() }
        try await eventually { self.count(.loadMoreMentions) == 1 }
        store.update { $0.mentions = self.mentions([125, 124, 123], more: true) }
        inbox.apply(EventBatch([.mentionsChanged]))

        paging.cancel()
        account.mentionLoadReplies.send(())
        await paging.value

        #expect(!inbox.loadingMore && inbox.offersMore)
        inbox.close()
    }

    // Akari: an earlier session's cards stay over the sentence and Try Again.
    @Test
    func aFailedFirstPageUnderCardsOffersTryAgainUnderThem() async throws {
        store.update { $0.mentions = self.mentions([103], state: .notLoaded) }
        account.mentionLoadError.withLock { $0 = .Network(kind: .connect) }
        let inbox = await opened()
        #expect(inbox.phase == .list && inbox.offersRetry && !inbox.offersMore && !inbox.loadingMore)

        account.mentionLoadError.withLock { $0 = nil }
        account.holdMentionLoads.withLock { $0 = true }
        account.mentionsAfterLoad.withLock { $0 = self.mentions([104, 103]) }
        let retrying = Task { await inbox.retry() }
        try await eventually { self.count(.loadMentions) == 2 }
        #expect(inbox.loadingMore && !inbox.offersRetry, "the spinner in their place")
        account.holdMentionLoads.withLock { $0 = false }
        account.mentionLoadReplies.send(())
        await retrying.value

        #expect(shown(inbox) == [104, 103])
        #expect(!inbox.offersRetry && !inbox.loadingMore)
        inbox.close()
    }

    @Test
    func mentionsChangedRereadsTheList() async throws {
        store.update { $0.mentions = self.mentions([103]) }
        let inbox = await opened()

        store.update { $0.mentions = self.mentions([104, 103]) }
        inbox.apply(EventBatch([.pinsChanged(channelId: id(11))]))
        #expect(shown(inbox) == [103])
        inbox.apply(EventBatch([.mentionsChanged]))

        #expect(shown(inbox) == [104, 103])
        inbox.close()
    }

    // MARK: Rows

    @Test
    func rowsCarryTheirChannelHeader() async throws {
        store.update { state in
            state.mentions = mentioned([
                self.mention(105), self.mention(104, in: 12), self.mention(103, in: 31),
                self.mention(102, in: 22), self.mention(101, in: 20),
            ])
        }
        let inbox = await opened()
        let headers = inbox.rows.map(\.header)

        #expect(headers.map(\.name) == ["general", "random", "bugs", "trio", "Ray"])
        #expect(
            headers.map(\.place) == [
                "Akari Lab \u{203A} Text Channels", "Akari Lab", "Akari Lab \u{203A} general", "3 Members",
                nil,
            ])
        #expect(headers.map(\.kind) == [.guildText, .guildText, .publicThread, .groupDm, .dm])
        #expect(headers.map(\.channelId) == [id(11), id(12), id(31), id(22), id(20)])
        #expect(headers.map(\.guildId) == [id(1), id(1), id(1), nil, nil])
        #expect(headers[0].icon == .server(name: "Akari Lab", icon: nil))
        #expect(headers[3].icon == .group(groupIcon))
        #expect(headers[4].icon == .avatar(ray.avatar))
        #expect(inbox.rows.map(\.row.authorName) == Array(repeating: "Ray", count: 5))
        inbox.close()
    }

    // The core lists a poll's result, the user's own poll's too: its card reads as the list's line.
    @Test
    func aPollsResultReadsAsTheListsLine() async throws {
        let poll = MessageReference(messageId: id(2), channelId: id(11), guildId: id(1))
        let result = message(
            104, in: 11, by: user(1, name: "me"), content: "", kind: .pollResult, reference: poll,
            fields: [EmbedField(name: "poll_question_text", value: "Lunch?")])
        store.update { $0.mentions = mentioned([result, self.mention(103, in: 31), self.mention(102, in: 20)]) }
        let inbox = await opened()
        let row = try #require(inbox.rows.first?.row)

        #expect(
            row.noticeParts == [.actor("me"), .text("'s poll "), .message("Lunch?", id: id(2)), .text(" has closed.")])
        #expect(inbox.rows.map(\.row.noticeContext.currentUserId) == [id(1), id(1), id(1)])
        #expect(inbox.rows.map(\.row.noticeContext.place) == [.channel, .thread, .dm])
        #expect(inbox.rows.map(\.row.noticeContext.guildId) == [id(1), id(1), nil])
        inbox.close()
    }

    @Test(arguments: [(0, "No Members"), (1, "1 Member"), (2, "2 Members")] as [(Int, String)])
    func aGroupsPlaceCountsItsMembersInTheOfficialWords(count: Int, words: String) {
        #expect(InboxModel.members(count) == words)
    }

    @Test
    func aRowsReplyLineFollowsItsTarget() async throws {
        let answer = reply(104, to: 1, in: 11, by: ray)
        store.update { $0.mentions = mentioned([answer]) }
        let inbox = await opened()
        #expect(inbox.rows.first?.row.reply?.target == .notLoaded)

        store.update { $0.answer(.deleted, message: 1, in: 11) }
        inbox.apply(EventBatch([.replyTargetChanged(channelId: id(11), targetId: id(1))]))

        #expect(inbox.rows.first?.row.reply?.target == .deleted)
        inbox.close()
    }

    // The FFI writes the names a reply line's text mentions as it reads the line.
    @Test
    func aRenamedPersonRenamesThemInARowsReplyLine() async throws {
        store.update { state in
            state.mentions = mentioned([reply(104, to: 1, in: 11, by: self.ray)])
            state.answer(preview(content: "ask @Sam"), message: 1, in: 11)
        }
        let inbox = await opened()

        store.update { state in
            state.users[id(3)] = user(3, name: "Samuel")
            state.answer(preview(content: "ask @Samuel"), message: 1, in: 11)
        }
        inbox.apply(EventBatch([.userUpdated(userId: id(3))]))

        #expect(inbox.rows.first?.row.reply?.target == preview(content: "ask @Samuel"))
        inbox.close()
    }

    @Test
    func aRenamedChannelOrServerRenamesItsHeader() async throws {
        store.update { $0.mentions = self.mentions([103]) }
        let inbox = await opened()

        store.update { state in
            state.channels[id(11)]?.name = "lobby"
            state.guilds[id(1)]?.name = "Lab"
        }
        inbox.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))
        #expect(inbox.rows.first?.header.name == "lobby")
        inbox.apply(EventBatch([.guildUpdated(guildId: id(1))]))

        #expect(inbox.rows.first?.header.place == "Lab \u{203A} Text Channels")
        inbox.close()
    }

    func picture(of message: UInt64, cover: MediaCover? = nil) -> AkariFFI.Attachment {
        .init(
            id: id(1), filename: "a.png", title: nil, description: nil, contentType: nil,
            size: 1, kind: .image, width: 4, height: 4, placeholder: nil, spoiler: false,
            animated: false, key: .attachment(channelId: id(11), messageId: id(message), attachmentId: id(1)),
            display: .media, cover: cover)
    }

    // Covers and mention spans change without a message event: the FFI README asks for a reread.
    @Test
    func theDisplaySettingsAndTheUsersRolesRereadTheCards() async throws {
        var covered = mention(103)
        covered.attachments = [picture(of: 103)]
        store.update { $0.mentions = mentioned([covered]) }
        let inbox = await opened()

        covered.attachments = [picture(of: 103, cover: .sensitive)]
        store.update { $0.mentions = mentioned([covered]) }
        inbox.apply(EventBatch([.displaySettingsChanged]))
        #expect(inbox.rows.first?.row.message.attachments.first?.cover == .sensitive)

        covered.content = "#secret"
        store.update { $0.mentions = mentioned([covered]) }
        inbox.apply(EventBatch([.currentMemberUpdated(guildId: id(2))]))
        #expect(inbox.rows.first?.row.message.content == "message 103", "another server's roles")
        inbox.apply(EventBatch([.currentMemberUpdated(guildId: id(1))]))

        #expect(inbox.rows.first?.row.message.content == "#secret")
        inbox.close()
    }

    @Test
    func aRenamedPersonRenamesTheirConversationsHeader() async throws {
        store.update { $0.mentions = self.mentions([101], in: 20) }
        let inbox = await opened()
        #expect(inbox.rows.first?.header.name == "Ray")

        store.update { $0.users[id(2)] = user(2, name: "Raymond") }
        inbox.apply(EventBatch([.userUpdated(userId: id(2))]))

        #expect(inbox.rows.first?.header.name == "Raymond")
        inbox.close()
    }

    // The user's own record carries whether they may see NSFW content, which the age gate reads.
    @Test
    func theUsersOwnUpdateRereadsTheCards() async throws {
        var gated = mention(103)
        gated.attachments = [picture(of: 103)]
        store.update { state in
            state.mentions = mentioned([gated])
            state.ageGates[id(11)] = .ask(server: false)
        }
        let inbox = await opened()
        #expect(inbox.rows.first?.hidesAccessories == true)

        store.update { $0.ageGates[id(11)] = .open }
        inbox.apply(EventBatch([.currentUserUpdated]))

        #expect(inbox.rows.first?.hidesAccessories == false)
        inbox.close()
    }

    @Test
    func aRowWhoseChannelTheStoreLacksHasNoCard() async throws {
        store.update { $0.mentions = mentioned([self.mention(104), self.mention(103, in: 99), self.mention(102)]) }
        let inbox = await opened()

        #expect(shown(inbox) == [104, 102])
        inbox.close()
    }

    // The official client draws such a row's text alone: nothing under it until the user agrees.
    @Test
    func aRowBehindTheAgeGateShowsItsTextAlone() async throws {
        var gated = mention(103)
        gated.attachments = [picture(of: 103)]
        gated.embeds = [
            Embed(
                index: 0, kind: .rich, inline: false, color: nil, url: nil, provider: nil, author: nil,
                title: nil, description: nil, fields: [], media: [], video: nil, thumbnail: nil,
                footer: nil, tall: false, cover: nil)
        ]
        gated.stickers = [Sticker(id: id(7), name: "wave", format: .png, key: .sticker(stickerId: id(7), format: .png))]
        store.update { state in
            state.mentions = mentioned([gated])
            state.ageGates[id(11)] = .ask(server: false)
        }
        let inbox = await opened()
        let row = try #require(inbox.rows.first)

        #expect(row.hidesAccessories)
        #expect(row.row.message.attachments.isEmpty && row.row.message.embeds.isEmpty)
        #expect(row.row.message.stickers.isEmpty)
        #expect(row.row.message.content == gated.content)

        store.update { $0.ageGates[id(11)] = .open }
        inbox.apply(EventBatch([.ageGateChanged(guildId: id(1))]))

        let open = try #require(inbox.rows.first)
        #expect(!open.hidesAccessories)
        #expect(open.row.message.attachments.count == 1 && open.row.message.stickers.count == 1)
        inbox.close()
    }

    // Akari: the official client shows nothing of a link whose embed stood for its text.
    @Test
    func behindTheAgeGateALinkWhoseEmbedHidItShowsItsText() async throws {
        var gated = mention(103)
        gated.content = "https://example.com/a.gif"
        gated.hidesContent = true
        gated.embeds = [
            Embed(
                index: 0, kind: .gifv, inline: false, color: nil, url: nil, provider: nil, author: nil,
                title: nil, description: nil, fields: [], media: [], video: nil, thumbnail: nil,
                footer: nil, tall: false, cover: nil)
        ]
        store.update { state in
            state.mentions = mentioned([gated])
            state.ageGates[id(11)] = .ask(server: false)
        }
        let inbox = await opened()
        #expect(inbox.rows.first?.row.message.hidesContent == false)

        store.update { $0.ageGates[id(11)] = .open }
        inbox.apply(EventBatch([.ageGateChanged(guildId: id(1))]))

        #expect(inbox.rows.first?.row.message.hidesContent == true, "under its embed again")
        inbox.close()
    }

    // MARK: Jump and the check

    @Test
    func jumpNamesTheMessageAndShiftAndAcksNothing() async throws {
        store.update { $0.mentions = mentioned([self.mention(2), self.mention(102, in: 12)]) }
        let inbox = await opened()

        inbox.jump(to: inbox.rows[0], shift: true)
        inbox.jump(to: inbox.rows[1], shift: false)

        #expect(
            jumps == [
                Jump(message: id(2), channel: id(11), shift: true),
                Jump(message: id(102), channel: id(12), shift: false),
            ])
        #expect(account.markedRead.current.isEmpty)
        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions])
        inbox.close()
        inbox.jump(to: try #require(inbox.rows.first), shift: false)
        #expect(jumps.count == 2, "not once closed")
    }

    @Test
    func theCheckRemovesTheRowAtOnce() async throws {
        account.holdMentionRemovals.withLock { $0 = true }
        account.mentionRemovalError.withLock { $0 = .ServerError(status: 500) }
        store.update { $0.mentions = self.mentions([103, 102, 101]) }
        let inbox = await opened()

        inbox.remove(inbox.rows[1])
        #expect(shown(inbox) == [103, 101], "before the core heard")
        // The core's list before the call: the row stays out.
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(shown(inbox) == [103, 101])
        try await eventually { self.store.log.calls.contains(.removeMention(id(102))) }
        inbox.apply(EventBatch([.mentionsChanged]))
        #expect(shown(inbox) == [103, 101])
        account.mentionRemovalReplies.send(())
        // A refusal brings nothing back.
        try await eventually { !inbox.removing.contains(id(102)) }

        #expect(shown(inbox) == [103, 101])
        #expect(account.markedRead.current.isEmpty, "nothing is read")
        inbox.close()
    }

    // The row comes back only if the core still lists it once Discord answered.
    @Test
    func aRowTheCoreKeepsAfterTheCheckShowsAgain() async throws {
        store.update { $0.mentions = self.mentions([103, 102]) }
        let inbox = await opened()
        account.holdMentionRemovals.withLock { $0 = true }

        inbox.remove(inbox.rows[1])
        try await eventually { self.store.log.calls.contains(.removeMention(id(102))) }
        store.update { $0.mentions = self.mentions([103, 102]) }
        account.mentionRemovalReplies.send(())

        try await eventually { self.shown(inbox) == [103, 102] }
        inbox.close()
    }

    // MARK: Filters

    @Test
    func filtersStayOnTheDevice() async throws {
        #expect(memory.inboxFilter == InboxFilter(everyone: true, roles: true, allServers: true))
        let inbox = await opened()
        #expect(inbox.filter == InboxFilter())
        #expect(!inboxCalls.contains { if case .setMentionsFilter = $0 { true } else { false } })

        inbox.setFilter(InboxFilter(everyone: false, roles: true, allServers: true))

        #expect(memory.inboxFilter == InboxFilter(everyone: false, roles: true, allServers: true))
        #expect(inbox.filter.everyone == false)
        #expect(inboxCalls.contains(.setMentionsFilter(MentionsFilter(everyone: false, roles: true, guildId: nil))))
        try await eventually { self.count(.loadMentions) == 2 }
        inbox.close()

        // Another account on this device sets it before its first page.
        let other = FakeAccount()
        let next = InboxModel(
            userId: id(1), guildId: id(1), store: other.fakeStore, account: other, memory: AccountMemory(defaults: defaults)
        ) { _, _, _ in }
        await next.open()
        #expect(
            other.fakeStore.log.actions == [
                .setMentionsFilter(MentionsFilter(everyone: false, roles: true, guildId: nil)), .setInboxOpen(true),
                .loadMentions,
            ])
    }

    // The popout tells the core its filter as it shows.
    @Test
    func aFilterBeforeOpeningWaitsForIt() async throws {
        let inbox = model()

        inbox.setFilter(InboxFilter(everyone: false))
        #expect(inboxCalls.isEmpty)
        #expect(inbox.pendingLoad == nil)
        #expect(memory.inboxFilter == InboxFilter(everyone: false))
        await inbox.open()

        #expect(
            inboxCalls == [
                .setInboxOpen(true), .setMentionsFilter(MentionsFilter(everyone: false, roles: true, guildId: nil)),
                .loadMentions,
            ])
        inbox.close()
    }

    // At home "this server" is all servers, which the core already has.
    @Test
    func aFilterTheCoreHasAsksNothing() async throws {
        let inbox = await opened(in: nil)

        inbox.setFilter(InboxFilter(allServers: false))

        #expect(inbox.filter == InboxFilter())
        #expect(inbox.pendingLoad == nil)
        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions])
        inbox.close()
    }

    @Test
    func theServerFilterIsOfferedOnlyInAServer() async throws {
        let inbox = await opened()
        #expect(inbox.offersServerFilter)
        inbox.placeChanged(to: nil)
        #expect(!inbox.offersServerFilter)
        #expect(!model(in: nil).offersServerFilter)
        inbox.close()
    }

    @Test
    func thisServerAsksForTheOpenServersMentions() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        let inbox = await opened()

        #expect(
            inboxCalls == [
                .setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(1))), .setInboxOpen(true),
                .loadMentions,
            ])
        inbox.close()
    }

    @Test
    func anotherServerInThisServerModeAsksForItsMentions() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        let inbox = await opened()
        #expect(count(.loadMentions) == 1)

        inbox.placeChanged(to: id(2))

        #expect(inboxCalls.contains(.setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(2)))))
        try await eventually { self.count(.loadMentions) == 2 }
        inbox.placeChanged(to: id(2))
        #expect(count(.setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(2)))) == 1)
        inbox.close()
    }

    // The core narrows its list before the popout's first frame, which shows none of its cards.
    @Test
    func openingInAnotherServerShowsNoneOfTheLastServersCards() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        store.update {
            $0.mentions = mentioned(
                [self.mention(104), self.mention(103)],
                filter: MentionsFilter(everyone: true, roles: true, guildId: id(1)))
        }

        let inbox = model(in: 2)

        #expect(inbox.rows.isEmpty)
        #expect(inbox.phase == .loading)
        #expect(inboxCalls == [.setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(2)))])
        await inbox.open()
        #expect(inboxCalls.dropFirst() == [.setInboxOpen(true), .loadMentions])
        inbox.close()
    }

    @Test
    func anotherServerWithAllServersAsksNothing() async throws {
        let inbox = await opened()

        inbox.placeChanged(to: id(2))
        await finished(inbox.pendingLoad)

        #expect(inbox.pendingLoad == nil)
        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions])
        inbox.close()
    }

    @Test
    func closingTellsTheCoreOnceAndAsksNothingMore() async throws {
        store.update { $0.mentions = self.mentions([103], more: true) }
        let shut = model()
        shut.close()
        #expect(inboxCalls.isEmpty, "never opened")
        let inbox = await opened()

        inbox.close()
        inbox.close()
        await inbox.open()
        await inbox.loadMore()
        inbox.setFilter(InboxFilter(everyone: false))

        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions, .setInboxOpen(false)])
    }

    @Test
    func thisServerAtHomeFallsBackToAllServers() async throws {
        memory.inboxFilter = InboxFilter(roles: false, allServers: false)
        let inbox = await opened(in: nil)

        #expect(inbox.filter == InboxFilter(roles: false, allServers: true))
        #expect(memory.inboxFilter == InboxFilter(roles: false, allServers: true), "saved")
        #expect(inboxCalls.contains(.setMentionsFilter(MentionsFilter(everyone: true, roles: false, guildId: nil))))
        inbox.close()
    }


}
