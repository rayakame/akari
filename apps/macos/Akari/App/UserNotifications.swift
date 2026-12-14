import AkariKit
import Foundation
import UserNotifications

/// The parts of the system's notification centre the presenter uses.
nonisolated protocol NotificationCentre: Sendable {
    func authorizationStatus() async -> UNAuthorizationStatus
    func requestAuthorization(options: UNAuthorizationOptions) async throws -> Bool
    func add(_ request: UNNotificationRequest) async throws
    func removeDeliveredNotifications(withIdentifiers identifiers: [String])
    func removePendingNotificationRequests(withIdentifiers identifiers: [String])
    func removeAllDeliveredNotifications()
    func removeAllPendingNotificationRequests()
}

extension UNUserNotificationCenter: NotificationCentre {
    nonisolated func authorizationStatus() async -> UNAuthorizationStatus {
        await notificationSettings().authorizationStatus
    }
}

/// Akari's notifications on the system's notification centre.
nonisolated final class UserNotificationPresenter: NotificationPresenter {
    private let centre: NotificationCentre

    init(centre: NotificationCentre = UNUserNotificationCenter.current()) {
        self.centre = centre
    }

    func authorization() async -> NotificationAuthorization {
        Self.authorization(await centre.authorizationStatus())
    }

    // The badge too, so System Settings has a badge switch for Akari.
    func requestAuthorization() async -> NotificationAuthorization {
        _ = try? await centre.requestAuthorization(options: [.alert, .sound, .badge])
        return await authorization()
    }

    func post(_ notification: PostedNotification) async throws {
        do {
            try await centre.add(Self.request(for: notification))
        } catch {
            notification.avatar.map { try? FileManager.default.removeItem(at: $0) }
            throw error
        }
    }

    // One the centre is still adding isn't delivered yet.
    func remove(identifiers: [String]) {
        centre.removeDeliveredNotifications(withIdentifiers: identifiers)
        centre.removePendingNotificationRequests(withIdentifiers: identifiers)
    }

    func removeAll() {
        centre.removeAllDeliveredNotifications()
        centre.removeAllPendingNotificationRequests()
    }

    static func request(for notification: PostedNotification) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        content.title = notification.title
        content.body = notification.body
        content.threadIdentifier = notification.threadIdentifier
        content.sound = notification.sound ? .default : nil
        content.userInfo = notification.route.userInfo
        if let avatar = notification.avatar {
            do {
                content.attachments = [
                    try UNNotificationAttachment(identifier: "avatar", url: avatar)
                ]
            } catch {
                try? FileManager.default.removeItem(at: avatar)
            }
        }
        return UNNotificationRequest(
            identifier: notification.identifier, content: content, trigger: nil)
    }

    static func authorization(_ status: UNAuthorizationStatus) -> NotificationAuthorization {
        switch status {
        case .notDetermined: .notDetermined
        case .denied: .denied
        case .authorized: .authorized
        case .provisional: .provisional
        // The centre itself refuses what it doesn't allow.
        @unknown default: .authorized
        }
    }
}

/// Hears the notification centre: Akari's notifications show while it is in front too, as the
/// official client's do, and a click goes to `open`.
final class NotificationDelegate: NSObject, UNUserNotificationCenterDelegate {
    /// Opens a clicked notification; a click heard before it is set waits for it.
    var open: ((NotificationRoute) -> Void)? {
        didSet { deliver() }
    }
    private(set) var clicked: NotificationRoute?

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completionHandler:
            @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .sound, .list])
    }

    // The centre calls on a queue of its own.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let route = NotificationRoute(userInfo: response.notification.request.content.userInfo)
        completionHandler()
        guard let route else {
            return
        }
        Task { @MainActor in
            clicked = route
            deliver()
        }
    }

    private func deliver() {
        guard let open, let route = clicked else {
            return
        }
        clicked = nil
        open(route)
    }
}
