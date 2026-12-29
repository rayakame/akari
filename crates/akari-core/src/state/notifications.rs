use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use super::events::StoreEvent;
use super::read_states::ReadStates;
use super::types::{Message, User};
use crate::model::{self, ChannelId, GuildId, MessageId};

/// A notification the store keeps until its channel is opened or read: see
/// [`Store::notification`](super::Store::notification).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NotificationRecord {
    pub message_id: MessageId,
    pub channel_id: ChannelId,
    pub guild_id: Option<GuildId>,
    pub kind: NotificationKind,
    /// The official client's title, its parts in Unicode isolates.
    pub title: Box<str>,
    pub body: NotificationBody,
    /// The sender, whose avatar is the notification's icon.
    pub author: Arc<User>,
    /// The message as it arrived: a host words a system line from it and parses the content.
    pub message: Arc<Message>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotificationKind {
    Message,
    /// A new forum or media post, named once its first message arrived.
    ForumPost,
}

/// Which of the official client's body rules a notification follows, in its order (module
/// 411238); the host words it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotificationBody {
    /// "Forwarded a message".
    Forwarded,
    /// "Sent a sticker: {name}", for the message's first sticker.
    Sticker { name: Box<str> },
    /// "[poll] {question}".
    Poll { question: Box<str> },
    /// "The poll {question} has closed": a poll's result, its question from the result's embed.
    PollResult { question: Box<str> },
    /// A system message: the host words it as the official client's notification does.
    System,
    /// The message's content, which isn't empty, as the notification rules parse it.
    Content,
    /// The first embed's text, without content: its title and description, else its first field.
    Embed { text: Box<str> },
    /// "Sent a voice message".
    VoiceMessage,
    /// "Uploaded {file_name}", for the first attachment: its title with the file's extension.
    Upload { file_name: Box<str> },
    /// Nothing to say: the notification has no body.
    Empty,
    /// "{post_name} - Posted by {author_name}": a new post, its author by their nickname in the
    /// guild, else their username.
    ForumPost {
        post_name: Box<str>,
        author_name: Box<str>,
    },
}

// The official client keeps this many per channel (module 534765).
pub(crate) const PER_CHANNEL: usize = 20;
// How long a new post waits for the first message that names its author.
pub(crate) const POST_WAIT_MILLIS: i64 = 30_000;

#[derive(Debug, Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Notifications {
    // Oldest first.
    channels: HashMap<ChannelId, VecDeque<Arc<NotificationRecord>>>,
    // Between the connection's loss and RESUMED: each channel's held notifications, oldest first.
    replay: Option<BTreeMap<ChannelId, Vec<Replayed>>>,
    posts: HashMap<ChannelId, PendingPost>,
}

// A new post the forum rule let through, waiting for its first message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingPost {
    // The store's clock.
    pub(crate) asked_at: i64,
    pub(crate) guild: GuildId,
    pub(crate) title: Box<str>,
    pub(crate) post_name: Box<str>,
}

// A notification a resume replayed, with the message the rule reads again at RESUMED.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Replayed {
    pub(crate) record: Arc<NotificationRecord>,
    pub(crate) source: model::Message,
}

impl Notifications {
    // During a replay it waits for RESUMED instead.
    pub(crate) fn arrive(
        &mut self,
        record: NotificationRecord,
        source: &model::Message,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(replay) = &mut self.replay else {
            self.deliver(Arc::new(record), events);
            return;
        };
        // A post's first message can pass the message rule too: the post's record came first.
        let entries = replay.entry(record.channel_id).or_default();
        if let Err(at) =
            entries.binary_search_by_key(&record.message_id, |held| held.record.message_id)
        {
            entries.insert(
                at,
                Replayed {
                    record: Arc::new(record),
                    source: source.clone(),
                },
            );
            if entries.len() > PER_CHANNEL {
                entries.remove(0);
            }
        }
    }

    pub(crate) fn wait_for_post(&mut self, post: ChannelId, waiting: PendingPost, now_millis: i64) {
        self.posts
            .retain(|_, waiting| now_millis - waiting.asked_at <= POST_WAIT_MILLIS);
        self.posts.insert(post, waiting);
    }

    // The post's first message: its wait, unless that ended.
    pub(crate) fn take_post(&mut self, post: ChannelId, now_millis: i64) -> Option<PendingPost> {
        self.posts
            .remove(&post)
            .filter(|waiting| now_millis - waiting.asked_at <= POST_WAIT_MILLIS)
    }

    #[cfg(test)]
    pub(crate) fn waiting_posts(&self) -> usize {
        self.posts.len()
    }

    pub(crate) fn begin_replay(&mut self) {
        self.replay.get_or_insert_with(BTreeMap::new);
    }

    // RESUMED: what waited, by channel (oldest first), for the caller to judge again.
    pub(crate) fn end_replay(&mut self) -> Vec<Vec<Replayed>> {
        self.replay
            .take()
            .map(|replay| replay.into_values().collect())
            .unwrap_or_default()
    }

    // A new session notifies nothing it missed, and takes back what was read meanwhile.
    pub(crate) fn new_session(&mut self, read_states: &ReadStates, events: &mut Vec<StoreEvent>) {
        self.replay = None;
        self.posts.clear();
        self.channels.retain(|channel, kept| {
            let read = read_states
                .get(*channel)
                .and_then(|state| state.acked)
                .is_some_and(|acked| kept.iter().all(|record| record.message_id <= acked));
            if read {
                events.push(StoreEvent::NotificationsCleared {
                    channel_id: *channel,
                });
            }
            !read
        });
    }

    pub(crate) fn deliver(
        &mut self,
        record: Arc<NotificationRecord>,
        events: &mut Vec<StoreEvent>,
    ) {
        let kept = self.channels.entry(record.channel_id).or_default();
        if kept
            .iter()
            .any(|known| known.message_id == record.message_id)
        {
            return;
        }
        events.push(StoreEvent::NotificationAdded {
            channel_id: record.channel_id,
            message_id: record.message_id,
        });
        kept.push_back(record);
        if kept.len() > PER_CHANNEL {
            kept.pop_front();
        }
    }

    pub(crate) fn clear(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        if let Some(replay) = &mut self.replay {
            replay.remove(&channel);
        }
        self.posts.remove(&channel);
        if self.channels.remove(&channel).is_some() {
            events.push(StoreEvent::NotificationsCleared {
                channel_id: channel,
            });
        }
    }

    pub(crate) fn forget_replayed(&mut self, channel: ChannelId, ids: &[MessageId]) {
        if let Some(replay) = &mut self.replay
            && let Some(entries) = replay.get_mut(&channel)
        {
            entries.retain(|held| !ids.contains(&held.record.message_id));
            if entries.is_empty() {
                replay.remove(&channel);
            }
        }
    }

    pub(crate) fn get(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<Arc<NotificationRecord>> {
        self.channels
            .get(&channel)?
            .iter()
            .find(|record| record.message_id == message)
            .cloned()
    }

    pub(crate) fn ids(&self, channel: ChannelId) -> Vec<MessageId> {
        self.channels
            .get(&channel)
            .map(|kept| kept.iter().map(|record| record.message_id).collect())
            .unwrap_or_default()
    }
}
