import Foundation
import Testing

@testable import AkariKit

// Channel 11 in guild 1; message 100 with two reactions.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class ReactionActionsTests {
    let store = FakeStore()
    let account: FakeAccount
    let reactions: ReactionsModel
    let here: ChannelId = id(11)
    let it: MessageId = id(100)
    var viewed: [MessageId] = []
    var asked: [MessageActionsModel.Confirmation] = []
    var failures: [MessageActionsModel.Failure] = []

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.reactions[id(100)] = [reaction("👍", 2), reaction("🎉", 1, me: true)]
        }
        reactions = ReactionsModel(store: store, account: account)
    }

    func model(reactions: ReactionsModel? = nil, without: Bool = false) -> MessageActionsModel {
        MessageActionsModel(
            store: store, account: account, copy: { _ in }, retry: { _ in }, discard: { _ in },
            createThread: { _, _ in }, viewThread: { _, _ in },
            reactions: without ? nil : reactions ?? self.reactions,
            viewReactions: { [unowned self] in viewed.append($0.message.id) },
            confirm: { [unowned self] in asked.append($0) },
            failed: { [unowned self] in failures.append($0) })
    }

    func row(
        _ actions: MessageActions = reacting(), _ raw: UInt64 = 100, delivery: Delivery = .sent
    ) -> MessageListModel.Row {
        store.update { $0.allow(actions, message: raw, in: 11) }
        return MessageListModel.Row(id: id(raw), message: message(raw, in: 11, delivery: delivery))
    }

    func bar(_ row: MessageListModel.Row, shift: Bool = false) -> [MessageAction] {
        model().bar(for: row, shift: shift).map(\.action)
    }

    func menu(_ row: MessageListModel.Row) -> [[MessageAction]] {
        model().menu(for: row).map { $0.map(\.action) }
    }

    var calls: [CallLog.Call] { store.log.actions }

    @Test
    func theBarStartsWithAddReactionWhereTheUserMayReact() {
        #expect(bar(row()) == [.addReaction, .more])
        #expect(bar(row(reacting(react: false))) == [.more])
        #expect(bar(row(), shift: true) == [.copyLink, .markUnread, .addReaction, .more])
    }

    @Test
    func theBarsQuickReactionsGoWithAddReactionAndLeaveWithShift() {
        store.update { $0.recentReactions[id(11)] = [pickerEmoji("🔥")] }

        #expect(model().quickReactions(for: row()).map(\.emoji.name) == ["💯", "😆", "💖"])
        #expect(model().menuReactions(for: row()).map(\.emoji.name) == ["🔥", "💯", "😆", "💖"])
        #expect(model(without: true).menuReactions(for: row()).isEmpty)
        #expect(model().quickReactions(for: row(), shift: true).isEmpty)
        #expect(model().quickReactions(for: row(reacting(react: false))).isEmpty)
        #expect(model(without: true).quickReactions(for: row()).isEmpty)
    }

    @Test
    func theMenuStartsWithTheReactionsGroup() {
        #expect(
            menu(row()) == [[.addReaction, .viewReactions], [.copyText, .markUnread, .copyLink]])
        #expect(
            menu(row(reacting(react: false, toggle: false))) == [
                [.viewReactions], [.copyText, .markUnread, .copyLink],
            ])
        #expect(menu(row(reacting(), 101)) == [[.addReaction], [.copyText, .markUnread, .copyLink]])
    }

    @Test
    func moderatorsHaveTheRemoveItems() {
        #expect(
            menu(row(reacting(remove: true))).last == [.removeReactions, .removeAllReactions])
        #expect(menu(row(reacting(remove: true), 101)).last == [.copyText, .markUnread, .copyLink])
        #expect(
            model().menu(for: row(reacting(remove: true))).last?.map(\.destructive) == [true, true])
    }

    @Test
    func withoutTheListsReactionsNothingIsOffered() {
        let allowed = row(reacting(remove: true))
        #expect(model(without: true).menu(for: allowed).map { $0.map(\.action) }
            == [[.copyText, .markUnread, .copyLink]])
        #expect(model(without: true).bar(for: allowed, shift: false).map(\.action) == [.more])
    }

    // The official client's setting takes the ways to react; what the message has stays in reach.
    @Test
    func withTheSettingOffTheMenuKeepsViewReactionsAndTheRemoveItems() {
        let allowed = row(reacting(remove: true))
        store.update { $0.displaySettings.renderReactions = false }
        let hidden = model(reactions: ReactionsModel(store: store, account: account))

        #expect(
            hidden.menu(for: allowed).map { $0.map(\.action) } == [
                [.viewReactions], [.copyText, .markUnread, .copyLink], [.removeReactions, .removeAllReactions],
            ])
        #expect(hidden.removableReactions(for: allowed).map(\.emoji.name) == ["👍", "🎉"])
        #expect(hidden.bar(for: allowed, shift: false).map(\.action) == [.more])
        #expect(hidden.quickReactions(for: allowed).isEmpty)
    }

    // React to Post, in a forum post's bar, offers them whatever the setting; the bar's go.
    @Test
    func withTheSettingOffAPostsBarStillOffersTheQuickReactions() async throws {
        let post = row()
        store.update { $0.displaySettings.renderReactions = false }
        let hidden = model(reactions: ReactionsModel(store: store, account: account))

        #expect(hidden.quickReactions(for: post, from: .hoverBar).isEmpty)
        #expect(hidden.quickReactions(for: post, from: .contextMenu).isEmpty)
        let offered = hidden.quickReactions(for: post, from: .forumToolbar)
        #expect(offered.map(\.emoji.name) == ["💯", "😆", "💖"])
        let quick = try #require(offered.first)
        await hidden.react(quick, on: post, from: .forumToolbar)
        #expect(calls == [.react(here, it, "💯", .forumToolbar)])
    }

    @Test
    func aFailedSendOffersNoReaction() {
        let failed = row(reacting(), 101, delivery: .failed)

        #expect(bar(failed) == [.retry])
        #expect(model().quickReactions(for: failed).isEmpty)
        #expect(!menu(failed).joined().contains(.addReaction))
    }

    @Test
    func aQuickReactionReactsFromWhereItWasClicked() async throws {
        let message = row()
        let quick = try #require(model().quickReactions(for: message).first)

        await model().react(quick, on: message, from: .hoverBar)

        #expect(calls == [.react(here, it, "💯", .hoverBar)])
    }

    @Test
    func viewReactionsOpensTheWindow() {
        model().perform(.viewReactions, on: row())

        #expect(viewed == [it])
    }

    @Test
    func removeAllReactionsAsksFirst() async throws {
        model().perform(.removeAllReactions, on: row(reacting(remove: true)))

        #expect(calls.isEmpty)
        let question = try #require(asked.first)
        #expect(question.title == "Remove All Reactions")
        #expect(question.message == "Are you sure you want to remove all reactions from this message?")
        #expect(question.confirm == "Yes")
        #expect(question.cancel == "No")

        question.run()
        try await eventually { self.calls == [.removeReactions(self.here, self.it, nil)] }
    }

    @Test
    func shiftSkipsTheQuestion() async throws {
        model().perform(.removeAllReactions, on: row(reacting(remove: true)), shift: true)

        try await eventually { self.calls == [.removeReactions(self.here, self.it, nil)] }
        #expect(asked.isEmpty)
    }

    @Test
    func removeReactionsListsTheMessagesEmojiAndRemovesOne() async throws {
        let message = row(reacting(remove: true))
        let choices = model().removableReactions(for: message)
        #expect(choices.map(\.emoji.name) == ["👍", "🎉"])
        #expect(model().removableReactions(for: row(reacting())).isEmpty)

        model().removeReactions(of: choices[1], on: message, shift: false)
        let question = try #require(asked.first)
        #expect(question.title == "Remove Reactions for Emoji")
        #expect(
            question.message
                == "Are you sure you want to remove all of the reactions for this emoji from this message?")
        question.run()

        try await eventually { self.calls == [.removeReactions(self.here, self.it, "🎉")] }
    }

    @Test(arguments: [
        (ReactionError.Forbidden, "You don't have permission to do that here."),
        (.Blocked, "You don't have permission to do that here."),
        (.RateLimited(retryAfter: nil), "Discord is asking Akari to slow down. Try again in a moment."),
        (.Request(error: .Network(kind: .other)), "Akari couldn't reach Discord. Check your connection, then try again."),
        (.Request(error: .Closed), "Akari isn't connected. Reconnect, then try again."),
        (.TooMany, "Discord had a problem. Try again in a moment."),
    ])
    func aRefusedRemovalSaysWhy(error: ReactionError, text: String) async {
        account.reactionError.withLock { $0 = error }

        await MessageActionsModel.removeReactions(
            of: nil, in: here, from: it, account: account, failed: { failures.append($0) })

        #expect(failures == [.init(title: "Couldn't Remove Reactions", message: text)])
    }

    @Test
    func hoverBarMatchesBarAndQuickReactionsWithOneStoreRead() {
        let actions = model()
        let allowed = row(reacting())
        let denied = row(MessageActions(
            reply: false, replyPings: false, mentionToggle: false, edit: false, delete: false,
            pin: false, unpin: false, react: false, toggleReaction: false, removeReactions: false,
            markUnread: true, copyLink: true, createThread: false, viewThread: false))

        for (target, shift) in [(allowed, false), (allowed, true), (denied, false)] {
            store.log.forget()
            let combined = actions.hoverBar(for: target, shift: shift)
            let reads = store.reads.count
            let expectedItems = actions.bar(for: target, shift: shift)
            let expectedQuick = actions.quickReactions(for: target, shift: shift, from: .hoverBar)

            #expect(combined.items == expectedItems)
            #expect(combined.quick == expectedQuick)
            #expect(reads == 2, "one reactions read and one messageActions read")
        }
    }
}
