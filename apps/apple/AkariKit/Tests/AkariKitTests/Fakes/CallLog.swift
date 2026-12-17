import AkariKit
import Foundation

// What the fakes were asked to do, in order, shared by a fake account and its store.
final class CallLog: Sendable {
    enum Call: Equatable {
        case subscribe
        case read(Read)
        case connect
        case disconnect
        case close
        case view(ChannelId)
        case load(ChannelId, MessageLoad)
        case supersede(ChannelId)
        case send(ChannelId, String)
        // Logged before its send.
        case reply(ChannelId, MessageId, mention: Bool)
        case deliver(ChannelId, MessageId)
        case retry(ChannelId, MessageId)
        case discard(ChannelId, MessageId)
        case fetchThread(ChannelId, ChannelId)
        case checkThread(ChannelId, ChannelId)
        case joinThread(ChannelId, ThreadLocation)
        case leaveThread(ChannelId, ThreadLocation)
        case markUnread(ChannelId, MessageId)
        case setSkinTone(SkinTone)
        // The emoji as the path names it: itself, or `name:id`.
        case react(ChannelId, MessageId, String, ReactionLocation)
        case unreact(ChannelId, MessageId, String, ReactionLocation)
        case removeReaction(ChannelId, MessageId, String, ReactionKind, UserId)
        case removeReactions(ChannelId, MessageId, String?)
        case edit(ChannelId, MessageId, String)
        case dismissEdit(ChannelId, MessageId)
        case delete(ChannelId, MessageId)
        case reactors(ChannelId, MessageId, String, ReactionKind, after: UserId?, limit: UInt8)
        case loadOlderThreads(ChannelId)
        case searchThreads(ChannelId, String)
        case setBrowsing(ChannelId?)
        case createThread(ChannelId, MessageId?, String, isPrivate: Bool, CreateThreadLocation)
        case openForum(ChannelId?)
        case createPost(ChannelId, String, [TagId], String)
        case refreshForum(ChannelId)
        case loadOlderPosts(ChannelId, ForumView)
        case searchPosts(ChannelId, String, ForumView)
        case requestPostPreviews(ChannelId, [ChannelId])
        case searchEmoji(ChannelId, String, EmojiVersion, limit: UInt32)
        case loadPins(ChannelId)
        case loadMorePins(ChannelId)
        case pin(ChannelId, MessageId)
        case unpin(ChannelId, MessageId)
        case ackPins(ChannelId)
        case setInboxOpen(Bool)
        case setMentionsFilter(MentionsFilter)
        case loadMentions
        case loadMoreMentions
        case removeMention(MessageId)
        case flushCache
        case flushSettings
    }

    enum Read: Equatable {
        case connection
        case currentUser
        case guildIds
        case serverList
        case guildSettings(GuildId?)
        case displaySettings
        case skinTone
        case mutedChannels([ChannelId])
        case guild(GuildId)
        case unavailableGuildIds
        case channelList(GuildId)
        case privateChannelList
        case user(UserId)
        case channel(ChannelId)
        case channels([ChannelId])
        case permissions(ChannelId)
        case window(ChannelId)
        case messages(ChannelId, [MessageId])
        case reactions(ChannelId, MessageId)
        case messageReactions(ChannelId, [MessageId])
        case replyTarget(ChannelId, MessageId)
        case replyTargets(ChannelId, [MessageId])
        case pinsUnread(ChannelId)
        case pins(ChannelId)
        case mentions
        case messageActions(ChannelId, MessageId)
        case messageLink(ChannelId, MessageId)
        case starterMessage(ChannelId)
        case latestMessage(ChannelId)
        case threadBrowser(ChannelId)
        case threadUnavailable(ChannelId)
        case threadCreation(ChannelId)
        case canStartThread(ChannelId, MessageId)
        case threadSlowmode(ChannelId)
        case postCreation(ChannelId)
        case messageLengthLimit
        case slowmode(ChannelId)
        case channelBadges([ChannelId])
        case guildBadges([GuildId])
        case readState(ChannelId)
        case unreadPrivateChannels
        case hidesMediaDownloads(ChannelId)
        case forumPosts(ChannelId, ForumView)
        case postPreview(ChannelId)
        case unreadPosts([ChannelId])
        case newPosts([ChannelId])
        case postNewCounts([ChannelId])
        case customEmojiSections(ChannelId)
        case recentReactions(ChannelId, EmojiVersion)
        case quickReactions(ChannelId, EmojiVersion)
        case newestEditableMessage(ChannelId)
        case appBadge
        case notificationIds(ChannelId)
        case notification(ChannelId, MessageId)
    }

    private let state = Locked<(calls: [Call], offMainThread: Int)>(([], 0))

    var calls: [Call] { state.current.calls }

    var reads: [Read] {
        calls.compactMap { call in
            if case .read(let read) = call { read } else { nil }
        }
    }

    // Everything but reads: subscriptions and account actions.
    var actions: [Call] {
        calls.filter { call in
            if case .read = call { false } else { true }
        }
    }

    // Store reads made off the main thread; view models only read on it.
    var readsOffTheMainThread: Int { state.current.offMainThread }

    func append(_ call: Call) {
        let main = Thread.isMainThread
        state.withLock { state in
            state.calls.append(call)
            if case .read = call, !main {
                state.offMainThread += 1
            }
        }
    }

    func forget() {
        state.withLock { $0.calls = [] }
    }
}
