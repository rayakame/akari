import AkariKit
import Foundation
import Testing
import UserNotifications

@testable import Akari

// What the notification centre asks Akari: how a notification shows while Akari is in front
// (D177), and where a click goes.
@MainActor
struct NotificationDelegateTests {
    let route = NotificationRoute(
        account: UserId(rawValue: 42), channel: ChannelId(rawValue: 10),
        guild: GuildId(rawValue: 1), message: MessageId(rawValue: 500))

    final class Opened {
        var routes: [NotificationRoute] = []
    }

    @Test
    func notificationsShowWhileAkariIsInFront() throws {
        var shown: UNNotificationPresentationOptions?

        NotificationDelegate().userNotificationCenter(
            .current(), willPresent: try delivered(userInfo: route.userInfo)
        ) { shown = $0 }

        #expect(shown == [.banner, .sound, .list])
    }

    @Test
    func aClickOpensItsRoute() async throws {
        let delegate = NotificationDelegate()
        let opened = Opened()
        delegate.open = { opened.routes.append($0) }
        var completed = false

        delegate.userNotificationCenter(
            .current(), didReceive: try clicked(userInfo: route.userInfo)
        ) { completed = true }

        #expect(completed)
        try await eventually { opened.routes == [route] }
    }

    // Told apart before anything is kept.
    @Test
    func aNotificationThatIsntAkarisOpensNothing() throws {
        let delegate = NotificationDelegate()
        let opened = Opened()
        delegate.open = { opened.routes.append($0) }
        var completed = false

        delegate.userNotificationCenter(
            .current(), didReceive: try clicked(userInfo: ["kind": "other"])
        ) { completed = true }

        #expect(completed)
        #expect(opened.routes.isEmpty)
        #expect(delegate.clicked == nil)
    }

    // A click that launches Akari comes before the window's content gives the app.
    @Test
    func aClickHeardBeforeTheAppIsThereOpensOnceItIs() async throws {
        let delegate = NotificationDelegate()
        let opened = Opened()

        delegate.userNotificationCenter(
            .current(), didReceive: try clicked(userInfo: route.userInfo)
        ) {}
        try await eventually { delegate.clicked == route }
        delegate.open = { opened.routes.append($0) }

        #expect(opened.routes == [route])
        #expect(delegate.clicked == nil)
        delegate.open = { opened.routes.append($0) }
        #expect(opened.routes == [route], "once")
    }
}

// The centre's objects, made by its own class factories: their initializers aren't public. A
// factory gone in a later macOS fails the test instead of the whole host.
func delivered(userInfo: [AnyHashable: Any]) throws -> UNNotification {
    let content = UNMutableNotificationContent()
    content.title = "Mira"
    content.userInfo = userInfo
    let request = UNNotificationRequest(identifier: "500", content: content, trigger: nil)
    return try made(
        UNNotification.self, by: "notificationWithRequest:date:", with: request, Date() as NSDate)
}

func clicked(userInfo: [AnyHashable: Any]) throws -> UNNotificationResponse {
    try made(
        UNNotificationResponse.self, by: "responseWithNotification:actionIdentifier:",
        with: try delivered(userInfo: userInfo), UNNotificationDefaultActionIdentifier as NSString)
}

private func made<Made: NSObject>(
    _ type: Made.Type, by factory: String, with first: NSObject, _ second: NSObject,
    sourceLocation: SourceLocation = #_sourceLocation
) throws -> Made {
    let selector = NSSelectorFromString(factory)
    try #require((type as AnyObject).responds(to: selector), "no +\(factory)", sourceLocation: sourceLocation)
    let object = (type as AnyObject).perform(selector, with: first, with: second)?.takeUnretainedValue()
    return try #require(object as? Made, sourceLocation: sourceLocation)
}
