use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use super::events::StoreEvent;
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
    /// A system message: its line as the message list words it.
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
}

// The official client keeps this many per channel (module 534765).
pub(crate) const PER_CHANNEL: usize = 20;

#[derive(Debug, Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Notifications {
    // Oldest first.
    channels: HashMap<ChannelId, VecDeque<Arc<NotificationRecord>>>,
    // Between the connection's loss and RESUMED: each channel's newest.
    replay: Option<BTreeMap<ChannelId, Replayed>>,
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
        replay.insert(
            record.channel_id,
            Replayed {
                record: Arc::new(record),
                source: source.clone(),
            },
        );
    }

    pub(crate) fn begin_replay(&mut self) {
        self.replay.get_or_insert_with(BTreeMap::new);
    }

    // RESUMED: what waited, by channel, for the caller to judge again.
    pub(crate) fn end_replay(&mut self) -> Vec<Replayed> {
        self.replay
            .take()
            .map(|replay| replay.into_values().collect())
            .unwrap_or_default()
    }

    // A new session notifies nothing it missed.
    pub(crate) fn drop_replay(&mut self) {
        self.replay = None;
    }

    pub(crate) fn deliver(
        &mut self,
        record: Arc<NotificationRecord>,
        events: &mut Vec<StoreEvent>,
    ) {
        events.push(StoreEvent::NotificationAdded {
            channel_id: record.channel_id,
            message_id: record.message_id,
        });
        let kept = self.channels.entry(record.channel_id).or_default();
        kept.push_back(record);
        if kept.len() > PER_CHANNEL {
            kept.pop_front();
        }
    }

    pub(crate) fn clear(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        if let Some(replay) = &mut self.replay {
            replay.remove(&channel);
        }
        if self.channels.remove(&channel).is_some() {
            events.push(StoreEvent::NotificationsCleared {
                channel_id: channel,
            });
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
