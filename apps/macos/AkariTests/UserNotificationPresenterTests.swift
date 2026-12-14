import AkariKit
import AppKit
import Testing
import UniformTypeIdentifiers
import UserNotifications

@testable import Akari

// What Akari hands the system's centre (D177). Only the smoke test reaches the centre itself.
@MainActor
struct UserNotificationPresenterTests {
    let route = NotificationRoute(
        account: UserId(rawValue: 42), channel: ChannelId(rawValue: 10),
        guild: GuildId(rawValue: 1), message: MessageId(rawValue: 500))

    func notification(sound: Bool = true, avatar: URL? = nil) -> PostedNotification {
        PostedNotification(
            identifier: "500", threadIdentifier: "10", title: "Mira (#general)", body: "hey",
            sound: sound, avatar: avatar, route: route)
    }

    @Test
    func aRequestCarriesTheMessageTheChannelTheWordsAndTheRoute() {
        let request = UserNotificationPresenter.request(for: notification())

        #expect(request.identifier == "500")
        #expect(request.trigger == nil)
        #expect(request.content.threadIdentifier == "10")
        #expect(request.content.title == "Mira (#general)")
        #expect(request.content.body == "hey")
        #expect(request.content.sound == .default)
        #expect(request.content.userInfo as? [String: String] == route.userInfo)
        #expect(request.content.attachments.isEmpty)
    }

    @Test
    func soundsOffPostsSilently() {
        let request = UserNotificationPresenter.request(for: notification(sound: false))

        #expect(request.content.sound == nil)
    }

    @Test
    func theAvatarIsAttached() throws {
        let avatar = try avatarFile()
        defer { try? FileManager.default.removeItem(at: avatar) }

        let attachments = UserNotificationPresenter.request(for: notification(avatar: avatar))
            .content.attachments

        #expect(attachments.map(\.identifier) == ["avatar"])
        #expect(attachments.first?.url.standardizedFileURL == avatar.standardizedFileURL)
        #expect(attachments.first?.type == UTType.png.identifier)
    }

    // The avatar's file is the presenter's: one the centre can't take isn't left behind.
    @Test
    func anAvatarThatCantBeAttachedIsDeleted() throws {
        let file = FileManager.default.temporaryDirectory.appending(
            path: "akari-notification-\(UUID().uuidString).unknown")
        try Data("not an image".utf8).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }

        let request = UserNotificationPresenter.request(for: notification(avatar: file))

        #expect(request.content.attachments.isEmpty)
        #expect(!FileManager.default.fileExists(atPath: file.path(percentEncoded: false)))
    }

    @Test(arguments: [
        (UNAuthorizationStatus.notDetermined, NotificationAuthorization.notDetermined),
        (.denied, .denied), (.authorized, .authorized), (.provisional, .provisional),
        (UNAuthorizationStatus(rawValue: 99)!, .authorized),
    ])
    func theCentresAnswersMapToAkaris(
        status: UNAuthorizationStatus, authorization: NotificationAuthorization
    ) {
        #expect(UserNotificationPresenter.authorization(status) == authorization)
    }

    // Never on CI: it asks for permission on its first run and shows a banner. Run it with
    // TEST_RUNNER_AKARI_NOTIFICATION_SMOKE=1.
    @Test(
        .enabled(if: ProcessInfo.processInfo.environment["AKARI_NOTIFICATION_SMOKE"] != nil),
        .timeLimit(.minutes(2)))
    func theSystemsCentreShowsAndRemovesANotification() async throws {
        let presenter = UserNotificationPresenter()
        var status = await presenter.authorization()
        if status == .notDetermined {
            status = await presenter.requestAuthorization()
        }
        try #require(status != .denied, "notifications are off for Akari's Debug build")
        let avatar = try avatarFile()
        var posted = notification(avatar: avatar)
        posted.identifier = "akari-smoke-\(UUID().uuidString)"
        posted.title = "Akari"
        posted.body = "The notification smoke test"
        let center = UNUserNotificationCenter.current()

        try await presenter.post(posted)
        var shown: UNNotification?
        for _ in 0..<50 where shown == nil {
            shown = await center.deliveredNotifications().first {
                $0.request.identifier == posted.identifier
            }
            if shown == nil {
                try await Task.sleep(for: .milliseconds(100))
            }
        }

        let content = try #require(shown).request.content
        #expect(content.threadIdentifier == "10")
        #expect(content.userInfo as? [String: String] == route.userInfo)
        #expect(content.attachments.count == 1)
        #expect(!FileManager.default.fileExists(atPath: avatar.path(percentEncoded: false)))
        // Long enough for whoever runs it to see the banner.
        try await Task.sleep(for: .seconds(3))

        presenter.remove(identifiers: [posted.identifier])
        var gone = false
        for _ in 0..<50 where !gone {
            gone = await !center.deliveredNotifications().contains {
                $0.request.identifier == posted.identifier
            }
            if !gone {
                try await Task.sleep(for: .milliseconds(100))
            }
        }
        #expect(gone)
    }

    // A red circle in a PNG of its own, as NotificationsModel writes the author's avatar.
    private func avatarFile() throws -> URL {
        let image = NSImage(size: NSSize(width: 128, height: 128), flipped: false) { rect in
            NSColor.systemRed.setFill()
            NSBezierPath(ovalIn: rect).fill()
            return true
        }
        let tiff = try #require(image.tiffRepresentation)
        let png = try #require(
            NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]))
        let url = FileManager.default.temporaryDirectory.appending(
            path: "akari-notification-\(UUID().uuidString).png")
        try png.write(to: url)
        return url
    }
}
