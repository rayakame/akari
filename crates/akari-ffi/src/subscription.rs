use std::sync::{Arc, Mutex, PoisonError};

use akari_core::model::{ChannelId, GuildId, MessageId, UserId};
use akari_core::state;
use tokio_util::sync::CancellationToken;

use crate::records::ConnectionState;

const BATCH: usize = 256;

/// A store's change events, pulled in batches.
#[derive(uniffi::Object)]
pub struct StoreSubscription {
    inner: Mutex<Option<Arc<state::Subscription>>>,
    closed: CancellationToken,
}

impl StoreSubscription {
    pub(crate) fn new(subscription: state::Subscription) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Some(Arc::new(subscription))),
            closed: CancellationToken::new(),
        })
    }

    fn inner(&self) -> Option<Arc<state::Subscription>> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn inner_for_tests(&self) -> std::sync::Weak<state::Subscription> {
        self.inner()
            .map(|inner| Arc::downgrade(&inner))
            .unwrap_or_default()
    }
}

#[uniffi::export]
impl StoreSubscription {
    /// The next changes in order, at most 256; waits while there are none. `None` after
    /// `close()`, or once the account is closed and every event was read.
    pub async fn next(&self) -> Option<Vec<StoreEvent>> {
        // Polled directly, not spawned: the store's queue only gives up events in the poll
        // that returns them, so a dropped call loses nothing.
        loop {
            let subscription = self.inner()?;
            let batch = tokio::select! {
                biased;
                () = self.closed.cancelled() => return None,
                batch = subscription.next_batch(BATCH) => batch,
            };
            if batch.is_empty() {
                return None;
            }
            let events: Vec<StoreEvent> = batch.into_iter().filter_map(StoreEvent::new).collect();
            if !events.is_empty() {
                return Some(events);
            }
        }
    }

    /// Ends the subscription: a waiting `next()` returns `None` and the store stops
    /// buffering for it. Swift cancellation doesn't reach Rust, so call this when done.
    pub fn close(&self) {
        self.closed.cancel();
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

/// A change in the store. IDs only; read the values with the store's reads.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum StoreEvent {
    Connection {
        state: ConnectionState,
    },
    /// The disk cache's state is in place, before the first READY; read everything.
    Restored,
    /// A new session's state is in place; read everything.
    Ready,
    CurrentUserUpdated,
    /// A DM or group DM recipient changed.
    UserUpdated {
        user_id: UserId,
    },
    GuildAdded {
        guild_id: GuildId,
    },
    /// Settings or roles changed; role changes can change channel permissions.
    GuildUpdated {
        guild_id: GuildId,
    },
    /// The user left or was removed. Its channels and messages are gone.
    GuildRemoved {
        guild_id: GuildId,
    },
    /// The guild is down; its channels and messages are gone until `GuildAdded`.
    GuildUnavailable {
        guild_id: GuildId,
    },
    /// The current user's membership changed, which can change channel permissions.
    CurrentMemberUpdated {
        guild_id: GuildId,
    },
    /// The server list's order or folders changed; read `server_list` again.
    ServerListChanged,
    /// The display settings changed; read `display_settings` again, and the messages: their
    /// attachments may show otherwise.
    DisplaySettingsChanged,
    /// The picker's skin tone changed; read `skin_tone` again.
    SkinToneChanged,
    /// The guild's custom emoji changed: read `custom_emoji_sections` again where the picker
    /// shows.
    GuildEmojisChanged {
        guild_id: GuildId,
    },
    /// The user agreed to see the guild's age-restricted channels; read `age_gate` again.
    AgeGateChanged {
        guild_id: GuildId,
    },
    /// The notification settings for a guild (`None`: DMs) changed, or a timed mute in it
    /// ended. Mutes, highlights and hidden channels may have changed.
    GuildSettingsChanged {
        guild_id: Option<GuildId>,
    },
    /// The channel's badge or read state changed; read `channel_badges` or `read_state`.
    BadgeChanged {
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    },
    /// The guild's badge changed, and with it the badge of a folder holding it.
    GuildBadgeChanged {
        guild_id: GuildId,
    },
    /// Whether the channel has pins the user hasn't seen changed: read `pins_unread` again.
    PinsUnreadChanged {
        channel_id: ChannelId,
    },
    /// The channel's pins list changed (a page, a pin or unpin, a pinned message's change, a
    /// new session): read `Store::pins` again.
    PinsChanged {
        channel_id: ChannelId,
    },
    /// The recent mentions list changed (a page began, came or failed, a mention came or went, a
    /// listed message changed, a row showed or hid with its channel or the age gate, the filter
    /// or a new session), at most once per change: read `Store::mentions` again.
    MentionsChanged,
    /// A notification for the message arrived; the channel's others, whose oldest beyond twenty
    /// went, are read by their IDs.
    NotificationAdded {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    /// The channel's notifications went: it was opened, read, or the window gained focus with it
    /// open.
    NotificationsCleared {
        channel_id: ChannelId,
    },
    /// The app icon's badge changed: read `Store::app_badge` again.
    AppBadgeChanged,
    /// A thread joined or left its guild's `channel_list` without changing itself, e.g. its
    /// inactivity window ended; read the list again.
    ThreadListingChanged {
        guild_id: GuildId,
        thread_id: ChannelId,
    },
    /// Discord refused a thread `Account.fetch_thread` or `check_thread` asked for, or it is
    /// gone: lines that name it stop linking it.
    ThreadUnavailable {
        guild_id: GuildId,
        thread_id: ChannelId,
    },
    /// A thread's newest message or latest message changed: its place in
    /// `Store::thread_browser` of `parent_id` and its `latest_message` may have.
    ThreadActivity {
        guild_id: GuildId,
        parent_id: ChannelId,
        thread_id: ChannelId,
    },
    /// Loading `parent_id`'s archived threads moved on (a page began, came or failed): read
    /// `Store::thread_browser` again.
    OlderThreadsChanged {
        parent_id: ChannelId,
    },
    /// The open forum's list changed, or loading its archived posts moved on: read
    /// `Store::forum_posts` again.
    ForumPostsChanged {
        forum_id: ChannelId,
    },
    /// A forum post's first message arrived, changed or went: read `Store::post_preview` again.
    PostPreviewChanged {
        post_id: ChannelId,
    },
    /// The new-message counts of the forum's posts may have changed: read
    /// `Store::post_new_counts` again.
    PostCountsChanged {
        forum_id: ChannelId,
    },
    ChannelAdded {
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    },
    ChannelUpdated {
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    },
    ChannelRemoved {
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    },
    MessageInserted {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    /// A loaded message was edited, or Discord added embeds to it.
    MessageUpdated {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    MessageDeleted {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    /// A message's reactions changed, and nothing else of it: read `reactions` again.
    MessageReactionsChanged {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    /// What `reply_target` answers for the message changed: it was loaded, edited or deleted.
    /// `channel_id` is the target's channel.
    ReplyTargetChanged {
        channel_id: ChannelId,
        target_id: MessageId,
    },
    /// Discord confirmed a pending message. The message is in the window if it is at the
    /// present; otherwise it comes with a later load.
    MessageReplaced {
        channel_id: ChannelId,
        pending_id: MessageId,
        message_id: MessageId,
    },
    /// Messages were added within `first..=last`.
    MessagesLoaded {
        channel_id: ChannelId,
        first: MessageId,
        last: MessageId,
    },
    /// Messages outside `first..=last` were dropped to keep the window within its limit.
    MessagesTrimmed {
        channel_id: ChannelId,
        first: MessageId,
        last: MessageId,
    },
    /// A new session may have missed changes; the messages stay until a refresh.
    MessagesStale {
        channel_id: ChannelId,
    },
    /// A stale window is current again, also when that changed none of its messages; read its
    /// state again.
    MessagesRefreshed {
        channel_id: ChannelId,
    },
    /// The window's messages were dropped.
    MessagesCleared {
        channel_id: ChannelId,
    },
}

impl StoreEvent {
    fn new(event: state::StoreEvent) -> Option<Self> {
        use state::StoreEvent as E;

        Some(match event {
            E::Connection(state) => Self::Connection {
                state: ConnectionState::from(&state),
            },
            E::Restored => Self::Restored,
            E::Ready => Self::Ready,
            E::CurrentUserUpdated(_) => Self::CurrentUserUpdated,
            E::UserUpdated(user) => Self::UserUpdated { user_id: user.id },
            E::GuildAdded(guild) => Self::GuildAdded { guild_id: guild.id },
            E::GuildUpdated(guild) => Self::GuildUpdated { guild_id: guild.id },
            E::GuildRemoved { guild_id } => Self::GuildRemoved { guild_id },
            E::GuildUnavailable { guild_id } => Self::GuildUnavailable { guild_id },
            E::CurrentMemberUpdated(member) => Self::CurrentMemberUpdated {
                guild_id: member.guild_id,
            },
            E::ServerListChanged => Self::ServerListChanged,
            E::DisplaySettingsChanged => Self::DisplaySettingsChanged,
            E::SkinToneChanged => Self::SkinToneChanged,
            E::GuildEmojisChanged { guild_id } => Self::GuildEmojisChanged { guild_id },
            E::AgeGateChanged { guild_id } => Self::AgeGateChanged { guild_id },
            E::GuildSettingsChanged { guild_id } => Self::GuildSettingsChanged { guild_id },
            E::BadgeChanged {
                channel_id,
                guild_id,
            } => Self::BadgeChanged {
                channel_id,
                guild_id,
            },
            E::GuildBadgeChanged { guild_id } => Self::GuildBadgeChanged { guild_id },
            E::PinsUnreadChanged { channel_id } => Self::PinsUnreadChanged { channel_id },
            E::PinsChanged { channel_id } => Self::PinsChanged { channel_id },
            E::MentionsChanged => Self::MentionsChanged,
            E::NotificationAdded {
                channel_id,
                message_id,
            } => Self::NotificationAdded {
                channel_id,
                message_id,
            },
            E::NotificationsCleared { channel_id } => Self::NotificationsCleared { channel_id },
            E::AppBadgeChanged => Self::AppBadgeChanged,
            E::ThreadListingChanged {
                guild_id,
                thread_id,
            } => Self::ThreadListingChanged {
                guild_id,
                thread_id,
            },
            E::ThreadUnavailable {
                guild_id,
                thread_id,
            } => Self::ThreadUnavailable {
                guild_id,
                thread_id,
            },
            E::ThreadActivity {
                guild_id,
                parent_id,
                thread_id,
            } => Self::ThreadActivity {
                guild_id,
                parent_id,
                thread_id,
            },
            E::OlderThreadsChanged { parent_id } => Self::OlderThreadsChanged { parent_id },
            E::ForumPostsChanged { forum_id } => Self::ForumPostsChanged { forum_id },
            E::PostPreviewChanged { post_id } => Self::PostPreviewChanged { post_id },
            E::PostCountsChanged { forum_id } => Self::PostCountsChanged { forum_id },
            E::ChannelAdded(channel) => Self::ChannelAdded {
                channel_id: channel.id,
                guild_id: channel.guild_id,
            },
            E::ChannelUpdated(channel) => Self::ChannelUpdated {
                channel_id: channel.id,
                guild_id: channel.guild_id,
            },
            E::ChannelRemoved {
                channel_id,
                guild_id,
            } => Self::ChannelRemoved {
                channel_id,
                guild_id,
            },
            E::MessageInserted(message) => Self::MessageInserted {
                channel_id: message.channel_id,
                message_id: message.id,
            },
            E::MessageUpdated(message) => Self::MessageUpdated {
                channel_id: message.channel_id,
                message_id: message.id,
            },
            E::MessageDeleted {
                channel_id,
                message_id,
            } => Self::MessageDeleted {
                channel_id,
                message_id,
            },
            E::MessageReactionsChanged {
                channel_id,
                message_id,
            } => Self::MessageReactionsChanged {
                channel_id,
                message_id,
            },
            E::ReplyTargetChanged {
                channel_id,
                target_id,
            } => Self::ReplyTargetChanged {
                channel_id,
                target_id,
            },
            E::MessageReplaced {
                channel_id,
                pending_id,
                message,
            } => Self::MessageReplaced {
                channel_id,
                pending_id,
                message_id: message.id,
            },
            E::MessagesLoaded {
                channel_id,
                first,
                last,
            } => Self::MessagesLoaded {
                channel_id,
                first,
                last,
            },
            E::MessagesTrimmed {
                channel_id,
                first,
                last,
            } => Self::MessagesTrimmed {
                channel_id,
                first,
                last,
            },
            E::MessagesStale { channel_id } => Self::MessagesStale { channel_id },
            E::MessagesRefreshed { channel_id } => Self::MessagesRefreshed { channel_id },
            E::MessagesCleared { channel_id } => Self::MessagesCleared { channel_id },
            // The event itself could hold message content, which logs never do.
            _ => {
                tracing::debug!("skipping a store event the bindings don't know");
                return None;
            }
        })
    }
}
