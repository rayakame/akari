import Testing

@testable import AkariKit

struct EventBatchTests {
    @Test
    func aServersEmojiChangeIsItsOwn() {
        let batch = EventBatch([.guildEmojisChanged(guildId: id(1)), .guildEmojisChanged(guildId: id(2))])

        #expect(batch.emojisChanged == [id(1), id(2)])
        #expect(batch.guildsChanged.isEmpty)
        #expect(!batch.guildListChanged)
    }

    @Test
    func touchedIdsAreCollectedPerKind() {
        let batch = EventBatch([
            .ready,
            .currentUserUpdated,
            .userUpdated(userId: id(9)),
            .guildAdded(guildId: id(1)),
            .guildUpdated(guildId: id(2)),
            .guildRemoved(guildId: id(3)),
            .guildUnavailable(guildId: id(4)),
            .currentMemberUpdated(guildId: id(5)),
            .channelAdded(channelId: id(10), guildId: id(1)),
            .channelUpdated(channelId: id(11), guildId: id(1)),
            .channelRemoved(channelId: id(12), guildId: id(2)),
            .channelUpdated(channelId: id(13), guildId: nil),
            .messageInserted(channelId: id(20), messageId: id(100)),
            .messageUpdated(channelId: id(21), messageId: id(101)),
            .messageDeleted(channelId: id(22), messageId: id(102)),
            .messageReplaced(channelId: id(23), pendingId: id(103), messageId: id(104)),
            .messagesLoaded(channelId: id(24), first: id(105), last: id(106)),
            .messagesTrimmed(channelId: id(25), first: id(107), last: id(108)),
            .messagesStale(channelId: id(26)),
            .messagesCleared(channelId: id(27)),
            .messagesRefreshed(channelId: id(28)),
        ])

        #expect(batch.ready)
        #expect(batch.currentUserChanged)
        #expect(batch.usersChanged == [id(9)])
        #expect(batch.guildsChanged == [id(1), id(2), id(3), id(4)])
        #expect(batch.removedGuilds == [id(3)])
        #expect(batch.unavailableGuilds == [id(4)])
        #expect(batch.droppedGuilds == [id(3), id(4)])
        #expect(batch.guildListChanged)
        #expect(batch.membersChanged == [id(5)])
        let channels: [GuildId?: Set<ChannelId>] = [
            id(1): [id(10), id(11)], id(2): [id(12)], nil: [id(13)],
        ]
        #expect(batch.channelsChanged == channels)
        #expect(batch.removedChannels == [id(12)])
        #expect(
            batch.windowsChanged == [id(20), id(22), id(23), id(24), id(25), id(26), id(27), id(28)])
        #expect(batch.clearedWindows == [id(27)])
        #expect(batch.updatedMessages == [id(21): [id(101)]])
        #expect(batch.confirmed == [id(23): [id(104): id(103)]])
    }

    @Test
    func displaySettingsChangedIsItsOwnFlag() {
        let batch = EventBatch([.displaySettingsChanged])

        #expect(batch.displaySettingsChanged)
        #expect(!batch.guildListChanged)
        #expect(!EventBatch([.serverListChanged]).displaySettingsChanged)
    }

    @Test
    func skinToneChangedIsItsOwnFlag() {
        let batch = EventBatch([.skinToneChanged])

        #expect(batch.skinToneChanged)
        #expect(!batch.displaySettingsChanged)
        #expect(!EventBatch([.displaySettingsChanged]).skinToneChanged)
    }

    @Test
    func threadListingChangedRereadsTheList() {
        let batch = EventBatch([.threadListingChanged(guildId: id(1), threadId: id(14))])

        #expect(batch.channelsChanged == [id(1): [id(14)]])
        #expect(batch.removedChannels.isEmpty)
    }

    // Its guild's lists read the lines that name it again.
    @Test
    func anUnavailableThreadRereadsItsGuildsLists() {
        let batch = EventBatch([.threadUnavailable(guildId: id(1), threadId: id(21))])

        #expect(batch.channelsChanged == [id(1): [id(21)]])
        #expect(batch.removedChannels.isEmpty)
    }

    @Test
    func badgeEventsAreCollectedPerGuild() {
        let batch = EventBatch([
            .badgeChanged(channelId: id(10), guildId: id(1)),
            .badgeChanged(channelId: id(11), guildId: id(1)),
            .badgeChanged(channelId: id(13), guildId: nil),
            .guildBadgeChanged(guildId: id(1)),
        ])

        let badges: [GuildId?: Set<ChannelId>] = [id(1): [id(10), id(11)], nil: [id(13)]]
        #expect(batch.badgesChanged == badges)
        #expect(batch.guildBadgesChanged == [id(1)])
        #expect(batch.channelsChanged.isEmpty)
        #expect(batch.guildsChanged.isEmpty)
    }

    @Test
    func settingsEventsAreCollected() {
        let batch = EventBatch([
            .serverListChanged,
            .guildSettingsChanged(guildId: id(1)),
            .guildSettingsChanged(guildId: nil),
        ])

        #expect(batch.guildListChanged)
        let settings: Set<GuildId?> = [id(1), nil]
        #expect(batch.guildSettingsChanged == settings)
        #expect(batch.guildsChanged.isEmpty)
    }

    @Test
    func anUpdatedGuildKeepsTheListAndAnEmptyBatchTouchesNothing() {
        let updated = EventBatch([.guildUpdated(guildId: id(1))])
        let empty = EventBatch([])

        #expect(!updated.guildListChanged)
        #expect(!empty.ready && !empty.currentUserChanged && !empty.guildListChanged)
        #expect(empty.connection == nil)
        #expect(empty.guildsChanged.isEmpty && empty.membersChanged.isEmpty)
        #expect(empty.channelsChanged.isEmpty && empty.windowsChanged.isEmpty)
    }

    @Test
    func reactionsReplyTargetsAndPinsAreCollectedApartFromTheirMessages() {
        let batch = EventBatch([
            .messageReactionsChanged(channelId: id(20), messageId: id(100)),
            .messageReactionsChanged(channelId: id(20), messageId: id(100)),
            .messageReactionsChanged(channelId: id(20), messageId: id(101)),
            .messageReactionsChanged(channelId: id(21), messageId: id(102)),
            .replyTargetChanged(channelId: id(20), targetId: id(90)),
            .replyTargetChanged(channelId: id(22), targetId: id(91)),
            .replyTargetChanged(channelId: id(22), targetId: id(91)),
            .pinsUnreadChanged(channelId: id(20)),
            .pinsUnreadChanged(channelId: id(23)),
            .pinsChanged(channelId: id(24)),
            .pinsChanged(channelId: id(24)),
        ])

        #expect(batch.reactionsChanged == [id(20): [id(100), id(101)], id(21): [id(102)]])
        #expect(batch.replyTargetsChanged == [id(20): [id(90)], id(22): [id(91)]])
        #expect(batch.pinsUnreadChanged == [id(20), id(23)])
        #expect(batch.pinsChanged == [id(24)])
        #expect(batch.windowsChanged.isEmpty)
        #expect(batch.updatedMessages.isEmpty)
        #expect(batch.channelsChanged.isEmpty && batch.badgesChanged.isEmpty)
        let empty = EventBatch([.messageUpdated(channelId: id(20), messageId: id(100))])
        #expect(empty.reactionsChanged.isEmpty && empty.replyTargetsChanged.isEmpty)
        #expect(empty.pinsUnreadChanged.isEmpty && empty.pinsChanged.isEmpty)
    }

    @Test
    func notificationsAndTheAppBadgeAreCollectedApartFromTheirChannels() {
        let batch = EventBatch([
            .notificationAdded(channelId: id(20), messageId: id(100)),
            .notificationAdded(channelId: id(20), messageId: id(101)),
            .notificationsCleared(channelId: id(21)),
            .appBadgeChanged,
        ])

        #expect(batch.notificationChannels == [id(20), id(21)])
        #expect(batch.appBadgeChanged)
        #expect(batch.channelsChanged.isEmpty && batch.badgesChanged.isEmpty)
        #expect(batch.windowsChanged.isEmpty && batch.updatedMessages.isEmpty)
        let badge = EventBatch([.badgeChanged(channelId: id(20), guildId: nil)])
        #expect(badge.notificationChannels.isEmpty && !badge.appBadgeChanged)
    }

    @Test
    func theRecentMentionsChangeAsOneList() {
        let batch = EventBatch([.mentionsChanged, .pinsChanged(channelId: id(20))])

        #expect(batch.mentionsChanged)
        #expect(batch.pinsChanged == [id(20)])
        #expect(batch.windowsChanged.isEmpty && batch.updatedMessages.isEmpty)
        #expect(!EventBatch([.pinsChanged(channelId: id(20))]).mentionsChanged)
    }

    @Test
    func theLastConnectionStateWins() {
        let batch = EventBatch([
            .connection(state: .connecting), .ready, .connection(state: .online),
        ])

        #expect(batch.connection == .online)
    }

    @Test
    func aRestoreChangesEverythingLikeReady() {
        #expect(EventBatch([.restored]).everythingChanged)
        #expect(EventBatch([.ready]).everythingChanged)
        #expect(!EventBatch([.restored]).ready)
        #expect(!EventBatch([.currentUserUpdated]).everythingChanged)
    }
}
