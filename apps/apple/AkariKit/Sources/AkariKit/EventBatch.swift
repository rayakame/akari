// What one batch touched, so each model reads only what changed.
struct EventBatch {
    var ready = false
    var restored = false
    var connection: ConnectionState?
    // Any state but online, even when the batch ends online again: the connection dropped.
    var leftOnline = false
    var currentUserChanged = false
    var usersChanged: Set<UserId> = []
    var guildsChanged: Set<GuildId> = []
    var guildListChanged = false
    var displaySettingsChanged = false
    var skinToneChanged = false
    var ageGatesChanged = false
    // Guilds whose custom emoji changed.
    var emojisChanged: Set<GuildId> = []
    var membersChanged: Set<GuildId> = []
    // The `nil` guild holds the DM settings.
    var guildSettingsChanged: Set<GuildId?> = []
    // The `nil` guild holds DMs and group DMs.
    var channelsChanged: [GuildId?: Set<ChannelId>] = [:]
    // Channels whose badge or read state changed, by guild (`nil`: DMs).
    var badgesChanged: [GuildId?: Set<ChannelId>] = [:]
    var guildBadgesChanged: Set<GuildId> = []
    var removedChannels: Set<ChannelId> = []
    // Channels whose Threads browser changed: a thread's newest or latest message, or the
    // archived pages.
    var threadBrowsersChanged: Set<ChannelId> = []
    // Forums whose page changed: their list refreshed, a post went or was pinned, archived pages.
    var forumsChanged: Set<ChannelId> = []
    // Posts whose first message arrived, changed or went.
    var previewsChanged: Set<ChannelId> = []
    // Forums whose posts' new-message counts changed.
    var postCountsChanged: Set<ChannelId> = []
    // Added or recovered from a guild outage (GUILD_CREATE).
    var addedGuilds: Set<GuildId> = []
    // Left or deleted, not down for an outage.
    var removedGuilds: Set<GuildId> = []
    // Down for an outage, even if recovered in the same batch: core dropped their windows and holds.
    var unavailableGuilds: Set<GuildId> = []
    var droppedGuilds: Set<GuildId> { unavailableGuilds.union(removedGuilds) }
    var windowsChanged: Set<ChannelId> = []
    // Every message was dropped; a page that replaced them names none of its rows.
    var clearedWindows: Set<ChannelId> = []
    var updatedMessages: [ChannelId: Set<MessageId>] = [:]
    var deletedMessages: [ChannelId: Set<MessageId>] = [:]
    // Confirmed message ID → the pending ID it replaced.
    var confirmed: [ChannelId: [MessageId: MessageId]] = [:]
    // Messages whose reactions changed, and nothing else of them.
    var reactionsChanged: [ChannelId: Set<MessageId>] = [:]
    // Messages that replies answer, by their own channel: loaded, edited or deleted.
    var replyTargetsChanged: [ChannelId: Set<MessageId>] = [:]
    // Channels whose pins dot changed.
    var pinsUnreadChanged: Set<ChannelId> = []
    var pinsChanged: Set<ChannelId> = []
    // Channels whose notifications were added or cleared: read `notificationIds` for each.
    var notificationChannels: Set<ChannelId> = []
    var appBadgeChanged = false
    var mentionsChanged = false

    // Read everything again: a new session, or the disk cache's state before the first one.
    var everythingChanged: Bool { ready || restored }

    init(_ events: [StoreEvent]) {
        for event in events {
            switch event {
            case .connection(let state):
                connection = state
                if state != .online {
                    leftOnline = true
                }
            case .ready:
                ready = true
            case .restored:
                restored = true
            case .currentUserUpdated:
                currentUserChanged = true
            case .userUpdated(let user):
                usersChanged.insert(user)
            case .guildAdded(let guild):
                guildsChanged.insert(guild)
                guildListChanged = true
                addedGuilds.insert(guild)
            case .guildUnavailable(let guild):
                guildsChanged.insert(guild)
                guildListChanged = true
                unavailableGuilds.insert(guild)
            case .guildRemoved(let guild):
                guildsChanged.insert(guild)
                guildListChanged = true
                removedGuilds.insert(guild)
            case .guildUpdated(let guild):
                guildsChanged.insert(guild)
            case .currentMemberUpdated(let guild):
                membersChanged.insert(guild)
            case .serverListChanged:
                guildListChanged = true
            case .displaySettingsChanged:
                displaySettingsChanged = true
            case .skinToneChanged:
                skinToneChanged = true
            case .ageGateChanged:
                ageGatesChanged = true
            case .guildEmojisChanged(let guild):
                emojisChanged.insert(guild)
            case .guildSettingsChanged(let guild):
                guildSettingsChanged.insert(guild)
            case .badgeChanged(let channel, let guild):
                badgesChanged[guild, default: []].insert(channel)
            case .guildBadgeChanged(let guild):
                guildBadgesChanged.insert(guild)
            case .channelAdded(let channel, let guild), .channelUpdated(let channel, let guild):
                channelsChanged[guild, default: []].insert(channel)
            case .threadListingChanged(let guild, let thread),
                .threadUnavailable(let guild, let thread):
                channelsChanged[guild, default: []].insert(thread)
            case .threadActivity(_, let parent, _), .olderThreadsChanged(let parent):
                threadBrowsersChanged.insert(parent)
            case .forumPostsChanged(let forum):
                forumsChanged.insert(forum)
            case .postPreviewChanged(let post):
                previewsChanged.insert(post)
            case .postCountsChanged(let forum):
                postCountsChanged.insert(forum)
            case .channelRemoved(let channel, let guild):
                channelsChanged[guild, default: []].insert(channel)
                removedChannels.insert(channel)
            case .messageDeleted(let channel, let message):
                windowsChanged.insert(channel)
                deletedMessages[channel, default: []].insert(message)
            case .messageInserted(let channel, _),
                .messagesLoaded(let channel, _, _), .messagesTrimmed(let channel, _, _),
                .messagesStale(let channel), .messagesRefreshed(let channel):
                windowsChanged.insert(channel)
            case .messagesCleared(let channel):
                windowsChanged.insert(channel)
                clearedWindows.insert(channel)
            case .messageUpdated(let channel, let message):
                updatedMessages[channel, default: []].insert(message)
            case .messageReplaced(let channel, let pending, let message):
                windowsChanged.insert(channel)
                confirmed[channel, default: [:]][message] = pending
            case .messageReactionsChanged(let channel, let message):
                reactionsChanged[channel, default: []].insert(message)
            case .replyTargetChanged(let channel, let target):
                replyTargetsChanged[channel, default: []].insert(target)
            case .pinsUnreadChanged(let channel):
                pinsUnreadChanged.insert(channel)
            case .pinsChanged(let channel):
                pinsChanged.insert(channel)
            case .notificationAdded(let channel, _), .notificationsCleared(let channel):
                notificationChannels.insert(channel)
            case .appBadgeChanged:
                appBadgeChanged = true
            case .mentionsChanged:
                mentionsChanged = true
            }
        }
    }
}
