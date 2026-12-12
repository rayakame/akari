import Foundation
import Testing

@testable import AkariKit

func editing(delete: Bool = true) -> MessageActions {
    allowed(edit: true, delete: delete)
}

// Channel 10 in guild 1: Ray's 100, the user's 101 and 102, and 103 with only a picture;
// channel 20 beside it.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class EditModelTests {
    let store = FakeStore()
    let account: FakeAccount
    let drafts = Drafts()
    let here: ChannelId = id(10)
    var deleteAsked: [MessageId] = []

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.channels[id(10)] = channel(10, guild: 1)
            state.channels[id(20)] = channel(20, guild: 1)
            state.permissions[id(10)] = [.viewChannel, .sendMessages]
            var picture = message(103, content: "")
            picture.attachments = [
                Attachment(
                    id: id(1), filename: "a.png", title: nil, description: nil, contentType: nil,
                    size: 1, kind: .image, width: 4, height: 4, placeholder: nil, spoiler: false,
                    animated: false,
                    key: .attachment(channelId: id(10), messageId: id(103), attachmentId: id(1)),
                    display: .media, cover: nil)
            ]
            state.show(
                message(100, by: user(2, name: "Ray"), content: "hello"),
                message(101, content: "my first"), message(102, content: "my second"), picture)
            state.windows[id(10)] = window([100, 101, 102, 103])
            state.allow(allowed(), message: 100, in: 10)
            state.allow(editing(), message: 101, in: 10)
            state.allow(editing(), message: 102, in: 10)
            state.allow(editing(), message: 103, in: 10)
        }
    }

    func list(_ channel: UInt64 = 10) -> MessageListModel {
        let list = MessageListModel(
            channelId: id(channel), userId: id(1), account: account, store: store, drafts: drafts)
        list.editor.askDelete = { [unowned self] row in deleteAsked.append(row.message.id) }
        return list
    }

    func row(_ raw: UInt64, in list: MessageListModel) throws -> MessageListModel.Row {
        try #require(list.rows.first { $0.message.id == id(raw) })
    }

    var edits: [CallLog.Call] {
        store.log.actions.filter { call in
            switch call {
            case .edit, .dismissEdit, .delete: true
            default: false
            }
        }
    }

    func updated(_ raw: UInt64, in channel: UInt64 = 10) -> EventBatch {
        EventBatch([.messageUpdated(channelId: id(channel), messageId: id(raw))])
    }

    @Test
    func anEditStartsWithTheMessagesTextAndNoProblem() throws {
        let list = list()

        list.editor.start(try row(101, in: list))

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.editing?.problem == nil)
        #expect(list.editor.text == "my first")
    }

    @Test
    func aMessageTheUserMayNotEditStartsNothing() throws {
        let list = list()

        list.editor.start(try row(100, in: list))

        #expect(list.editor.editing == nil)
        #expect(list.editor.text == "")
    }

    @Test
    func editOnTheMessageBeingEditedKeepsWhatWasTypedAndAsksTheEditorsFocus() throws {
        let list = list()
        list.editor.start(try row(103, in: list))
        list.editor.text = "typed"
        let first = try #require(list.editor.editing)

        list.editor.start(try row(103, in: list))
        #expect(list.editor.text == "typed")
        #expect(list.editor.editing?.opening == first.opening, "nothing new to load")
        #expect(list.editor.editing?.focus == first.focus + 1)

        #expect(list.editNewest(), "Up arrow on the newest, already edited")
        #expect(list.editor.text == "typed")
        #expect(list.editor.editing?.opening == first.opening)
        #expect(list.editor.editing?.focus == first.focus + 2)
        #expect(self.list().editor.text == "typed", "kept for the channel")
    }

    @Test
    func anotherEditInTheChannelReplacesTheFirstAndItsText() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "typed"
        let first = try #require(list.editor.editing?.opening)

        list.editor.start(try row(102, in: list))

        #expect(list.editor.editing?.messageId == id(102))
        #expect(list.editor.text == "my second")
        #expect(try #require(list.editor.editing?.opening) > first, "a new opening fills the editor")
    }

    @Test
    func theEditAndItsTextAreKeptPerChannelAcrossAChannelSwitch() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = "half typed"

        #expect(list(20).editor.editing == nil)
        let back = list()
        #expect(back.editor.editing?.messageId == id(101))
        #expect(back.editor.text == "half typed")
        #expect(back.editor.editing?.opening != first.editor.editing?.opening, "it opens again")
    }

    @Test
    func cancellingEndsItLeavesTheMessageAndGivesTheComposerTheFocus() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        let focus = list.composer.focusRequests

        list.editor.cancel()

        #expect(list.editor.editing == nil)
        #expect(self.list().editor.editing == nil, "gone for the channel")
        #expect(list.composer.focusRequests == focus + 1)
        #expect(edits.isEmpty)
    }

    // The core knows whether a lost request may have changed Discord's text meanwhile.
    @Test(arguments: ["my first", "  my first\n"])
    func anUnchangedSaveLeavesItToTheCoreAndCloses(text: String) async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = text

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
        #expect(edits == [.edit(here, id(101), "my first")])
        #expect(deleteAsked.isEmpty)
    }

    @Test
    func anEmptiedSaveAsksToDeleteTheMessageAndCloses() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = " \n "

        list.editor.save()

        #expect(list.editor.editing == nil)
        #expect(deleteAsked == [id(101)])
        #expect(edits.isEmpty)
    }

    @Test
    func anEmptiedSaveOfAMessageWithAPictureSavesNoText() async throws {
        store.update { $0.messages[id(103)]?.content = "caption" }
        let list = list()
        list.editor.start(try row(103, in: list))
        list.editor.text = ""

        list.editor.save()
        await finished(list.editor.saving)

        #expect(edits == [.edit(here, id(103), "")])
        #expect(deleteAsked.isEmpty)
    }

    // Nitro bought meanwhile: the reason would name a limit that no longer holds.
    @Test
    func aTooLongReasonGoesWhenTheLimitGrowsPastTheText() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = String(repeating: "a", count: 2001)
        list.editor.save()
        #expect(list.editor.editing?.problem == .tooLong(by: 1, limit: 2000))

        store.update { $0.lengthLimit = 4000 }
        list.apply(EventBatch([.currentUserUpdated]))

        #expect(list.editor.editing?.problem == nil)
        #expect(list.editor.text.count == 2001)
    }

    // The limit grew while the channel was closed: the list made on return reads the new one.
    @Test
    func aKeptTooLongReasonIsCheckedAgainstTheLimitWhenTheChannelOpensAgain() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = String(repeating: "a", count: 2001)
        first.editor.save()
        #expect(first.editor.editing?.problem == .tooLong(by: 1, limit: 2000))

        store.update { $0.lengthLimit = 4000 }
        let back = list()

        #expect(back.editor.editing?.messageId == id(101))
        #expect(back.editor.editing?.problem == nil)
        #expect(back.editor.text.count == 2001)
    }

    // Opening another message's refused save from a too-long edit keeps the refusal's reason.
    @Test
    func aRefusalOpenedFromATooLongEditKeepsItsReason() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = String(repeating: "a", count: 2001)
        list.editor.save()
        store.update { state in
            state.messages[id(102)]?.edit = .failed(content: "short", error: .Forbidden)
        }
        list.apply(updated(102))
        #expect(list.editor.editing?.messageId == id(101), "waits while the edit is open")

        list.editor.start(try row(102, in: list))

        #expect(list.editor.editing?.problem == .refused(.Forbidden))
        #expect(self.list().editor.editing?.problem == .refused(.Forbidden), "kept for the channel")
    }

    // The spaces at the ends aren't saved, so they don't count against the limit.
    @Test
    func aTooLongReasonCountsTheTextASaveWouldSend() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        let words = String(repeating: "a", count: 2001)
        list.editor.text = String(repeating: " ", count: 2000) + words
        list.editor.save()
        #expect(list.editor.editing?.problem == .tooLong(by: 1, limit: 2000))

        store.update { $0.lengthLimit = 4000 }
        list.apply(EventBatch([.currentUserUpdated]))
        #expect(list.editor.editing?.problem == nil, "2,001 fit")

        store.update { $0.lengthLimit = 2000 }
        list.apply(EventBatch([.currentUserUpdated]))
        list.editor.save()
        list.editor.text = "  " + String(repeating: "a", count: 2000) + "  "
        #expect(list.editor.editing?.problem == nil, "2,000 fit, the spaces aside")
    }

    @Test
    func aSaveTooLongStaysOpenWithTheReasonAndSendsNothing() throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        let opening = list.editor.editing?.opening
        list.editor.text = String(repeating: "a", count: 2001)

        list.editor.save()

        #expect(list.editor.editing?.problem == .tooLong(by: 1, limit: 2000))
        #expect(list.editor.editing?.opening == opening, "the text stays as typed")
        #expect(list.editor.text.count == 2001)
        #expect(edits.isEmpty)
        list.editor.text = String(repeating: "a", count: 2002)
        #expect(list.editor.editing?.problem == .tooLong(by: 1, limit: 2000), "until the next save")
        list.editor.text = String(repeating: "a", count: 2000)
        #expect(list.editor.editing?.problem == nil, "gone once it fits")
        #expect(list.editor.editing?.opening == opening)
        #expect(
            EditProblem.tooLong(by: 1, limit: 2000).text(locale: Locale(identifier: "en_US"))
                == "This message is 1 character too long. The limit is 2,000.")
    }

    @Test
    func nitrosLimitIsTheCoresAndFollowsTheUser() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = String(repeating: "a", count: 2001)
        store.update { $0.lengthLimit = 4000 }
        list.apply(EventBatch([.currentUserUpdated]))

        list.editor.save()

        #expect(list.editor.editing == nil)
        await finished(list.editor.saving)
        #expect(edits.count == 1)
    }

    @Test
    func aSaveOfExactlyTheLimitGoes() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = String(repeating: "a", count: 2000)

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
        #expect(edits.count == 1)
    }

    // Trimmed away from the reader: the message may still be there, so the edit stays open.
    @Test
    func aSaveOfAMessageTheListNoLongerShowsClosesTheEditorAndSendsNothing() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "changed"
        store.update { $0.windows[id(10)] = window([102, 103]) }
        list.apply(EventBatch([.messagesTrimmed(channelId: here, first: id(102), last: id(103))]))
        #expect(list.editor.editing != nil)

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
        #expect(edits.isEmpty)
    }

    @Test
    func anEmptiedSaveOfAStickerWithTextSavesNoText() async throws {
        store.update { state in
            state.messages[id(103)]?.attachments = []
            state.messages[id(103)]?.content = "caption"
            state.messages[id(103)]?.stickers = [
                Sticker(id: id(7), name: "wave", format: .png, key: .sticker(stickerId: id(7), format: .png))
            ]
        }
        let list = list()
        list.editor.start(try row(103, in: list))
        list.editor.text = ""

        list.editor.save()
        await finished(list.editor.saving)

        #expect(edits == [.edit(here, id(103), "")])
        #expect(deleteAsked.isEmpty)
    }

    @Test
    func theTooLongReasonStaysAcrossAChannelSwitch() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = String(repeating: "a", count: 2001)
        first.editor.save()

        let back = list()

        #expect(back.editor.editing?.problem == .tooLong(by: 1, limit: 2000))
    }

    @Test
    func theCounterShowsFromATenthOfTheLimit() throws {
        let list = list()
        list.editor.start(try row(101, in: list))

        list.editor.text = String(repeating: "a", count: 1799)
        #expect(list.editor.remaining == nil)
        list.editor.text = String(repeating: "a", count: 1800)
        #expect(list.editor.remaining == 200)
        list.editor.text = String(repeating: "a", count: 2001)
        #expect(list.editor.remaining == -1)

        store.update { $0.lengthLimit = 4000 }
        list.apply(EventBatch([.currentUserUpdated]))
        list.editor.text = String(repeating: "a", count: 3599)
        #expect(list.editor.remaining == nil)
        list.editor.text = String(repeating: "a", count: 3600)
        #expect(list.editor.remaining == 400)
    }

    @Test
    func aSaveClosesTheEditorAtOnceAndSendsTheTrimmedTextWithTheRowsIds() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "  my first, edited \n"
        account.holdEdits.withLock { $0 = true }

        list.editor.save()

        #expect(list.editor.editing == nil)
        try await eventually { self.edits == [.edit(self.here, id(101), "my first, edited")] }
        account.editReplies.send(())
        // Before the save starts the edit is nil too; only the answer leaves the text with it.
        try await eventually {
            let message = self.store.messages(channelId: self.here, ids: [id(101)]).first
            return message?.content == "my first, edited" && message?.edit == nil
        }
        list.apply(updated(101))
        #expect(list.editor.editing == nil, "nothing opens after Discord took it")
    }

    @Test
    func aRefusedSaveOpensAgainWithTheSavedTextAndWhyOnce() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "rude words"
        account.editError.withLock { $0 = .MessageBlocked(reason: "Blocked by AutoMod.") }

        list.editor.save()
        await finished(list.editor.saving)
        list.apply(updated(101))

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.editing?.problem == .refused(.MessageBlocked(reason: "Blocked by AutoMod.")))
        #expect(list.editor.text == "rude words")
        #expect(
            edits == [.edit(here, id(101), "rude words"), .dismissEdit(here, id(101))],
            "the core forgets it once the editor has it")
    }

    @Test
    func theMessagesRefusalOpensTheEditorAndTheAnswerAfterItDoesNothing() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "rude words"
        account.editError.withLock { $0 = .Forbidden }
        account.holdEdits.withLock { $0 = true }
        // A failed requirement below would leave the held save waiting for good.
        defer { account.editReplies.finish() }
        list.editor.save()
        // The fake writes `.pending` after it logs the call and before it waits.
        await account.editReplies.pulled(1)

        // The core's event comes before its answer.
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "rude words", error: .Forbidden)
        }
        list.apply(updated(101))
        let opening = try #require(list.editor.editing?.opening)
        list.editor.text = "kinder words"
        account.editReplies.send(())
        await finished(list.editor.saving)

        #expect(list.editor.editing?.opening == opening, "opened once")
        #expect(list.editor.text == "kinder words")
        #expect(list.editor.editing?.problem == .refused(.Forbidden))
        #expect(edits.filter { $0 == .dismissEdit(here, id(101)) }.count == 1)
    }

    @Test
    func aRefusalGivenUpBeforeDiscordsAnswerStaysGivenUp() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "rude words"
        account.editError.withLock { $0 = .Forbidden }
        account.holdEdits.withLock { $0 = true }
        list.editor.save()
        await account.editReplies.pulled(1)
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "rude words", error: .Forbidden)
        }
        list.apply(updated(101))
        #expect(list.editor.editing != nil)

        list.editor.cancel()
        account.editReplies.send(())
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
    }

    @Test
    func aChannelOpenedAgainKeepsItsEditOverARefusal() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = "half typed"
        store.update { state in
            state.messages[id(102)]?.edit = .failed(content: "saved", error: .Forbidden)
        }

        let back = list()

        #expect(back.editor.editing?.messageId == id(101))
        #expect(back.editor.text == "half typed")
        #expect(!edits.contains(.dismissEdit(here, id(102))))
    }

    @Test
    func theAnswerOpensTheEditorAndTheMessagesRefusalAfterItDoesNothing() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "rude words"
        account.editError.withLock { $0 = .Forbidden }

        list.editor.save()
        await finished(list.editor.saving)
        let opening = try #require(list.editor.editing?.opening)
        list.apply(updated(101))

        #expect(list.editor.editing?.opening == opening)
        #expect(list.editor.text == "rude words")
        #expect(edits == [.edit(here, id(101), "rude words"), .dismissEdit(here, id(101))])
    }

    @Test
    func aRefusalBeforeAskingOpensTheEditorWithTheThrownReason() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "new"
        account.editRefusedEarly.withLock { $0 = .Request(error: .InvalidRequest) }

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing?.problem == .refused(.Request(error: .InvalidRequest)))
        #expect(list.editor.text == "new")
    }

    @Test
    func aRefusalOpensWithANewSession() {
        let list = list()
        store.update { state in
            state.messages[id(102)]?.edit = .failed(content: "saved", error: .Forbidden)
        }

        list.apply(EventBatch([.ready]))

        #expect(list.editor.editing?.messageId == id(102))
    }

    @Test
    func aRefusalOfAMessageALoadBringsOpens() {
        store.update { state in
            state.windows[id(10)] = window([102, 103], oldest: false)
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        let list = list()
        #expect(list.editor.editing == nil)

        store.update { $0.windows[id(10)] = window([100, 101, 102, 103]) }
        list.apply(EventBatch([.messagesLoaded(channelId: here, first: id(100), last: id(101))]))

        #expect(list.editor.editing?.messageId == id(101))
    }

    @Test
    func theNewestRefusalOpensFirst() {
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "older", error: .Forbidden)
            state.messages[id(102)]?.edit = .failed(content: "newer", error: .Forbidden)
        }

        let list = list()

        #expect(list.editor.editing?.messageId == id(102))
        list.editor.cancel()
        #expect(list.editor.editing?.messageId == id(101))
    }

    // The editor took the refusal; a row read before the core forgot it still shows `.failed`.
    @Test
    func anEditOfARowReadBeforeTheCoreForgotATakenRefusalTakesTheMessagesText() throws {
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        let list = list()
        #expect(list.editor.editing?.messageId == id(101))
        let stale = try row(101, in: list)

        list.editor.cancel()
        list.editor.start(stale)

        #expect(list.editor.text == "my first")
        #expect(list.editor.editing?.problem == nil)
    }

    @Test
    func aLaterSavesRefusalOpensAgainThoughTheEarlierOneWasTaken() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "rude words"
        account.editError.withLock { $0 = .Forbidden }
        list.editor.save()
        await finished(list.editor.saving)
        list.editor.cancel()

        list.editor.start(try row(101, in: list))
        list.editor.text = "rude again"
        account.holdEdits.withLock { $0 = true }
        list.editor.save()
        await account.editReplies.pulled(1)
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "rude again", error: .Forbidden)
        }
        list.apply(updated(101))

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "rude again")
        account.editReplies.send(())
        await finished(list.editor.saving)
    }

    // The refusal came while the editor was open on its own message: the next save is newer.
    @Test
    func aSaveOfAMessageWhoseRefusalWaitedBehindItsOwnEditorLeavesThatRefusalBehind() async throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "first try", error: .Forbidden)
        }
        list.apply(updated(101))
        #expect(list.editor.editing?.problem == nil, "waits while the edit is open")
        list.editor.text = "second try"

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
        #expect(list.editor.text == "")
        #expect(edits.contains(.edit(here, id(101), "second try")))
    }

    // Saved, opened again while the save waited, refused meanwhile: the call's error waits too.
    @Test
    func aSecondSaveFromAnEditorOpenedWhileTheFirstWaitedLeavesTheFirstsRefusalBehind() async throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "first try"
        account.editError.withLock { $0 = .Forbidden }
        account.holdEdits.withLock { $0 = true }
        defer { account.editReplies.finish() }
        list.editor.save()
        let first = list.editor.saving
        await account.editReplies.pulled(1)
        list.apply(updated(101))
        list.editor.start(try row(101, in: list))
        #expect(list.editor.text == "first try", "the text on its way")
        account.editReplies.send(())
        await finished(first)
        #expect(list.editor.editing?.problem == nil, "waits while the edit is open")

        account.editError.withLock { $0 = nil }
        account.holdEdits.withLock { $0 = false }
        list.editor.text = "second try"
        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
        #expect(list.editor.text == "")
        #expect(store.messages(channelId: here, ids: [id(101)]).first?.content == "second try")
    }

    // The first save's refusal came by the call's error; its row's update comes after Return,
    // read before the core has the second save.
    @Test
    func aRefusalWhoseRowComesAfterTheNextSaveOfItsMessageOpensNothing() async throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "first try"
        account.editError.withLock { $0 = .Forbidden }
        account.holdEdits.withLock { $0 = true }
        defer { account.editReplies.finish() }
        list.editor.save()
        let first = list.editor.saving
        await account.editReplies.pulled(1)
        list.apply(updated(101))
        list.editor.start(try row(101, in: list))
        account.editReplies.send(())
        await finished(first)
        account.editError.withLock { $0 = nil }
        account.holdEdits.withLock { $0 = false }
        list.editor.text = "second try"

        list.editor.save()
        list.apply(updated(101))

        #expect(list.editor.editing == nil, "the row still read the first save's refusal")
        await finished(list.editor.saving)
        #expect(list.editor.editing == nil)
        #expect(store.messages(channelId: here, ids: [id(101)]).first?.content == "second try")
    }

    // The first save is still on its way at Return; Discord's refusal of it reaches the row
    // before the core has the second.
    @Test
    func aRefusalOfASaveReplacedWhileOnItsWayOpensNothing() async throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "first try"
        account.holdEdits.withLock { $0 = true }
        defer { account.editReplies.finish() }
        list.editor.save()
        let first = list.editor.saving
        await account.editReplies.pulled(1)
        list.apply(updated(101))
        list.editor.start(try row(101, in: list))
        list.editor.text = "second try"

        list.editor.save()
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "first try", error: .Forbidden)
        }
        list.apply(updated(101))

        #expect(list.editor.editing == nil)
        account.editReplies.send(())
        await finished(first)
        account.editReplies.send(())
        await finished(list.editor.saving)
        #expect(list.editor.editing == nil)
    }

    // Both refusals are there once the editor is free: the newer save's is the one to open.
    @Test
    func aSaveRefusedBeforeAskingOpensWithItsOwnTextNotTheWaitingRefusals() async throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "first try", error: .Forbidden)
        }
        list.apply(updated(101))
        list.editor.text = "second try"
        account.editRefusedEarly.withLock { $0 = .Request(error: .Closed) }

        list.editor.save()
        await finished(list.editor.saving)

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "second try")
        #expect(list.editor.editing?.problem == .refused(.Request(error: .Closed)))
    }

    // Cancel saved nothing newer: the refusal the user hasn't seen opens as after any edit.
    @Test
    func cancellingAnEditOverItsOwnMessagesWaitingRefusalOpensIt() throws {
        let list = self.list()
        list.editor.start(try row(101, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "first try", error: .Forbidden)
        }
        list.apply(updated(101))

        list.editor.cancel()

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "first try")
        #expect(list.editor.editing?.problem == .refused(.Forbidden))
    }

    @Test
    func cancellingAnEditWithAWaitingRefusalDoesNotFocusTheComposer() throws {
        let list = self.list()
        list.editor.start(try row(102, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        list.apply(updated(101))
        let focus = list.composer.focusRequests

        list.editor.cancel()

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.composer.focusRequests == focus)
    }

    @Test
    func aRefusalWaitsWhileAnotherEditIsOpenAndOpensWhenItEnds() throws {
        let list = list()
        list.editor.start(try row(102, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        list.apply(updated(101))
        #expect(list.editor.editing?.messageId == id(102))

        list.editor.cancel()

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "saved")
    }

    @Test
    func aRefusalOpensTheEditorWhenTheChannelOpensAgain() {
        store.update { state in
            state.messages[id(102)]?.edit = .failed(content: "saved", error: .Forbidden)
        }

        let list = list()

        #expect(list.editor.editing?.messageId == id(102))
        #expect(list.editor.editing?.problem == .refused(.Forbidden))
        #expect(edits == [.dismissEdit(here, id(102))])
    }

    @Test
    func anEditOfARefusedMessageTakesTheSavedText() throws {
        let list = list()
        list.editor.start(try row(102, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        list.apply(updated(101))

        list.editor.start(try row(101, in: list))

        #expect(list.editor.text == "saved")
        #expect(list.editor.editing?.problem == .refused(.Forbidden))
    }

    @Test
    func theEditEndsWhenItsMessageIsDeletedAlsoInABulk() throws {
        let list = list()
        list.editor.start(try row(101, in: list))

        list.apply(
            EventBatch([
                .messageDeleted(channelId: here, messageId: id(100)),
                .messageDeleted(channelId: here, messageId: id(101)),
            ]))

        #expect(list.editor.editing == nil)
        #expect(self.list().editor.editing == nil)
    }

    @Test
    func anotherMessagesDeleteLeavesTheEdit() throws {
        let list = list()
        list.editor.start(try row(101, in: list))

        list.apply(EventBatch([.messageDeleted(channelId: here, messageId: id(100))]))

        #expect(list.editor.editing?.messageId == id(101))
    }

    @Test(arguments: [EditError.Deleted, .Request(error: .Network(kind: .timeout))])
    func aSaveAnsweredAfterItsMessageWentOpensNothing(error: EditError) async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "new"
        account.editError.withLock { $0 = error }
        account.holdEdits.withLock { $0 = true }
        list.editor.save()
        try await eventually { !self.edits.isEmpty }

        store.update { state in
            state.messages[id(101)] = nil
            state.windows[id(10)] = window([100, 102, 103])
        }
        list.apply(EventBatch([.messageDeleted(channelId: here, messageId: id(101))]))
        account.editReplies.send(())
        await finished(list.editor.saving)

        #expect(list.editor.editing == nil)
    }

    // Nothing is left to save to; the row's own deletion says the rest.
    @Test
    func aRefusalForADeletedMessageOpensNothingWhileItsRowStillShows() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "new"
        account.editError.withLock { $0 = .Deleted }

        list.editor.save()
        await finished(list.editor.saving)
        list.apply(updated(101))

        #expect(list.editor.editing == nil)
        list.editor.start(try row(101, in: list))
        #expect(list.editor.text == "my first")
        #expect(list.editor.editing?.problem == nil)
    }

    @Test
    func aKeptEditWhoseMessageWentWhileTheChannelWasClosedIsGone() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = "half typed"
        store.update { state in
            state.messages[id(101)] = nil
            state.windows[id(10)] = window([100, 102, 103])
        }

        let back = list()

        #expect(back.editor.editing == nil)
        #expect(back.composer.focusRequests == 0)
        #expect(self.list().editor.editing == nil, "gone for the channel")
    }

    @Test
    func aKeptEditOfTheNewestMessageThatWentIsGoneToo() throws {
        let first = list()
        first.editor.start(try row(103, in: first))
        store.update { state in
            state.messages[id(103)] = nil
            state.windows[id(10)] = window([100, 101, 102])
        }

        #expect(list().editor.editing == nil)
    }

    @Test
    func aKeptEditOfAMessageBeyondTheLoadedRowsStays() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        first.editor.text = "half typed"
        store.update { $0.windows[id(10)] = window([102, 103], latest: false) }

        let back = list()

        #expect(back.editor.editing?.messageId == id(101))
        #expect(back.editor.text == "half typed")
    }

    @Test
    func aKeptEditWhoseChannelLoadsWithoutItsMessageEnds() throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        store.update { $0.windows[id(10)] = nil }
        let back = list()
        #expect(back.editor.editing?.messageId == id(101), "nothing to tell yet")

        store.update { state in
            state.messages[id(101)] = nil
            state.windows[id(10)] = window([100, 102, 103])
        }
        back.apply(EventBatch([.messagesLoaded(channelId: here, first: id(100), last: id(103))]))

        #expect(back.editor.editing == nil)
        #expect(back.composer.focusRequests == 0)
    }

    @Test
    func aKeptEditWhoseChannelLoadsEmptyEndsOnlyOnceTheEmptyListReachesBothEnds() throws {
        let first = list()
        first.editor.start(try row(103, in: first))
        store.update { state in
            for message: UInt64 in [100, 101, 102, 103] {
                state.messages[id(message)] = nil
            }
            state.windows[id(10)] = window([])
        }
        #expect(list().editor.editing?.messageId == id(103), "older messages may hold it")

        store.update { $0.windows[id(10)] = window([], oldest: true, stale: true) }
        #expect(list().editor.editing?.messageId == id(103), "the disk's copy says nothing")

        store.update { $0.windows[id(10)] = window([], oldest: true) }
        let back = list()

        #expect(back.editor.editing == nil)
        #expect(self.list().editor.editing == nil, "gone for the channel")
    }

    // An empty page in an empty window changes nothing the core would tell.
    @Test
    func aKeptEditEndsWhenItsChannelsPageLoadsEmptyWithoutABatch() async throws {
        let first = list()
        first.editor.start(try row(103, in: first))
        store.update { state in
            for message: UInt64 in [100, 101, 102, 103] {
                state.messages[id(message)] = nil
            }
            state.windows[id(10)] = nil
        }
        let back = list()
        #expect(back.editor.editing?.messageId == id(103))
        account.windowAfterLoad.withLock { $0 = window([], oldest: true) }

        await back.open()

        #expect(back.editor.editing == nil)
    }

    // The user left while a page loaded and edits another message in the channel's new list.
    @Test
    func aRetiredListsPageLeavesTheChannelsEditAlone() async throws {
        let first = list()
        first.editor.start(try row(101, in: first))
        account.holdLoads.withLock { $0 = true }
        let loading = Task { await first.jumpToPresent() }
        await account.loadReplies.pulled(1)
        first.retire()
        store.update { state in
            state.messages[id(101)] = nil
            state.windows[id(10)] = window([100, 102, 103])
        }
        let back = list()
        back.editor.start(try row(102, in: back))
        back.editor.text = "typing"

        account.loadReplies.send(nil)
        await loading.value

        #expect(self.list().editor.editing?.messageId == id(102))
        #expect(self.list().editor.text == "typing")
    }

    // A refusal waits behind the channel's open edit and opens once that one ends, also when a
    // page with no batch shows the edited message gone.
    @Test
    func aRefusalThatWaitedBehindAnEditAPageEndsOpensWithThatPage() async throws {
        let list = list()
        list.editor.start(try row(102, in: list))
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "saved", error: .Forbidden)
        }
        list.apply(updated(101))
        try #require(list.editor.editing?.messageId == id(102), "the refusal waits")
        store.update { state in
            state.messages[id(102)] = nil
            state.windows[id(10)] = window([100, 101, 103])
        }

        await list.jumpToPresent()

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "saved")
    }

    // The retry's own batch hasn't come; the load reuses the row that still shows the refusal.
    @Test
    func aPageAfterARetryDoesntReopenTheRefusalTheRetryAnswered() async throws {
        let list = list()
        store.update { state in
            state.messages[id(101)]?.edit = .failed(content: "rude words", error: .Forbidden)
        }
        list.apply(updated(101))
        #expect(list.editor.editing?.messageId == id(101))
        list.editor.text = "kind words"
        account.holdEdits.withLock { $0 = true }
        list.editor.save()
        #expect(list.editor.editing == nil)

        await list.jumpToPresent()

        #expect(list.editor.editing == nil)
        account.editReplies.send(())
        await finished(list.editor.saving)
    }

    // The disk's copy may be older than the message, which the page then brings.
    @Test
    func aKeptEditStaysWhileTheChannelShowsTheDisksCopyWithoutItsMessage() throws {
        let first = list()
        first.editor.start(try row(103, in: first))
        first.editor.text = "half typed"
        store.update { $0.windows[id(10)] = nil }
        let back = list()

        store.update { $0.windows[id(10)] = window([100, 101, 102], stale: true) }
        back.apply(EventBatch([.messagesStale(channelId: here)]))
        #expect(back.editor.editing?.messageId == id(103), "the disk's copy says nothing")
        #expect(self.list().editor.editing?.messageId == id(103), "nor when the list opens on it")

        store.update { $0.windows[id(10)] = window([100, 101, 102, 103]) }
        back.apply(EventBatch([.messagesRefreshed(channelId: here)]))
        #expect(back.editor.editing?.messageId == id(103))
        #expect(back.editor.text == "half typed")
    }

    @Test
    func anEditItsMessagesDeletionEndsAsksTheFocusOnlyWhenTheEditorHadIt() throws {
        let list = list()
        list.editor.start(try row(101, in: list))

        list.apply(EventBatch([.messageDeleted(channelId: here, messageId: id(101))]))
        #expect(list.editor.editing == nil)
        #expect(list.composer.focusRequests == 0, "the user may be typing elsewhere")

        list.editor.start(try row(102, in: list))
        list.editor.editorFocused = true
        list.apply(EventBatch([.messageDeleted(channelId: here, messageId: id(102))]))
        #expect(list.composer.focusRequests == 1)
    }

    // Asked as itself, a thread's starter row has no edit, though the user may edit its message.
    @Test
    func aStarterRowOpensNoEditor() throws {
        store.update { state in
            state.show(message(7, in: 10, content: "the start"))
            state.allow(editing(), message: 7, in: 10)
            state.channels[id(31)] = thread(31, in: 10)
            state.show(message(31, in: 31, kind: .threadStarterMessage))
            state.windows[id(31)] = window([31], oldest: true)
            state.starters[id(31)] = .loaded(message: message(7, in: 10, content: "the start"))
        }
        let list = list(31)

        list.editor.start(try row(31, in: list))

        #expect(list.editor.editing == nil)
        #expect(list.editor.text == "")
    }

    // Both panes held the refused row while other edits were open; the parent took the refusal.
    @Test
    func aRefusalTakenInOnePaneDoesntOpenAgainFromTheOtherPanesCopy() async throws {
        store.update { state in
            state.show(message(7, in: 10, content: "the start"))
            state.windows[id(10)] = window([7, 100, 101, 102, 103])
            state.allow(editing(), message: 7, in: 10)
            state.channels[id(31)] = thread(31, in: 10)
            state.show(message(31, in: 31, kind: .threadStarterMessage), message(32, in: 31, content: "mine"))
            state.windows[id(31)] = window([31, 32], oldest: true)
            state.starters[id(31)] = .loaded(message: message(7, in: 10, content: "the start"))
            state.allow(editing(), message: 32, in: 31)
        }
        let parent = list()
        let split = list(31)
        parent.editor.start(try row(7, in: parent))
        parent.editor.text = "changed"
        account.holdEdits.withLock { $0 = true }
        parent.editor.save()
        let saving = parent.editor.saving
        await account.editReplies.pulled(1)
        parent.editor.start(try row(101, in: parent))
        split.editor.start(try row(32, in: split))
        store.update { state in
            var refused = message(7, in: 10, content: "the start")
            refused.edit = .failed(content: "changed", error: .Forbidden)
            state.show(refused)
            state.starters[id(31)] = .loaded(message: refused)
        }
        parent.apply(updated(7))
        split.apply(updated(31, in: 31))

        parent.editor.cancel()
        #expect(parent.editor.editing?.messageId == id(7), "the pane that saved takes it")
        split.editor.cancel()

        #expect(split.editor.editing == nil)
        account.editReplies.send(())
        await finished(saving)
    }

    @Test
    func aRefusalBeforeAskingWaitsWhileAnotherEditIsOpenAndOpensWhenItEnds() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "new"
        account.editRefusedEarly.withLock { $0 = .Request(error: .InvalidRequest) }
        list.editor.save()
        list.editor.start(try row(102, in: list))

        await finished(list.editor.saving)
        #expect(list.editor.editing?.messageId == id(102))
        list.editor.cancel()

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "new")
        #expect(list.editor.editing?.problem == .refused(.Request(error: .InvalidRequest)))
    }

    // The earlier save's answer, after the later save started, isn't the later one's.
    @Test
    func aRefusalBeforeAskingAfterAnEarlierSavesAnswerStillOpensTheEditor() async throws {
        let list = list()
        account.holdEdits.withLock { $0 = true }
        list.editor.start(try row(101, in: list))
        list.editor.text = "first"
        list.editor.save()
        let first = list.editor.saving
        await account.editReplies.pulled(1)
        list.editor.start(try row(101, in: list))
        list.editor.text = "second"
        account.editRefusedEarly.withLock { $0 = .Request(error: .InvalidRequest) }
        list.editor.save()
        await account.editReplies.pulled(2)

        account.editReplies.send(())
        await finished(first)
        account.editReplies.send(())
        await finished(list.editor.saving)

        #expect(list.editor.editing?.messageId == id(101))
        #expect(list.editor.text == "second")
        #expect(list.editor.editing?.problem == .refused(.Request(error: .InvalidRequest)))
    }

    @Test
    func aSupersededSaveBeforeItsTaskStartsDoesNotSendTheStaleText() async throws {
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "first"
        list.editor.save()
        let first = list.editor.saving

        list.editor.start(try row(101, in: list))
        list.editor.text = "second"
        list.editor.save()
        let second = list.editor.saving

        await finished(first)
        await finished(second)

        #expect(edits == [.edit(here, id(101), "second")])
    }

    @Test
    func upArrowEditsTheNewestLoadedMessageTheUserMayEdit() {
        let list = list()

        #expect(list.editNewest())
        #expect(list.editor.editing?.messageId == id(103))

        store.update { $0.allow(allowed(), message: 103, in: 10) }
        #expect(list.editNewest())
        #expect(list.editor.editing?.messageId == id(102))
    }

    // The core has the message before the list's batch brings its row.
    @Test
    func upArrowEditsTheNewestRowTheUserMayEditWhenTheCoresNewestIsNoRowYet() {
        let list = list()
        store.update { state in
            state.show(message(104, content: "just sent"))
            state.windows[id(10)] = window([100, 101, 102, 103, 104])
            state.allow(editing(), message: 104, in: 10)
        }

        #expect(list.editNewest())
        #expect(list.editor.editing?.messageId == id(103))
    }

    @Test
    func upArrowWithNothingToEditDoesNothing() {
        store.update { state in
            for raw: UInt64 in [101, 102, 103] {
                state.allow(allowed(), message: raw, in: 10)
            }
        }
        let list = list()

        #expect(!list.editNewest())
        #expect(list.editor.editing == nil)
    }

    @Test
    func upArrowDoesNotScanOtherUsersRowsWithMessageActions() {
        let others = (200...219).map { message($0, by: user(2, name: "Ray"), content: "other \($0)") }
        store.update { state in
            for msg in others {
                state.show(msg)
                state.allow(allowed(), message: msg.id.rawValue, in: 10)
            }
            state.windows[id(10)] = window(others.map(\.id.rawValue))
        }
        let empty = list()
        store.log.forget()

        #expect(!empty.editNewest())
        let emptyReads = store.reads.filter {
            if case .messageActions = $0 { true } else { false }
        }
        #expect(emptyReads.isEmpty, "short-circuit when newestEditableMessage is nil")

        // Fallback when newestEditableMessage is not yet in rows skips other authors' rows.
        store.update { state in
            state.windows[id(10)] = window([101] + others.map(\.id.rawValue))
        }
        let fallback = list()
        store.update { state in
            state.show(message(104, content: "just sent"))
            state.windows[id(10)] = window([101] + others.map(\.id.rawValue) + [104])
            state.allow(editing(), message: 104, in: 10)
        }
        store.log.forget()

        #expect(fallback.editNewest())
        #expect(fallback.editor.editing?.messageId == id(101))
        let scanned = store.reads.compactMap { read -> MessageId? in
            if case .messageActions(_, let messageId) = read { messageId } else { nil }
        }
        #expect(Set(scanned) == [id(101)])
    }

    // Nothing says where it was saved: the message's own row opens it, never a starter row.
    @Test
    func aStarterRowOpensNoRefusalOfTheMessageItShows() {
        store.update { state in
            var original = message(7, in: 10, content: "the start")
            original.edit = .failed(content: "the new start", error: .Forbidden)
            state.show(original)
            state.windows[id(10)] = window([7, 100, 101, 102, 103])
            state.allow(editing(), message: 7, in: 10)
            state.channels[id(31)] = thread(31, in: 10)
            state.show(message(31, in: 31, kind: .threadStarterMessage))
            state.windows[id(31)] = window([31], oldest: true)
            state.starters[id(31)] = .loaded(message: original)
        }

        let threadList = list(31)

        #expect(threadList.editor.editing == nil)
        #expect(edits.isEmpty, "the refusal stays the parent's")

        let parent = list()

        #expect(parent.editor.editing?.messageId == id(7))
        #expect(parent.editor.text == "the new start")
        #expect(edits == [.dismissEdit(here, id(7))])
    }

    @Test
    func cancelPendingInputEndsTheEditBeforeAPendingReply() throws {
        store.update { $0.allow(replying(edit: true), message: 100, in: 10) }
        let list = list()
        list.composer.startReply(to: try row(100, in: list), shift: false)
        list.editor.start(try row(101, in: list))

        #expect(list.cancelPendingInput())
        #expect(list.editor.editing == nil)
        #expect(list.composer.reply != nil)

        #expect(list.cancelPendingInput())
        #expect(list.composer.reply == nil)

        #expect(!list.cancelPendingInput())
    }

    @Test
    func escapeEndsTheEditBeforeAPendingReplyAndMarkingRead() async throws {
        store.update { $0.allow(replying(edit: true), message: 100, in: 10) }
        let list = list()
        list.composer.startReply(to: try row(100, in: list), shift: false)
        list.editor.start(try row(101, in: list))

        await list.escape()
        #expect(list.editor.editing == nil)
        #expect(list.composer.reply != nil)

        await list.escape()
        #expect(list.composer.reply == nil)
        #expect(account.markedRead.current.isEmpty)

        await list.escape()
        #expect(account.markedRead.current == [here])
    }

    // A reconnect ends the session, not the user's text: a save still on its way opens its
    // refusal in the new one, and only the closed connection's reason goes.
    @Test
    func aReconnectKeepsEditRefusalsAndDropsOnlyTheClosedConnectionsReason() async throws {
        store.update { state in
            state.show(message(104, content: "my third"))
            state.windows[id(10)] = window([100, 101, 102, 103, 104])
            state.allow(editing(), message: 104, in: 10)
        }
        let session = SessionModel(
            userId: id(1), account: account, memory: AccountMemory(defaults: MemoryDefaults()), drafts: drafts
        ) { _ in }
        let list = list()

        // On their way when the session closes: Discord blocks one, the closed account the other.
        account.holdEdits.withLock { $0 = true }
        account.editRefusedEarly.withLock { $0 = .MessageBlocked(reason: "Blocked words.") }
        list.editor.start(try row(101, in: list))
        list.editor.text = "on its way"
        list.editor.save()
        let blocked = list.editor.saving
        await account.editReplies.pulled(1)
        account.editRefusedEarly.withLock { $0 = .Request(error: .Closed) }
        list.editor.start(try row(104, in: list))
        list.editor.text = "late"
        list.editor.save()
        let late = list.editor.saving
        await account.editReplies.pulled(2)

        // Refused as not connected: the open edit, and one waiting for its editor.
        account.holdEdits.withLock { $0 = false }
        list.editor.start(try row(102, in: list))
        list.editor.text = "keep me"
        list.editor.save()
        await finished(list.editor.saving)
        list.editor.reopenRefused()
        #expect(drafts.edits[here]?.problem == .refused(.Request(error: .Closed)))
        drafts.recordThrownRefusal(
            id(103), channel: here, guild: id(1), text: "queued", error: .Request(error: .Closed))

        let saves = drafts.saves
        session.keepUnsentAsDrafts()
        session.close()

        #expect(drafts.saves == saves, "an old save's answer can't pass for a newer save's")
        #expect(drafts.takenRefusals.isEmpty)
        #expect(drafts.refusalWaits == nil)
        #expect(drafts.edits[here]?.text == "keep me")
        #expect(drafts.edits[here]?.problem == nil)

        let next = SessionModel(
            userId: id(1), account: account, memory: AccountMemory(defaults: MemoryDefaults()), drafts: drafts
        ) { _ in }
        defer { next.close() }
        account.editReplies.send(())
        account.editReplies.send(())
        await finished(blocked)
        await finished(late)

        let reopened = self.list()
        #expect(reopened.editor.editing?.messageId == id(102))
        #expect(reopened.editor.editing?.problem == nil)
        #expect(reopened.editor.text == "keep me")

        reopened.editor.cancel()
        #expect(reopened.editor.editing?.messageId == id(104))
        #expect(reopened.editor.editing?.problem == nil)
        #expect(reopened.editor.text == "late")

        reopened.editor.cancel()
        #expect(reopened.editor.editing?.messageId == id(103))
        #expect(reopened.editor.editing?.problem == nil)
        #expect(reopened.editor.text == "queued")

        reopened.editor.cancel()
        #expect(reopened.editor.editing?.messageId == id(101))
        #expect(
            reopened.editor.editing?.problem == .refused(.MessageBlocked(reason: "Blocked words.")))
        #expect(reopened.editor.text == "on its way")
    }

    @Test
    func sessionPrunesEditDraftsOnChannelAndGuildRemovalAndReadyWhilePreservingOutages() throws {
        let session = SessionModel(
            userId: id(1), account: account, memory: AccountMemory(defaults: MemoryDefaults()), drafts: drafts
        ) { _ in }
        defer { session.close() }

        // 1. Removed channel prunes its edit draft and refusals.
        let list = list()
        list.editor.start(try row(101, in: list))
        list.editor.text = "channel draft"
        drafts.recordThrownRefusal(
            id(102), channel: here, guild: id(1), text: "x", error: .Request(error: .InvalidRequest))
        drafts.takeRefusal(id(103), channel: here, guild: id(1))
        #expect(drafts.edits[here] != nil)
        session.apply(EventBatch([.channelRemoved(channelId: here, guildId: id(1))]))
        #expect(drafts.edits[here] == nil)
        #expect(drafts.thrownRefusals.isEmpty)
        #expect(drafts.takenRefusals.isEmpty)

        // 2. Removed guild prunes its channels' edit drafts and refusals.
        let list2 = self.list()
        list2.editor.start(try row(101, in: list2))
        list2.editor.text = "guild draft"
        #expect(drafts.edits[here]?.text == "guild draft")
        drafts.recordThrownRefusal(
            id(102), channel: here, guild: id(1), text: "x", error: .Request(error: .InvalidRequest))
        drafts.takeRefusal(id(103), channel: here, guild: id(1))
        session.apply(EventBatch([.guildRemoved(guildId: id(1))]))
        #expect(drafts.edits[here] == nil)
        #expect(drafts.thrownRefusals.isEmpty)
        #expect(drafts.takenRefusals.isEmpty)

        // 3. READY with guild unavailable preserves edit draft; READY without channel & not unavailable prunes it.
        let list3 = self.list()
        list3.editor.start(try row(101, in: list3))
        list3.editor.text = "outage draft"
        #expect(drafts.edits[here]?.text == "outage draft")
        store.update { state in
            state.channels[here] = nil
            state.unavailableGuildIds = [id(1)]
        }
        session.apply(EventBatch([.ready]))
        #expect(drafts.edits[here]?.text == "outage draft", "draft preserved across temporary guild outage")

        store.update { state in
            state.unavailableGuildIds = []
        }
        session.apply(EventBatch([.ready]))
        #expect(drafts.edits[here] == nil, "draft pruned once channel is gone outside an outage")

        // 4. Guild recovery (guildAdded -> guildListChanged) omitting a channel prunes its edit draft.
        store.update { state in
            state.list([channel(10)], in: 1)
            state.show(message(101, in: 10, content: "mine"))
            state.windows[here] = window([101])
            state.allow(editing(), message: 101, in: 10)
        }
        let list4 = self.list()
        list4.editor.start(try row(101, in: list4))
        list4.editor.text = "lost during outage"
        #expect(drafts.edits[here]?.text == "lost during outage")
        store.update { state in
            state.channels[here] = nil
            state.unavailableGuildIds = []
        }
        session.apply(EventBatch([.guildAdded(guildId: id(1))]))
        #expect(drafts.edits[here] == nil, "draft pruned on guild recovery omitting the channel")
    }

    @Test
    func takenRefusalsAreCappedInFifoOrderWhileThrownOnesAllWait() {
        for raw: UInt64 in 1...20 {
            drafts.recordThrownRefusal(
                id(raw), channel: here, guild: id(1), text: "t\(raw)",
                error: .Request(error: .InvalidRequest))
            drafts.takeRefusal(id(raw), channel: here, guild: id(1))
        }
        #expect(drafts.thrownRefusals.count == 20, "a refused text waits for its editor however many wait")
        #expect(drafts.takenRefusals.count == Drafts.refusalLimit)
        for evicted: UInt64 in 1...4 {
            #expect(drafts.thrownRefusals[id(evicted)]?.text == "t\(evicted)")
            #expect(!drafts.hasTakenRefusal(id(evicted)))
        }
        for kept: UInt64 in 5...20 {
            #expect(drafts.thrownRefusals[id(kept)] != nil)
            #expect(drafts.hasTakenRefusal(id(kept)))
        }

        // Overwriting the oldest kept key refreshes its eviction order.
        drafts.recordThrownRefusal(
            id(5), channel: here, guild: id(1), text: "t5-refreshed",
            error: .Request(error: .InvalidRequest))
        drafts.takeRefusal(id(5), channel: here, guild: id(1))
        drafts.takeRefusal(id(21), channel: here, guild: id(1))
        #expect(drafts.thrownRefusals[id(5)]?.text == "t5-refreshed")
        #expect(drafts.hasTakenRefusal(id(5)))
        #expect(!drafts.hasTakenRefusal(id(6)))
        #expect(drafts.hasTakenRefusal(id(21)))

        drafts.forget([here: [id(20)]])
        #expect(drafts.thrownRefusals[id(20)] == nil)
        #expect(!drafts.hasTakenRefusal(id(20)))
    }
}

@Suite
struct EditProblemTests {
    private func text(_ problem: EditProblem) -> String {
        problem.text(locale: Locale(identifier: "en_US"))
    }

    @Test
    func autoModsReasonIsDiscordsAndItsOwnWordsWithoutOne() {
        #expect(text(.refused(.MessageBlocked(reason: "Blocked words."))) == "Blocked words.")
        #expect(
            text(.refused(.MessageBlocked(reason: "")))
                == "This message can't be edited because it contains content blocked by this "
                + "community. The message may also be viewed by the community owners.")
    }

    @Test
    func theEditLimitSaysTheMinutesRoundedUp() {
        let start = "To keep announcements speedy, published messages can only be edited 3 times "
            + "per hour. Please try again in "
        #expect(text(.refused(.TooManyEdits(retryAfter: 61))) == start + "2 minutes.")
        #expect(text(.refused(.TooManyEdits(retryAfter: 30))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: nil))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: 0))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: -10))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: 1e300))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: .infinity))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: -.infinity))) == start + "1 minute.")
        #expect(text(.refused(.TooManyEdits(retryAfter: .nan))) == start + "1 minute.")
    }

    @Test
    func aRateLimitsWaitIsSaidInSecondsThenMinutes() {
        let wait = { (seconds: TimeInterval) in
            self.text(.refused(.RateLimited(retryAfter: seconds)))
        }
        #expect(wait(1) == "You're editing too quickly. Try again in 1 second.")
        #expect(wait(59) == "You're editing too quickly. Try again in 59 seconds.")
        #expect(wait(60) == "You're editing too quickly. Try again in 1 minute.")
        #expect(wait(90) == "You're editing too quickly. Try again in 2 minutes.")
        #expect(wait(1e300) == "You're editing too quickly. Try again in a moment.", "no number that big")
        #expect(wait(.infinity) == "You're editing too quickly. Try again in a moment.")
        #expect(wait(0) == "You're editing too quickly. Try again in a moment.")
        #expect(wait(-5) == "You're editing too quickly. Try again in a moment.")
        #expect(wait(-.infinity) == "You're editing too quickly. Try again in a moment.")
        #expect(wait(.nan) == "You're editing too quickly. Try again in a moment.")
    }

    @Test
    func theOtherRefusalsSayWhy() {
        #expect(text(.refused(.Forbidden)) == "You don't have permission to edit this message.")
        #expect(text(.refused(.Deleted)) == "This message was deleted.")
        #expect(text(.refused(.RateLimited(retryAfter: 5))) == "You're editing too quickly. Try again in 5 seconds.")
        #expect(text(.refused(.RateLimited(retryAfter: nil))) == "You're editing too quickly. Try again in a moment.")
        #expect(
            text(.refused(.Request(error: .Network(kind: .timeout))))
                == "Akari couldn't reach Discord. Check your connection, then save again.")
        #expect(text(.refused(.Request(error: .ServerError(status: 502)))) == "Discord had a problem. Try again in a moment.")
        #expect(
            text(.refused(.Request(error: .Discord(status: 400, code: 50035, message: "Invalid"))))
                == "Discord refused this edit as too long or malformed.")
        #expect(text(.refused(.Request(error: .TooLong(limit: 2000)))) == "This message is longer than 2,000 characters.")
        #expect(text(.refused(.Request(error: .Closed))) == "Akari isn't connected. Reconnect to edit messages.")
        #expect(
            text(.refused(.Request(error: .Discord(status: 400, code: 50006, message: "Cannot send an empty message"))))
                == "Discord refused this edit: Cannot send an empty message")
        #expect(text(.refused(.Request(error: .InvalidRequest))) == "This message can't be edited now.")
    }
}
