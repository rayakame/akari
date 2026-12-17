import Foundation
import Testing

@testable import AkariKit

// The inbox in the session: the title bar's button and ⌘I, the other popouts, the open server for
// "this server", and Jump. The places are `stageInbox`'s.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class InboxSessionTests {
    let store = FakeStore()
    let account: FakeAccount
    let memory = AccountMemory(defaults: MemoryDefaults())

    init() {
        account = FakeAccount(store: store)
        stageInbox(store)
    }

    func mention(_ raw: UInt64, in channel: UInt64 = 11) -> Message {
        message(raw, in: channel, by: inboxRay)
    }

    func mentions(_ raws: [UInt64], in channel: UInt64 = 11, more: Bool = false, state: MentionsState = .loaded)
        -> MentionsPage
    {
        mentioned(raws.map { mention($0, in: channel) }, more: more, state: state)
    }

    func session(at place: SessionModel.Place = .guild(id(1)), channel: UInt64? = 11) -> SessionModel {
        let session = testSession(userId: id(1), account: account, memory: memory)
        session.start()
        session.open(place)
        if let channel {
            session.open(channel: id(channel))
        }
        return session
    }

    func opened(_ session: SessionModel) async throws -> InboxModel {
        session.toggleInbox()
        let inbox = try #require(session.inbox)
        await inbox.open()
        return inbox
    }

    func count(_ call: CallLog.Call) -> Int {
        store.log.calls.filter { $0 == call }.count
    }

    var inboxCalls: [CallLog.Call] {
        store.log.actions.filter { call in
            switch call {
            case .setInboxOpen, .setMentionsFilter, .loadMentions, .loadMoreMentions, .removeMention: true
            default: false
            }
        }
    }

    @Test
    func jumpClosesThePopoutUnlessShiftIsHeldAndAcksNothing() async throws {
        store.update { $0.mentions = mentioned([self.mention(2), self.mention(102, in: 12)]) }
        let session = session()
        let list = try #require(session.messages)
        let inbox = try await opened(session)

        inbox.jump(to: try #require(inbox.rows.first), shift: true)
        #expect(session.inbox === inbox)
        await finished(session.jumping)
        #expect(list.messageJump?.messageId == id(2))

        inbox.jump(to: try #require(inbox.rows.last), shift: false)
        #expect(session.inbox == nil)
        #expect(session.messages?.channelId == id(12))
        #expect(session.messages?.jumpOnOpen == id(102))
        #expect(inboxCalls.last == .setInboxOpen(false))
        #expect(account.markedRead.current.isEmpty)
        #expect(!store.log.actions.contains { if case .removeMention = $0 { true } else { false } })
        session.close()
    }

    // Akari doesn't open a voice or stage channel's chat yet: as a notification's click, its server.
    @Test(arguments: [ChannelType.guildVoice, .guildStageVoice])
    func jumpToAVoiceChatsMentionOpensItsServer(kind: ChannelType) async throws {
        store.update { state in
            state.channels[id(13)] = channel(13, kind: kind, name: "Lounge")
            state.mentions = mentioned([self.mention(103, in: 13)])
        }
        let session = session(at: .guild(id(2)), channel: 41)
        let inbox = try await opened(session)

        inbox.jump(to: try #require(inbox.rows.first), shift: false)

        #expect(session.place == .guild(id(1)))
        #expect(session.inbox == nil)
        session.close()
    }

    @Test
    func goingHomeInThisServerModeFallsBackToAllServers() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        let session = session()
        let inbox = try await opened(session)

        session.open(.home)

        #expect(inbox.filter.allServers)
        #expect(memory.inboxFilter.allServers)
        #expect(inboxCalls.last(where: { if case .setMentionsFilter = $0 { true } else { false } }) == .setMentionsFilter(allMentions))
        try await eventually { self.count(.loadMentions) == 2 }
        session.close()
    }

    @Test
    func changingServersInThisServerModeAsksAgain() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        let session = session()
        _ = try await opened(session)
        #expect(count(.loadMentions) == 1)

        session.open(.guild(id(2)))

        #expect(inboxCalls.contains(.setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(2)))))
        try await eventually { self.count(.loadMentions) == 2 }
        session.close()
    }

    @Test
    func changingServersWithAllServersAsksNothing() async throws {
        let session = session()
        let inbox = try await opened(session)

        session.open(.guild(id(2)))
        await finished(inbox.pendingLoad)

        #expect(inbox.pendingLoad == nil)
        #expect(inboxCalls == [.setInboxOpen(true), .loadMentions])
        session.close()
    }

    // The core never hears of a closed inbox's server: the next inbox sets the filter.

    @Test
    func aClosedInboxLeavesTheFilterToItsNextOpening() async throws {
        memory.inboxFilter = InboxFilter(allServers: false)
        let session = session()
        _ = try await opened(session)
        session.toggleInbox()
        store.log.forget()

        session.open(.guild(id(2)))
        #expect(inboxCalls.isEmpty)
        _ = try await opened(session)

        #expect(
            inboxCalls == [
                .setMentionsFilter(MentionsFilter(everyone: true, roles: true, guildId: id(2))), .setInboxOpen(true),
                .loadMentions,
            ])
        session.close()
    }

    @Test
    func togglingOpensAndClosesTheInboxAndTheCoreHearsIt() async throws {
        let session = session()
        let inbox = try await opened(session)

        session.toggleInbox()

        #expect(session.inbox == nil)
        #expect(inboxCalls.last == .setInboxOpen(false))
        await inbox.open()
        #expect(count(.setInboxOpen(true)) == 1, "a closed model asks nothing")
        session.close()
    }

    @Test
    func theInboxDoesNothingUnderAModal() async throws {
        let session = session()
        let list = try #require(session.messages)
        list.setMediaViewerOpen(true)
        #expect(session.showsModal)

        session.toggleInbox()
        #expect(session.inbox == nil)
        list.setMediaViewerOpen(false)
        _ = try await opened(session)
        list.setMediaViewerOpen(true)
        session.toggleInbox()

        #expect(session.inbox != nil, "nor closes under one")
        session.close()
    }

    @Test
    func theInboxAndTheOtherPopoutsTakeEachOthersPlace() async throws {
        let session = session()
        session.togglePins()
        #expect(session.pins != nil)

        session.toggleInbox()
        #expect(session.pins == nil && session.inbox != nil)
        session.openThreadBrowser(of: id(11), as: .popout)
        #expect(session.inbox == nil)
        #expect(inboxCalls.isEmpty, "never shown, never opened")
        session.toggleInbox()
        #expect(session.threadBrowser == nil)
        session.togglePins()

        #expect(session.inbox == nil && session.pins != nil)
        session.close()
    }

    @Test
    func closingTheSessionRetiresTheInbox() async throws {
        store.update { $0.mentions = self.mentions([103], state: .notLoaded) }
        let session = session()
        session.toggleInbox()
        let inbox = try #require(session.inbox)

        session.close()
        await inbox.open()

        #expect(inboxCalls.isEmpty)
    }

    @Test
    func aSessionTheGatewayEndsRetiresTheInbox() async throws {
        let session = session()
        session.toggleInbox()
        let inbox = try #require(session.inbox)

        session.apply(EventBatch([.connection(state: .closed(error: .AuthenticationFailed))]))
        await inbox.open()

        #expect(inboxCalls.isEmpty)
        session.close()
    }

    @Test
    func theSessionsBatchesReachTheInbox() async throws {
        store.update { $0.mentions = self.mentions([103]) }
        let session = session()
        let inbox = try await opened(session)

        store.update { $0.mentions = self.mentions([104, 103], state: .notLoaded) }
        session.apply(EventBatch([.mentionsChanged]))

        #expect(inbox.rows.map(\.id) == [id(104), id(103)])
        try await eventually { self.count(.loadMentions) == 2 }
        session.close()
    }

    @Test
    func closingTheConnectionOrOpeningAThreadFormClosesTheInboxAndTellsTheCore() async throws {
        store.update { state in
            state.threadCreations[id(11)] = ThreadCreation(public: true, private: true)
        }
        let first = session()
        _ = try await opened(first)
        first.openThreadForm(in: id(11), location: .threadBrowserToolbar)
        #expect(first.inbox == nil)
        #expect(inboxCalls.last == .setInboxOpen(false))

        _ = try await opened(first)
        first.apply(EventBatch([.connection(state: .closed(error: .Stopped))]))
        #expect(first.inbox == nil)
        #expect(inboxCalls.last == .setInboxOpen(false))
        first.close()

        let second = session()
        _ = try await opened(second)
        second.close()
        #expect(second.inbox == nil)
        #expect(inboxCalls.last == .setInboxOpen(false))
    }

    // The official click only opens the channel (module 534765); the inbox isn't the channel's.
    @Test
    func aNotificationsClickLeavesTheInboxOpen() async throws {
        let session = session()
        let inbox = try await opened(session)

        session.openNotified(NotificationRoute(account: id(1), channel: id(12), guild: id(1), message: id(500)))

        #expect(session.messages?.channelId == id(12))
        #expect(session.inbox === inbox)
        #expect(!inboxCalls.contains(.setInboxOpen(false)))
        session.close()
    }

    @Test
    func jumpingToAnAlreadySelectedAgeGatedChannelWaitsForTheAgreement() async throws {
        store.update { state in
            state.ageGates[id(11)] = .ask(server: false)
            state.mentions = mentioned([self.mention(500, in: 11)])
        }
        let session = session()
        #expect(session.messages?.channelId == id(11))
        let inbox = try await opened(session)

        inbox.jump(to: try #require(inbox.rows.first), shift: false)
        await finished(session.jumping)

        #expect(session.jumping == nil)
        #expect(session.messages?.jumpOnOpen == id(500))
        #expect(
            !store.log.calls.contains { call in
                if case .load(id(11), .around) = call { true } else { false }
            })
        session.close()
    }
}
