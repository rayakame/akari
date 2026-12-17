use std::collections::{HashMap, HashSet};

use super::types::Channel;
use crate::gateway::{
    MessageAck, ReadStateEntry, Relationship, RelationshipRemove, RelationshipUpdate, Versioned,
};
use crate::model::{ChannelId, MessageId, RelationshipType, Snowflake, Timestamp, UserId};

const CHANNEL: u8 = 0;
const MENTION_LOW_IMPORTANCE: u64 = 1 << 2;

/// Where the user stopped reading a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadState {
    /// The last acknowledged message; `None` when nothing is read yet. In forum and media
    /// channels it is a thread.
    pub acked: Option<MessageId>,
    /// Unread mentions, the red count.
    pub mentions: u32,
    /// Discord sent no read state, so Akari started one: `acked` is then the user's join or
    /// the message before the first one it saw, not a message the user read.
    pub estimated: bool,
    // The mentions count only because every message counts here (READY's flag 4).
    pub(crate) low_importance: bool,
}

impl ReadState {
    // Module 217366's setter: low only from a count of 0, and a mention makes it high.
    pub(crate) fn count(&mut self, mentions: u32, low_importance: bool) {
        self.low_importance = low_importance && (self.mentions == 0 || self.low_importance);
        self.mentions = self.mentions.saturating_add(mentions);
    }
}

// A channel the store just marked read, for the account to tell Discord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ack {
    pub(crate) channel: ChannelId,
    // The channel's newest message, or a forum's newest post.
    pub(crate) cursor: Option<MessageId>,
    // Discord's "now" instead, never below the cursor.
    pub(crate) now: bool,
    // The channel's read state before the store took this ack, to restore if Discord refuses it.
    pub(crate) before: Option<ReadState>,
    // The one it left, which a refusal may undo only while the store still holds it.
    pub(crate) after: Option<ReadState>,
    pub(crate) body: AckBody,
}

// What a single ack says besides its message, as the official client sends it (Q28).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AckBody {
    #[default]
    Channel,
    // IS_THREAD; a thread the user hasn't joined goes without `last_viewed`.
    Thread {
        joined: bool,
    },
}

impl AckBody {
    pub(crate) fn of(channel: &Channel) -> Self {
        match channel.thread.as_deref() {
            Some(info) => Self::Thread {
                joined: info.joined(),
            },
            None => Self::Channel,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReadStates {
    channels: HashMap<ChannelId, ReadState>,
    pin_acks: HashMap<ChannelId, Timestamp>,
    // The newest message counted per channel, so a repeated MESSAGE_CREATE adds nothing.
    counted: HashMap<ChannelId, MessageId>,
    blocked: HashSet<UserId>,
    ignored: HashSet<UserId>,
    friends: HashSet<UserId>,
    incoming: HashSet<UserId>,
    spam_requests: HashSet<UserId>,
}

impl ReadStates {
    pub(crate) fn from_ready(
        read_states: Versioned<ReadStateEntry>,
        relationships: Vec<Relationship>,
    ) -> Self {
        let pin_acks = read_states
            .entries
            .iter()
            .filter(|entry| entry.read_state_type == CHANNEL)
            .filter_map(|entry| Some((entry.id.cast(), entry.last_pin_timestamp?)))
            .filter(|(_, acked)| acked.unix_millis() > 0)
            .collect();
        let mut next = Self {
            pin_acks,
            channels: read_states
                .entries
                .into_iter()
                .filter(|entry| entry.read_state_type == CHANNEL)
                .map(|entry| {
                    let state = ReadState {
                        acked: entry.last_message_id.map(Snowflake::cast),
                        mentions: entry.mention_count,
                        estimated: false,
                        low_importance: entry.flags & MENTION_LOW_IMPORTANCE != 0,
                    };
                    (entry.id.cast(), state)
                })
                .collect(),
            ..Self::default()
        };
        for relationship in relationships {
            next.relate(relationship);
        }
        next
    }

    pub(crate) fn channels(&self) -> &HashMap<ChannelId, ReadState> {
        &self.channels
    }

    pub(crate) fn insert(&mut self, channel: ChannelId, state: ReadState) {
        self.channels.insert(channel, state);
    }

    pub(crate) fn first_sight(&mut self, channel: ChannelId, message: MessageId) -> bool {
        if self
            .counted
            .get(&channel)
            .is_some_and(|counted| *counted >= message)
        {
            return false;
        }
        self.counted.insert(channel, message);
        true
    }

    pub(crate) fn pin_acks(&self) -> &HashMap<ChannelId, Timestamp> {
        &self.pin_acks
    }

    pub(crate) fn pins_acked(&self, channel: ChannelId) -> Option<Timestamp> {
        self.pin_acks.get(&channel).copied()
    }

    pub(crate) fn ack_pins(&mut self, channel: ChannelId, pinned: Timestamp) {
        let acked = self.pin_acks.entry(channel).or_insert(pinned);
        *acked = (*acked).max(pinned);
    }

    pub(crate) fn forget(&mut self, channel: ChannelId) {
        self.pin_acks.remove(&channel);
        self.channels.remove(&channel);
        self.counted.remove(&channel);
    }

    pub(crate) fn get(&self, channel: ChannelId) -> Option<ReadState> {
        self.channels.get(&channel).copied()
    }

    /// Blocked or ignored: their messages never count as mentions.
    pub(crate) fn ignores(&self, user: UserId) -> bool {
        self.blocked.contains(&user) || self.ignored.contains(&user)
    }

    pub(crate) fn relate(&mut self, relationship: Relationship) {
        let blocked = relationship.kind == RelationshipType::Blocked;
        set(&mut self.blocked, relationship.id, blocked);
        set(
            &mut self.friends,
            relationship.id,
            relationship.kind == RelationshipType::Friend,
        );
        set(
            &mut self.ignored,
            relationship.id,
            relationship.user_ignored,
        );
        set(
            &mut self.incoming,
            relationship.id,
            relationship.kind == RelationshipType::IncomingRequest,
        );
        set(
            &mut self.spam_requests,
            relationship.id,
            relationship.is_spam_request,
        );
    }

    pub(crate) fn update_relationship(&mut self, update: RelationshipUpdate) {
        // The official client reads an update as the whole relationship (module 35425).
        if let Some(kind) = update.kind {
            set(
                &mut self.blocked,
                update.id,
                kind == RelationshipType::Blocked,
            );
            set(
                &mut self.friends,
                update.id,
                kind == RelationshipType::Friend,
            );
            set(
                &mut self.incoming,
                update.id,
                kind == RelationshipType::IncomingRequest,
            );
        }
        set(
            &mut self.ignored,
            update.id,
            update.user_ignored.unwrap_or(false),
        );
        let spam = update.is_spam_request.unwrap_or(false);
        set(&mut self.spam_requests, update.id, spam);
    }

    pub(crate) fn unrelate(&mut self, removed: RelationshipRemove) {
        let user = removed.id;
        self.blocked.remove(&user);
        set(&mut self.ignored, user, removed.user_ignored);
        self.friends.remove(&user);
        self.incoming.remove(&user);
        self.spam_requests.remove(&user);
    }

    // The official client's `isUnfilteredPendingIncoming` (module 994500).
    pub(crate) fn pending_requests(&self) -> u32 {
        let pending = self
            .incoming
            .iter()
            .filter(|user| !self.spam_requests.contains(user) && !self.ignored.contains(user))
            .count();
        u32::try_from(pending).unwrap_or(u32::MAX)
    }

    pub(crate) fn is_friend(&self, user: UserId) -> bool {
        self.friends.contains(&user)
    }

    // With `recount`, an ack at the stored position sets the count: a replay kept READY's there.
    pub(crate) fn ack(&mut self, ack: &MessageAck, newest: Option<u64>, recount: bool) -> bool {
        let position = ack.message_id.get();
        let known = self.get(ack.channel_id);
        // An echo of an ack the store already took mustn't reset a mention counted since; a
        // position the store estimated takes a real one at it.
        let behind = known.is_some_and(|state| {
            state.acked.is_some_and(|acked| {
                if state.estimated || recount {
                    acked.get() > position
                } else {
                    acked.get() >= position
                }
            })
        });
        if !ack.manual && behind {
            return false;
        }
        let mentions = match ack.mention_count {
            Some(count) => count,
            None if newest.is_none_or(|newest| position >= newest) => 0,
            None => known.map_or(0, |state| state.mentions),
        };
        self.put(
            ack.channel_id,
            ReadState {
                acked: Some(Snowflake::new(position)),
                mentions,
                estimated: false,
                low_importance: ack.manual
                    && mentions > 0
                    && known.is_some_and(|state| state.low_importance),
            },
        )
    }

    pub(crate) fn read_up_to(&mut self, channel: ChannelId, message: MessageId) -> bool {
        if self
            .get(channel)
            .and_then(|state| state.acked)
            .is_some_and(|acked| acked >= message)
        {
            return false;
        }
        self.put(
            channel,
            ReadState {
                acked: Some(message),
                mentions: 0,
                estimated: false,
                low_importance: false,
            },
        )
    }

    // Akari's own ack: up to `cursor` (never back), without mentions.
    pub(crate) fn read(&mut self, channel: ChannelId, cursor: Option<MessageId>) -> bool {
        let acked = self.get(channel).and_then(|state| state.acked).max(cursor);
        self.put(
            channel,
            ReadState {
                acked,
                mentions: 0,
                estimated: false,
                low_importance: false,
            },
        )
    }

    // Back to a state from before Akari's ack; `None` when there was none.
    pub(crate) fn restore(&mut self, channel: ChannelId, state: Option<ReadState>) {
        match state {
            Some(state) => self.channels.insert(channel, state),
            None => self.channels.remove(&channel),
        };
    }

    pub(crate) fn start(&mut self, channel: ChannelId, acked: Option<MessageId>) {
        self.channels.entry(channel).or_insert(ReadState {
            acked,
            mentions: 0,
            estimated: true,
            low_importance: false,
        });
    }

    pub(crate) fn mention(
        &mut self,
        channel: ChannelId,
        start: Option<MessageId>,
        low_importance: bool,
    ) {
        self.start(channel, start);
        if let Some(state) = self.channels.get_mut(&channel) {
            state.count(1, low_importance);
        }
    }

    fn put(&mut self, channel: ChannelId, state: ReadState) -> bool {
        self.channels.insert(channel, state) != Some(state)
    }
}

fn set(users: &mut HashSet<UserId>, user: UserId, member: bool) {
    if member {
        users.insert(user);
    } else {
        users.remove(&user);
    }
}
