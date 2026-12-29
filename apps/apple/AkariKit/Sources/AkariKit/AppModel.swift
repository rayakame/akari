import Observation
import os

/// The app's top level: restores the last account or shows the login screen, and returns to
/// it when the session ends for good.
@MainActor @Observable
public final class AppModel {
    public enum Screen {
        case starting
        case login(LoginModel)
        case session(SessionModel)
    }

    public enum Warning: Equatable, Sendable {
        case tokenNotSaved
        /// Discord didn't confirm the logout; the session may still be active there.
        case logoutNotConfirmed

        public var text: String {
            switch self {
            case .tokenNotSaved:
                "Akari couldn't save your login to the Keychain, so you'll need to log in again "
                    + "next time."
            case .logoutNotConfirmed:
                "Discord didn't confirm the logout. The session may still be active; you can end "
                    + "it in Discord's settings under Devices."
            }
        }
    }

    public private(set) var screen: Screen = .starting
    public private(set) var warning: Warning?
    /// Why the last log out didn't happen; the session stays open.
    public private(set) var logoutError: TokenStoreError?
    /// Brings the main window forward; the host sets it.
    @ObservationIgnored public var bringForward: @MainActor () -> Void = {}
    /// What the main window's focus is right now; a starting or reconnecting session tells the
    /// core before Identify.
    @ObservationIgnored public var windowFocus: (@MainActor () -> (active: Bool, key: Bool))?

    @ObservationIgnored private let client: DiscordClient
    @ObservationIgnored private let memory: AccountMemory
    @ObservationIgnored private let presenter: NotificationPresenter
    @ObservationIgnored private let dockTile: DockTile?
    @ObservationIgnored private var started = false
    // The open session's token, so a reconnect needs no Keychain read and a log out can end
    // the session on Discord after the Keychain item is gone.
    @ObservationIgnored private var token: Token?
    @ObservationIgnored private var loggingOut = false
    // A reconnect that couldn't open the account keeps its drafts for the next session, which
    // gets them only if it's the same account.
    @ObservationIgnored private var keptDrafts: (userId: UserId, drafts: Drafts)?
    @ObservationIgnored var endingSession: Task<Void, Never>?
    // A click that launched Akari: its session opens it.
    @ObservationIgnored private var clickedWhileStarting: NotificationRoute?

    /// Notifications go to `presenter` and the app badge to `dockTile`; with the defaults
    /// nothing shows.
    public init(
        client: DiscordClient, memory: AccountMemory = AccountMemory(),
        presenter: NotificationPresenter = SilentPresenter(), dockTile: DockTile? = nil
    ) {
        self.client = client
        self.memory = memory
        self.presenter = presenter
        self.dockTile = dockTile
    }

    /// Removes the last launch's notifications, then restores the last account or shows the
    /// login screen.
    public func start() async {
        // Set before the token load awaits, which can wait on a Keychain dialog.
        guard !started else {
            return
        }
        started = true
        presenter.removeAll()
        guard let userId = memory.lastAccount else {
            // Files a crash between forgetting a token and deleting its cache left behind.
            Task { [client] in await client.clearCaches() }
            return showLogin(nil)
        }
        // The first message load then finds a connection instead of paying the handshake, and
        // the cache is read while the Keychain is.
        client.warmUp()
        client.preload(userId: userId)
        let token: Token?
        do {
            token = try await client.loadToken(account: userId)
        } catch {
            return showLogin(.tokenUnreadable)
        }
        LaunchLog.mark("token loaded")
        guard let token else {
            memory.lastAccount = nil
            return showLogin(nil)
        }
        open(userId, token)
    }

    /// Deletes the token from the Keychain, then shows the login screen and ends the session
    /// on Discord in the background. If the Keychain item can't be deleted, the session stays
    /// open and `logoutError` says why.
    public func logOut() async {
        guard case .session(let session) = screen, !loggingOut else {
            return
        }
        loggingOut = true
        defer { loggingOut = false }
        let token = self.token
        do {
            try await client.forgetAccount(account: session.userId)
        } catch {
            logoutError = error as? TokenStoreError ?? .Unavailable
            return
        }
        // The session may have expired meanwhile; that already returned to the login screen.
        guard case .session(let current) = screen, current === session else {
            return
        }
        end(session)
        forget(session.userId)
        warning = nil
        showLogin(nil)
        guard let token else {
            return
        }
        endingSession = Task { [client] in
            do {
                try await client.endSession(token: token)
            } catch {
                if case .login = self.screen {
                    self.warning = .logoutNotConfirmed
                }
            }
        }
    }

    /// Opens a new session from the held token after a close that wasn't a rejected token.
    public func reconnect() {
        guard !loggingOut, case .session(let old) = screen,
            case .closed(let error) = old.connection, error != .AuthenticationFailed, let token
        else {
            return
        }
        old.keepUnsentAsDrafts()
        end(old)
        if !open(old.userId, token, drafts: old.drafts, failure: .reconnectFailed) {
            self.token = nil
            keptDrafts = (old.userId, old.drafts)
        }
    }

    /// Writes the open session's cache; returns within `limit` either way.
    public func prepareToQuit(limit: Duration = .seconds(1)) async {
        guard case .session(let session) = screen else {
            return
        }
        let finished = OSAllocatedUnfairLock(initialState: false)
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            let finish = {
                let first = finished.withLock { finished in
                    defer { finished = true }
                    return !finished
                }
                if first {
                    done.resume()
                }
            }
            Task {
                await session.flushCache()
                finish()
            }
            Task {
                try? await Task.sleep(for: limit)
                finish()
            }
        }
    }

    /// Disconnects the open session, e.g. before the system sleeps.
    public func suspend() {
        if case .session(let session) = screen {
            session.suspend()
        }
    }

    public func resume() {
        if case .session(let session) = screen {
            client.warmUp()
            session.resume()
        }
    }

    /// A notification's click: the window comes forward and, for the open account's
    /// notification, its channel opens, not the message, as in the official client. A click
    /// while the last account is being restored opens once its session is there.
    public func openNotification(_ route: NotificationRoute) {
        bringForward()
        if case .starting = screen {
            clickedWhileStarting = route
            return
        }
        guard case .session(let session) = screen, session.userId == route.account else {
            return
        }
        session.openNotified(route)
    }

    public func dismissWarning() {
        warning = nil
    }

    public func dismissLogoutError() {
        logoutError = nil
    }

    private func showLogin(_ notice: LoginNotice?) {
        clickedWhileStarting = nil
        screen = .login(
            LoginModel(client: client, notice: notice) { [weak self] success in
                await self?.loggedIn(success)
            })
    }

    private func loggedIn(_ success: LoginSuccess) async {
        do {
            try await client.saveToken(account: success.userId, token: success.token)
            memory.lastAccount = success.userId
            warning = nil
        } catch {
            warning = .tokenNotSaved
        }
        open(success.userId, success.token)
    }

    @discardableResult
    private func open(
        _ userId: UserId, _ token: Token, drafts: Drafts? = nil, failure: LoginNotice? = nil
    ) -> Bool {
        let account: Account
        do {
            account = try client.account(token: token, userId: userId)
        } catch {
            showLogin(failure)
            return false
        }
        self.token = token
        let kept = keptDrafts?.userId == userId ? keptDrafts?.drafts : nil
        keptDrafts = nil
        let session = SessionModel(
            userId: userId, account: account, memory: memory, drafts: drafts ?? kept ?? Drafts(),
            presenter: presenter, dockTile: dockTile
        ) { [weak self] error in
            self?.closed(userId, error)
        }
        screen = .session(session)
        if let focus = windowFocus?() {
            session.setAppActive(focus.active)
            session.setWindowKey(focus.key)
        }
        let clicked = clickedWhileStarting
        clickedWhileStarting = nil
        if let clicked, clicked.account == userId {
            session.openNotified(clicked)
        }
        session.start()
        return true
    }

    private func closed(_ userId: UserId, _ error: GatewayError?) {
        guard error == .AuthenticationFailed, case .session(let session) = screen,
            session.userId == userId
        else {
            return
        }
        end(session)
        forget(userId)
        showLogin(.sessionExpired)
        Task { [client] in
            try? await client.forgetAccount(account: userId)
        }
    }

    // Its notifications and badge go with it: the next session's core has no records of them.
    private func end(_ session: SessionModel) {
        session.close()
        session.notifications.end()
        session.appBadge.end()
    }

    private func forget(_ userId: UserId) {
        token = nil
        memory.lastAccount = nil
        memory.forget(userId)
    }
}
