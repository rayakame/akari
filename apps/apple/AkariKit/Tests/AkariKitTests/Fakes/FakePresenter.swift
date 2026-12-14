import AkariKit
import Foundation

// The notification centre as a list of what shows, with every call recorded.
final class FakePresenter: NotificationPresenter, @unchecked Sendable {
    let status = Locked(NotificationAuthorization.notDetermined)
    // What the user picks when asked; `status` becomes it.
    let answer = Locked(NotificationAuthorization.authorized)
    let reads = Locked(0)
    let requests = Locked(0)
    let posts = Locked<[PostedNotification]>([])
    let removals = Locked<[[String]]>([])
    let removedAll = Locked(0)
    // Identifiers in the order they were posted, less those removed.
    let shown = Locked<[String]>([])
    let postError = Locked<Error?>(nil)
    // While set, each post waits for one value here before it shows.
    let holdPosts = Locked(false)
    let postReplies = AsyncQueue<Void>()
    // While set, the user answers a request once a value comes here.
    let holdRequests = Locked(false)
    let requestReplies = AsyncQueue<Void>()
    // What the centre allowed when each post came; it refuses what it doesn't allow.
    let statusAtPosts = Locked<[NotificationAuthorization]>([])

    func authorization() async -> NotificationAuthorization {
        reads.withLock { $0 += 1 }
        return status.current
    }

    func requestAuthorization() async -> NotificationAuthorization {
        requests.withLock { $0 += 1 }
        if holdRequests.current {
            _ = await requestReplies.next()
        }
        let picked = answer.current
        status.withLock { $0 = picked }
        return picked
    }

    func post(_ notification: PostedNotification) async throws {
        statusAtPosts.withLock { $0.append(status.current) }
        if holdPosts.current {
            _ = await postReplies.next()
        }
        if let error = postError.current {
            throw error
        }
        posts.withLock { $0.append(notification) }
        shown.withLock { $0.append(notification.identifier) }
    }

    func remove(identifiers: [String]) {
        removals.withLock { $0.append(identifiers) }
        shown.withLock { shown in shown.removeAll(where: identifiers.contains) }
    }

    func removeAll() {
        removedAll.withLock { $0 += 1 }
        shown.withLock { $0 = [] }
    }
}
