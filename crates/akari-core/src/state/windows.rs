use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use super::apply::wall_millis;
use super::edits::Admitted;
use super::events::StoreEvent;
use super::reactions::{ReactionChange, ReactionEmoji, react};
use super::replies::{ReplyPreview, ReplyTarget, ReplyTargets};
use super::types::{Delivery, Message, StarterMessage, User};
use crate::gateway::MessageUpdate;
use crate::load_report::PageOutcome;
use crate::model::{self, ChannelId, MessageId, MessageType, Timestamp, UserId};

#[cfg(test)]
thread_local! {
    static KEPT_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the windows on this thread have looked at a change kept for a running read.
#[cfg(test)]
pub(crate) fn kept_changes_looked_at() -> usize {
    KEPT_LOOKED_AT.with(std::cell::Cell::get)
}

fn look_at_kept() {
    #[cfg(test)]
    KEPT_LOOKED_AT.with(|count| count.set(count.get() + 1));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowLimits {
    pub(crate) channels: usize,
    pub(crate) messages: usize,
}

pub(crate) const DEFAULT_LIMITS: WindowLimits = WindowLimits {
    channels: 10,
    messages: 200,
};

mod mentions;
mod pins;

pub(crate) use mentions::{MENTIONS_PAGE, MentionsAsk, MentionsLoad};
pub use mentions::{MentionsFilter, MentionsPage, MentionsState};
#[cfg(test)]
pub(crate) use pins::MAX_MISSED as PINS_MAX_MISSED;
pub(crate) use pins::{PINS_PAGE, PinsAsk, PinsLoad};
pub use pins::{PinnedMessage, PinsPage, PinsState};

const RECENT_AUTHORS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Older,
    Newer,
}

pub(crate) struct FinishedLoad {
    pub(crate) outcome: PageOutcome,
    pub(crate) deleted: Vec<MessageId>,
    pub(crate) took_reactions: Vec<(MessageId, Option<ReactionEmoji>)>,
    pub(crate) dropped_refresh: bool,
}

impl FinishedLoad {
    fn rejected(outcome: PageOutcome) -> Self {
        Self {
            outcome,
            deleted: Vec::new(),
            took_reactions: Vec::new(),
            dropped_refresh: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadKind {
    Latest,
    // Like Latest, but keeps the window's position if the page doesn't reach it.
    Refresh,
    Older,
    Newer,
    Around(MessageId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cursor {
    Latest,
    Before(MessageId),
    After(MessageId),
    Around(MessageId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LoadTicket {
    pub(crate) channel: ChannelId,
    pub(crate) kind: LoadKind,
    pub(crate) cursor: Cursor,
    generation: u64,
    stale_epoch: u64,
    placing: u64,
    holds: bool,
    // The channel's newest message when the load began.
    newest: Option<MessageId>,
    // `Windows::misses` when the load began; its page has the changes up to it.
    missed: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedWindow {
    // Milliseconds since the Unix epoch, so it orders against earlier sessions' windows.
    pub(crate) viewed_at: i64,
    pub(crate) messages: Vec<Arc<Message>>,
    // By the target's channel and ID; not loaded ones are left out.
    pub(crate) targets: CachedTargets,
}

pub(crate) type CachedTargets = HashMap<(ChannelId, MessageId), ReplyTarget>;

#[derive(Debug, Clone, Default)]
pub(crate) struct CachedMessages {
    pub(crate) messages: Vec<Arc<Message>>,
    pub(crate) targets: CachedTargets,
}

/// A snapshot of a viewed channel's loaded messages.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageWindow {
    /// Oldest first, without gaps.
    pub messages: Vec<Arc<Message>>,
    /// Ends with the channel's newest message; new messages are appended.
    pub latest: bool,
    /// Starts with the channel's first message.
    pub oldest: bool,
    /// A new session may have missed changes; a refresh is due.
    pub stale: bool,
    /// Our pending and failed messages, in send order, shown after `messages`.
    pub pending: Vec<Arc<Message>>,
}

#[derive(Default)]
#[cfg_attr(test, derive(PartialEq))]
struct Window {
    messages: Vec<Arc<Message>>,
    latest: bool,
    oldest: bool,
    stale: bool,
    stale_epoch: u64,
    // Copies up to this message are from before the session, or from the disk, and no page
    // has read them again: they may have missed reactions.
    unchecked_through: Option<MessageId>,
    // Loads that end at the present still running; live messages wait for them.
    holding: u32,
    // Live messages that arrived while stale or holding; appending them would leave a gap.
    held: Vec<Arc<Message>>,
    // Held messages Discord confirmed as ours since the last reconnect: a page without one
    // was read before it, even where it has a newer message.
    sent: Vec<MessageId>,
    // Bumped whenever the messages are replaced, so a load for the old ones is dropped.
    generation: u64,
    // The newest placing, in the host's order, of a Latest or Around load or a supersede: an
    // Around page placed before it is dropped. Kept over a replace, as the host's order is.
    placing: u64,
    // The newest Around load's placing: a Latest page from before it leaves it the window.
    around_placing: u64,
    // At the present, a message up to this one that isn't among `messages` was deleted.
    present_through: Option<MessageId>,
    // The newest held message that was deleted: `present_through` once the held ones are rows.
    held_deleted: Option<MessageId>,
    // The newest held message dropped for the limit; rows before it can't join the held ones.
    held_dropped: Option<MessageId>,
    // Pending and failed messages; never trimmed.
    outbox: Vec<Arc<Message>>,
    // The outbox's replies that don't ping their target's author.
    quiet: Vec<MessageId>,
    // `Windows::misses` when each running load began.
    reading: Vec<u64>,
    viewed_at: i64,
    // A page landed; until then the window holds at most live messages and isn't cached.
    filled: bool,
    // Filled by the disk cache; the first page checks only its own range, so older rows go.
    from_disk: bool,
}

#[cfg_attr(test, derive(PartialEq))]
enum Missed {
    Updated(Box<MessageUpdate>),
    Deleted(MessageId),
    Reacted(MessageId, ReactionChange),
}

pub(crate) struct Outgoing {
    pub(crate) message: Arc<Message>,
    pub(crate) mention: bool,
}

pub(crate) struct Answered {
    pub(crate) target: MessageId,
    pub(crate) preview: Arc<ReplyPreview>,
    pub(crate) edited_timestamp: Option<Timestamp>,
    // Kept beside the outbox for a retry.
    pub(crate) mention: bool,
}

impl Window {
    fn outgoing(&self, message: &Arc<Message>) -> Outgoing {
        Outgoing {
            message: message.clone(),
            mention: !self.quiet.contains(&message.id),
        }
    }

    fn appends_live(&self) -> bool {
        self.latest && !self.stale && self.holding == 0
    }

    fn holds_live(&self) -> bool {
        self.holding > 0 || (self.stale && self.latest)
    }

    fn loading(&self) -> bool {
        !self.reading.is_empty()
    }

    fn stop_reading(&mut self, missed: u64) {
        if let Some(index) = self.reading.iter().position(|&began| began == missed) {
            self.reading.swap_remove(index);
        }
    }

    // A page read the channel again from `first` to its present.
    fn checked_from(&mut self, first: Option<MessageId>) {
        let Some(first) = first else {
            return;
        };
        let older = self.messages.partition_point(|message| message.id < first);
        let unchecked = self.messages[..older].last().map(|message| message.id);
        self.unchecked_through = self.unchecked_through.min(unchecked);
    }

    fn copy(&self, id: MessageId) -> Option<&Arc<Message>> {
        [&self.messages, &self.held]
            .into_iter()
            .find_map(|copies| copies.get(Window::position(copies, id).ok()?))
    }

    // Read by a page or arrived live in this session, so it counted every reaction since.
    fn current_copy(&self, id: MessageId) -> Option<&Arc<Message>> {
        self.copy(id)
            .filter(|_| self.unchecked_through.is_none_or(|through| id > through))
    }

    #[must_use]
    fn release_or_drop_held(
        &mut self,
        channel_id: ChannelId,
        limit: usize,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        if self.appends_live() {
            self.release_held(channel_id, limit, events)
        } else if !self.holds_live() {
            let loosened = self
                .held
                .drain(..)
                .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
                .collect();
            self.sent.clear();
            self.held_deleted = None;
            self.held_dropped = None;
            loosened
        } else {
            Vec::new()
        }
    }

    #[must_use]
    fn merge(
        &mut self,
        channel_id: ChannelId,
        batch: Vec<Arc<Message>>,
        end: End,
        reached_end: bool,
        limit: usize,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        let mut added = Added::default();
        for message in batch {
            match Window::position(&self.messages, message.id) {
                Ok(index) => {
                    if self.messages[index] != message {
                        self.messages[index] = message.clone();
                        events.push(StoreEvent::MessageUpdated(message));
                    }
                }
                Err(index) => {
                    added.add(message.id);
                    self.messages.insert(index, message);
                }
            }
        }
        added.push(channel_id, events);
        match end {
            End::Older => self.oldest |= reached_end,
            End::Newer => self.latest |= reached_end,
        }
        let away_from_the_load = match end {
            End::Older => End::Newer,
            End::Newer => End::Older,
        };
        self.trim(channel_id, limit, away_from_the_load, events)
    }

    fn joining_held(
        &self,
        held: Vec<Arc<Message>>,
        sent: &[MessageId],
    ) -> (Vec<Arc<Message>>, Vec<ChannelId>) {
        let newest = self.messages.last().map(|message| message.id);
        let oldest = self.messages.first().map(|message| message.id);
        let mut kept = Vec::new();
        let mut loosened = Vec::new();
        for message in held {
            let keep = newest.is_none_or(|newest| message.id > newest)
                // A page's copy of it is the newer one; before the oldest it would leave a gap.
                || sent.contains(&message.id)
                    && (self.oldest || oldest.is_some_and(|oldest| message.id > oldest))
                    && Window::position(&self.messages, message.id).is_err();
            if keep {
                kept.push(message);
            } else if let Some((ch, _)) = message.replied_to() {
                loosened.push(ch);
            }
        }
        (kept, loosened)
    }

    #[must_use]
    fn release_held(
        &mut self,
        channel_id: ChannelId,
        limit: usize,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        let newest = self.messages.last().map(|message| message.id);
        let sent = std::mem::take(&mut self.sent);
        let held = std::mem::take(&mut self.held);
        let (held, mut loosened) = self.joining_held(held, &sent);
        let dropped = self
            .held_dropped
            .take()
            .filter(|dropped| newest < Some(*dropped));
        loosened.extend(self.merge(channel_id, held, End::Newer, false, usize::MAX, events));
        // Appended live, the held messages would have trimmed every row before the dropped ones.
        if let Some(dropped) = dropped {
            loosened.extend(self.drop_older(|id| id <= dropped, channel_id, events));
        }
        loosened.extend(self.trim(channel_id, limit, End::Older, events));
        self.present_through = self.present_through.max(self.held_deleted.take());
        loosened
    }

    // The page is the channel's newest: the truth from its oldest message onward, or for the whole
    // window when short. Returns the deleted rows and the channels whose reply targets may loosen.
    #[must_use]
    fn reconcile(
        &mut self,
        channel_id: ChannelId,
        page: Vec<Arc<Message>>,
        reached_end: bool,
        limit: usize,
        events: &mut Vec<StoreEvent>,
    ) -> (Vec<MessageId>, Vec<ChannelId>) {
        let mut deleted = Vec::new();
        let mut loosened = Vec::new();
        let floor = page
            .first()
            .map(|message| message.id)
            .filter(|_| !reached_end);
        // An empty page can't tell deleted messages from a missing READ_MESSAGE_HISTORY.
        if !page.is_empty() {
            let ids: HashSet<MessageId> = page.iter().map(|message| message.id).collect();
            self.messages.retain(|message| {
                let in_range = floor.is_none_or(|first| message.id >= first);
                let gone = in_range && !ids.contains(&message.id);
                if gone {
                    if let Some((ch, _)) = message.replied_to() {
                        loosened.push(ch);
                    }
                    deleted.push(message.id);
                    events.push(StoreEvent::MessageDeleted {
                        channel_id,
                        message_id: message.id,
                    });
                }
                !gone
            });
        }
        loosened.extend(self.merge(
            channel_id,
            page,
            End::Older,
            reached_end,
            usize::MAX,
            events,
        ));
        if self.holding == 0 {
            loosened.extend(self.release_held(channel_id, usize::MAX, events));
        }
        self.stale = false;
        self.latest = true;
        loosened.extend(self.trim(channel_id, limit, End::Older, events));
        (deleted, loosened)
    }

    #[must_use]
    fn place(
        &mut self,
        channel_id: ChannelId,
        message: Arc<Message>,
        limit: usize,
        announce: bool,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        match Window::position(&self.messages, message.id) {
            Ok(index) => {
                if self.messages[index] != message {
                    self.messages[index] = message.clone();
                    if announce {
                        events.push(StoreEvent::MessageUpdated(message));
                    }
                }
                Vec::new()
            }
            Err(_) if self.holds_live() => {
                upsert(&mut self.held, message);
                let excess = self.held.len().saturating_sub(limit);
                let mut trimmed = Vec::new();
                let mut last_dropped = None;
                for dropped in self.held.drain(..excess) {
                    self.sent.retain(|sent| *sent != dropped.id);
                    if let Some((target_channel, _)) = dropped.replied_to() {
                        trimmed.push(target_channel);
                    }
                    last_dropped = Some(dropped.id);
                }
                if let Some(dropped) = last_dropped {
                    self.held_dropped = self.held_dropped.max(Some(dropped));
                }
                trimmed
            }
            Err(index) if self.appends_live() => {
                self.messages.insert(index, message.clone());
                if announce {
                    events.push(StoreEvent::MessageInserted(message));
                }
                self.trim(channel_id, limit, End::Older, events)
            }
            Err(_) => Vec::new(),
        }
    }

    #[must_use]
    fn drop_before(
        &mut self,
        first: Option<MessageId>,
        channel_id: ChannelId,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        match first {
            Some(first) => self.drop_older(|id| id < first, channel_id, events),
            None => Vec::new(),
        }
    }

    #[must_use]
    fn drop_older(
        &mut self,
        older: impl Fn(MessageId) -> bool,
        channel_id: ChannelId,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        let count = self
            .messages
            .iter()
            .take_while(|message| older(message.id))
            .count();
        if count == 0 {
            return Vec::new();
        }
        let loosened = self
            .messages
            .drain(..count)
            .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
            .collect();
        self.oldest = false;
        events.push(match self.range() {
            Some((first, last)) => StoreEvent::MessagesTrimmed {
                channel_id,
                first,
                last,
            },
            None => StoreEvent::MessagesCleared { channel_id },
        });
        loosened
    }

    fn reaches(&self, page: &[Arc<Message>]) -> bool {
        match (page.first(), self.messages.last()) {
            (Some(first), Some(last)) => first.id <= last.id,
            _ => true,
        }
    }
    fn position(messages: &[Arc<Message>], id: MessageId) -> Result<usize, usize> {
        messages.binary_search_by_key(&id, |message| message.id)
    }

    fn range(&self) -> Option<(MessageId, MessageId)> {
        Some((self.messages.first()?.id, self.messages.last()?.id))
    }

    #[must_use]
    fn trim(
        &mut self,
        channel_id: ChannelId,
        limit: usize,
        end: End,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<ChannelId> {
        let excess = self.messages.len().saturating_sub(limit);
        if excess == 0 {
            return Vec::new();
        }
        let trimmed: Vec<ChannelId> = match end {
            End::Older => {
                self.oldest = false;
                self.messages
                    .drain(..excess)
                    .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
                    .collect()
            }
            End::Newer => {
                self.latest = false;
                self.messages
                    .drain(limit..)
                    .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
                    .collect()
            }
        };
        if let Some((first, last)) = self.range() {
            events.push(StoreEvent::MessagesTrimmed {
                channel_id,
                first,
                last,
            });
        }
        trimmed
    }
}

#[derive(Default)]
struct Added(Option<(MessageId, MessageId)>);

impl Added {
    fn add(&mut self, id: MessageId) {
        self.0 = Some(
            self.0
                .map_or((id, id), |(first, last)| (first.min(id), last.max(id))),
        );
    }

    fn push(self, channel_id: ChannelId, events: &mut Vec<StoreEvent>) {
        if let Some((first, last)) = self.0 {
            events.push(StoreEvent::MessagesLoaded {
                channel_id,
                first,
                last,
            });
        }
    }
}

fn upsert(messages: &mut Vec<Arc<Message>>, message: Arc<Message>) {
    match Window::position(messages, message.id) {
        Ok(index) => messages[index] = message,
        Err(index) => messages.insert(index, message),
    }
}

#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Windows {
    limits: WindowLimits,
    // Most recently viewed first.
    order: VecDeque<ChannelId>,
    windows: HashMap<ChannelId, Window>,
    generations: u64,
    // Sent along with the thread's first message, or what the fetch found.
    starters: HashMap<ChannelId, Starter>,
    targets: ReplyTargets,
    // The message each channel's pending reply answers: its target stays without the window.
    holds: HashMap<ChannelId, MessageId>,
    // Changes by number, each with its channel, kept while a page or a starter's fetch that
    // began before them runs: it may have read the message before them.
    missed: Vec<(u64, ChannelId, Missed)>,
    misses: u64,
    fetches: u64,
    pins: HashMap<ChannelId, pins::PinsList>,
    pin_counter: u64,
    mentions: mentions::MentionsList,
}

/// A thread's starter to fetch, and the fetch its answer settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StarterAsk {
    pub(crate) thread: ChannelId,
    pub(crate) channel: ChannelId,
    pub(crate) message: MessageId,
    fetch: u64,
}

// `Some(None)`: Discord sent it along as deleted.
type Referenced = Option<Option<Admitted>>;

#[derive(Debug, Clone, PartialEq)]
enum Starter {
    // The fetch's number, so only its own answer settles it, and `Windows::misses` when it
    // began.
    Fetching(u64, u64),
    Found(Arc<Message>),
    Gone,
    // A request that failed; the thread's next page asks again.
    Failed,
}

// The starter row's ID and what it showed.
type ShownStarter = (Option<MessageId>, Option<Starter>);

/// What fetching a thread's starter found.
#[derive(Debug)]
pub(crate) enum StarterFetch<M = Box<model::Message>> {
    Found(M),
    Gone,
    Failed,
}

impl Windows {
    pub(crate) fn new(limits: WindowLimits) -> Self {
        Self {
            limits,
            order: VecDeque::new(),
            windows: HashMap::new(),
            generations: 0,
            starters: HashMap::new(),
            targets: ReplyTargets::default(),
            holds: HashMap::new(),
            missed: Vec::new(),
            misses: 0,
            fetches: 0,
            pins: HashMap::new(),
            pin_counter: 0,
            mentions: mentions::MentionsList::default(),
        }
    }

    // A thread started from a message begins with one pointing back at it.
    fn starter_row(&self, thread: ChannelId) -> Option<&Arc<Message>> {
        self.windows
            .get(&thread)?
            .messages
            .iter()
            .find(|message| message.kind == MessageType::ThreadStarterMessage)
    }

    fn origin(starter: &Message) -> Option<(ChannelId, MessageId)> {
        let reference = starter.reference.as_deref()?;
        Some((reference.channel_id?, reference.message_id?))
    }

    pub(crate) fn starter_message(&self, thread: ChannelId) -> Option<StarterMessage> {
        let row = self.starter_row(thread)?;
        let origin = Self::origin(row);
        // The parent's window has the newest copy, edits included.
        let fresh = |message: &Arc<Message>| {
            origin
                .and_then(|(channel, id)| self.message(channel, id))
                .unwrap_or_else(|| message.clone())
        };
        Some(match self.starters.get(&thread) {
            Some(Starter::Found(message)) => StarterMessage::Loaded(fresh(message)),
            Some(Starter::Gone) => StarterMessage::Unavailable,
            Some(Starter::Failed) => StarterMessage::Failed,
            Some(Starter::Fetching(..)) | None if origin.is_none() => StarterMessage::Unavailable,
            Some(Starter::Fetching(..)) | None => StarterMessage::Loading,
        })
    }

    // The message `thread`'s starter row `id` shows in its own place, once it is loaded.
    pub(crate) fn shown_by_row(&self, thread: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        let row = self.message(thread, id)?;
        if row.kind != MessageType::ThreadStarterMessage {
            return None;
        }
        match self.starter_message(thread) {
            Some(StarterMessage::Loaded(starter)) => Some(starter),
            _ => None,
        }
    }

    // `id` of `channel` as a viewed thread's starter, without checking `channel`'s own window.
    pub(crate) fn starter_of(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.starters
            .iter()
            .find_map(|(thread, state)| match state {
                Starter::Found(starter)
                    if starter.channel_id == channel
                        && starter.id == id
                        && self.starter_row(*thread).is_some() =>
                {
                    Some(starter.clone())
                }
                _ => None,
            })
    }

    // `id` of `channel` as its window or a viewed thread's starter shows it.
    pub(crate) fn shown(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.message(channel, id)
            .or_else(|| self.starter_of(channel, id))
    }

    // The starter rows of viewed threads that show `id` of `channel`.
    pub(crate) fn starter_rows_showing(
        &self,
        channel: ChannelId,
        id: MessageId,
    ) -> Vec<Arc<Message>> {
        self.starters
            .iter()
            .filter_map(|(thread, state)| match state {
                Starter::Found(starter) if starter.channel_id == channel && starter.id == id => {
                    self.starter_row(*thread).cloned()
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn wanted_starter(&self, thread: ChannelId) -> Option<(ChannelId, MessageId)> {
        let row = self.starter_row(thread)?;
        match self.starters.get(&thread) {
            None | Some(Starter::Failed) => Self::origin(row),
            Some(Starter::Fetching(..) | Starter::Found(_) | Starter::Gone) => None,
        }
    }

    // Marks the fetch as running, so each thread's starter is asked for once.
    pub(crate) fn starter_to_fetch(&mut self, thread: ChannelId) -> Option<StarterAsk> {
        let (channel, message) = self.wanted_starter(thread)?;
        self.fetches += 1;
        self.starters
            .insert(thread, Starter::Fetching(self.fetches, self.misses));
        Some(StarterAsk {
            thread,
            channel,
            message,
            fetch: self.fetches,
        })
    }

    pub(crate) fn settle_starter(
        &mut self,
        ask: StarterAsk,
        fetch: StarterFetch<Admitted>,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        let thread = ask.thread;
        // Dropped with its thread meanwhile, or asked for again since: another fetch's answer.
        let Some(&Starter::Fetching(fetch_id, since)) = self.starters.get(&thread) else {
            return;
        };
        if fetch_id != ask.fetch {
            return;
        }
        let (settled, named) = match fetch {
            StarterFetch::Found(message) => self.read_starter(message, since, users, events),
            StarterFetch::Gone => (Starter::Gone, None),
            StarterFetch::Failed => (Starter::Failed, None),
        };
        self.starters.insert(thread, settled);
        if let Some(target_channel) = named {
            self.loosen_targets(target_channel);
        }
        if let Some(row) = self.starter_row(thread) {
            events.push(StoreEvent::MessageUpdated(row.clone()));
        }
        self.let_go();
    }

    // After a failed page, whose fetch would fail too; the next page asks again.
    pub(crate) fn fail_starter(&mut self, thread: ChannelId, events: &mut Vec<StoreEvent>) {
        if self.starters.contains_key(&thread) || self.wanted_starter(thread).is_none() {
            return;
        }
        self.starters.insert(thread, Starter::Failed);
        if let Some(row) = self.starter_row(thread) {
            events.push(StoreEvent::MessageUpdated(row.clone()));
        }
    }

    fn starter_shown(&self, thread: ChannelId) -> ShownStarter {
        (
            self.starter_row(thread).map(|row| row.id),
            self.starters.get(&thread).cloned(),
        )
    }

    // A row that stays equal while its starter changes has no event of its own.
    fn announce_starter(
        &self,
        thread: ChannelId,
        before: &ShownStarter,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(row) = self.starter_row(thread) else {
            return;
        };
        if before.0 != Some(row.id) || self.starters.get(&thread) == before.1.as_ref() {
            return;
        }
        let announced = events.iter().any(|event| {
            matches!(event, StoreEvent::MessageUpdated(updated)
                if updated.id == row.id && updated.channel_id == thread)
        });
        if !announced {
            events.push(StoreEvent::MessageUpdated(row.clone()));
        }
    }

    fn next_generation(&mut self) -> u64 {
        self.generations += 1;
        self.generations
    }

    pub(crate) fn view(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        let now = wall_millis();
        if let Some(index) = self.order.iter().position(|viewed| *viewed == channel) {
            self.order.remove(index);
            if let Some(window) = self.windows.get_mut(&channel) {
                window.viewed_at = now;
            }
        } else {
            let generation = self.next_generation();
            self.windows.insert(
                channel,
                Window {
                    latest: true,
                    generation,
                    viewed_at: now,
                    ..Window::default()
                },
            );
        }
        self.order.push_front(channel);
        while self.order.len() > self.limits.channels {
            // Windows with our own unsent messages stay, so those messages aren't lost; the
            // viewed one stays for the send that may follow.
            let Some(index) = self.order.iter().rposition(|viewed| {
                *viewed != channel
                    && self
                        .windows
                        .get(viewed)
                        .is_none_or(|window| window.outbox.is_empty())
            }) else {
                break;
            };
            if let Some(evicted) = self.order.remove(index) {
                let mut cross: Vec<ChannelId> = self
                    .windows
                    .remove(&evicted)
                    .into_iter()
                    .flat_map(|window| window.messages.into_iter().chain(window.held))
                    .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
                    .filter(|ch| *ch != evicted)
                    .collect();
                cross.sort_unstable();
                cross.dedup();
                self.drop_starter(evicted);
                self.prune_targets(evicted);
                for target_channel in cross {
                    self.loosen_targets(target_channel);
                }
                events.push(StoreEvent::MessagesCleared {
                    channel_id: evicted,
                });
                self.let_go();
            }
        }
    }

    // Only windows at the present that no new session made stale; others could be wrong.
    pub(crate) fn cache_windows(&self, per_window: usize) -> Vec<(ChannelId, CachedWindow)> {
        self.order
            .iter()
            .filter_map(|channel| {
                let window = self.windows.get(channel)?;
                if !window.filled || window.loading() || !window.latest || window.stale {
                    return None;
                }
                let skip = window.messages.len().saturating_sub(per_window);
                let messages = window.messages[skip..].to_vec();
                let targets = messages
                    .iter()
                    .filter_map(|message| message.replied_to())
                    .map(|(channel, id)| ((channel, id), self.targets.get(channel, id)))
                    .filter(|(_, target)| *target != ReplyTarget::NotLoaded)
                    .collect();
                Some((
                    *channel,
                    CachedWindow {
                        viewed_at: window.viewed_at,
                        messages,
                        targets,
                    },
                ))
            })
            .collect()
    }

    pub(crate) fn snapshot(&self, channel: ChannelId) -> Option<MessageWindow> {
        let window = self.windows.get(&channel)?;
        Some(MessageWindow {
            messages: window.messages.clone(),
            latest: window.latest,
            oldest: window.oldest,
            stale: window.stale,
            pending: window.outbox.clone(),
        })
    }

    // The newest row of a list at the present, or a deleted message past it, which Discord keeps
    // as the channel's newest; `None` while the list is away from the present or stale.
    pub(crate) fn newest_at_present(&self, channel: ChannelId) -> Option<MessageId> {
        let window = self.windows.get(&channel)?;
        if !window.latest || window.stale {
            return None;
        }
        window
            .messages
            .last()
            .map(|message| message.id)
            .max(window.present_through)
    }

    pub(crate) fn messages(&self, channel: ChannelId) -> &[Arc<Message>] {
        self.windows
            .get(&channel)
            .map_or(&[], |window| window.messages.as_slice())
    }

    pub(crate) fn message(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        let messages = &self.windows.get(&channel)?.messages;
        let index = Window::position(messages, id).ok()?;
        messages.get(index).cloned()
    }

    pub(crate) fn pending(&self, channel: ChannelId, id: MessageId) -> Option<Outgoing> {
        let window = self.windows.get(&channel)?;
        window
            .outbox
            .iter()
            .find(|message| message.id == id && message.delivery == Delivery::Pending)
            .map(|message| window.outgoing(message))
    }

    pub(crate) fn outbox_message(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.windows
            .get(&channel)?
            .outbox
            .iter()
            .find(|message| message.id == id)
            .cloned()
    }

    // The newest loaded message; pending and failed ones aren't in `messages`.
    pub(crate) fn newest_message(&self, channel: ChannelId) -> Option<Arc<Message>> {
        self.windows.get(&channel)?.messages.last().cloned()
    }

    // The loaded row of `parent` that shows `thread`'s box: the one with the thread's ID.
    pub(crate) fn box_row(&self, parent: ChannelId, thread: ChannelId) -> Option<Arc<Message>> {
        let messages = &self.windows.get(&parent)?.messages;
        let index = Window::position(messages, thread.cast()).ok()?;
        messages
            .get(index)
            .filter(|message| message.has_thread())
            .cloned()
    }

    pub(crate) fn has(&self, channel: ChannelId) -> bool {
        self.windows.contains_key(&channel)
    }

    // A loaded "started a thread" line of `parent` names `thread`.
    pub(crate) fn names_thread(&self, parent: ChannelId, thread: ChannelId) -> bool {
        self.windows.get(&parent).is_some_and(|window| {
            window.messages.iter().any(|message| {
                message.kind == MessageType::ThreadCreated
                    && message
                        .reference
                        .as_deref()
                        .is_some_and(|reference| reference.channel_id == Some(thread))
            })
        })
    }

    #[cfg(test)]
    pub(crate) fn held(&self, channel: ChannelId) -> Vec<Arc<Message>> {
        self.windows
            .get(&channel)
            .map(|window| window.held.clone())
            .unwrap_or_default()
    }

    pub(crate) fn live(
        &mut self,
        message: Admitted,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        let pending = message
            .nonce
            .as_ref()
            .and_then(model::Nonce::as_u64)
            .map(MessageId::new);
        self.receive(message, pending, users, events);
    }

    // The REST response for a pending message; the echo may have replaced it already.
    pub(crate) fn confirm(
        &mut self,
        channel: ChannelId,
        pending_id: MessageId,
        message: Admitted,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        // Without its pending row the echo placed it, and the row may have changed since.
        let queued = self
            .windows
            .get(&channel)
            .is_some_and(|window| window.outbox.iter().any(|queued| queued.id == pending_id));
        if message.channel_id == channel && queued {
            self.receive(message, Some(pending_id), users, events);
        }
    }

    fn receive(
        &mut self,
        mut message: Admitted,
        pending_id: Option<MessageId>,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        let channel_id = message.channel_id;
        let limit = self.limits.messages;
        let Some(window) = self.windows.get(&channel_id) else {
            return;
        };
        // Other users see our nonces and may send the same value.
        let pending = pending_id.and_then(|id| {
            window
                .outbox
                .iter()
                .position(|queued| queued.id == id && queued.author.id == message.author.id)
                .map(|index| (id, index))
        });
        let visible = Window::position(&window.messages, message.id).is_ok();
        if pending.is_none() && !visible && !window.appends_live() && !window.holds_live() {
            return;
        }
        let referenced = message.take_referenced();
        let mut message =
            Message::from_wire(message, &mut |user| intern(user, users, &window.messages));
        let known = [&window.messages, &window.held]
            .into_iter()
            .find_map(|copies| copies.get(Window::position(copies, message.id).ok()?));
        // Neither a create nor a send's answer has reactions; the gateway tells of others' after.
        if let Some(known) = known {
            message.reactions = known.own_reactions();
        }
        let message = Arc::new(message);
        let starter = self.starter_shown(channel_id);
        let was_fetching = matches!(self.starters.get(&channel_id), Some(Starter::Fetching(..)));
        let named = self.keep_referenced(&message, referenced, self.misses, users, events);
        if was_fetching && !matches!(self.starters.get(&channel_id), Some(Starter::Fetching(..))) {
            self.let_go();
        }
        self.targets.arrived(&message, events);
        let Some(window) = self.windows.get_mut(&channel_id) else {
            return;
        };
        let mut trimmed_targets = match pending {
            Some((pending_id, index)) => {
                window.outbox.remove(index);
                window.quiet.retain(|quiet| *quiet != pending_id);
                let trimmed = window.place(channel_id, message.clone(), limit, false, events);
                if Window::position(&window.held, message.id).is_ok()
                    && !window.sent.contains(&message.id)
                {
                    window.sent.push(message.id);
                }
                events.push(StoreEvent::MessageReplaced {
                    channel_id,
                    pending_id,
                    message,
                });
                trimmed
            }
            None => window.place(channel_id, message, limit, true, events),
        };
        self.announce_starter(channel_id, &starter, events);
        if let Some(target_channel) = named {
            trimmed_targets.push(target_channel);
        }
        trimmed_targets.sort_unstable();
        trimmed_targets.dedup();
        for target_channel in trimmed_targets {
            self.loosen_targets(target_channel);
        }
    }

    // `read_at`: `misses` when the copy was read; a change since may be newer than it.
    fn keep_referenced(
        &mut self,
        message: &Message,
        referenced: Referenced,
        read_at: u64,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) -> Option<ChannelId> {
        if message.kind == MessageType::ThreadStarterMessage {
            let (starter, named) = match referenced {
                Some(Some(original)) => self.read_starter(original, read_at, users, events),
                Some(None) => (Starter::Gone, None),
                None => return None,
            };
            self.starters.insert(message.channel_id, starter);
            return named;
        }
        let (channel, id) = message.replied_to()?;
        let (target, edited_timestamp) = match referenced {
            Some(Some(original)) => match self.since(read_at, &original) {
                Some((updates, edited)) => {
                    let mut interned = |user| intern(user, users, self.messages(channel));
                    let read = ReplyPreview::from_wire(original, &mut interned);
                    let preview = updates
                        .into_iter()
                        .fold(read, |preview, update| preview.patch(update, &mut interned));
                    (ReplyTarget::Loaded(Arc::new(preview)), edited)
                }
                None => (ReplyTarget::Deleted, None),
            },
            Some(None) => (ReplyTarget::Deleted, None),
            // The pins or mentions list's copy may be older: it fills a target, never replaces one.
            None => match self.message(channel, id).or_else(|| {
                self.pinned(channel, id)
                    .or_else(|| self.listed_mention(channel, id))
                    .filter(|_| self.targets.get(channel, id) == ReplyTarget::NotLoaded)
            }) {
                Some(loaded) => (
                    ReplyTarget::Loaded(Arc::new(ReplyPreview::of(&loaded))),
                    loaded.edited_timestamp,
                ),
                None => {
                    self.targets.name(channel, id);
                    return Some(channel);
                }
            },
        };
        self.targets
            .set(channel, id, target, edited_timestamp, events);
        Some(channel)
    }

    // The message a thread started from as a read brought it, with what was heard of it since.
    fn read_starter(
        &mut self,
        mut original: Admitted,
        read_at: u64,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) -> (Starter, Option<ChannelId>) {
        let Some((updates, _)) = self.since(read_at, &original) else {
            return (Starter::Gone, None);
        };
        let answered = original.take_referenced();
        let mut interned = |user| intern(user, users, &[]);
        let read = Message::from_wire(original, &mut interned);
        let found = updates.into_iter().fold(read, |found, update| {
            found.patch(update.clone(), &mut interned)
        });
        let found = Arc::new(found);
        let named = self.keep_referenced(&found, answered, read_at, users, events);
        (Starter::Found(found), named)
    }

    pub(crate) fn target_gone(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.targets.delete(channel, id, events);
    }

    pub(crate) fn reply_target(&self, channel: ChannelId, id: MessageId) -> ReplyTarget {
        self.targets.get(channel, id)
    }

    // What was heard of the copy's message after it was read: `None` once it was deleted, else
    // its updates in order, skipping any older than the newest edit seen so far.
    fn since(
        &self,
        read_at: u64,
        copy: &model::Message,
    ) -> Option<(Vec<&MessageUpdate>, Option<Timestamp>)> {
        // Numbered in order: only those after the read are looked at, none for a live message.
        let start = self.missed.partition_point(|(number, ..)| {
            look_at_kept();
            *number <= read_at
        });
        let mut updates = Vec::new();
        let mut edited = copy.edited_timestamp;
        for (_, channel, missed) in &self.missed[start..] {
            look_at_kept();
            if *channel != copy.channel_id {
                continue;
            }
            match missed {
                Missed::Deleted(id) if *id == copy.id => return None,
                Missed::Updated(update)
                    if update.id == copy.id && !edit_is_newer(edited, update) =>
                {
                    if let Some(timestamp) = update.edited_timestamp {
                        edited = edited.max(timestamp);
                    }
                    updates.push(&**update);
                }
                _ => {}
            }
        }
        Some((updates, edited))
    }

    // The start of the oldest read still running: a page or a starter's fetch.
    fn oldest_read(&self) -> Option<u64> {
        self.windows
            .values()
            .flat_map(|window| window.reading.iter().copied())
            .chain(self.starters.values().filter_map(|starter| match starter {
                Starter::Fetching(_, since) => Some(*since),
                _ => None,
            }))
            .min()
    }

    // `true` while a read runs. What began after a change has it; what began before may not.
    // Numbered in order, so only a prefix expires.
    fn let_go(&mut self) -> bool {
        let oldest = self.oldest_read();
        let expired = match oldest {
            Some(oldest) => self.missed.partition_point(|(number, ..)| {
                look_at_kept();
                *number <= oldest
            }),
            None => self.missed.len(),
        };
        self.missed.drain(..expired);
        oldest.is_some()
    }

    fn note(&mut self, channel: ChannelId, missed: Missed) {
        self.misses += 1;
        self.missed.push((self.misses, channel, missed));
    }

    #[cfg(test)]
    pub(crate) fn deleted_len(&self) -> usize {
        self.missed
            .iter()
            .filter(|(.., missed)| matches!(missed, Missed::Deleted(_)))
            .count()
    }

    #[cfg(test)]
    pub(crate) fn kept_len(&self) -> usize {
        self.missed.len()
    }

    #[cfg(test)]
    pub(crate) fn targets_len(&self, channel: ChannelId) -> usize {
        self.targets.len(channel)
    }

    fn named_targets(&self, channel: ChannelId) -> HashSet<MessageId> {
        let rows = self.windows.values().flat_map(|window| {
            window
                .messages
                .iter()
                .chain(&window.held)
                .chain(&window.outbox)
        });
        let starters = self.starters.values().filter_map(|starter| match starter {
            Starter::Found(message) => Some(message),
            _ => None,
        });
        rows.chain(starters)
            .chain(self.pinned_messages())
            .chain(self.mention_messages())
            .filter_map(|message| message.replied_to())
            .filter(|(named, _)| *named == channel)
            .map(|(_, id)| id)
            .chain(self.holds.get(&channel).copied())
            .collect()
    }

    pub(crate) fn hold_reply(&mut self, target: &Message, events: &mut Vec<StoreEvent>) {
        let channel = target.channel_id;
        let preview = Arc::new(ReplyPreview::of(target));
        self.targets.set(
            channel,
            target.id,
            ReplyTarget::Loaded(preview),
            target.edited_timestamp,
            events,
        );
        self.holds.insert(channel, target.id);
        self.loosen_targets(channel);
    }

    pub(crate) fn release_reply(&mut self, channel: ChannelId) {
        if self.holds.remove(&channel).is_some() {
            self.loosen_targets(channel);
        }
    }

    pub(crate) fn release_replies(&mut self) {
        let channels: Vec<ChannelId> = self.holds.drain().map(|(channel, _)| channel).collect();
        for channel in channels {
            self.loosen_targets(channel);
        }
    }

    pub(crate) fn held_reply(&self, channel: ChannelId) -> Option<MessageId> {
        self.holds.get(&channel).copied()
    }

    pub(crate) fn held_preview(
        &self,
        channel: ChannelId,
        target: MessageId,
    ) -> Option<(Arc<ReplyPreview>, Option<Timestamp>)> {
        if self.held_reply(channel) != Some(target) {
            return None;
        }
        match self.targets.get(channel, target) {
            ReplyTarget::Loaded(preview) => {
                Some((preview, self.targets.edited_timestamp(channel, target)))
            }
            ReplyTarget::Deleted | ReplyTarget::NotLoaded => None,
        }
    }
    fn loosen_targets(&mut self, channel: ChannelId) {
        if self.windows.contains_key(&channel) {
            self.trim_targets(channel);
        } else {
            self.prune_targets(channel);
        }
    }

    fn loosen_many(&mut self, mut channels: Vec<ChannelId>) {
        channels.sort_unstable();
        channels.dedup();
        for target_channel in channels {
            self.loosen_targets(target_channel);
        }
    }

    fn trim_targets(&mut self, channel: ChannelId) {
        if self.targets.over_limit(channel) {
            let named = self.named_targets(channel);
            self.targets.trim(channel, |id| named.contains(&id));
        }
    }

    fn drop_starter(&mut self, thread: ChannelId) {
        let answered = match self.starters.remove(&thread) {
            Some(Starter::Found(starter)) => starter.replied_to(),
            _ => None,
        };
        if let Some((channel, _)) = answered {
            self.loosen_targets(channel);
        }
    }

    fn prune_targets(&mut self, channel: ChannelId) {
        let named = self.named_targets(channel);
        self.targets.prune(channel, |id| named.contains(&id));
    }

    pub(crate) fn queue(
        &mut self,
        channel: ChannelId,
        message: Arc<Message>,
        answers: Option<Answered>,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        let Some(window) = self.windows.get_mut(&channel) else {
            return false;
        };
        let Some(answered) = answers else {
            window.outbox.push(message.clone());
            events.push(StoreEvent::MessageInserted(message));
            return true;
        };
        if !answered.mention {
            window.quiet.push(message.id);
        }
        window.outbox.push(message.clone());
        let target = ReplyTarget::Loaded(answered.preview);
        self.targets.set(
            channel,
            answered.target,
            target,
            answered.edited_timestamp,
            events,
        );
        events.push(StoreEvent::MessageInserted(message));
        // The row names the target from here on.
        self.holds.remove(&channel);
        self.trim_targets(channel);
        true
    }

    fn set_delivery(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        from: Delivery,
        to: Delivery,
        events: &mut Vec<StoreEvent>,
    ) -> Option<Outgoing> {
        let window = self.windows.get_mut(&channel)?;
        let queued = window
            .outbox
            .iter_mut()
            .find(|queued| queued.id == id && queued.delivery == from)?;
        let mut next = (**queued).clone();
        next.delivery = to;
        *queued = Arc::new(next);
        events.push(StoreEvent::MessageUpdated(queued.clone()));
        let queued = queued.clone();
        Some(window.outgoing(&queued))
    }

    pub(crate) fn fail(&mut self, channel: ChannelId, id: MessageId, events: &mut Vec<StoreEvent>) {
        self.set_delivery(channel, id, Delivery::Pending, Delivery::Failed, events);
    }

    pub(crate) fn retry(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) -> Option<Outgoing> {
        self.set_delivery(channel, id, Delivery::Failed, Delivery::Pending, events)
    }

    pub(crate) fn discard(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        let Some(window) = self.windows.get_mut(&channel) else {
            return false;
        };
        let Some(index) = window
            .outbox
            .iter()
            .position(|queued| queued.id == id && queued.delivery == Delivery::Failed)
        else {
            return false;
        };
        let removed = window.outbox.remove(index);
        window.quiet.retain(|quiet| *quiet != id);
        events.push(StoreEvent::MessageDeleted {
            channel_id: channel,
            message_id: id,
        });
        if let Some((target_channel, _)) = removed.replied_to() {
            self.loosen_targets(target_channel);
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn insert_batch(
        &mut self,
        channel_id: ChannelId,
        batch: Vec<Arc<Message>>,
        end: End,
        reached_end: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        let limit = self.limits.messages;
        let loosened = self
            .windows
            .get_mut(&channel_id)
            .map(|window| window.merge(channel_id, batch, end, reached_end, limit, events))
            .unwrap_or_default();
        self.loosen_many(loosened);
    }

    // None if there's nothing to load: no window, one at the present for Newer, a fresh one
    // for Refresh.
    pub(crate) fn begin_load(
        &mut self,
        channel: ChannelId,
        kind: LoadKind,
        placing: u64,
        newest: Option<MessageId>,
        events: &mut Vec<StoreEvent>,
    ) -> Option<LoadTicket> {
        if matches!(kind, LoadKind::Latest | LoadKind::Around(_)) {
            self.view(channel, events);
        }
        let missed = self.misses;
        let window = self.windows.get_mut(&channel)?;
        let first = window.messages.first().map(|message| message.id);
        let last = window.messages.last().map(|message| message.id);
        let (kind, cursor) = match (kind, first, last) {
            (LoadKind::Older, Some(first), _) => (kind, Cursor::Before(first)),
            (LoadKind::Newer, _, Some(last)) if !window.latest => (kind, Cursor::After(last)),
            (LoadKind::Newer, _, Some(_)) => return None,
            (LoadKind::Refresh, ..) if !window.stale => return None,
            (LoadKind::Refresh, ..) => (kind, Cursor::Latest),
            (LoadKind::Around(id), ..) => (kind, Cursor::Around(id)),
            (LoadKind::Latest | LoadKind::Older | LoadKind::Newer, ..) => {
                (LoadKind::Latest, Cursor::Latest)
            }
        };
        let holds = matches!(kind, LoadKind::Latest | LoadKind::Refresh | LoadKind::Newer)
            && !window.appends_live();
        if holds {
            window.holding += 1;
        }
        if matches!(kind, LoadKind::Latest | LoadKind::Around(_)) {
            window.placing = window.placing.max(placing);
        }
        if matches!(kind, LoadKind::Around(_)) {
            window.around_placing = window.around_placing.max(placing);
        }
        window.reading.push(missed);
        Some(LoadTicket {
            channel,
            kind,
            cursor,
            generation: window.generation,
            stale_epoch: window.stale_epoch,
            placing,
            holds,
            newest,
            missed,
        })
    }

    pub(crate) fn finish_load(
        &mut self,
        ticket: LoadTicket,
        page: Vec<Admitted>,
        users: &HashMap<UserId, Arc<User>>,
        reached_end: bool,
        events: &mut Vec<StoreEvent>,
    ) -> FinishedLoad {
        let outcome = self.land(ticket, page, users, reached_end, events);
        self.let_go();
        outcome
    }

    fn land(
        &mut self,
        ticket: LoadTicket,
        page: Vec<Admitted>,
        users: &HashMap<UserId, Arc<User>>,
        reached_end: bool,
        events: &mut Vec<StoreEvent>,
    ) -> FinishedLoad {
        let window_limit = self.limits.messages;
        let generation = self.next_generation();
        let channel_id = ticket.channel;
        // Asked for after the load began: what it lacks up to the channel's newest was deleted.
        let through = page
            .iter()
            .map(|message| message.id)
            .max()
            .max(ticket.newest);
        let Some(window) = self
            .windows
            .get_mut(&channel_id)
            .filter(|window| window.generation == ticket.generation)
        else {
            return FinishedLoad::rejected(PageOutcome::Outdated);
        };
        let was_stale = window.stale;
        let dropped_refresh = ticket.kind == LoadKind::Refresh && !was_stale;
        if ticket.holds {
            window.holding = window.holding.saturating_sub(1);
        }
        window.stop_reading(ticket.missed);
        let stale = ticket.stale_epoch != window.stale_epoch
            && (ticket.kind == LoadKind::Refresh
                || (ticket.kind == LoadKind::Latest && window.latest)
                || (ticket.kind == LoadKind::Newer && reached_end));
        // A trim or delete at the end the page continues from would leave a gap.
        let moved = match ticket.cursor {
            Cursor::Before(first) => {
                window.messages.first().map(|message| message.id) != Some(first)
            }
            Cursor::After(last) => window.messages.last().map(|message| message.id) != Some(last),
            Cursor::Latest | Cursor::Around(_) => false,
        };
        let overtaken =
            matches!(ticket.kind, LoadKind::Around(_)) && ticket.placing < window.placing;
        if stale || moved || overtaken {
            let loosened = window.release_or_drop_held(channel_id, window_limit, events);
            self.loosen_many(loosened);
            let outcome = if stale || moved {
                PageOutcome::Outdated
            } else {
                PageOutcome::Overtaken
            };
            return FinishedLoad::rejected(outcome);
        }
        // The edit time of each message the page has, as a row or in a reply, for the replay.
        let mut page_edits = HashMap::new();
        let (mut page, referenced): (Vec<Arc<Message>>, Vec<Referenced>) = page
            .into_iter()
            .map(|mut message| {
                let referenced = message.take_referenced();
                if let Some(Some(original)) = &referenced {
                    page_edits.insert(
                        (original.channel_id, original.id),
                        original.edited_timestamp,
                    );
                }
                page_edits.insert((message.channel_id, message.id), message.edited_timestamp);
                let message =
                    Message::from_wire(message, &mut |user| intern(user, users, &window.messages));
                (Arc::new(message), referenced)
            })
            .unzip();
        let starter = self.starter_shown(channel_id);
        let mut touched = HashSet::new();
        for (message, referenced) in page.iter().zip(referenced) {
            if let Some(target_channel) =
                self.keep_referenced(message, referenced, ticket.missed, users, events)
            {
                touched.insert(target_channel);
            }
        }
        for message in &page {
            self.targets.arrived(message, events);
        }
        let Some(window) = self.windows.get_mut(&channel_id) else {
            return FinishedLoad::rejected(PageOutcome::Outdated);
        };
        page.sort_by_key(|message| message.id);
        let mut took_reactions = Vec::new();
        let since = self.missed.partition_point(|(number, ..)| {
            look_at_kept();
            *number <= ticket.missed
        });
        let since_the_load = self.missed[since..].iter().filter(|(_, channel, _)| {
            look_at_kept();
            *channel == channel_id
        });
        for (.., missed) in since_the_load {
            match missed {
                Missed::Deleted(id) => {
                    page.retain(|message| message.id != *id);
                    self.targets.delete(channel_id, *id, events);
                }
                Missed::Reacted(id, change) => {
                    let Ok(index) = Window::position(&page, *id) else {
                        continue;
                    };
                    // A copy of this session counted every reaction since; the page may or may
                    // not have this one.
                    let live = [&window.messages, &window.held]
                        .into_iter()
                        .find_map(|copies| {
                            let index = Window::position(copies, *id).ok()?;
                            copies.get(index)
                        })
                        .filter(|_| window.unchecked_through.is_none_or(|through| *id > through));
                    match live {
                        Some(live) if live.reactions != page[index].reactions => {
                            page[index] = Arc::new(Message {
                                reactions: live.reactions.clone(),
                                ..(*page[index]).clone()
                            });
                            took_reactions.push((*id, None));
                        }
                        Some(_) => {
                            took_reactions.push((*id, None));
                        }
                        None => {
                            react(&mut page[index], std::slice::from_ref(change));
                            if let Some(scope) = change.own_scope() {
                                took_reactions.push((*id, scope.cloned()));
                            }
                        }
                    }
                }
                Missed::Updated(update) => {
                    let page_is_newer = page_edits
                        .get(&(update.channel_id, update.id))
                        .is_some_and(|edit| edit_is_newer(*edit, update));
                    if page_is_newer {
                        continue;
                    }
                    self.targets.update(
                        update,
                        &mut |user| intern(user, users, &window.messages),
                        events,
                    );
                    let Ok(index) = Window::position(&page, update.id) else {
                        continue;
                    };
                    if !edit_is_newer(page[index].edited_timestamp, update) {
                        page[index] =
                            Arc::new(page[index].patch((**update).clone(), &mut |user| {
                                intern(user, users, &window.messages)
                            }));
                    }
                }
            }
        }
        let mut reconciled_deleted = Vec::new();
        let mut applied_page = true;
        match ticket.kind {
            LoadKind::Older => {
                touched.extend(window.merge(
                    channel_id,
                    page,
                    End::Older,
                    reached_end,
                    window_limit,
                    events,
                ));
            }
            LoadKind::Newer => {
                touched.extend(window.merge(
                    channel_id,
                    page,
                    End::Newer,
                    reached_end,
                    window_limit,
                    events,
                ));
                // Older parts of a stale window aren't re-checked, like the official client.
                window.stale &= !reached_end;
                if reached_end {
                    window.present_through = window.present_through.max(through);
                }
            }
            LoadKind::Latest if window.appends_live() => {
                let first = page.first().map(|message| message.id);
                touched.extend(window.merge(
                    channel_id,
                    page,
                    End::Older,
                    reached_end,
                    window_limit,
                    events,
                ));
                window.present_through = window.present_through.max(through);
                window.checked_from(first);
            }
            LoadKind::Refresh if !window.stale => {
                applied_page = false;
            }
            LoadKind::Latest | LoadKind::Refresh if window.stale && window.reaches(&page) => {
                let first = page.first().map(|message| message.id);
                let (deleted, loosened) =
                    window.reconcile(channel_id, page, reached_end, window_limit, events);
                touched.extend(loosened);
                for &id in &deleted {
                    self.targets.delete(channel_id, id, events);
                }
                reconciled_deleted = deleted;
                window.present_through = window.present_through.max(through);
                if window.from_disk {
                    touched.extend(window.drop_before(first, channel_id, events));
                }
                window.checked_from(first);
            }
            LoadKind::Refresh => {
                applied_page = false;
                window.latest = false;
                events.push(StoreEvent::MessagesStale { channel_id });
            }
            // Replacing would change the generation and drop the newer Around page.
            LoadKind::Latest
                if window.around_placing > ticket.placing
                    && window.placing == window.around_placing =>
            {
                // As for an aborted load: should the Around load fail, nothing would refresh it.
                if window.holding == 0 && window.stale && window.latest {
                    window.latest = false;
                    events.push(StoreEvent::MessagesStale { channel_id });
                }
                touched.extend(window.release_or_drop_held(channel_id, window_limit, events));
                self.announce_starter(channel_id, &starter, events);
                for target_channel in touched {
                    self.loosen_targets(target_channel);
                }
                return FinishedLoad::rejected(PageOutcome::Overtaken);
            }
            LoadKind::Latest | LoadKind::Around(_) => {
                if !window.messages.is_empty() {
                    events.push(StoreEvent::MessagesCleared { channel_id });
                }
                touched.extend(
                    window
                        .messages
                        .iter()
                        .chain(&window.held)
                        .filter_map(|message| message.replied_to().map(|(ch, _)| ch)),
                );
                let at_present = ticket.kind == LoadKind::Latest;
                let held = std::mem::take(&mut window.held);
                let sent = std::mem::take(&mut window.sent);
                let held_deleted = window.held_deleted;
                // As for a release: the page can't join held messages past a dropped one.
                let past_dropped =
                    at_present && page.last().map(|message| message.id) < window.held_dropped;
                if past_dropped {
                    page.clear();
                }
                let outbox = std::mem::take(&mut window.outbox);
                let quiet = std::mem::take(&mut window.quiet);
                *window = Window {
                    generation,
                    outbox,
                    quiet,
                    placing: window.placing,
                    around_placing: window.around_placing,
                    stale_epoch: window.stale_epoch,
                    viewed_at: window.viewed_at,
                    ..Window::default()
                };
                let mut added = Added::default();
                for message in &page {
                    added.add(message.id);
                }
                window.messages = page;
                window.oldest = at_present && reached_end && !past_dropped;
                window.latest = at_present;
                window.present_through = through.max(held_deleted).filter(|_| at_present);
                if at_present {
                    for message in window.joining_held(held, &sent).0 {
                        if let Err(index) = Window::position(&window.messages, message.id) {
                            added.add(message.id);
                            window.messages.insert(index, message);
                        }
                    }
                }
                added.push(channel_id, events);
                touched.extend(window.trim(channel_id, window_limit, End::Older, events));
            }
        }
        if applied_page {
            window.filled = true;
        }
        if !window.stale {
            window.from_disk = false;
        }
        touched.extend(window.release_or_drop_held(channel_id, window_limit, events));
        // A refresh that found nothing new sends no other event.
        if was_stale && !window.stale {
            events.push(StoreEvent::MessagesRefreshed { channel_id });
        }
        for &id in &reconciled_deleted {
            self.starters_gone(channel_id, id, events);
            self.delete_pin(channel_id, id, events);
        }
        self.announce_starter(channel_id, &starter, events);
        touched.insert(channel_id);
        for target_channel in touched {
            self.loosen_targets(target_channel);
        }
        FinishedLoad {
            outcome: PageOutcome::Applied,
            deleted: reconciled_deleted,
            took_reactions,
            dropped_refresh,
        }
    }

    // Escape or a mark as read, where no Latest load runs to drop the page.
    pub(crate) fn supersede_around(&mut self, channel: ChannelId, placing: u64) {
        if let Some(window) = self.windows.get_mut(&channel) {
            window.placing = window.placing.max(placing);
        }
    }

    // Cached messages show while the window's first page loads; they may be outdated, so the
    // window is stale and the page reconciles or replaces them. Too late, they change nothing.
    pub(crate) fn fill_from_cache(
        &mut self,
        ticket: LoadTicket,
        cached: CachedMessages,
        events: &mut Vec<StoreEvent>,
    ) {
        let CachedMessages { messages, targets } = cached;
        let channel_id = ticket.channel;
        let Some(window) = self.windows.get_mut(&channel_id).filter(|window| {
            window.generation == ticket.generation
                && window.loading()
                && window.messages.is_empty()
                && !window.filled
                && window.latest
        }) else {
            return;
        };
        let mut added = Added::default();
        for message in &messages {
            added.add(message.id);
        }
        window.messages = messages;
        window.messages.sort_by_key(|message| message.id);
        let newest = window.messages.last().map(|message| message.id);
        window.unchecked_through = window.unchecked_through.max(newest);
        window.stale = true;
        window.from_disk = true;
        // What this session learned since is newer than the file.
        let mut touched = HashSet::new();
        for ((channel, id), target) in targets {
            if self.targets.get(channel, id) == ReplyTarget::NotLoaded {
                self.targets.set(channel, id, target, None, events);
                touched.insert(channel);
            }
        }
        added.push(channel_id, events);
        events.push(StoreEvent::MessagesStale { channel_id });
        touched.insert(channel_id);
        for target_channel in touched {
            self.loosen_targets(target_channel);
        }
    }

    pub(crate) fn abort_load(&mut self, ticket: LoadTicket, events: &mut Vec<StoreEvent>) {
        let limit = self.limits.messages;
        let channel_id = ticket.channel;
        let Some(window) = self
            .windows
            .get_mut(&channel_id)
            .filter(|window| window.generation == ticket.generation)
        else {
            return;
        };
        window.stop_reading(ticket.missed);
        self.let_go();
        if !ticket.holds {
            return;
        }
        let Some(window) = self.windows.get_mut(&channel_id) else {
            return;
        };
        window.holding = window.holding.saturating_sub(1);
        // A stale window that can't be refreshed would hold live messages forever.
        if ticket.stale_epoch == window.stale_epoch
            && window.holding == 0
            && window.stale
            && window.latest
        {
            window.latest = false;
            events.push(StoreEvent::MessagesStale { channel_id });
        }
        let loosened = window.release_or_drop_held(channel_id, limit, events);
        self.loosen_many(loosened);
    }

    // `true` with a copy of this session.
    fn known_copy(&self, channel: ChannelId, id: MessageId) -> Option<(Arc<Message>, bool)> {
        let in_window = self.windows.get(&channel).and_then(|window| {
            let copy = window.copy(id)?;
            Some((copy.clone(), window.current_copy(id).is_some()))
        });
        in_window.or_else(|| {
            self.starters.values().find_map(|starter| match starter {
                Starter::Found(message) if message.channel_id == channel && message.id == id => {
                    Some((message.clone(), false))
                }
                _ => None,
            })
        })
    }

    pub(crate) fn update(
        &mut self,
        update: &MessageUpdate,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        if self.let_go() {
            self.note(update.channel_id, Missed::Updated(Box::new(update.clone())));
        }
        let recent = self
            .windows
            .get(&update.channel_id)
            .map_or(&[][..], |window| window.messages.as_slice());
        self.targets
            .update(update, &mut |user| intern(user, users, recent), events);
        let (channel, id) = (update.channel_id, update.id);
        let known = (update.pinned == Some(true)
            && self
                .pins
                .get(&channel)
                .is_some_and(|list| list.position(id).is_none()))
        .then(|| self.known_copy(channel, id))
        .flatten();
        let starters = self.update_starters(update, users);
        self.update_pins(update, known, users, events);
        self.update_mentions(update, users, events);
        let Some(window) = self.windows.get_mut(&channel) else {
            self.announce_starters(channel, id, starters, events);
            return false;
        };
        let mut row = false;
        if let Ok(index) = Window::position(&window.messages, id) {
            let known = window.messages[index].clone();
            if !edit_is_newer(known.edited_timestamp, update) {
                let next = Arc::new(known.patch(update.clone(), &mut |user| {
                    intern(user, users, &window.messages)
                }));
                if next != known {
                    window.messages[index] = next.clone();
                    events.push(StoreEvent::MessageUpdated(next));
                    row = true;
                }
            }
        } else if let Ok(index) = Window::position(&window.held, id)
            && !edit_is_newer(window.held[index].edited_timestamp, update)
        {
            let next = window.held[index]
                .patch(update.clone(), &mut |user| Arc::new(User::from_wire(user)));
            window.held[index] = Arc::new(next);
        }
        self.announce_starters(channel, id, starters | row, events);
        row
    }

    // `true` when a viewed thread's starter changed.
    fn update_starters(
        &mut self,
        update: &MessageUpdate,
        users: &HashMap<UserId, Arc<User>>,
    ) -> bool {
        let mut changed = false;
        for starter in self.starters.values_mut() {
            if let Starter::Found(message) = starter
                && message.channel_id == update.channel_id
                && message.id == update.id
                && !edit_is_newer(message.edited_timestamp, update)
            {
                let next = message.patch(update.clone(), &mut |user| intern(user, users, &[]));
                if next != **message {
                    *message = Arc::new(next);
                    changed = true;
                }
            }
        }
        changed
    }

    fn announce_starters(
        &self,
        channel: ChannelId,
        id: MessageId,
        changed: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        if changed {
            events.extend(
                self.starter_rows_showing(channel, id)
                    .into_iter()
                    .map(StoreEvent::MessageUpdated),
            );
        }
    }

    pub(crate) fn note_missed_reactions(
        &mut self,
        channel_id: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
    ) {
        self.note_missed_pins_reactions(channel_id, id, changes);
        self.note_missed_mentions_reactions(channel_id, id, changes);
        let loading = self.windows.get(&channel_id).is_some_and(Window::loading);
        if loading && self.let_go() {
            for change in changes {
                self.note(channel_id, Missed::Reacted(id, change.clone()));
            }
        }
    }

    pub(crate) fn react(
        &mut self,
        channel_id: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        let mut row = false;
        self.react_pins(channel_id, id, changes, events);
        self.react_mentions(channel_id, id, changes, events);
        if let Some(window) = self.windows.get_mut(&channel_id) {
            if let Ok(index) = Window::position(&window.messages, id) {
                row = react(&mut window.messages[index], changes);
            } else if let Ok(index) = Window::position(&window.held, id) {
                react(&mut window.held[index], changes);
            }
        }
        if row {
            events.push(StoreEvent::MessageReactionsChanged {
                channel_id,
                message_id: id,
            });
        }
        self.react_to_starters(channel_id, id, changes);
        row
    }

    // A starter row shows no reactions, so its copy of the message changes without an event.
    fn react_to_starters(&mut self, channel: ChannelId, id: MessageId, changes: &[ReactionChange]) {
        for starter in self.starters.values_mut() {
            if let Starter::Found(message) = starter
                && message.channel_id == channel
                && message.id == id
            {
                react(message, changes);
            }
        }
    }

    pub(crate) fn delete(
        &mut self,
        channel_id: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.targets.delete(channel_id, id, events);
        self.starters_gone(channel_id, id, events);
        if self.let_go() {
            self.note(channel_id, Missed::Deleted(id));
        }
        self.delete_pin(channel_id, id, events);
        self.delete_mention(channel_id, id, events);
        let Some(window) = self.windows.get_mut(&channel_id) else {
            return;
        };
        let mut loosened = Vec::new();
        if let Ok(index) = Window::position(&window.messages, id) {
            let removed = window.messages.remove(index);
            if let Some((target_channel, _)) = removed.replied_to() {
                loosened.push(target_channel);
            }
            if index == window.messages.len() && window.latest && !window.stale {
                window.present_through = window.present_through.max(Some(id));
            }
            events.push(StoreEvent::MessageDeleted {
                channel_id,
                message_id: id,
            });
        }
        // A page shows a held message while another load still holds live ones: both copies go.
        if let Ok(index) = Window::position(&window.held, id) {
            let removed = window.held.remove(index);
            if let Some((target_channel, _)) = removed.replied_to() {
                loosened.push(target_channel);
            }
            window.held_deleted = window.held_deleted.max(Some(id));
        }
        window.sent.retain(|sent| *sent != id);
        loosened.sort_unstable();
        loosened.dedup();
        for target_channel in loosened {
            if !self.windows.contains_key(&target_channel) {
                self.prune_targets(target_channel);
            }
        }
    }

    fn starters_gone(&mut self, channel: ChannelId, id: MessageId, events: &mut Vec<StoreEvent>) {
        let threads: Vec<ChannelId> = self
            .starters
            .iter()
            .filter(|(thread, starter)| match starter {
                Starter::Found(message) => message.channel_id == channel && message.id == id,
                // A late answer may have read the message before the delete.
                Starter::Fetching(..) => {
                    self.starter_row(**thread).and_then(|row| Self::origin(row))
                        == Some((channel, id))
                }
                Starter::Gone | Starter::Failed => false,
            })
            .map(|(thread, _)| *thread)
            .collect();
        if !threads.is_empty() {
            for thread in threads {
                self.starters.insert(thread, Starter::Gone);
                if let Some(row) = self.starter_row(thread) {
                    events.push(StoreEvent::MessageUpdated(row.clone()));
                }
            }
            self.let_go();
        }
    }

    pub(crate) fn drop_channel(&mut self, channel: ChannelId) {
        let generation = self.next_generation();
        let mut cross = Vec::new();
        if let Some(window) = self.windows.get_mut(&channel) {
            cross.extend(
                window
                    .messages
                    .iter()
                    .chain(&window.held)
                    .filter_map(|message| message.replied_to().map(|(ch, _)| ch))
                    .filter(|ch| *ch != channel),
            );
            // Our unsent messages stay readable and retryable, so a UI can offer their text again.
            if !window.outbox.is_empty() {
                let outbox = std::mem::take(&mut window.outbox);
                let quiet = std::mem::take(&mut window.quiet);
                let viewed_at = window.viewed_at;
                let stale_epoch = window.stale_epoch;
                let placing = window.placing;
                *window = Window {
                    generation,
                    outbox,
                    quiet,
                    viewed_at,
                    stale_epoch,
                    placing,
                    ..Window::default()
                };
            } else {
                self.windows.remove(&channel);
                self.order.retain(|viewed| *viewed != channel);
            }
        }
        self.drop_starter(channel);
        self.drop_pins(channel);
        self.holds.remove(&channel);
        self.prune_targets(channel);
        cross.sort_unstable();
        cross.dedup();
        for target_channel in cross {
            self.loosen_targets(target_channel);
        }
        self.let_go();
    }

    pub(crate) fn channels(&self) -> impl Iterator<Item = ChannelId> + '_ {
        self.windows.keys().copied()
    }

    pub(crate) fn is_stale(&self, channel: ChannelId) -> bool {
        self.windows
            .get(&channel)
            .is_some_and(|window| window.stale)
    }

    pub(crate) fn at_present(&self, channel: ChannelId) -> bool {
        self.windows
            .get(&channel)
            .is_some_and(|window| window.latest && !window.stale)
    }

    pub(crate) fn is_checked(&self, channel: ChannelId, id: MessageId) -> bool {
        self.windows.get(&channel).is_some_and(|window| {
            !window.stale && window.unchecked_through.is_none_or(|through| id > through)
        })
    }

    pub(crate) fn stale_channels(&self) -> Vec<ChannelId> {
        let mut channels: Vec<ChannelId> = self
            .windows
            .iter()
            .filter(|(_, window)| window.stale && window.latest)
            .map(|(channel, _)| *channel)
            .collect();
        channels.sort_unstable();
        channels
    }

    pub(crate) fn mark_stale(&mut self, events: &mut Vec<StoreEvent>) {
        self.mark_stale_windows(true, events);
    }

    pub(crate) fn mark_loaded_stale(&mut self, events: &mut Vec<StoreEvent>) {
        self.mark_stale_windows(false, events);
    }

    fn mark_stale_windows(&mut self, include_empty: bool, events: &mut Vec<StoreEvent>) {
        let mut channels: Vec<ChannelId> = self.windows.keys().copied().collect();
        channels.sort_unstable();
        for channel_id in channels {
            if let Some(window) = self.windows.get_mut(&channel_id) {
                if !include_empty
                    && window.messages.is_empty()
                    && window.held.is_empty()
                    && !window.filled
                {
                    continue;
                }
                let newest = [&window.messages, &window.held]
                    .into_iter()
                    .filter_map(|copies| copies.last())
                    .map(|message| message.id)
                    .max();
                window.unchecked_through = window.unchecked_through.max(newest);
                window.stale = true;
                window.stale_epoch += 1;
                // A delete may have been missed since.
                window.sent.clear();
                events.push(StoreEvent::MessagesStale { channel_id });
            }
        }
        self.stale_pins(events);
        self.stale_mentions(events);
    }
}

pub(crate) fn edit_is_newer(shown: Option<Timestamp>, update: &MessageUpdate) -> bool {
    match (update.edited_timestamp, shown) {
        (Some(Some(edit)), Some(shown)) => shown > edit,
        // Edits only move forward: an update of an unedited message is older.
        (Some(None), Some(_)) => true,
        _ => false,
    }
}

fn intern(
    user: model::User,
    directory: &HashMap<UserId, Arc<User>>,
    recent: &[Arc<Message>],
) -> Arc<User> {
    let user = User::from_wire(user);
    if let Some(known) = directory.get(&user.id)
        && **known == user
    {
        return known.clone();
    }
    recent
        .iter()
        .rev()
        .take(RECENT_AUTHORS)
        .flat_map(|message| std::iter::once(&message.author).chain(message.mentions.iter()))
        .find(|known| ***known == user)
        .cloned()
        .unwrap_or_else(|| Arc::new(user))
}

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;
