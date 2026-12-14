import AkariKit
import AppKit
import UserNotifications

// Quitting waits for the session's cache to be written, at most `limit`.
final class AppDelegate: NSObject, NSApplicationDelegate {
    var quit: ((Duration) async -> Void)?
    var limit: Duration = .seconds(1)
    var reply: (Bool) -> Void = { NSApp.reply(toApplicationShouldTerminate: $0) }
    let notifications = NotificationDelegate()
    private var showWindow: @MainActor () -> Void = {}

    func applicationWillFinishLaunching(_ notification: Notification) {
        launching(testing: Launch.isTesting)
    }

    // Before launching ends, so the centre hands over a click that launched Akari.
    func launching(
        testing: Bool,
        hear: (NotificationDelegate) -> Void = { UNUserNotificationCenter.current().delegate = $0 }
    ) {
        if testing {
            TestHost.start()
        } else {
            hear(notifications)
        }
    }

    /// The window's content hands over what opens the window again, and the app to quit,
    /// reopen and open clicks for.
    func attach(_ app: AppModel?, showWindow: @escaping @MainActor () -> Void) {
        self.showWindow = showWindow
        guard let app else {
            return
        }
        quit = { limit in await app.prepareToQuit(limit: limit) }
        app.bringForward = showWindow
        notifications.open = { app.openNotification($0) }
    }

    // Closing the window keeps the session: notifications, the Dock's badge and the cache.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        guard !hasVisibleWindows else {
            return true
        }
        showWindow()
        return false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let quit else {
            return .terminateNow
        }
        let limit = limit
        Task {
            // The app keeps its own limit too; this one holds even if that work hangs.
            await firstOf({ await quit(limit) }, orAfter: limit + .milliseconds(500))
            reply(true)
        }
        return .terminateLater
    }
}

private func firstOf(_ work: @escaping () async -> Void, orAfter limit: Duration) async {
    var finished = false
    await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
        let finish = { @MainActor in
            guard !finished else {
                return
            }
            finished = true
            done.resume()
        }
        Task { @MainActor in
            await work()
            finish()
        }
        Task { @MainActor in
            try? await Task.sleep(for: limit)
            finish()
        }
    }
}
