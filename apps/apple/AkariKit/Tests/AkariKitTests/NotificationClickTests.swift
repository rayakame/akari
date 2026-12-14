import Testing

@testable import AkariKit

// A notification's click (D177): the window comes forward and the channel opens, not the
// message, as in the official client (module 534765).
@MainActor @Suite(.timeLimit(.minutes(1)))
final class NotificationClickTests {
    let client = FakeClient()
    let memory = AccountMemory(defaults: MemoryDefaults())
    var forward = 0

    func restored() async throws -> (AppModel, SessionModel, FakeAccount) {
        memory.lastAccount = id(42)
        client.tokens.withLock { $0[id(42)] = "stored.token" }
        let app = AppModel(client: client, memory: memory)
        app.bringForward = { [unowned self] in forward += 1 }
        await app.start()
        let session = try #require(app.screen.session)
        let account = try #require(client.accounts.current.first)
        account.fakeStore.update { state in
            state.connection = .online
            state.currentUser = user(42)
            state.add(guild(1), guild(2))
            state.list([channel(10)], in: 1)
            state.list([channel(20, guild: 2, kind: .guildVoice)], in: 2)
        }
        session.apply(EventBatch([.ready]))
        return (app, session, account)
    }

    func route(_ channel: UInt64, guild: UInt64?, account: UInt64 = 42) -> NotificationRoute {
        NotificationRoute(account: id(account), channel: id(channel), guild: guild.map(id), message: id(500))
    }

    @Test
    func aClickOpensItsChannelNotTheMessage() async throws {
        let (app, session, account) = try await restored()

        app.openNotification(route(10, guild: 1))

        #expect(forward == 1)
        #expect(session.place == .guild(id(1)))
        #expect(session.messages?.channelId == id(10))
        await session.messages?.open()
        let arounds = account.log.calls.filter { call in
            if case .load(_, .around) = call { true } else { false }
        }
        #expect(arounds.isEmpty, "not a jump to the message")
        #expect(session.jumping == nil)
        try #require(app.screen.session).close()
    }

    @Test
    func anotherAccountsClickOnlyBringsTheWindowForward() async throws {
        let (app, session, _) = try await restored()
        let before = session.messages?.channelId

        app.openNotification(route(10, guild: 1, account: 7))

        #expect(forward == 1)
        #expect(session.place == .home)
        #expect(session.messages?.channelId == before)
        session.close()
    }

    // Akari doesn't open voice chats yet.
    @Test
    func aVoiceChatsClickOpensItsServer() async throws {
        let (app, session, _) = try await restored()

        app.openNotification(route(20, guild: 2))

        #expect(forward == 1)
        #expect(session.place == .guild(id(2)))
        session.close()
    }

    // The new session's store has the server and its channel before the session starts.
    func storesKnowTheChannel() {
        client.prepare.withLock {
            $0 = { account in
                account.fakeStore.update { state in
                    state.add(guild(1))
                    state.list([channel(10)], in: 1)
                }
            }
        }
    }

    // A click that launches Akari comes while the last account is still being restored.
    @Test
    func aClickWhileAkariStartsOpensItsChannelOnceTheSessionIsThere() async throws {
        memory.lastAccount = id(42)
        client.tokens.withLock { $0[id(42)] = "stored.token" }
        client.holdTokenLoads.withLock { $0 = true }
        storesKnowTheChannel()
        let app = AppModel(client: client, memory: memory)
        app.bringForward = { [unowned self] in forward += 1 }

        async let started: Void = app.start()
        await client.tokenLoads.pulled(1)
        app.openNotification(route(10, guild: 1))
        #expect(forward == 1)
        client.tokenLoads.send(())
        await started

        let session = try #require(app.screen.session)
        #expect(session.place == .guild(id(1)))
        #expect(session.messages?.channelId == id(10))

        session.open(.home)
        let account = try #require(client.accounts.current.first)
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)
        app.reconnect()
        let next = try #require(app.screen.session)
        #expect(next !== session)
        #expect(next.place == .home, "the click opened its channel once")
        next.close()
    }

    @Test
    func aClickWhileAkariStartsForAnotherAccountOpensNothing() async throws {
        memory.lastAccount = id(42)
        client.tokens.withLock { $0[id(42)] = "stored.token" }
        client.holdTokenLoads.withLock { $0 = true }
        storesKnowTheChannel()
        let app = AppModel(client: client, memory: memory)

        async let started: Void = app.start()
        await client.tokenLoads.pulled(1)
        app.openNotification(route(10, guild: 1, account: 7))
        client.tokenLoads.send(())
        await started

        let session = try #require(app.screen.session)
        #expect(session.place == .home)
        #expect(session.messages == nil)
        session.close()
    }

    @Test
    func aClickOnTheLoginScreenOnlyBringsTheWindowForward() async {
        let app = AppModel(client: client, memory: memory)
        app.bringForward = { [unowned self] in forward += 1 }
        await app.start()

        app.openNotification(route(10, guild: 1))

        #expect(forward == 1)
        #expect(app.screen.login != nil)
    }
}
