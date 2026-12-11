import Foundation
import Testing

@testable import AkariKit

func allowed(
    reply: Bool = false, edit: Bool = false, delete: Bool = false, pin: Bool = false,
    unpin: Bool = false, react: Bool = false, markUnread: Bool = true, copyLink: Bool = true,
    createThread: Bool = false, viewThread: Bool = false
) -> MessageActions {
    MessageActions(
        reply: reply, replyPings: false, mentionToggle: false, edit: edit, delete: delete, pin: pin,
        unpin: unpin, react: react, toggleReaction: react, removeReactions: false,
        markUnread: markUnread, copyLink: copyLink, createThread: createThread,
        viewThread: viewThread)
}

private enum MarkAlert {
    static let network = "Akari couldn't reach Discord. Check your connection, then try again."
    static let permission = "You don't have permission to do that here."
    static let slowDown = "Discord is asking Akari to slow down. Try again in a moment."
    static let notConnected = "Akari isn't connected. Reconnect, then try again."
    static let problem = "Discord had a problem. Try again in a moment."
}

// Channel 11 in guild 1 with messages 100 (another's) and 101 (the user's); DM 20.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class MessageActionsTests {
    let store = FakeStore()
    let account: FakeAccount
    var copied: [String] = []
    var threadsCreated: [String] = []
    var threadsViewed: [String] = []
    var failures: [MessageActionsModel.Failure] = []
    var marks: [String] = []
    var edited: [MessageId] = []
    var deleteQuestions: [MessageActionsModel.DeleteQuestion] = []
    var discarded: [MessageId] = []

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.channels[id(20)] = dm(20, with: 2)
        }
    }

    func model() -> MessageActionsModel {
        MessageActionsModel(
            store: store, account: account,
            copy: { [unowned self] in copied.append($0) },
            retry: { _ in }, discard: { [unowned self] in discarded.append($0) },
            createThread: { [unowned self] in threadsCreated.append("\($0.rawValue) \($1.rawValue)") },
            viewThread: { [unowned self] in threadsViewed.append("\($0.rawValue) \($1.rawValue)") },
            marking: { [unowned self] channel, message in
                marks.append("mark \(channel.rawValue) \(message.rawValue)")
                return { [unowned self] taken in
                    if !taken {
                        marks.append("undo \(message.rawValue)")
                    }
                }
            },
            edit: { [unowned self] in edited.append($0.message.id) },
            askDelete: { [unowned self] in deleteQuestions.append($0) },
            failed: { [unowned self] in failures.append($0) })
    }

    func row(
        _ raw: UInt64, in channel: UInt64 = 11, _ actions: MessageActions? = allowed(),
        content: String? = nil, delivery: Delivery = .sent, kind: MessageType = .default
    ) -> MessageListModel.Row {
        let message = message(raw, in: channel, content: content, delivery: delivery, kind: kind)
        store.update { $0.allow(actions, message: raw, in: channel) }
        return MessageListModel.Row(id: id(raw), message: message)
    }

    func bar(_ row: MessageListModel.Row, shift: Bool = false) -> [MessageAction] {
        model().bar(for: row, shift: shift).map(\.action)
    }

    func menu(_ row: MessageListModel.Row) -> [[MessageAction]] {
        model().menu(for: row).map { $0.map(\.action) }
    }

    @Test
    func theBarOfAnotherUsersMessageEndsWithMore() {
        #expect(bar(row(100)) == [.more])
        #expect(bar(row(100, allowed(createThread: true))) == [.createThread, .more])
        #expect(bar(row(100, allowed(viewThread: true))) == [.viewThread, .more])
    }

    @Test
    func shiftPutsCopyLinkAndMarkUnreadFirst() {
        let message = row(100, allowed(createThread: true))

        #expect(bar(message, shift: true) == [.copyLink, .markUnread, .createThread, .more])
        #expect(bar(row(101, allowed(markUnread: false)), shift: true) == [.copyLink, .more])
    }

    @Test
    func theBarsWordsAreTheOfficialClients() {
        let items = model().bar(for: row(100, allowed(createThread: true)), shift: true)

        #expect(items.map(\.title) == ["Copy Link", "Mark Unread", "Create Thread", "More"])
        #expect(items.map(\.symbol) == ["link", "message.badge", "text.bubble", "ellipsis"])
        #expect(items.allSatisfy { $0.enabled && !$0.destructive })
        #expect(model().bar(for: row(101, allowed(viewThread: true)), shift: false).first?.title == "View Thread")
    }

    @Test
    func aRowThatAllowsNothingHasNoBar() {
        let nothing = allowed(markUnread: false, copyLink: false)

        #expect(bar(row(100, nothing)).isEmpty)
        #expect(bar(row(100, nothing), shift: true).isEmpty)
        #expect(bar(row(100, nil, delivery: .pending)).isEmpty)
    }

    @Test
    func aFailedSendHasRetryAndDeleteWithOrWithoutShift() {
        let failed = row(100, allowed(delete: true, markUnread: false, copyLink: false), delivery: .failed)
        let items = model().bar(for: failed, shift: false)

        #expect(items.map(\.action) == [.retry, .delete])
        #expect(items.map(\.title) == ["Retry", "Delete"])
        #expect(items.map(\.symbol) == ["arrow.clockwise", "trash"])
        #expect(items.map(\.destructive) == [false, false])
        #expect(bar(failed, shift: true) == [.retry, .delete])
    }

    @Test
    func deleteIsOnlyWhereTheCoreAllowsIt() {
        let kept = row(
            100, allowed(markUnread: false, copyLink: false), content: "x", delivery: .failed)

        #expect(bar(kept) == [.retry])
        #expect(bar(kept, shift: true) == [.retry])
        #expect(menu(kept) == [[.copyText, .retry]])
    }

    @Test
    func aDeletableMessageHasDeleteInTheShiftBarInMoresPlaceAndInTheMenu() {
        let sent = row(100, allowed(delete: true), content: "x")

        #expect(bar(sent) == [.more])
        #expect(bar(sent, shift: true) == [.copyLink, .markUnread, .delete])
        #expect(menu(sent) == [[.copyText, .markUnread, .copyLink], [.delete]])
        let bar = model().bar(for: sent, shift: true)
        #expect(bar.last?.title == "Delete")
        #expect(bar.last?.destructive == true)
        #expect(model().menu(for: sent).last?.first?.title == "Delete Message")
    }

    @Test
    func anEditableMessageHasEditAndReplyMovesIntoTheShiftBar() {
        let own = row(101, allowed(reply: true, edit: true), content: "x")

        #expect(bar(own) == [.edit, .more])
        #expect(bar(own, shift: true) == [.copyLink, .markUnread, .reply, .edit, .more])
        #expect(menu(own) == [[.edit, .reply], [.copyText, .markUnread, .copyLink]])
        #expect(model().bar(for: own, shift: false).first?.title == "Edit")
        #expect(model().bar(for: own, shift: false).first?.symbol == "pencil")
        #expect(model().menu(for: own).first?.first?.title == "Edit Message")
    }

    @Test
    func aFailedSendHasNoEdit() {
        let failed = row(100, allowed(edit: true, delete: true), content: "x", delivery: .failed)

        #expect(!menu(failed).joined().contains(.edit))
        #expect(bar(failed) == [.retry, .delete])
    }

    @Test
    func editOpensTheRowsEditor() {
        model().perform(.edit, on: row(101, allowed(edit: true)))

        #expect(edited == [id(101)])
    }

    @Test
    func deleteFromTheMenuAsksWithTheTipAndFromTheBarWithout() throws {
        let sent = row(100, allowed(delete: true))
        let model = model()

        model.perform(.delete, on: sent, shift: false, from: .menu)
        model.perform(.delete, on: sent, shift: false, from: .bar)

        #expect(deleteQuestions.map(\.row.message.id) == [id(100), id(100)])
        #expect(deleteQuestions.map(\.showsTip) == [true, false])
        #expect(!store.log.calls.contains(.delete(id(11), id(100))), "nothing before the answer")
        try #require(deleteQuestions.first).run()
        #expect(MessageActionsModel.DeleteQuestion.title == "Delete Message")
        #expect(
            MessageActionsModel.DeleteQuestion.message == "Are you sure you want to delete this message?")
        #expect(MessageActionsModel.DeleteQuestion.protip == "Protip:")
        #expect(
            MessageActionsModel.DeleteQuestion.tip
                == "You can hold down shift when clicking delete message to bypass this "
                + "confirmation entirely.")
    }

    @Test(arguments: [MessageActionsModel.Surface.bar, .menu])
    func shiftDeletesAtOnce(from surface: MessageActionsModel.Surface) async throws {
        model().perform(.delete, on: row(100, allowed(delete: true)), shift: true, from: surface)

        try await eventually { self.store.log.calls.contains(.delete(id(11), id(100))) }
        #expect(deleteQuestions.isEmpty)
    }

    // Asked as itself, a starter row has no delete, though the user may delete its message.
    @Test
    func aStarterRowDeletesNothing() async throws {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 11)
            state.allow(allowed(delete: true), message: 7, in: 11)
        }
        let starter = MessageListModel.Row(
            id: id(31), message: message(31, in: 31, kind: .threadStarterMessage),
            starter: .loaded(message(7, in: 11)))

        model().perform(.delete, on: starter, from: .menu)
        model().perform(.delete, on: starter, shift: true, from: .bar)

        #expect(deleteQuestions.isEmpty)
        // A delete asked after them has gone once theirs would have.
        model().perform(.delete, on: row(101, allowed(delete: true)), shift: true, from: .menu)
        try await eventually { self.store.log.calls.contains(.delete(id(11), id(101))) }
        #expect(!store.log.calls.contains(.delete(id(31), id(31))))
        #expect(!store.log.calls.contains(.delete(id(11), id(7))))
    }

    @Test
    func aFailedSendGoesWithoutAQuestionOrARequest() async throws {
        let failed = row(100, allowed(delete: true), delivery: .failed)

        model().perform(.delete, on: failed, from: .menu)
        model().perform(.delete, on: failed, from: .bar)
        model().perform(.delete, on: failed, shift: true, from: .menu)

        #expect(discarded == [id(100), id(100), id(100)])
        #expect(deleteQuestions.isEmpty)
        // A delete asked after them has gone once theirs would have.
        model().perform(.delete, on: row(101, allowed(delete: true)), shift: true, from: .menu)
        try await eventually { self.store.log.calls.contains(.delete(id(11), id(101))) }
        #expect(!store.log.calls.contains(.delete(id(11), id(100))))
    }

    @Test
    func aMessageThatMayNotBeDeletedIsNotAsked() {
        model().perform(.delete, on: row(100, allowed()), from: .menu)

        #expect(deleteQuestions.isEmpty)
        #expect(!store.log.calls.contains(.delete(id(11), id(100))))
    }

    // The question may be answered after the host let the model go.
    @Test
    func aRefusedDeleteSaysSoOnce() async throws {
        account.deleteError.withLock { $0 = .Discord(status: 403, code: 50013, message: "Missing Permissions") }
        model().perform(.delete, on: row(100, allowed(delete: true)))
        let question = try #require(deleteQuestions.first)

        question.run()

        try await eventually { !self.failures.isEmpty }
        #expect(
            failures
                == [.init(title: "Couldn't Delete Message", message: "You don't have permission to do that here.")])
    }

    @Test
    func aSystemLineHasTheSameBar() {
        let join = row(100, allowed(), kind: .userJoin)

        #expect(bar(join) == [.more])
        #expect(bar(join, shift: true) == [.copyLink, .markUnread, .more])
    }

    @Test
    func theMenuKeepsTheOfficialClientsGroups() {
        let message = row(100, allowed(createThread: true), content: "hello")
        let items = model().menu(for: message)

        #expect(items.map { $0.map(\.action) } == [[.createThread], [.copyText, .markUnread, .copyLink]])
        #expect(
            items.map { $0.map(\.title) }
                == [["Create Thread"], ["Copy Text", "Mark Unread", "Copy Message Link"]])
    }

    @Test
    func theMenuLeavesOutWhatDoesNotApply() {
        #expect(menu(row(100, allowed(viewThread: true), content: "")) == [[.viewThread], [.markUnread, .copyLink]])
        #expect(menu(row(100, allowed(markUnread: false), content: "x")) == [[.copyText, .copyLink]])
        #expect(menu(row(100, nil, content: "x", delivery: .pending)) == [[.copyText]])
        #expect(menu(row(100, nil, content: "", delivery: .pending)).isEmpty)
    }

    @Test
    func aFailedSendsMenuResendsAndDeletes() {
        let failed = row(
            100, allowed(delete: true, markUnread: false, copyLink: false), content: "x",
            delivery: .failed)
        let items = model().menu(for: failed)

        #expect(items.map { $0.map(\.title) } == [["Copy Text", "Resend message"], ["Delete Message"]])
        #expect(items[1][0].destructive)
    }

    // What later features add falls into these places.
    @Test
    func theOrdersNameEveryActionOnce() {
        #expect(
            MessageActionsModel.barOrder.map(\.action)
                == [.addReaction, .reply, .edit, .createThread, .viewThread, .more])
        #expect(
            MessageActionsModel.shiftBarOrder.map(\.action)
                == [
                    .copyId, .copyLink, .markUnread, .pin, .unpin, .reply, .addReaction, .reply,
                    .edit, .createThread, .viewThread, .delete, .more,
                ])
        #expect(
            MessageActionsModel.menuOrder
                == [
                    [.addReaction, .viewReactions],
                    [.edit, .reply, .createThread, .viewThread],
                    [.copyText, .pin, .unpin, .retry, .markUnread, .copyLink],
                    [.removeReactions, .removeAllReactions, .delete],
                    [.copyId],
                ])
        #expect(
            MessageActionsModel.barOrder.map(\.when)
                == [.always, .notEditable, .always, .always, .always, .always])
        #expect(
            MessageActionsModel.shiftBarOrder.map(\.when)
                == [
                    .always, .always, .always, .always, .always, .editable, .always, .notEditable,
                    .always, .always, .always, .always, .withoutDelete,
                ])
        let listed = Set(MessageActionsModel.menuOrder.joined())
            .union(MessageActionsModel.shiftBarOrder.map(\.action))
        #expect(listed == Set(MessageAction.allCases))
    }

    // Reply stands in the first row unless the message can be edited, then in the Shift row;
    // More gives way to Delete.
    @Test
    func aSlotsRuleSaysWhenItFits() {
        typealias When = MessageActionsModel.When
        func fits(_ when: When) -> [Bool] {
            [(false, false), (true, false), (false, true), (true, true)].map {
                when.fits(editable: $0.0, deletable: $0.1)
            }
        }

        #expect(fits(.always) == [true, true, true, true])
        #expect(fits(.editable) == [false, true, false, true])
        #expect(fits(.notEditable) == [true, false, true, false])
        #expect(fits(.withoutDelete) == [true, true, false, false])
    }

    @Test
    func theBarAsksTheStoreEachTime() {
        let message = row(100, allowed(createThread: true))
        #expect(bar(message) == [.createThread, .more])

        store.update { $0.allow(allowed(viewThread: true), message: 100, in: 11) }

        #expect(bar(message) == [.viewThread, .more])
        #expect(store.reads.filter { $0 == .messageActions(id(11), id(100)) }.count == 2)
    }

    // The link is the core's, asked with the row's IDs.
    @Test
    func copyTextAndTheLinkGoToTheHost() {
        let message = row(100, content: "hello **there**")
        let model = model()

        model.perform(.copyText, on: message)
        model.perform(.copyLink, on: message)
        model.perform(.copyLink, on: row(200, in: 20))

        #expect(copied == ["hello **there**", "link 11 100", "link 20 200"])
        #expect(store.reads.contains(.messageLink(id(11), id(100))))
        #expect(store.reads.contains(.messageLink(id(20), id(200))))
    }

    @Test
    func theThreadActionsNameTheMessagesChannel() {
        let model = model()

        model.perform(.createThread, on: row(100, allowed(createThread: true)))
        model.perform(.viewThread, on: row(101, allowed(viewThread: true)))

        #expect(threadsCreated == ["11 100"])
        #expect(threadsViewed == ["101 11"])
    }

    @Test
    func theMarkUnreadItemMarks() async throws {
        model().perform(.markUnread, on: row(100))

        try await eventually { self.store.log.calls.contains(.markUnread(id(11), id(100))) }
        #expect(marks == ["mark 11 100"])
        #expect(failures.isEmpty)
    }

    @Test
    func markUnreadAsksTheAccount() async {
        let model = model()

        await model.markUnread(from: row(100))

        #expect(store.log.calls.contains(.markUnread(id(11), id(100))))
        #expect(failures.isEmpty)
        #expect(marks == ["mark 11 100"])
    }

    @Test
    func aMessageThatCannotBeMarkedIsNotAsked() async {
        await model().markUnread(from: row(100, allowed(markUnread: false)))

        #expect(!store.log.calls.contains(.markUnread(id(11), id(100))))
    }

    @Test(arguments: [
        (RequestError.Network(kind: .connect), MarkAlert.network),
        (.Discord(status: 403, code: 50001, message: "Missing Access"), MarkAlert.permission),
        (.Discord(status: 400, code: 50013, message: "Missing Permissions"), MarkAlert.permission),
        (.Discord(status: 404, code: 10008, message: "Unknown Message"), MarkAlert.problem),
        (.RateLimited(retryAfter: 2), MarkAlert.slowDown),
        (.Closed, MarkAlert.notConnected),
        (.ServerError(status: 502), MarkAlert.problem),
    ])
    func aRefusedMarkSaysSoOnce(error: RequestError, text: String) async {
        account.markUnreadError.withLock { $0 = error }

        await model().markUnread(from: row(100))

        #expect(marks == ["mark 11 100", "undo 100"])
        #expect(failures == [.init(title: "Couldn't Mark as Unread", message: text)])
    }

    // An ack, another mark, another device or a READY took its place: nothing for the user to do.
    @Test
    func aReplacedMarkIsTakenBackWithoutAnAlert() async {
        account.markUnreadOutcome.withLock { $0 = .replaced }

        await model().markUnread(from: row(100))

        #expect(marks == ["mark 11 100", "undo 100"])
        #expect(failures.isEmpty)
    }

    // As Discord sends it, the row's own message has no text.
    func starterRow(showing text: String = "the start", own: String = "") -> MessageListModel.Row {
        let original = message(100, in: 11, content: text)
        let starter = message(300, in: 100, content: own, kind: .threadStarterMessage)
        return MessageListModel.Row(id: id(300), message: starter, starter: .loaded(original))
    }

    // The official client gives the row no bar, no menu and no click (module 875282); asked as
    // the row, the core offers nothing for it, whatever the original allows.
    @Test
    func aStarterRowOffersNothing() async {
        store.update { $0.allow(allowed(createThread: true, viewThread: true), message: 100, in: 11) }
        let unavailable = MessageListModel.Row(
            id: id(300), message: message(300, in: 100, content: "never shown", kind: .threadStarterMessage),
            starter: .unavailable)
        let model = model()

        for row in [starterRow(), starterRow(showing: "", own: "never shown"), unavailable] {
            #expect(model.bar(for: row, shift: false).isEmpty)
            #expect(model.bar(for: row, shift: true).isEmpty)
            #expect(model.menu(for: row).isEmpty)
            await model.markUnread(from: row)
        }

        #expect(marks.isEmpty)
        #expect(!store.log.calls.contains(.markUnread(id(100), id(300))))
        #expect(!store.log.calls.contains(.markUnread(id(11), id(100))))
        let asked = store.reads.filter { if case .messageActions = $0 { true } else { false } }
        #expect(!asked.isEmpty)
        #expect(asked.allSatisfy { $0 == .messageActions(id(100), id(300)) }, "never as the original")
    }
}

// A session with channel 11 open: what its lists' menus and bars do.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class SessionMessageActionsTests {
    let store = FakeStore()
    let account: FakeAccount
    let session: SessionModel

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.add(guild(1))
            state.list([channel(11)], in: 1)
            state.allow(allowed(), message: 100, in: 11)
        }
        session = SessionModel(userId: id(1), account: account) { _ in }
        session.start()
        session.open(.guild(id(1)))
        session.open(channel: id(11))
    }

    @Test
    func aFailedMarkAlertsUntilDismissed() async throws {
        account.markUnreadError.withLock { $0 = .ServerError(status: 502) }
        let list = try #require(session.messages)
        let model = session.messageActions(for: list) { _ in }

        await model.markUnread(from: MessageListModel.Row(id: id(100), message: message(100, in: 11)))

        #expect(session.messageActionFailure?.title == "Couldn't Mark as Unread")
        #expect(session.messageActionFailure?.message == "Discord had a problem. Try again in a moment.")
        session.dismissMessageActionFailure()
        #expect(session.messageActionFailure == nil)
        session.close()
    }

    @Test
    func aMarkMovesTheOpenListsLine() async throws {
        store.update { state in
            state.currentUser = user(1)
            for raw in UInt64(100)...102 {
                state.show(message(raw, in: 11, by: user(2)))
            }
            state.windows[id(11)] = window([100, 101, 102])
            state.readStates[id(11)] = ReadState(acked: id(102), mentions: 0, estimated: false)
            state.allow(allowed(), message: 101, in: 11)
            state.allow(allowed(), message: 100, in: 11)
        }
        let list = try #require(session.messages)
        list.apply(EventBatch([.messagesLoaded(channelId: id(11), first: id(100), last: id(102))]))
        let row = try #require(list.rows.first { $0.id == id(101) })
        #expect(list.newMessagesLine == nil)

        await session.messageActions(for: list) { _ in }.markUnread(from: row)
        #expect(list.newMessagesLine == id(101))

        account.markUnreadError.withLock { $0 = .ServerError(status: 502) }
        await session.messageActions(for: list) { _ in }.markUnread(from: try #require(list.rows.first))
        #expect(list.newMessagesLine == id(101))
        session.close()
    }

    func unreadFrom101() throws -> MessageListModel {
        store.update { state in
            state.currentUser = user(1)
            for raw in UInt64(100)...102 {
                state.show(message(raw, in: 11, by: user(2)))
            }
            state.windows[id(11)] = window([100, 101, 102])
            state.readStates[id(11)] = ReadState(acked: id(102), mentions: 0, estimated: false)
            state.allow(allowed(), message: 101, in: 11)
        }
        let list = try #require(session.messages)
        list.apply(EventBatch([.messagesLoaded(channelId: id(11), first: id(100), last: id(102))]))
        return list
    }

    @Test
    func aReplacedMarkTakesItsLineBack() async throws {
        let list = try unreadFrom101()
        let row = try #require(list.rows.first { $0.id == id(101) })
        account.markUnreadOutcome.withLock { $0 = .replaced }

        await session.messageActions(for: list) { _ in }.markUnread(from: row)

        #expect(list.newMessagesLine == nil)
        #expect(session.messageActionFailure == nil)
        session.close()
    }

    // Both marks are with the core before either is answered; the answers come in either order.
    @Test(arguments: [
        (MarkOutcome.replaced, [101, 100], nil), (.replaced, [100, 101], nil),
        (.marked, [101, 100], 101), (.marked, [100, 101], 101),
    ] as [(MarkOutcome, [UInt64], UInt64?)])
    func aRefusedSecondMarkGoesBackToWhatDiscordHas(
        first: MarkOutcome, order: [UInt64], line: UInt64?
    ) async throws {
        let list = try unreadFrom101()
        store.update { $0.allow(allowed(), message: 100, in: 11) }
        let actions = session.messageActions(for: list) { _ in }
        var marks: [UInt64: (answers: AsyncQueue<Result<MarkOutcome, RequestError>>, done: Task<Void, Never>)] = [:]
        for raw in [101, 100] as [UInt64] {
            let answers = account.holdMark(from: id(raw))
            let row = try #require(list.rows.first { $0.id == id(raw) })
            marks[raw] = (answers, Task { await actions.markUnread(from: row) })
            await answers.pulled(1)
        }
        #expect(list.newMessagesLine == id(100))

        for raw in order {
            marks[raw]?.answers.send(raw == 101 ? .success(first) : .failure(.ServerError(status: 502)))
            await marks[raw]?.done.value
        }

        #expect(list.newMessagesLine == line.map { id($0) })
        #expect(session.messageActionFailure?.title == "Couldn't Mark as Unread")
        session.close()
    }

    // Marked twice from the same message: the first mark's answer isn't the second one's.
    @Test
    func anEarlierMarksAnswerLeavesALaterMarksLine() throws {
        let list = try unreadFrom101()

        let first = list.markUnread(from: id(101))
        _ = list.markUnread(from: id(101))
        first(false)

        #expect(list.newMessagesLine == id(101))
        session.close()
    }

    @Test
    func aFailedSendsButtonsReachTheComposer() async throws {
        let list = try #require(session.messages)
        let model = session.messageActions(for: list) { _ in }
        let failed = MessageListModel.Row(id: id(100), message: message(100, in: 11, delivery: .failed))
        store.update { $0.allow(allowed(delete: true), message: 100, in: 11) }

        model.perform(.delete, on: MessageListModel.Row(id: id(101), message: message(101, in: 11)))
        #expect(!store.log.calls.contains(.discard(id(11), id(101))), "a sent message stays")
        model.perform(.delete, on: failed)
        model.perform(.retry, on: failed)
        try await eventually { self.store.log.calls.contains(.retry(id(11), id(100))) }

        #expect(store.log.calls.contains(.discard(id(11), id(100))))
        session.close()
    }

    func ownMessages() throws -> MessageListModel {
        store.update { state in
            state.show(message(100, in: 11, content: "first"), message(101, in: 11, content: "second"))
            state.windows[id(11)] = window([100, 101])
            state.allow(allowed(edit: true, delete: true), message: 100, in: 11)
            state.allow(allowed(edit: true, delete: true), message: 101, in: 11)
        }
        let list = try #require(session.messages)
        list.apply(EventBatch([.messagesLoaded(channelId: id(11), first: id(100), last: id(101))]))
        return list
    }

    @Test
    func deleteAsksTheSessionAndOnlyItsYesDeletes() async throws {
        let list = try ownMessages()
        let model = session.messageActions(for: list) { _ in }
        let row = try #require(list.rows.first)

        model.perform(.delete, on: row, from: .menu)
        #expect(session.deleteQuestion?.row.message.id == id(100))
        #expect(session.deleteQuestion?.showsTip == true)
        session.answerDeleteQuestion(false)
        #expect(session.deleteQuestion == nil)

        model.perform(.delete, on: row, from: .bar)
        session.answerDeleteQuestion(true)
        try await eventually { self.store.log.calls.contains(.delete(id(11), id(100))) }
        #expect(store.log.calls.filter { $0 == .delete(id(11), id(100)) }.count == 1)
        session.close()
    }

    @Test
    func aQuestionWhoseMessageGoesMeanwhileCloses() throws {
        let list = try ownMessages()
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        #expect(session.deleteQuestion != nil)

        session.apply(EventBatch([.messageDeleted(channelId: id(11), messageId: id(101))]))
        #expect(session.deleteQuestion != nil, "another message's delete leaves it")
        session.apply(EventBatch([.messageDeleted(channelId: id(11), messageId: id(100))]))

        #expect(session.deleteQuestion == nil)
        #expect(!store.log.calls.contains(.delete(id(11), id(100))))
        session.close()
    }

    // A deleted channel takes its messages along without a delete of each.
    @Test
    func aQuestionWhoseChannelIsDeletedMeanwhileCloses() throws {
        let list = try ownMessages()
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        #expect(session.deleteQuestion != nil)

        session.apply(EventBatch([.channelRemoved(channelId: id(12), guildId: id(1))]))
        #expect(session.deleteQuestion != nil, "another channel's removal leaves it")
        session.apply(EventBatch([.channelRemoved(channelId: id(11), guildId: id(1))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    // A channel overwrite took the user's View Channel: the message may no longer be deleted.
    @Test
    func aQuestionWhoseMessageMayNoLongerBeDeletedCloses() throws {
        let list = try ownMessages()
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        store.update { $0.allow(allowed(edit: true, delete: true), message: 101, in: 11) }
        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))
        #expect(session.deleteQuestion != nil, "still open")

        store.update { $0.allow(allowed(), message: 100, in: 11) }
        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    // Removed from a private thread without Manage Threads: Discord sends no delete of it.
    @Test
    func aQuestionInAPrivateThreadTheUserLeftCloses() throws {
        store.update { state in
            var secret = thread(31, in: 11)
            secret.thread?.private = true
            state.channels[id(31)] = secret
            state.permissions[id(31)] = [.viewChannel, .sendMessages, .manageMessages]
            state.show(message(40, in: 31, content: "mine"))
            state.windows[id(31)] = window([40], oldest: true)
            state.allow(allowed(edit: true, delete: true), message: 40, in: 31)
        }
        session.open(channel: id(31))
        let list = try #require(session.messages)
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        #expect(session.deleteQuestion != nil)

        store.update { $0.channels[id(31)]?.thread?.joined = false }
        session.apply(EventBatch([.channelUpdated(channelId: id(31), guildId: id(1))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    // A left server takes its channels along without an event for each.
    @Test
    func aQuestionWhoseServerIsLeftCloses() throws {
        let list = try ownMessages()
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        #expect(session.deleteQuestion != nil)

        session.apply(EventBatch([.guildRemoved(guildId: id(2))]))
        #expect(session.deleteQuestion != nil, "another server's leaves it")
        session.apply(EventBatch([.guildRemoved(guildId: id(1))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    @Test
    func aDeleteQuestionClosesWhenItsChannelGoesBehindTheAgeGate() throws {
        let list = try ownMessages()
        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))
        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))
        #expect(session.deleteQuestion != nil, "still open")

        store.update { $0.ageGates[id(11)] = .ask(server: false) }
        session.apply(EventBatch([.channelUpdated(channelId: id(11), guildId: id(1))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    // Asked as itself, a thread's starter row has no delete, so it asks no question.
    @Test
    func aStarterRowAsksNoDeleteQuestion() throws {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 11)
            state.show(message(31, in: 31, kind: .threadStarterMessage))
            state.windows[id(31)] = window([31], oldest: true)
            state.starters[id(31)] = .loaded(message: message(7, in: 11, content: "the start"))
            state.allow(allowed(edit: true, delete: true), message: 7, in: 11)
        }
        session.open(channel: id(31))
        let list = try #require(session.messages)

        session.messageActions(for: list) { _ in }.perform(.delete, on: try #require(list.rows.first))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    @Test
    func aDeleteInAChannelThatIsntOpenEndsItsKeptEdit() throws {
        store.update { $0.list([channel(11), channel(12)], in: 1) }
        let list = try ownMessages()
        list.editor.start(try #require(list.rows.first))
        list.editor.text = "half typed"
        session.open(channel: id(12))

        store.update { state in
            state.messages[id(100)] = nil
            state.windows[id(11)] = window([101])
        }
        session.apply(EventBatch([.messageDeleted(channelId: id(11), messageId: id(100))]))
        session.open(channel: id(11))

        #expect(session.messages?.editor.editing == nil)
        session.close()
    }

    // The thread was locked while the editor was open: emptying the text asks nothing then.
    @Test
    func anEmptiedEditOfAMessageThatMayNoLongerBeDeletedAsksNothing() throws {
        let list = try ownMessages()
        list.editor.start(try #require(list.rows.last))
        store.update { $0.allow(allowed(edit: true, delete: false), message: 101, in: 11) }
        list.editor.text = ""

        list.editor.save()

        #expect(session.deleteQuestion == nil)
        #expect(list.editor.editing == nil)
        session.close()
    }

    @Test
    func anEmptiedEditsRefusedDeleteAlerts() async throws {
        let list = try ownMessages()
        account.deleteError.withLock { $0 = .Network(kind: .connect) }
        list.editor.start(try #require(list.rows.last))
        list.editor.text = ""
        list.editor.save()

        session.answerDeleteQuestion(true)

        try await eventually { self.session.messageActionFailure != nil }
        #expect(session.messageActionFailure?.title == "Couldn't Delete Message")
        session.close()
    }

    // The channel's list was made again meanwhile: the refusal reaches the new one's editor.
    @Test
    func aRefusalBeforeAskingThatComesAfterAChannelSwitchOpensInTheChannelsNewList() async throws {
        store.update { $0.list([channel(11), channel(12)], in: 1) }
        let list = try ownMessages()
        list.editor.start(try #require(list.rows.last))
        list.editor.text = "changed"
        account.editRefusedEarly.withLock { $0 = .Request(error: .Closed) }
        account.holdEdits.withLock { $0 = true }
        list.editor.save()
        let saving = list.editor.saving
        await account.editReplies.pulled(1)
        weak var first = list
        session.open(channel: id(12))
        session.open(channel: id(11))
        try #require(session.messages !== first)
        #expect(session.messages?.editor.editing == nil)

        account.editReplies.send(())
        await finished(saving)

        #expect(session.messages?.editor.editing?.messageId == id(101))
        #expect(session.messages?.editor.text == "changed")
        session.close()
    }

    @Test
    func aDeleteDiscordRefusesAlerts() async throws {
        let list = try ownMessages()
        account.deleteError.withLock { $0 = .Network(kind: .connect) }

        session.messageActions(for: list) { _ in }.perform(
            .delete, on: try #require(list.rows.first), shift: true)

        try await eventually { self.session.messageActionFailure != nil }
        #expect(session.messageActionFailure?.title == "Couldn't Delete Message")
        session.close()
    }

    @Test
    func rapidShiftDeleteAndOpenQuestionSendOnlyOneDelete() async throws {
        let list = try ownMessages()
        let target = try #require(list.rows.first)
        let actions = session.messageActions(for: list) { _ in }

        // Open delete question, then Shift-delete twice before the first delete task starts.
        actions.perform(.delete, on: target, shift: false)
        #expect(session.deleteQuestion?.row.message.id == target.message.id)
        actions.perform(.delete, on: target, shift: true)
        actions.perform(.delete, on: target, shift: true)
        session.answerDeleteQuestion(true)

        try await eventually {
            self.store.log.calls.contains(.delete(id(11), target.message.id))
        }
        try await Task.sleep(for: .milliseconds(20))
        let deletes = store.log.calls.filter { $0 == .delete(id(11), target.message.id) }
        #expect(deletes.count == 1)
        #expect(session.deleteQuestion == nil)
        session.close()
    }

    @Test
    func theDeleteQuestionGoesWithThePermissionWhicheverBatchComes() throws {
        let list = try ownMessages()
        let target = try #require(list.rows.first)
        session.messageActions(for: list) { _ in }.perform(.delete, on: target)
        #expect(session.deleteQuestion != nil)

        session.apply(EventBatch([.messageInserted(channelId: id(12), messageId: id(999))]))
        #expect(session.deleteQuestion != nil)

        store.update { state in
            state.allow(replying(), message: target.message.id.rawValue, in: 11)
        }
        session.apply(EventBatch([.messageInserted(channelId: id(12), messageId: id(999))]))

        #expect(session.deleteQuestion == nil)
        session.close()
    }

    @Test
    func editStartsTheListsEditor() throws {
        let list = try ownMessages()

        session.messageActions(for: list) { _ in }.perform(.edit, on: try #require(list.rows.last))

        #expect(list.editor.editing?.messageId == id(101))
        session.close()
    }

    @Test
    func anEmptiedEditAsksToDeleteWithoutTheTip() throws {
        let list = try ownMessages()
        list.editor.start(try #require(list.rows.last))
        list.editor.text = ""

        list.editor.save()

        #expect(session.deleteQuestion?.row.message.id == id(101))
        #expect(session.deleteQuestion?.showsTip == false)
        session.close()
    }

    @Test
    func escapeEndsAnEditBeforeAPendingReply() async throws {
        let list = try ownMessages()
        store.update { $0.allow(replying(edit: true), message: 100, in: 11) }
        list.composer.startReply(to: try #require(list.rows.first), shift: false)
        list.editor.start(try #require(list.rows.last))

        #expect(!session.escape(from: id(11)))
        #expect(list.editor.editing == nil)
        #expect(list.composer.reply != nil)
        #expect(!session.escape(from: id(11)))
        #expect(list.composer.reply == nil)
        session.close()
    }

    @Test
    func escapeFromSplitPaneOrThreadFormCancelsUnfocusedEditWithoutFocusingItsComposer() async throws {
        store.update { state in
            state.channels[id(31)] = thread(31, in: 11)
            state.permissions[id(31)] = [.viewChannel, .sendMessages]
            state.windows[id(31)] = window([], oldest: true)
            state.threadCreations[id(11)] = ThreadCreation(public: true, private: false)
        }
        let list = try ownMessages()
        await session.openBeside(thread: id(31), from: id(11))
        let split = try #require(session.split)

        // Unfocused edit in main pane, Escape pressed from split pane.
        list.editor.start(try #require(list.rows.last))
        list.editor.editorFocused = false
        let focusBefore = list.composer.focusRequests
        #expect(!session.escape(from: split.channelId))
        #expect(list.editor.editing == nil)
        #expect(list.composer.focusRequests == focusBefore)

        // Unfocused edit in main pane, Escape pressed while ThreadForm is open.
        session.openThreadForm(in: id(11), from: nil, location: .message)
        list.editor.start(try #require(list.rows.last))
        list.editor.editorFocused = false
        let focusBeforeForm = list.composer.focusRequests
        #expect(!session.escape())
        #expect(list.editor.editing == nil)
        #expect(list.composer.focusRequests == focusBeforeForm)
        session.close()
    }

    // The key found nothing open: a refusal's editor that opens before the lists' turn isn't
    // its to end.
    @Test
    func anEscapeThatFoundNothingOpenLeavesAnEditThatOpensBeforeItsTurn() async throws {
        let list = try ownMessages()

        #expect(session.escape(from: id(11)))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        list.apply(EventBatch([.messageUpdated(channelId: id(11), messageId: id(101))]))
        #expect(list.editor.editing?.messageId == id(101))
        await finished(session.escaping)

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "saved")
        #expect(account.markedRead.current == [id(11)])
        session.close()
    }

    @Test
    func theThreadItemsReachTheSession() async throws {
        store.update { state in
            state.channels[id(101)] = thread(101, in: 11)
            state.threadCreations[id(11)] = ThreadCreation(public: true, private: false)
            state.startable = [id(100)]
            state.show(message(100, in: 11), message(101, in: 11, hasThread: true))
        }
        let list = try #require(session.messages)
        let model = session.messageActions(for: list) { _ in }

        model.perform(.createThread, on: MessageListModel.Row(id: id(100), message: message(100, in: 11)))
        #expect(session.threadForm?.parentId == id(11))
        #expect(session.threadForm?.source?.id == id(100))
        #expect(session.threadForm?.location == .message)

        let parent = message(101, in: 11, hasThread: true)
        model.perform(.viewThread, on: MessageListModel.Row(id: id(101), message: parent))
        try await eventually { self.session.split?.channelId == id(101) }
        session.close()
    }

    // A row of another channel, as a list still showing while the session moved on.
    @Test
    func aMarkInAnotherChannelLeavesTheLine() async throws {
        let list = try unreadFrom101()
        store.update { $0.allow(allowed(), message: 101, in: 12) }

        await session.messageActions(for: list) { _ in }
            .markUnread(from: MessageListModel.Row(id: id(101), message: message(101, in: 12)))

        #expect(store.log.calls.contains(.markUnread(id(12), id(101))))
        #expect(list.newMessagesLine == nil)
        session.close()
    }
}
