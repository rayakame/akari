import CoreGraphics
import Foundation
import ImageIO
import Testing
import UniformTypeIdentifiers

@testable import AkariKit

// The core's notifications on the system's centre (D174, D177, D178): posted once in the core's
// order, taken back when the core no longer keeps them, never on CI.
@MainActor @Suite(.timeLimit(.minutes(1)))
final class NotificationsModelTests {
    let store = FakeStore()
    let account: FakeAccount
    let presenter = FakePresenter()
    let client = FakeClient()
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
            userId: id(1), account: account, memory: memory, presenter: presenter
        ) { _ in }
        session.start()
        return session
    }

    func makeModel(
        wait: Duration = .seconds(5),
        avatar: @escaping @MainActor @Sendable (ImageKey) async -> URL?
    ) -> NotificationsModel {
        NotificationsModel(
            accountId: id(1), store: store, presenter: presenter,
            preferences: { NotificationPreferences() }, avatar: avatar, avatarWait: wait)
    }

    // The core keeps the records and says so; returns once their posts are done.
    func deliver(_ records: [NotificationRecord], to model: NotificationsModel, in core: FakeStore? = nil)
        async
    {
        (core ?? store).update { state in
            for record in records {
                state.notify(record)
            }
        }
        model.apply(EventBatch(records.map(Self.added)))
        await finished(model.posting)
    }

    func deliver(_ records: [NotificationRecord], to session: SessionModel) async {
        await deliver(records, to: session.notifications)
    }

    func clear(_ channel: UInt64, in model: NotificationsModel) {
        store.update { $0.notifications[id(channel)] = nil }
        model.apply(EventBatch([.notificationsCleared(channelId: id(channel))]))
    }

    static func added(_ record: NotificationRecord) -> StoreEvent {
        .notificationAdded(channelId: record.channelId, messageId: record.messageId)
    }

    var postedIds: [String] {
        presenter.posts.current.map(\.identifier)
    }

    @Test
    func theLastLaunchsNotificationsAreRemovedAtStart() async {
        let app = AppModel(client: FakeClient(), memory: memory, presenter: presenter)

        await app.start()
        await app.start()

        #expect(presenter.removedAll.current == 1)
        #expect(presenter.requests.current == 0, "permission waits for a session online")
    }

    @Test
    func anAddedNotificationPostsWithTheMessageAsIdentifierAndTheChannelAsThread() async {
        let session = makeSession()

        await deliver([notification(500, in: 10, guild: 1)], to: session)

        let route = NotificationRoute(account: id(1), channel: id(10), guild: id(1), message: id(500))
        #expect(
            presenter.posts.current == [
                PostedNotification(
                    identifier: "500", threadIdentifier: "10", title: "\u{2068}Ray\u{2069}",
                    body: "message 500", sound: true, avatar: nil, route: route)
            ])
        session.apply(EventBatch([.notificationAdded(channelId: id(10), messageId: id(500))]))
        await finished(session.notifications.posting)
        #expect(presenter.posts.current.count == 1, "posted once")
        session.close()
    }

    @Test
    func aRouteTravelsInUserInfo() {
        let route = NotificationRoute(account: id(1), channel: id(10), guild: id(2), message: id(500))
        let dm = NotificationRoute(account: id(1), channel: id(11), guild: nil, message: id(501))

        #expect(NotificationRoute(userInfo: route.userInfo) == route)
        #expect(NotificationRoute(userInfo: dm.userInfo) == dm)
        #expect(dm.userInfo["guild"] == nil)
        for key in ["account", "channel", "message"] {
            var info = route.userInfo
            info[key] = nil
            #expect(NotificationRoute(userInfo: info) == nil, "another app's, without \(key)")
        }
    }

    @Test
    func theOldestPostedGoesWhenTheCoreKeepsTwentyNewer() async {
        let session = makeSession()
        await deliver((501...520).map { notification($0) }, to: session)
        #expect(presenter.shown.current == (501...520).map(String.init))

        await deliver([notification(521)], to: session)

        #expect(presenter.removals.current == [["501"]])
        #expect(presenter.shown.current == (502...521).map(String.init))
        session.close()
    }

    @Test
    func aClearedChannelTakesBackWhatItPosted() async {
        let session = makeSession()
        await deliver(
            [notification(500, in: 10), notification(501, in: 10), notification(600, in: 11)],
            to: session)

        clear(10, in: session.notifications)
        clear(10, in: session.notifications)

        #expect(presenter.removals.current == [["500", "501"]], "once")
        #expect(presenter.shown.current == ["600"])
        session.close()
    }

    @Test
    func aNotificationClearedInTheSameBatchIsNeverPosted() async {
        let session = makeSession()

        session.apply(
            EventBatch([
                .notificationAdded(channelId: id(10), messageId: id(500)),
                .notificationsCleared(channelId: id(10)),
            ]))
        await finished(session.notifications.posting)

        #expect(presenter.posts.current.isEmpty)
        #expect(store.reads.filter { $0 == .notificationIds(id(10)) }.count == 1)
        #expect(!store.reads.contains(.notification(id(10), id(500))))
        session.close()
    }

    @Test
    func desktopNotificationsOffPostsNothingAndSoundsOffPostsSilently() async {
        #expect(memory.notificationPreferences == NotificationPreferences(), "on by default")
        let session = makeSession()
        memory.notificationPreferences.desktopNotifications = false

        await deliver([notification(500)], to: session)
        #expect(presenter.posts.current.isEmpty)

        memory.notificationPreferences = NotificationPreferences(sounds: false)
        await deliver([notification(501)], to: session)

        #expect(postedIds == ["501"], "what came while they were off never shows")
        #expect(presenter.posts.current.map(\.sound) == [false])
        #expect(memory.notificationPreferences == NotificationPreferences(sounds: false))
        session.close()
    }

    @Test
    func theAvatarIsACircularPngOfTheAuthor() async throws {
        let images = TestImages()
        let file = try images.png("ray", width: 256, height: 256, color: [255, 0, 0, 255])
        account.imageAnswer.withLock { answer in
            answer = { _ in
                ImageFile(path: file.path, width: 256, height: 256, animated: false, fromDisk: false)
            }
        }
        var ray = user(2, name: "Ray")
        ray.avatar = .testAvatar(2)
        let session = makeSession()

        await deliver([notification(500, by: ray)], to: session)

        #expect(
            account.imageRequests.current == [
                ImageSpec(key: .testAvatar(2), width: 128, height: 128).request
            ])
        let avatar = try #require(presenter.posts.current.first?.avatar)
        defer { try? FileManager.default.removeItem(at: avatar) }
        let source = try #require(CGImageSourceCreateWithURL(avatar as CFURL, nil))
        #expect(CGImageSourceGetType(source) as String? == UTType.png.identifier)
        let image = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
        #expect((image.width, image.height) == (128, 128))
        let pixels = try ImageIOWebPTests.pixels(image)
        ImageIOWebPTests.expectColor(pixels.at(x: 64, y: 64), [255, 0, 0, 255], "the middle")
        for (x, y) in [(1, 1), (126, 1), (1, 126), (126, 126)] {
            #expect(pixels.at(x: x, y: y)[3] == 0, "outside the circle at \(x), \(y)")
        }
        #expect(pixels.at(x: 64, y: 1)[3] > 0, "the circle touches the edge")
        session.close()
    }

    // A resume's replay can bring several channels' newest at once: the oldest shows first.
    @Test
    func aBatchsNotificationsPostOldestFirst() async {
        let session = makeSession()

        await deliver(
            [notification(600, in: 10), notification(500, in: 11), notification(550, in: 12)],
            to: session)

        #expect(postedIds == ["500", "550", "600"])
        session.close()
    }

    @Test
    func aSlowAvatarDoesntHoldItsBanner() async {
        let never = Signal()
        let model = makeModel(wait: .milliseconds(50)) { _ in
            await never.wait()
            return nil
        }

        await deliver([notification(500)], to: model)

        #expect(postedIds == ["500"])
        #expect(presenter.posts.current.first?.avatar == nil)
    }

    // One that ignores cancellation and still writes its file: nothing takes it.
    @Test
    func anAvatarPastItsWaitIsDeleted() async throws {
        let images = TestImages()
        let late = try images.png("late", width: 8, height: 8)
        let model = makeModel(wait: .milliseconds(20)) { _ in
            await withCheckedContinuation { done in
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { done.resume() }
            }
            return late
        }

        await deliver([notification(500)], to: model)

        #expect(presenter.posts.current.first?.avatar == nil)
        #expect(!FileManager.default.fileExists(atPath: late.path))
    }

    // A burst's avatars come at once; only the posts wait for the one before.
    @Test
    func bannersComeInTheCoresOrderWithTheirAvatarsFetchedTogether() async throws {
        let held = Signal()
        let asked = Locked<[ImageKey]>([])
        let model = makeModel { key in
            asked.withLock { $0.append(key) }
            if key == user(2).avatar {
                await held.wait()
            }
            return nil
        }
        store.update { $0.notify(notification(500, by: user(2)), notification(501, by: user(3))) }

        model.apply(EventBatch([Self.added(notification(500)), Self.added(notification(501))]))
        try await eventually { asked.current.count == 2 }
        #expect(presenter.posts.current.isEmpty, "the newer one waits for the older")
        held.fire()
        await finished(model.posting)

        #expect(postedIds == ["500", "501"])
    }

    @Test
    func aNotificationTakenBackWhileItWaitsAsksForNoAvatar() async {
        let asked = Locked<[ImageKey]>([])
        let model = makeModel { key in
            asked.withLock { $0.append(key) }
            return nil
        }
        store.update { $0.notify(notification(500, by: user(2)), notification(600, in: 11, by: user(3))) }

        model.apply(EventBatch([Self.added(notification(500)), Self.added(notification(600, in: 11))]))
        clear(11, in: model)
        await finished(model.posting)

        #expect(postedIds == ["500"])
        #expect(asked.current == [user(2).avatar])
    }

    @Test
    func aNotificationTakenBackWhileItsAvatarLoadsIsNeverPosted() async throws {
        let images = TestImages()
        let file = try images.png("ray", width: 8, height: 8)
        let (loading, held) = (Signal(), Signal())
        let model = makeModel { _ in
            loading.fire()
            await held.wait()
            return file
        }
        store.update { $0.notify(notification(500)) }
        model.apply(EventBatch([Self.added(notification(500))]))
        await loading.wait()

        clear(10, in: model)
        held.fire()
        await finished(model.posting)

        #expect(presenter.posts.current.isEmpty)
        #expect(!FileManager.default.fileExists(atPath: file.path))
    }

    // Releasing the model while an earlier post waits still deletes the queued notification's file.
    @Test
    func releasingTheModelWhileAPostWaitsRemovesItsAvatarFile() async throws {
        let images = TestImages()
        let file = try images.png("ray", width: 8, height: 8)
        presenter.holdPosts.withLock { $0 = true }
        let prepared = Signal()
        var model: NotificationsModel? = makeModel { key in
            guard key == user(3).avatar else {
                return nil
            }
            prepared.fire()
            return file
        }
        store.update { $0.notify(notification(500, by: user(2)), notification(501, by: user(3))) }
        model?.apply(EventBatch([Self.added(notification(500)), Self.added(notification(501))]))
        await presenter.postReplies.pulled(1)
        await prepared.wait()
        let posting = model?.posting
        model = nil

        presenter.postReplies.send(())
        await finished(posting)

        #expect(postedIds == ["500"])
        #expect(!FileManager.default.fileExists(atPath: file.path))
    }

    @Test
    func aNotificationTakenBackWhileItPostsIsRemovedAgain() async {
        presenter.holdPosts.withLock { $0 = true }
        let model = makeModel { _ in nil }
        store.update { $0.notify(notification(500)) }
        model.apply(EventBatch([Self.added(notification(500))]))
        await presenter.postReplies.pulled(1)

        clear(10, in: model)
        presenter.postReplies.send(())
        await finished(model.posting)

        #expect(postedIds == ["500"])
        #expect(presenter.removals.current == [["500"], ["500"]])
        #expect(presenter.shown.current.isEmpty)
    }

    @Test
    func aFailedPostDoesntStopTheNext() async {
        let session = makeSession()
        presenter.postError.withLock { $0 = CocoaError(.featureUnsupported) }
        await deliver([notification(500)], to: session)

        presenter.postError.withLock { $0 = nil }
        await deliver([notification(501)], to: session)

        #expect(postedIds == ["501"])
        session.close()
    }

    // The client's banner, not the list's line: a new thread's content, a starter message by its
    // thread's name, the server by its name.
    @Test
    func aSystemNotificationIsWordedAsTheClientsBanner() async {
        store.update { state in
            state.add(guild(1, name: "Lab"))
            state.channels[id(10)] = channel(10, guild: 1, name: "general")
            state.channels[id(30)] = thread(30, in: 10, name: "plans")
        }
        var started = message(500, in: 10, by: user(2, name: "Ray"), kind: .threadCreated)
        started.content = "the old name"
        started.reference = MessageReference(messageId: nil, channelId: id(30), guildId: id(1))
        let joined = message(
            501, in: 10, by: user(2, name: "Ray"), kind: .call,
            call: MessageCall(participants: [id(2), id(1)], endedTimestamp: nil))
        let starter = message(502, in: 30, by: user(2, name: "Ray"), kind: .threadStarterMessage)
        let lifted = message(503, in: 10, by: user(2, name: "Ray"), kind: .guildIncidentAlertModeDisabled)
        let session = makeSession()

        await deliver(
            [
                notification(500, body: .system, of: started), notification(501, body: .system, of: joined),
                notification(502, in: 30, body: .system, of: starter),
                notification(503, body: .system, of: lifted),
            ],
            to: session)

        #expect(
            presenter.posts.current.map(\.body) == [
                "the old name", #"Ray started a thread, "plans""#, "Ray disabled security actions for Lab",
            ])
        session.close()
    }

    @Test
    func permissionIsAskedOnceWhenTheSessionFirstComesOnline() async {
        store.update { $0.connection = .offline }
        let session = makeSession()
        #expect(session.notifications.asking == nil, "not at launch")

        session.apply(EventBatch([.connection(state: .online)]))
        await finished(session.notifications.asking)
        #expect(presenter.requests.current == 1)
        #expect(session.notifications.authorization == .authorized)
        session.apply(EventBatch([.connection(state: .connecting)]))
        session.apply(EventBatch([.connection(state: .online)]))
        await finished(session.notifications.asking)

        #expect(presenter.requests.current == 1, "not again after a reconnect")
        #expect(presenter.reads.current == 1)
        session.close()
    }

    // The centre refuses a post while the prompt is up: it waits for the user's answer.
    @Test
    func aNotificationThatComesWhileThePromptIsUpPostsOnceTheUserAllows() async {
        presenter.holdRequests.withLock { $0 = true }
        let model = makeModel { _ in nil }
        model.askPermissionOnce()
        await presenter.requestReplies.pulled(1)
        store.update { $0.notify(notification(500)) }

        model.apply(EventBatch([Self.added(notification(500))]))
        #expect(await !finishes(model.posting, within: .milliseconds(200)), "held")
        presenter.requestReplies.send(())
        await finished(model.posting)

        #expect(postedIds == ["500"])
        #expect(presenter.statusAtPosts.current == [.authorized])
    }

    // Whether `task` ends within `limit`; it keeps running either way.
    func finishes(_ task: Task<Void, Never>?, within limit: Duration) async -> Bool {
        let done = Signal()
        Task {
            await task?.value
            done.fire()
        }
        return await withTaskGroup(of: Bool.self) { group in
            group.addTask {
                await done.wait()
                return true
            }
            group.addTask {
                try? await Task.sleep(for: limit)
                return false
            }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
    }

    @Test
    func permissionAlreadyDecidedIsNotAskedAgain() async {
        presenter.status.withLock { $0 = .denied }
        store.update { $0.connection = .offline }
        let session = makeSession()

        session.apply(EventBatch([.connection(state: .online)]))
        await finished(session.notifications.asking)

        #expect(presenter.requests.current == 0)
        #expect(session.notifications.authorization == .denied)
        session.close()
    }

    @Test
    func aDeniedPermissionPostsNothingAndTheBadgeIsStillSet() async {
        presenter.answer.withLock { $0 = .denied }
        store.update { $0.connection = .offline }
        let tile = FakeDockTile()
        let session = SessionModel(
            userId: id(1), account: account, memory: memory, presenter: presenter, dockTile: tile
        ) { _ in }
        session.start()
        session.apply(EventBatch([.connection(state: .online)]))
        await finished(session.notifications.asking)

        store.update { $0.appBadge = AppBadge(count: 1, dot: false) }
        store.update { $0.notify(notification(500)) }
        session.apply(EventBatch([.notificationAdded(channelId: id(10), messageId: id(500)), .appBadgeChanged]))
        await finished(session.notifications.posting)
        #expect(presenter.posts.current.isEmpty)
        #expect(tile.badgeLabel == "1")

        // Allowed in System Settings meanwhile: the next one shows.
        presenter.status.withLock { $0 = .authorized }
        await deliver([notification(501)], to: session)

        #expect(postedIds == ["501"])
        #expect(session.notifications.authorization == .authorized)
        session.close()
    }

    // The centre refuses every post until macOS has a decision; a refusal would log an error.
    @Test
    func aDismissedPromptPostsNothingAndIsNotAskedAgain() async {
        presenter.answer.withLock { $0 = .notDetermined }
        let model = makeModel { _ in nil }
        model.askPermissionOnce()
        await finished(model.asking)

        await deliver([notification(500)], to: model)
        await deliver([notification(501)], to: model)

        #expect(presenter.statusAtPosts.current.isEmpty, "never handed to the centre")
        #expect(presenter.requests.current == 1)
        #expect(model.authorization == .notDetermined)
    }

    @Test(arguments: [NotificationAuthorization.authorized, .provisional])
    func aDecisionAfterADismissedPromptPostsTheNextNotification(_ decided: NotificationAuthorization) async {
        presenter.answer.withLock { $0 = .notDetermined }
        let model = makeModel { _ in nil }
        model.askPermissionOnce()
        await finished(model.asking)
        await deliver([notification(500)], to: model)

        presenter.status.withLock { $0 = decided }
        await deliver([notification(501)], to: model)

        #expect(postedIds == ["501"])
        #expect(model.authorization == decided)
    }

    @Test
    func aLogOutTakesBackWhatTheSessionPosted() async throws {
        let (app, session, core) = try await restored()
        await deliver([notification(500, in: 10), notification(600, in: 11)], to: session.notifications, in: core)

        await app.logOut()

        #expect(presenter.removals.current.map(Set.init) == [["500", "600"]])
        #expect(presenter.shown.current.isEmpty)
    }

    @Test
    func anExpiredSessionTakesBackWhatItPosted() async throws {
        let (app, session, core) = try await restored()
        await deliver([notification(500)], to: session.notifications, in: core)

        session.apply(EventBatch([.connection(state: .closed(error: .AuthenticationFailed))]))

        #expect(app.screen.login != nil)
        #expect(presenter.shown.current.isEmpty)
    }

    // The batch that ends the session may carry more: nothing of it shows on the login screen.
    @Test
    func anEndedSessionPostsAndBadgesNothingMore() async throws {
        let tile = FakeDockTile()
        let (app, session, core) = try await restored(tile: tile)
        core.update { state in
            state.notify(notification(500))
            state.appBadge = AppBadge(count: 3, dot: false)
        }

        session.apply(
            EventBatch([
                .notificationAdded(channelId: id(10), messageId: id(500)), .appBadgeChanged,
                .connection(state: .closed(error: .AuthenticationFailed)),
            ]))
        await finished(session.notifications.posting)

        #expect(app.screen.login != nil)
        #expect(presenter.posts.current.isEmpty)
        #expect(tile.labels == [nil], "cleared, never set again")
    }

    // The new session's core keeps no records of the old one's, so nothing would take them back.
    @Test
    func aReconnectTakesBackWhatTheOldSessionPosted() async throws {
        let tile = FakeDockTile()
        let (app, session, core) = try await restored(tile: tile)
        await deliver([notification(500, in: 10), notification(600, in: 11)], to: session.notifications, in: core)
        core.update { $0.appBadge = AppBadge(count: 2, dot: false) }
        session.apply(EventBatch([.appBadgeChanged, .connection(state: .closed(error: .Stopped))]))

        app.reconnect()

        let next = try #require(app.screen.session)
        #expect(next !== session)
        #expect(presenter.removals.current.map(Set.init) == [["500", "600"]])
        #expect(presenter.shown.current.isEmpty)
        #expect(tile.labels == ["2", nil], "until the new session reads its own")
        next.close()
    }

    @Test
    func aReconnectThatCantOpenTheAccountLeavesNothingBehind() async throws {
        let tile = FakeDockTile()
        let (app, session, core) = try await restored(tile: tile)
        await deliver([notification(500)], to: session.notifications, in: core)
        core.update { $0.appBadge = AppBadge(count: 1, dot: false) }
        session.apply(EventBatch([.appBadgeChanged, .connection(state: .closed(error: .Stopped))]))
        client.accountError.withLock { $0 = .Stopped }

        app.reconnect()

        #expect(app.screen.login != nil)
        #expect(presenter.shown.current.isEmpty)
        #expect(tile.labels == ["1", nil])
    }

    @Test
    func theSilentPresenterPostsNothingAndIsNeverAllowed() async throws {
        let silent = SilentPresenter()
        let images = TestImages()
        let file = try images.png("ray", width: 8, height: 8)
        let route = NotificationRoute(account: id(1), channel: id(10), guild: nil, message: id(500))

        #expect(await silent.authorization() == .denied)
        #expect(await silent.requestAuthorization() == .denied)
        try await silent.post(
            PostedNotification(
                identifier: "500", threadIdentifier: "10", title: "Ray", body: "hi", sound: true,
                avatar: file, route: route))
        silent.remove(identifiers: ["500"])
        silent.removeAll()

        #expect(!FileManager.default.fileExists(atPath: file.path), "nothing took its file")
    }

    func restored(tile: FakeDockTile? = nil) async throws -> (AppModel, SessionModel, FakeStore) {
        memory.lastAccount = id(1)
        client.tokens.withLock { $0[id(1)] = "stored.token" }
        let app = AppModel(client: client, memory: memory, presenter: presenter, dockTile: tile)
        await app.start()
        let session = try #require(app.screen.session)
        let core = try #require(client.accounts.current.first).fakeStore
        return (app, session, core)
    }
}
