import Testing

@testable import AkariKit

// The Dock's badge (D176, D179): the core's number, else a dot, else nothing, as the official
// client sets it (modules 253400, 747310).
@MainActor @Suite(.timeLimit(.minutes(1)))
final class AppBadgeModelTests {
    let store = FakeStore()
    let account: FakeAccount
    let tile = FakeDockTile()
    let memory = AccountMemory(defaults: MemoryDefaults())

    init() {
        account = FakeAccount(store: store)
        store.update { state in
            state.connection = .online
            state.currentUser = user(1)
        }
    }

    func makeSession() -> SessionModel {
        let session = SessionModel(
            userId: id(1), account: account, memory: memory, dockTile: tile
        ) { _ in }
        session.start()
        return session
    }

    func change(_ session: SessionModel, to badge: AppBadge) {
        store.update { $0.appBadge = badge }
        session.apply(EventBatch([.appBadgeChanged]))
    }

    @Test
    func theDockShowsTheCountTheDotOrNothing() {
        #expect(AppBadgeModel.label(AppBadge(count: 3, dot: false), unreadBadge: true) == "3")
        #expect(AppBadgeModel.label(AppBadge(count: 1234, dot: true), unreadBadge: true) == "1234")
        #expect(AppBadgeModel.label(AppBadge(count: 0, dot: true), unreadBadge: true) == "•")
        #expect(AppBadgeModel.label(AppBadge(count: 0, dot: false), unreadBadge: true) == nil)

        store.update { $0.appBadge = AppBadge(count: 2, dot: false) }
        let session = makeSession()
        #expect(tile.labels == ["2"], "read at the start")

        change(session, to: AppBadge(count: 0, dot: true))
        change(session, to: AppBadge(count: 0, dot: true))
        change(session, to: AppBadge(count: 0, dot: false))
        store.update { $0.appBadge = AppBadge(count: 7, dot: false) }
        session.apply(EventBatch([.ready]))

        #expect(tile.labels == ["2", "•", nil, "7"], "each change once, READY read again")
        session.close()
    }

    @Test
    func turningTheUnreadBadgeOffHidesOnlyTheDot() {
        #expect(AppBadgeModel.label(AppBadge(count: 0, dot: true), unreadBadge: false) == nil)
        #expect(AppBadgeModel.label(AppBadge(count: 4, dot: false), unreadBadge: false) == "4")

        memory.notificationPreferences.unreadBadge = false
        let session = makeSession()
        change(session, to: AppBadge(count: 0, dot: true))
        #expect(tile.badgeLabel == nil)
        change(session, to: AppBadge(count: 4, dot: false))

        #expect(tile.labels == ["4"])
        #expect(memory.notificationPreferences == NotificationPreferences(unreadBadge: false))
        session.close()
    }

    @Test
    func withoutATileNothingIsRead() {
        let session = SessionModel(userId: id(1), account: account, memory: memory) { _ in }
        session.start()

        session.apply(EventBatch([.appBadgeChanged]))

        #expect(!store.reads.contains(.appBadge))
        session.close()
    }

    @Test
    func theDockClearsWhenTheSessionEnds() async throws {
        let (app, session, core) = try await restored()
        core.update { $0.appBadge = AppBadge(count: 5, dot: false) }
        session.apply(EventBatch([.appBadgeChanged]))
        #expect(tile.badgeLabel == "5")

        await app.logOut()

        #expect(tile.labels == ["5", nil])
    }

    @Test
    func theDockClearsWhenTheSessionExpires() async throws {
        let (app, session, core) = try await restored()
        core.update { $0.appBadge = AppBadge(count: 0, dot: true) }
        session.apply(EventBatch([.appBadgeChanged]))

        session.apply(EventBatch([.connection(state: .closed(error: .AuthenticationFailed))]))

        #expect(app.screen.login != nil)
        #expect(tile.labels == ["•", nil])
    }

    func restored() async throws -> (AppModel, SessionModel, FakeStore) {
        let client = FakeClient()
        memory.lastAccount = id(1)
        client.tokens.withLock { $0[id(1)] = "stored.token" }
        let app = AppModel(client: client, memory: memory, dockTile: tile)
        await app.start()
        let session = try #require(app.screen.session)
        let core = try #require(client.accounts.current.first).fakeStore
        return (app, session, core)
    }
}
