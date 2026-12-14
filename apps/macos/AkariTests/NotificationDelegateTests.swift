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
    func notificationsShowWhileAkariIsInFront() {
        var shown: UNNotificationPresentationOptions?

        NotificationDelegate().userNotificationCenter(
            .current(), willPresent: delivered(userInfo: route.userInfo)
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
            .current(), didReceive: clicked(userInfo: route.userInfo)
        ) { completed = true }

        #expect(completed)
        try await eventually { opened.routes == [route] }
    }

    @Test
    func aNotificationThatIsntAkarisOpensNothing() async {
        let delegate = NotificationDelegate()
        let opened = Opened()
        delegate.open = { opened.routes.append($0) }
        var completed = false

        delegate.userNotificationCenter(
            .current(), didReceive: clicked(userInfo: ["kind": "other"])
        ) { completed = true }
        await quiet(for: .milliseconds(50))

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
            .current(), didReceive: clicked(userInfo: route.userInfo)
        ) {}
        try await eventually { delegate.clicked == route }
        delegate.open = { opened.routes.append($0) }

        #expect(opened.routes == [route])
        #expect(delegate.clicked == nil)
        delegate.open = { opened.routes.append($0) }
        #expect(opened.routes == [route], "once")
    }
}

// The centre's objects, made by its own class factories: their initializers aren't public.
func delivered(userInfo: [AnyHashable: Any]) -> UNNotification {
    let content = UNMutableNotificationContent()
    content.title = "Mira"
    content.userInfo = userInfo
    let request = UNNotificationRequest(identifier: "500", content: content, trigger: nil)
    let made = (UNNotification.self as AnyObject).perform(
        NSSelectorFromString("notificationWithRequest:date:"), with: request, with: Date())
    return made?.takeUnretainedValue() as! UNNotification
}

func clicked(userInfo: [AnyHashable: Any]) -> UNNotificationResponse {
    let made = (UNNotificationResponse.self as AnyObject).perform(
        NSSelectorFromString("responseWithNotification:actionIdentifier:"),
        with: delivered(userInfo: userInfo), with: UNNotificationDefaultActionIdentifier)
    return made?.takeUnretainedValue() as! UNNotificationResponse
}
