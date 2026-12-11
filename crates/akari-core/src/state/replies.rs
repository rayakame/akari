use std::collections::HashMap;
use std::sync::Arc;

use super::convert::Intern;
use super::edits::Admitted;
use super::events::StoreEvent;
use super::types::{Message, User};
use crate::gateway::MessageUpdate;
use crate::model::{ChannelId, MessageId, MessageReferenceType, MessageType, Timestamp, UserId};

// The official client's ReferencedMessageStore keeps this many per channel.
const LIMIT: usize = 100;

/// What a message to send answers: see [`Account::send_message`](crate::Account::send_message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyTo {
    /// A message of the channel the reply goes to.
    pub message: MessageId,
    /// Whether the reply pings the message's author; a reply to the user's own message never
    /// does.
    pub mention: bool,
}

/// The message a reply answers, as its preview line needs it: see
/// [`Store::reply_target`](super::Store::reply_target).
// Exhaustive, so a new case can't reach the apps as one of these unnoticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyTarget {
    Loaded(Arc<ReplyPreview>),
    /// Discord says it is gone, or it was deleted since.
    Deleted,
    /// Discord didn't send it along and no load has brought it.
    NotLoaded,
}

/// What a reply's one-line preview shows of the message it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReplyPreview {
    /// System kinds have their own wording; `ChatInputCommand` and `ContextMenuCommand` are
    /// a command's result.
    pub kind: MessageType,
    /// As sent with the message; the member's name and color are looked up by its ID in the
    /// target's guild, unless `webhook`.
    pub author: Arc<User>,
    /// The author is a webhook's name and avatar, not a user.
    pub webhook: bool,
    pub content: Box<str>,
    pub edited: bool,
    /// The message's flags, such as [`Message::IS_VOICE_MESSAGE`].
    pub flags: u64,
    pub has_attachments: bool,
    pub has_embeds: bool,
    pub has_sticker: bool,
    /// A forward: its content is in a snapshot Akari doesn't read.
    pub forwarded: bool,
}

impl ReplyPreview {
    pub(crate) fn of(message: &Message) -> Self {
        Self {
            kind: message.kind,
            author: message.author.clone(),
            webhook: message.webhook_id.is_some(),
            content: message.content.clone(),
            edited: message.edited_timestamp.is_some(),
            flags: message.flags,
            has_attachments: !message.attachments.is_empty(),
            has_embeds: !message.embeds.is_empty(),
            has_sticker: !message.stickers.is_empty(),
            forwarded: message
                .reference
                .as_deref()
                .is_some_and(|reference| reference.kind == MessageReferenceType::Forward),
        }
    }

    pub(crate) fn from_wire(message: Admitted, intern: Intern<'_>) -> Self {
        let message = message.into_inner();
        Self {
            kind: message.kind,
            author: intern(message.author),
            webhook: message.webhook_id.is_some(),
            content: message.content.into_boxed_str(),
            edited: message.edited_timestamp.is_some(),
            flags: message.flags,
            has_attachments: !message.attachments.is_empty(),
            has_embeds: !message.embeds.is_empty(),
            has_sticker: !message.sticker_items.is_empty(),
            forwarded: message
                .message_reference
                .is_some_and(|reference| reference.kind == MessageReferenceType::Forward),
        }
    }

    pub(crate) fn patch(&self, update: &MessageUpdate, intern: Intern<'_>) -> Self {
        let mut next = self.clone();
        next.kind = update.kind.unwrap_or(next.kind);
        if let Some(author) = &update.author {
            next.author = intern(author.clone());
        }
        next.webhook |= update.webhook_id.is_some();
        if let Some(content) = &update.content {
            next.content = content.as_str().into();
        }
        if let Some(edited) = update.edited_timestamp {
            next.edited = edited.is_some();
        }
        next.flags = update.flags.unwrap_or(next.flags);
        if let Some(attachments) = &update.attachments {
            next.has_attachments = !attachments.is_empty();
        }
        if let Some(embeds) = &update.embeds {
            next.has_embeds = !embeds.is_empty();
        }
        if let Some(stickers) = &update.sticker_items {
            next.has_sticker = !stickers.is_empty();
        }
        next
    }
}

impl Message {
    /// Whether the message's mentions name `user`. For a reply and its target's author: the
    /// reply pinged, or mentions them in its text, and the preview's name gets its "@".
    pub fn mentions_user(&self, user: UserId) -> bool {
        self.mentions.iter().any(|mentioned| mentioned.id == user)
    }

    /// The message this one answers, as [`Store::reply_target`](super::Store::reply_target)
    /// takes it: for a reply and a context-menu command's result, `None` for every other kind,
    /// whatever its reference.
    pub fn replied_to(&self) -> Option<(ChannelId, MessageId)> {
        if !matches!(
            self.kind,
            MessageType::Reply | MessageType::ContextMenuCommand
        ) {
            return None;
        }
        let reference = self.reference.as_deref()?;
        Some((
            reference.channel_id.unwrap_or(self.channel_id),
            reference.message_id?,
        ))
    }
}

#[cfg_attr(test, derive(PartialEq))]
struct Slot {
    target: ReplyTarget,
    edited_timestamp: Option<Timestamp>,
    // When a reply or the message itself last fed it; the oldest go first.
    fed: u64,
}

/// The targets of the replies the windows hold, per the target's channel.
#[derive(Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct ReplyTargets {
    channels: HashMap<ChannelId, HashMap<MessageId, Slot>>,
    feeds: u64,
}

impl ReplyTargets {
    pub(crate) fn get(&self, channel: ChannelId, id: MessageId) -> ReplyTarget {
        self.channels
            .get(&channel)
            .and_then(|targets| targets.get(&id))
            .map_or(ReplyTarget::NotLoaded, |slot| slot.target.clone())
    }

    pub(crate) fn edited_timestamp(&self, channel: ChannelId, id: MessageId) -> Option<Timestamp> {
        self.channels
            .get(&channel)
            .and_then(|targets| targets.get(&id))
            .and_then(|slot| slot.edited_timestamp)
    }

    fn has(&self, channel: ChannelId, id: MessageId) -> bool {
        self.channels
            .get(&channel)
            .is_some_and(|targets| targets.contains_key(&id))
    }

    #[cfg(test)]
    pub(crate) fn len(&self, channel: ChannelId) -> usize {
        self.channels.get(&channel).map_or(0, HashMap::len)
    }

    pub(crate) fn name(&mut self, channel: ChannelId, id: MessageId) {
        self.feeds += 1;
        self.channels
            .entry(channel)
            .or_default()
            .entry(id)
            .or_insert(Slot {
                target: ReplyTarget::NotLoaded,
                edited_timestamp: None,
                fed: 0,
            })
            .fed = self.feeds;
    }

    pub(crate) fn set(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        target: ReplyTarget,
        edited_timestamp: Option<Timestamp>,
        events: &mut Vec<StoreEvent>,
    ) {
        let known = self.get(channel, id);
        // A deleted message never comes back; a page or reply read before its deletion still has it.
        if known == ReplyTarget::Deleted {
            return;
        }
        if matches!(target, ReplyTarget::Loaded(_))
            && let Some(existing) = self
                .channels
                .get_mut(&channel)
                .and_then(|targets| targets.get_mut(&id))
            && matches!(existing.target, ReplyTarget::Loaded(_))
            && let Some(shown) = existing.edited_timestamp
            && edited_timestamp.is_none_or(|edit| shown > edit)
        {
            self.feeds += 1;
            existing.fed = self.feeds;
            return;
        }
        if known != target {
            events.push(StoreEvent::ReplyTargetChanged {
                channel_id: channel,
                target_id: id,
            });
        }
        self.feeds += 1;
        self.channels.entry(channel).or_default().insert(
            id,
            Slot {
                target,
                edited_timestamp,
                fed: self.feeds,
            },
        );
    }

    pub(crate) fn arrived(&mut self, message: &Message, events: &mut Vec<StoreEvent>) {
        if self.has(message.channel_id, message.id) {
            let preview = Arc::new(ReplyPreview::of(message));
            self.set(
                message.channel_id,
                message.id,
                ReplyTarget::Loaded(preview),
                message.edited_timestamp,
                events,
            );
        }
    }

    pub(crate) fn update(
        &mut self,
        update: &MessageUpdate,
        intern: Intern<'_>,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(slot) = self
            .channels
            .get(&update.channel_id)
            .and_then(|targets| targets.get(&update.id))
        else {
            return;
        };
        let ReplyTarget::Loaded(known) = &slot.target else {
            return;
        };
        match (update.edited_timestamp, slot.edited_timestamp) {
            (Some(Some(edit)), Some(shown)) if shown > edit => return,
            (Some(None), Some(_)) => return,
            _ => {}
        }
        let next = known.patch(update, intern);
        let next_edited = update.edited_timestamp.unwrap_or(slot.edited_timestamp);
        let changed = next != **known;
        if let Some(slot) = self
            .channels
            .get_mut(&update.channel_id)
            .and_then(|targets| targets.get_mut(&update.id))
        {
            slot.edited_timestamp = next_edited;
            if changed {
                slot.target = ReplyTarget::Loaded(Arc::new(next));
                events.push(StoreEvent::ReplyTargetChanged {
                    channel_id: update.channel_id,
                    target_id: update.id,
                });
            }
        }
    }

    pub(crate) fn delete(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        let slot = self
            .channels
            .get_mut(&channel)
            .and_then(|targets| targets.get_mut(&id));
        if let Some(slot) = slot
            && slot.target != ReplyTarget::Deleted
        {
            slot.target = ReplyTarget::Deleted;
            slot.edited_timestamp = None;
            events.push(StoreEvent::ReplyTargetChanged {
                channel_id: channel,
                target_id: id,
            });
        }
    }

    pub(crate) fn over_limit(&self, channel: ChannelId) -> bool {
        self.channels
            .get(&channel)
            .is_some_and(|targets| targets.len() > LIMIT)
    }

    // A target a held reply names always stays.
    pub(crate) fn trim(&mut self, channel: ChannelId, named: impl Fn(MessageId) -> bool) {
        self.keep(channel, LIMIT, named);
    }

    // The channel's window is gone: only what other windows' replies name stays.
    pub(crate) fn prune(&mut self, channel: ChannelId, named: impl Fn(MessageId) -> bool) {
        self.keep(channel, 0, named);
    }

    fn keep(&mut self, channel: ChannelId, limit: usize, named: impl Fn(MessageId) -> bool) {
        let Some(targets) = self.channels.get_mut(&channel) else {
            return;
        };
        let excess = targets.len().saturating_sub(limit);
        if excess > 0 {
            let mut loose: Vec<(u64, MessageId)> = targets
                .iter()
                .filter(|(id, _)| !named(**id))
                .map(|(id, slot)| (slot.fed, *id))
                .collect();
            if loose.len() > excess {
                loose.sort_unstable();
            }
            for (_, id) in loose.into_iter().take(excess) {
                targets.remove(&id);
            }
        }
        if targets.is_empty() {
            self.channels.remove(&channel);
        }
    }

    pub(crate) fn drop_channel(&mut self, channel: ChannelId) {
        self.channels.remove(&channel);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use proptest::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::state::types::{Delivery, Discriminator};

    const CHANNELS: [u64; 2] = [10, 20];
    const IDS: [u64; 6] = [1, 2, 3, 4, 5, 6];

    fn author() -> Arc<User> {
        Arc::new(User {
            id: UserId::new(1),
            username: "ann".into(),
            global_name: None,
            discriminator: Discriminator::Migrated,
            avatar: None,
            bot: false,
            system: false,
            public_flags: 0,
        })
    }

    fn ts(v: u8) -> Timestamp {
        serde_json::from_value(json!(format!("2026-11-15T12:00:{v:02}+00:00")))
            .expect("valid timestamp")
    }

    fn preview(text: u8, edited: bool) -> Arc<ReplyPreview> {
        Arc::new(ReplyPreview {
            kind: MessageType::Default,
            author: author(),
            webhook: false,
            content: format!("m{text}").into(),
            edited,
            flags: 0,
            has_attachments: false,
            has_embeds: false,
            has_sticker: false,
            forwarded: false,
        })
    }

    fn message(channel: ChannelId, id: MessageId, text: u8, edited: Option<Timestamp>) -> Message {
        Message {
            id,
            channel_id: channel,
            kind: MessageType::Default,
            author: author(),
            webhook_id: None,
            content: format!("m{text}").into(),
            timestamp: ts(0),
            edited_timestamp: edited,
            flags: 0,
            pinned: false,
            tts: false,
            mention_everyone: false,
            mentions: Box::default(),
            mention_roles: Box::default(),
            attachments: Box::default(),
            embeds: Box::default(),
            stickers: Box::default(),
            reactions: None,
            reference: None,
            delivery: Delivery::Sent,
            system: None,
        }
    }

    #[derive(Debug, Clone)]
    enum SetKind {
        Loaded(u8, Option<u8>),
        Deleted,
        NotLoaded,
    }

    #[derive(Debug, Clone)]
    enum Op {
        Name(u8, u8),
        Set(u8, u8, SetKind),
        Arrived(u8, u8, u8, Option<u8>),
        Trim { ch: u8, limit: usize, pinned: u8 },
        Prune { ch: u8, pinned: u8 },
        DropChannel(u8),
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        let ch = 0u8..2;
        let id = 0u8..6;
        let text = 0u8..5;
        let opt_ts = prop::option::of(0u8..6);
        let set_kind = prop_oneof![
            (text.clone(), opt_ts.clone()).prop_map(|(t, e)| SetKind::Loaded(t, e)),
            Just(SetKind::Deleted),
            Just(SetKind::NotLoaded),
        ];
        prop_oneof![
            (ch.clone(), id.clone()).prop_map(|(c, i)| Op::Name(c, i)),
            (ch.clone(), id.clone(), set_kind).prop_map(|(c, i, k)| Op::Set(c, i, k)),
            (ch.clone(), id, text, opt_ts).prop_map(|(c, i, t, e)| Op::Arrived(c, i, t, e)),
            (ch.clone(), 0usize..5, any::<u8>()).prop_map(|(ch, limit, pinned)| Op::Trim {
                ch,
                limit,
                pinned
            }),
            (ch.clone(), any::<u8>()).prop_map(|(ch, pinned)| Op::Prune { ch, pinned }),
            ch.prop_map(Op::DropChannel),
        ]
    }

    fn pinned_ids(pinned: u8) -> BTreeSet<MessageId> {
        IDS.iter()
            .enumerate()
            .filter(|(idx, _)| (pinned & (1 << idx)) != 0)
            .map(|(_, &raw)| MessageId::new(raw))
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 512,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn reply_targets_state_machine_invariants(ops in prop::collection::vec(op_strategy(), 1..80)) {
            let mut targets = ReplyTargets::default();
            // When a reply or the message itself last fed each target.
            let mut model_fed: BTreeMap<(ChannelId, MessageId), u64> = BTreeMap::new();
            let mut feed_clock = 0u64;

            for op in ops {
                let mut events = Vec::new();
                match op {
                    Op::Name(c, i) => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        let mid = MessageId::new(IDS[usize::from(i)]);
                        targets.name(ch, mid);
                        feed_clock += 1;
                        model_fed.insert((ch, mid), feed_clock);
                    }
                    Op::Set(c, i, kind) => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        let mid = MessageId::new(IDS[usize::from(i)]);
                        let (target, edited) = match kind {
                            SetKind::Loaded(t, e) => {
                                let edited = e.map(ts);
                                (ReplyTarget::Loaded(preview(t, edited.is_some())), edited)
                            }
                            SetKind::Deleted => (ReplyTarget::Deleted, None),
                            SetKind::NotLoaded => (ReplyTarget::NotLoaded, None),
                        };
                        let deleted = targets.get(ch, mid) == ReplyTarget::Deleted;
                        targets.set(ch, mid, target, edited, &mut events);
                        if deleted {
                            prop_assert_eq!(targets.get(ch, mid), ReplyTarget::Deleted);
                        } else {
                            feed_clock += 1;
                            model_fed.insert((ch, mid), feed_clock);
                        }
                    }
                    Op::Arrived(c, i, t, e) => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        let mid = MessageId::new(IDS[usize::from(i)]);
                        let had = targets.has(ch, mid);
                        let deleted = targets.get(ch, mid) == ReplyTarget::Deleted;
                        targets.arrived(&message(ch, mid, t, e.map(ts)), &mut events);
                        prop_assert_eq!(targets.has(ch, mid), had);
                        if deleted {
                            prop_assert_eq!(targets.get(ch, mid), ReplyTarget::Deleted);
                        } else if had {
                            feed_clock += 1;
                            model_fed.insert((ch, mid), feed_clock);
                        }
                    }
                    Op::Trim { ch: c, limit, pinned } => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        let pinned_set = pinned_ids(pinned);
                        let present_before: Vec<(u64, MessageId)> = IDS
                            .iter()
                            .map(|&raw| MessageId::new(raw))
                            .filter(|mid| targets.has(ch, *mid))
                            .map(|mid| (model_fed[&(ch, mid)], mid))
                            .collect();
                        let pinned_present = present_before
                            .iter()
                            .filter(|(_, mid)| pinned_set.contains(mid))
                            .count();
                        targets.keep(ch, limit, |mid| pinned_set.contains(&mid));
                        for &(_, mid) in &present_before {
                            if pinned_set.contains(&mid) {
                                prop_assert!(targets.has(ch, mid));
                            }
                        }
                        prop_assert!(targets.len(ch) <= limit.max(pinned_present));
                        // The least recently fed loose targets go first.
                        let mut max_evicted_fed = 0u64;
                        let mut min_kept_loose_fed = u64::MAX;
                        for &(fed, mid) in &present_before {
                            if !pinned_set.contains(&mid) {
                                if targets.has(ch, mid) {
                                    min_kept_loose_fed = min_kept_loose_fed.min(fed);
                                } else {
                                    max_evicted_fed = max_evicted_fed.max(fed);
                                    model_fed.remove(&(ch, mid));
                                }
                            }
                        }
                        prop_assert!(max_evicted_fed <= min_kept_loose_fed);
                    }
                    Op::Prune { ch: c, pinned } => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        let pinned_set = pinned_ids(pinned);
                        let present_before: Vec<MessageId> = IDS
                            .iter()
                            .map(|&raw| MessageId::new(raw))
                            .filter(|mid| targets.has(ch, *mid))
                            .collect();
                        targets.prune(ch, |mid| pinned_set.contains(&mid));
                        for mid in present_before {
                            let expected = pinned_set.contains(&mid);
                            prop_assert_eq!(targets.has(ch, mid), expected);
                            if !expected {
                                model_fed.remove(&(ch, mid));
                            }
                        }
                        if targets.len(ch) == 0 {
                            prop_assert!(!targets.channels.contains_key(&ch));
                        }
                    }
                    Op::DropChannel(c) => {
                        let ch = ChannelId::new(CHANNELS[usize::from(c)]);
                        targets.drop_channel(ch);
                        prop_assert_eq!(targets.len(ch), 0);
                        prop_assert!(!targets.channels.contains_key(&ch));
                        model_fed.retain(|(kch, _), _| *kch != ch);
                    }
                }
            }
        }
    }
}
