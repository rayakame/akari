import Foundation
import Testing

@testable import AkariKit

@MainActor @Suite(.timeLimit(.minutes(1)))
final class AppModelTests {
    let client = FakeClient()
    let defaults = MemoryDefaults()
    let memory: AccountMemory
    let trustedHost = URL(string: "https://example.com/")!

    init() {
        memory = AccountMemory(defaults: defaults)
    }

    func trusts(_ account: UInt64) -> Bool {
        TrustedLinks(account: id(account), defaults: defaults).isTrusted(trustedHost)
    }

    func makeApp() -> AppModel {
        AppModel(client: client, memory: memory)
    }

    func restored() async throws -> (AppModel, SessionModel, FakeAccount) {
        memory.lastAccount = id(42)
        memory.remember(.init(place: .home, channel: id(5)), of: id(42))
        TrustedLinks(account: id(42), defaults: defaults).trust(trustedHost)
        TrustedLinks(account: id(7), defaults: defaults).trust(trustedHost)
        client.tokens.withLock { $0[id(42)] = "stored.token" }
        let app = makeApp()
        await app.start()
        let session = try #require(app.screen.session)
        let account = try #require(client.accounts.current.first)
        return (app, session, account)
    }

    @Test
    func startRestoresTheLastAccount() async throws {
        let (_, session, account) = try await restored()

        #expect(session.userId == id(42))
        #expect(
            client.calls.current == [
                .warmUp, .preload(id(42)), .loadToken(id(42)), .account(token: "stored.token"),
            ])
        #expect(account.log.calls.contains(.connect))
        session.close()
    }

    @Test
    func aSecondStartDuringTheTokenLoadDoesNothing() async throws {
        memory.lastAccount = id(42)
        client.tokens.withLock { $0[id(42)] = "stored.token" }
        client.holdTokenLoads.withLock { $0 = true }
        let app = makeApp()

        async let first: Void = app.start()
        await client.tokenLoads.pulled(1)
        client.tokenLoads.send(())
        client.tokenLoads.send(())
        await app.start()
        await first

        let accounts = client.calls.current.filter { call in
            if case .account = call { true } else { false }
        }
        #expect(accounts.count == 1)
        #expect(client.calls.current.filter { $0 == .loadToken(id(42)) }.count == 1)
        try #require(app.screen.session).close()
    }

    @Test
    func startShowsLoginWithoutAStoredToken() async throws {
        let fresh = makeApp()
        await fresh.start()
        #expect(try #require(fresh.screen.login).notice == nil)
        #expect(client.calls.current.isEmpty)

        memory.lastAccount = id(42)
        let app = makeApp()
        await app.start()

        #expect(try #require(app.screen.login).notice == nil)
        #expect(memory.lastAccount == nil)
    }

    @Test
    func anUnreadableTokenShowsLoginWithANotice() async throws {
        memory.lastAccount = id(42)
        client.loadError.withLock { $0 = .Unavailable }
        let app = makeApp()

        await app.start()

        #expect(try #require(app.screen.login).notice == .tokenUnreadable)
        #expect(memory.lastAccount == id(42))
    }

    @Test
    func loginSavesRemembersAndOpensTheSession() async throws {
        let password = FakePasswordLogin()
        client.passwordLogins.withLock { $0 = [password] }
        let app = makeApp()
        await app.start()
        await client.cleared.wait()
        let login = try #require(app.screen.login)

        login.login = "me@example.com"
        login.password = "hunter2"
        password.reply(.done(success: success(7, token: "fresh.token")))
        await login.submit()

        let session = try #require(app.screen.session)
        #expect(session.userId == id(7))
        #expect(client.calls.current.contains(.saveToken(id(7), "fresh.token")))
        #expect(client.calls.current.last == .account(token: "fresh.token"))
        #expect(memory.lastAccount == id(7))
        #expect(app.warning == nil)
        session.close()
    }

    @Test
    func aTokenThatCantBeSavedStillLogsIn() async throws {
        let password = FakePasswordLogin()
        client.passwordLogins.withLock { $0 = [password] }
        client.saveError.withLock { $0 = .Unavailable }
        let app = makeApp()
        await app.start()
        let login = try #require(app.screen.login)

        login.login = "me@example.com"
        login.password = "hunter2"
        password.reply(.done(success: success(7)))
        await login.submit()

        let session = try #require(app.screen.session)
        #expect(app.warning == .tokenNotSaved)
        #expect(memory.lastAccount == nil)
        session.close()
    }

    @Test
    func aRejectedTokenReturnsToLoginAndForgetsIt() async throws {
        let (app, _, account) = try await restored()

        account.fakeStore.subscription.send(
            .connection(state: .closed(error: .AuthenticationFailed))
        )
        await client.forgotten.wait()

        #expect(client.calls.current.filter { $0 == .forgetAccount(id(42)) }.count == 1)
        #expect(!client.calls.current.contains(.logout(id(42))))
        #expect(memory.lastAccount == nil)
        #expect(memory.lastSpot(of: id(42)) == nil)
        #expect(try #require(app.screen.login).notice == .sessionExpired)
        #expect(account.log.calls.contains(.close))
    }

    @Test
    func anExpiredSessionForgetsTheTrustedLinkHosts() async throws {
        let (app, _, account) = try await restored()

        account.fakeStore.subscription.send(
            .connection(state: .closed(error: .AuthenticationFailed))
        )
        await client.forgotten.wait()

        #expect(app.screen.login != nil)
        #expect(!trusts(42))
        #expect(trusts(7))
    }

    @Test
    func logOutForgetsTheTrustedLinkHosts() async throws {
        let (app, _, _) = try await restored()

        await app.logOut()
        await app.endingSession?.value

        #expect(!trusts(42))
        #expect(trusts(7))
    }

    @Test
    func otherClosesStayOnTheSession() async throws {
        let (app, session, account) = try await restored()

        account.fakeStore.subscription.send(
            .connection(state: .closed(error: .Rejected(code: 4000))))
        await account.fakeStore.subscription.batches.pulled(2)

        #expect(app.screen.session === session)
        #expect(memory.lastAccount == id(42))
        #expect(!client.calls.current.contains(.forgetAccount(id(42))))
        session.close()
    }

    @Test
    func logOutForgetsFirstThenEndsTheSessionInTheBackground() async throws {
        let (app, _, account) = try await restored()
        client.holdEndSessions.withLock { $0 = true }

        await app.logOut()

        #expect(try #require(app.screen.login).notice == nil)
        #expect(account.log.calls.contains(.close))
        #expect(memory.lastAccount == nil)
        #expect(memory.lastSpot(of: id(42)) == nil)
        client.endSessions.send(())
        await app.endingSession?.value
        let calls = client.calls.current
        let forgot = try #require(calls.firstIndex(of: .forgetAccount(id(42))))
        let ended = try #require(calls.firstIndex(of: .endSession("stored.token")))
        #expect(forgot < ended)
        #expect(!calls.contains(.logout(id(42))))
        #expect(app.warning == nil)
    }

    @Test
    func aFailedForgetStaysOnTheSession() async throws {
        let (app, session, account) = try await restored()
        client.forgetError.withLock { $0 = .Unavailable }

        await app.logOut()

        #expect(app.screen.session === session)
        #expect(!account.log.calls.contains(.close))
        #expect(memory.lastAccount == id(42))
        #expect(memory.lastSpot(of: id(42)) != nil)
        #expect(trusts(42))
        #expect(app.logoutError == .Unavailable)
        #expect(!client.calls.current.contains(.endSession("stored.token")))
        app.dismissLogoutError()
        #expect(app.logoutError == nil)
        session.close()
    }

    @Test
    func logOutRunsOnce() async throws {
        let (app, _, _) = try await restored()
        client.holdForgets.withLock { $0 = true }

        async let first: Void = app.logOut()
        await client.forgets.pulled(1)
        await app.logOut()
        client.forgets.send(())
        await first

        #expect(client.calls.current.filter { $0 == .forgetAccount(id(42)) }.count == 1)
        #expect(app.screen.login != nil)
    }

    @Test
    func aSessionThatExpiresDuringLogOutIsntClosedTwice() async throws {
        let (app, _, account) = try await restored()
        client.holdForgets.withLock { $0 = true }

        async let logOut: Void = app.logOut()
        await client.forgets.pulled(1)
        account.fakeStore.subscription.send(
            .connection(state: .closed(error: .AuthenticationFailed))
        )
        await account.fakeStore.subscription.batches.pulled(2)
        let expired = try #require(app.screen.login)
        client.forgets.send(())
        client.forgets.send(())
        await logOut
        await client.forgotten.wait()

        #expect(app.screen.login === expired)
        #expect(expired.notice == .sessionExpired)
        #expect(!client.calls.current.contains(.endSession("stored.token")))
    }

    @Test
    func aLoginDuringTheBackgroundLogoutKeepsItsToken() async throws {
        let (app, _, _) = try await restored()
        client.holdEndSessions.withLock { $0 = true }
        let password = FakePasswordLogin()
        client.passwordLogins.withLock { $0 = [password] }

        await app.logOut()
        let login = try #require(app.screen.login)
        login.login = "me@example.com"
        login.password = "hunter2"
        password.reply(.done(success: success(42, token: "token-2")))
        await login.submit()
        client.endSessions.send(())
        await app.endingSession?.value

        #expect(client.tokens.current[id(42)] == "token-2")
        let calls = client.calls.current
        let saved = try #require(calls.firstIndex(of: .saveToken(id(42), "token-2")))
        let storeCallsAfter = calls[(saved + 1)...].filter { call in
            switch call {
            case .forgetAccount, .logout, .saveToken: true
            default: false
            }
        }
        #expect(storeCallsAfter.isEmpty)
        try #require(app.screen.session).close()
    }

    @Test
    func anUnconfirmedLogoutWarnsOnTheLoginScreen() async throws {
        let (app, _, _) = try await restored()
        client.endSessionError.withLock { $0 = .Network(kind: .connect) }

        await app.logOut()
        await app.endingSession?.value

        #expect(app.warning == .logoutNotConfirmed)
        app.dismissWarning()
        #expect(app.warning == nil)
    }

    @Test
    func reconnectBuildsANewSessionFromTheHeldToken() async throws {
        let (app, session, account) = try await restored()
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)
        #expect(session.connection == .closed(error: .Stopped))

        app.reconnect()

        let next = try #require(app.screen.session)
        #expect(next !== session)
        #expect(next.userId == id(42))
        let calls = client.calls.current
        #expect(calls.filter { $0 == .account(token: "stored.token") }.count == 2)
        #expect(calls.filter { $0 == .loadToken(id(42)) }.count == 1)
        #expect(account.log.calls.contains(.close))
        let second = try #require(client.accounts.current.last)
        #expect(second !== account)
        #expect(second.log.calls.contains(.connect))
        next.close()
    }

    @Test
    func reconnectOnlyAfterAnErrorClose() async throws {
        let (app, session, account) = try await restored()

        app.reconnect()
        #expect(app.screen.session === session)

        account.fakeStore.subscription.send(
            .connection(state: .closed(error: .AuthenticationFailed))
        )
        await client.forgotten.wait()
        app.reconnect()

        #expect(app.screen.login != nil)
        #expect(client.accounts.current.count == 1)
    }

    @Test
    func reconnectTurnsUnsentMessagesIntoDrafts() async throws {
        let (app, session, account) = try await restored()
        account.fakeStore.update { state in
            state.channels[id(5)] = dm(5, with: 50)
            state.windows[id(5)] = window([], pending: [7, 8])
            state.show(
                message(7, in: 5, content: "one", delivery: .failed),
                message(8, in: 5, content: "two", delivery: .pending))
        }
        session.messages?.composer.draft = "draft"
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)

        app.reconnect()

        let next = try #require(app.screen.session)
        #expect(next.messages?.channelId == id(5))
        #expect(next.messages?.composer.draft == "draft\none\ntwo")
        next.close()
    }

    @Test
    func reconnectKeepsPendingReplies() async throws {
        let (app, session, account) = try await restored()
        account.fakeStore.update { state in
            state.channels[id(5)] = dm(5, with: 50)
            state.windows[id(5)] = window([100])
            state.show(message(100, in: 5, by: user(50, name: "Ray")))
            state.allow(replying(toggle: false), message: 100, in: 5)
        }
        let row = MessageListModel.Row(
            id: id(100), message: message(100, in: 5, by: user(50, name: "Ray")))
        session.messages?.composer.startReply(to: row, shift: false)
        #expect(session.messages?.composer.reply?.messageId == id(100))

        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)

        app.reconnect()

        let next = try #require(app.screen.session)
        #expect(next.messages?.channelId == id(5))
        #expect(next.drafts.replies[id(5)]?.messageId == id(100))
        #expect(next.messages?.composer.reply?.messageId == id(100))
        next.close()
    }

    @Test
    func aReconnectThatCantOpenTheAccountShowsLogin() async throws {
        let (app, _, account) = try await restored()
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)
        client.accountError.withLock { $0 = .Stopped }

        app.reconnect()
        #expect(try #require(app.screen.login).notice == .reconnectFailed)
        #expect(account.log.calls.contains(.close))
        app.reconnect()

        #expect(client.calls.current.filter { $0 == .account(token: "stored.token") }.count == 2)
        #expect(memory.lastAccount == id(42))
    }

    // A failed reconnect with a failed and a pending message and a draft in DM 5, then a login.
    func loginAfterAFailedReconnect(as user: UInt64) async throws -> SessionModel {
        let (app, session, account) = try await restored()
        account.fakeStore.update { state in
            state.channels[id(5)] = dm(5, with: 50)
            state.windows[id(5)] = window([], pending: [7, 8])
            state.show(
                message(7, in: 5, content: "one", delivery: .failed),
                message(8, in: 5, content: "two", delivery: .pending))
        }
        session.messages?.composer.draft = "draft"
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)
        client.accountError.withLock { $0 = .Stopped }
        app.reconnect()
        client.accountError.withLock { $0 = nil }
        let password = FakePasswordLogin()
        client.passwordLogins.withLock { $0 = [password] }

        let login = try #require(app.screen.login)
        login.login = "me@example.com"
        login.password = "hunter2"
        password.reply(.done(success: success(user)))
        await login.submit()

        return try #require(app.screen.session)
    }

    @Test
    func draftsFromAFailedReconnectReturnWithTheSameAccount() async throws {
        let next = try await loginAfterAFailedReconnect(as: 42)

        #expect(next.drafts[id(5)] == "draft\none\ntwo")
        next.close()
    }

    @Test
    func draftsFromAFailedReconnectNeverReachAnotherAccount() async throws {
        let next = try await loginAfterAFailedReconnect(as: 7)

        #expect(next.userId == id(7))
        #expect(next.drafts[id(5)] == "")
        next.close()
    }

    @Test
    func reconnectWaitsForALogOut() async throws {
        let (app, _, account) = try await restored()
        account.fakeStore.subscription.send(.connection(state: .closed(error: .Stopped)))
        await account.fakeStore.subscription.batches.pulled(2)
        client.holdForgets.withLock { $0 = true }

        async let logOut: Void = app.logOut()
        await client.forgets.pulled(1)
        app.reconnect()
        #expect(client.accounts.current.count == 1)
        client.forgets.send(())
        await logOut

        #expect(app.screen.login != nil)
    }

    @Test
    func aLaunchPreloadsAndWarmsUpBeforeTheTokenLoads() async throws {
        let (_, session, _) = try await restored()

        #expect(
            Array(client.calls.current.prefix(3)) == [
                .warmUp, .preload(id(42)), .loadToken(id(42)),
            ]
        )
        #expect(!client.calls.current.contains(.clearCaches))
        session.close()
    }

    @Test
    func aLaunchWithoutAnAccountClearsCaches() async {
        let app = makeApp()

        await app.start()
        await client.cleared.wait()

        #expect(client.calls.current.contains(.clearCaches))
        #expect(app.screen.login != nil)
    }

    @Test
    func quittingWaitsForTheFlushAtMostTheLimit() async throws {
        let (app, session, account) = try await restored()
        account.holdFlushes.withLock { $0 = true }

        let started = ContinuousClock.now
        await app.prepareToQuit(limit: .milliseconds(200))
        let waited = started.duration(to: .now)

        #expect(waited >= .milliseconds(200))
        #expect(waited < .seconds(2))
        #expect(account.log.actions.contains(.flushCache))
        #expect(account.log.actions.contains(.flushSettings))
        account.flushes.send(())

        account.holdFlushes.withLock { $0 = false }
        let quick = ContinuousClock.now
        await app.prepareToQuit(limit: .seconds(10))
        #expect(quick.duration(to: .now) < .seconds(2))
        session.close()
    }

    @Test
    func quittingWithoutASessionReturnsAtOnce() async {
        let app = makeApp()
        await app.start()

        let started = ContinuousClock.now
        await app.prepareToQuit(limit: .seconds(10))

        #expect(started.duration(to: .now) < .seconds(1))
    }

    // After a sleep the pooled connection is usually gone.
    @Test
    func aWakeWarmsUpAgain() async throws {
        let fresh = makeApp()
        await fresh.start()
        // A launch without an account clears the caches in the background.
        await client.cleared.wait()
        fresh.resume()
        #expect(!client.calls.current.contains(.warmUp))

        let (app, session, _) = try await restored()
        client.calls.withLock { $0.removeAll() }
        app.suspend()
        app.resume()

        #expect(client.calls.current == [.warmUp])
        session.close()
    }

    @Test
    func suspendAndResumeReachTheOpenSession() async throws {
        let fresh = makeApp()
        await fresh.start()
        fresh.suspend()
        fresh.resume()

        let (app, session, account) = try await restored()
        account.log.forget()
        app.suspend()
        app.resume()

        #expect(account.log.calls == [.disconnect, .connect])
        session.close()
    }

    @Test
    func warningsSayWhatHappened() {
        #expect(
            AppModel.Warning.tokenNotSaved.text
                == "Akari couldn't save your login to the Keychain, so you'll need to log in "
                + "again next time.")
        #expect(
            AppModel.Warning.logoutNotConfirmed.text
                == "Discord didn't confirm the logout. The session may still be active; you can "
                + "end it in Discord's settings under Devices.")
    }

    @Test
    func warningsCanBeDismissed() async throws {
        let password = FakePasswordLogin()
        client.passwordLogins.withLock { $0 = [password] }
        client.saveError.withLock { $0 = .Unavailable }
        let app = makeApp()
        await app.start()
        let login = try #require(app.screen.login)
        login.login = "me@example.com"
        login.password = "hunter2"
        password.reply(.done(success: success(7)))
        await login.submit()
        #expect(app.warning == .tokenNotSaved)

        app.dismissWarning()

        #expect(app.warning == nil)
        try #require(app.screen.session).close()
    }
}

extension AppModel.Screen {
    var session: SessionModel? {
        if case .session(let session) = self { session } else { nil }
    }

    var login: LoginModel? {
        if case .login(let login) = self { login } else { nil }
    }
}
