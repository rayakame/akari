use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Missed, Window, Windows, edit_is_newer, intern};
use crate::gateway::MessageUpdate;
use crate::model::{ChannelId, GuildId, MessageId, MessageType, UserId};
use crate::state::edits::Admitted;
use crate::state::events::StoreEvent;
use crate::state::reactions::{ReactionChange, ReactionEmoji, react};
use crate::state::types::{Message, User};

// The official client's page, and what the list keeps while the inbox is closed.
pub(crate) const MENTIONS_PAGE: u8 = 25;
const KEPT: usize = MENTIONS_PAGE as usize;

/// The user's recent mentions as loaded: see [`Store::mentions`](crate::state::Store::mentions).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct MentionsPage {
    /// The newest first, each kept current like a window's copy; only those the official client
    /// draws a row for: of a channel the store has, and not behind the age gate unless Discord
    /// says the user may see NSFW content; and only of channels the user may view.
    pub items: Vec<Arc<Message>>,
    /// Discord has more after `items`:
    /// [`Account::load_more_mentions`](crate::Account::load_more_mentions) asks.
    pub has_more: bool,
    pub state: MentionsState,
    pub filter: MentionsFilter,
}

/// Where the recent mentions list stands in this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum MentionsState {
    /// Not asked for in this connection or under this filter; items shown stay until the first
    /// page replaces them.
    #[default]
    NotLoaded,
    /// A page is on its way.
    Loading,
    /// As Discord listed them, kept current by the gateway.
    Loaded,
    /// The last page failed. Without items it isn't an empty list: nothing it shows is known.
    Failed,
}

/// The inbox's filter menu, which the host keeps on the device as the official client keeps
/// `recentMentionFilterSettings` (module 849171).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MentionsFilter {
    /// "Include @everyone mentions".
    pub everyone: bool,
    /// "Include @role mentions".
    pub roles: bool,
    /// "Include all servers" off: only this server's mentions; `None` for all.
    pub guild: Option<GuildId>,
}

impl MentionsFilter {
    pub fn new(everyone: bool, roles: bool, guild: Option<GuildId>) -> Self {
        Self {
            everyone,
            roles,
            guild,
        }
    }
}

impl Default for MentionsFilter {
    fn default() -> Self {
        Self::new(true, true, None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MentionsLoad {
    First,
    More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MentionsAsk {
    pub(crate) before: Option<MessageId>,
    pub(crate) filter: MentionsFilter,
    ticket: u64,
}

#[derive(Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(super) struct MentionsList {
    items: Vec<Arc<Message>>,
    more: bool,
    state: MentionsState,
    // Restored when the request is dropped.
    previous: MentionsState,
    filter: MentionsFilter,
    // The host asked for a page once: before that, the first page would replace any live row.
    asked: bool,
    // Closed, the list keeps the first page's worth.
    open: bool,
    // A first page of this connection and filter landed.
    fresh: bool,
    // The page on its way replaces the list.
    first: bool,
    // The oldest message the pages listed, left out or not: the next page goes on before it.
    reached: Option<MessageId>,
    // The page asked last: an answer to an earlier one is dropped.
    ticket: u64,
    // Changes while a page loads, which it may predate.
    missed: Vec<(ChannelId, Missed)>,
    missed_overflow: bool,
    // Live mentions while a first page loads, kept above it when newer.
    inserted: Vec<MessageId>,
    // Taken out while a page loads, kept out of it.
    removed: HashSet<MessageId>,
    // Channels deleted or left while a page loads, whose rows it leaves out.
    gone: HashSet<ChannelId>,
    // Users blocked or ignored while a page loads, whose messages it leaves out.
    ignored: HashSet<UserId>,
    // Rows from an earlier gateway session: their reactions may have missed events offline.
    unchecked: HashSet<MessageId>,
}

impl MentionsList {
    fn position(&self, channel: ChannelId, id: MessageId) -> Option<usize> {
        self.items
            .iter()
            .position(|row| row.id == id && row.channel_id == channel)
    }

    fn loading(&self) -> bool {
        self.state == MentionsState::Loading
    }

    fn wants(&self, load: MentionsLoad) -> bool {
        match (load, self.state) {
            (_, MentionsState::Loading) => false,
            (MentionsLoad::First, MentionsState::NotLoaded) => true,
            // After a later page failed, `More` asks again.
            (MentionsLoad::First, MentionsState::Failed) => !self.fresh,
            (MentionsLoad::First, _) => false,
            // Closed, the list would cut the page away and still say more.
            (MentionsLoad::More, _) => self.more && self.open,
        }
    }

    fn asked(&self, ask: &MentionsAsk) -> bool {
        self.ticket == ask.ticket && self.loading()
    }

    fn note(&mut self, channel: ChannelId, missed: Missed) {
        if !self.loading() || self.missed_overflow {
            return;
        }
        if self.missed.len() >= super::pins::MAX_MISSED {
            self.missed_overflow = true;
            self.missed = Vec::new();
            return;
        }
        self.missed.push((channel, missed));
    }

    fn settle(&mut self, state: MentionsState) {
        self.state = state;
        self.missed = Vec::new();
        self.missed_overflow = false;
        self.inserted.clear();
        self.removed.clear();
        self.gone.clear();
        self.ignored.clear();
    }

    // Closed, the list keeps a page's worth; the channels its cut rows' replies named.
    fn trim(&mut self) -> Option<Vec<ChannelId>> {
        if self.open || self.items.len() <= KEPT {
            return None;
        }
        let cut = self.items.split_off(KEPT);
        for row in &cut {
            self.unchecked.remove(&row.id);
        }
        self.more = true;
        self.reached = self.items.last().map(|row| row.id).max(self.reached);
        // A later page would go on from a row that went.
        if self.loading() && !self.first {
            self.settle(self.previous);
        }
        Some(
            cut.iter()
                .filter_map(|row| row.replied_to().map(|(channel, _)| channel))
                .collect(),
        )
    }
}

impl Windows {
    pub(crate) fn mentions(&self) -> MentionsPage {
        let list = &self.mentions;
        MentionsPage {
            items: list.items.clone(),
            has_more: list.more,
            state: list.state,
            filter: list.filter,
        }
    }

    pub(crate) fn mentions_filter(&self) -> MentionsFilter {
        self.mentions.filter
    }

    // Whether live mentions join the list.
    pub(crate) fn takes_mentions(&self) -> bool {
        self.mentions.asked
    }

    pub(crate) fn listed_mention(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        let list = &self.mentions;
        list.position(channel, id)
            .map(|index| list.items[index].clone())
    }

    pub(crate) fn mention_messages(&self) -> impl Iterator<Item = &Arc<Message>> {
        self.mentions.items.iter()
    }

    pub(crate) fn wants_mentions(&self, load: MentionsLoad) -> bool {
        self.mentions.wants(load)
    }

    pub(crate) fn begin_mentions(
        &mut self,
        load: MentionsLoad,
        events: &mut Vec<StoreEvent>,
    ) -> Option<MentionsAsk> {
        let list = &mut self.mentions;
        if !list.wants(load) {
            return None;
        }
        // Without a first page of this connection, the next one starts over.
        let before = match load {
            MentionsLoad::More if list.fresh => list.reached,
            _ => None,
        };
        list.asked = true;
        list.ticket += 1;
        list.previous = list.state;
        list.settle(MentionsState::Loading);
        list.first = before.is_none();
        events.push(StoreEvent::MentionsChanged);
        Some(MentionsAsk {
            before,
            filter: list.filter,
            ticket: list.ticket,
        })
    }

    pub(crate) fn mentions_asked(&self, ask: &MentionsAsk) -> bool {
        self.mentions.asked(ask)
    }

    #[cfg(test)]
    pub(crate) fn mentions_missed_len(&self) -> usize {
        self.mentions.missed.len()
    }

    pub(crate) fn mentions_overflowed(&self, ask: &MentionsAsk) -> bool {
        self.mentions.asked(ask) && self.mentions.missed_overflow
    }

    pub(crate) fn finish_mentions(
        &mut self,
        ask: MentionsAsk,
        page: Vec<Admitted>,
        received: usize,
        oldest: Option<MessageId>,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<(ChannelId, MessageId, Option<ReactionEmoji>)> {
        if !self.mentions.asked(&ask) {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut touched = HashSet::new();
        let mut rows = Vec::with_capacity(page.len());
        for mut wire in page {
            if !seen.insert(wire.id) || self.mentions.removed.contains(&wire.id) {
                continue;
            }
            let referenced = wire.take_referenced();
            let recent = self.messages(wire.channel_id);
            let message = Arc::new(Message::from_wire(wire, &mut |user| {
                intern(user, users, recent)
            }));
            // A starter's reference is its thread's, which only the thread's window keeps.
            if message.kind != MessageType::ThreadStarterMessage {
                touched.extend(self.keep_referenced(
                    &message,
                    referenced,
                    self.misses,
                    users,
                    events,
                ));
            }
            self.targets.arrived(&message, events);
            rows.push(message);
        }
        let took = take_current_reactions(&self.mentions, &self.windows, &mut rows);
        let mut took_reactions: Vec<(ChannelId, MessageId, Option<ReactionEmoji>)> = took
            .iter()
            .map(|&(channel, id)| (channel, id, None))
            .collect();
        let mut interned = |user| intern(user, users, &[]);
        for (channel, missed) in std::mem::take(&mut self.mentions.missed) {
            let row = |rows: &[Arc<Message>], id: MessageId| {
                rows.iter()
                    .position(|row| row.id == id && row.channel_id == channel)
            };
            match missed {
                Missed::Deleted(id) => {
                    self.targets.delete(channel, id, events);
                    if let Some(index) = row(&rows, id) {
                        rows.remove(index);
                    }
                }
                Missed::Updated(update) => {
                    // The page may have set the message a reply answers from an older copy.
                    self.targets.update(&update, &mut interned, events);
                    if let Some(index) = row(&rows, update.id)
                        && !edit_is_newer(rows[index].edited_timestamp, &update)
                    {
                        rows[index] = Arc::new(rows[index].patch(*update, &mut interned));
                    }
                }
                Missed::Reacted(id, change) => {
                    if took.contains(&(channel, id)) {
                        continue;
                    }
                    if let Some(index) = row(&rows, id) {
                        react(&mut rows[index], std::slice::from_ref(&change));
                        if let Some(scope) = change.own_scope() {
                            took_reactions.push((channel, id, scope.cloned()));
                        }
                    }
                }
            }
        }
        let list = &mut self.mentions;
        if ask.before.is_none() {
            let newest = rows.iter().map(|row| row.id).max();
            let mut kept = Vec::new();
            for row in std::mem::take(&mut list.items) {
                if list.inserted.contains(&row.id) && newest.is_none_or(|newest| row.id > newest) {
                    kept.push(row);
                } else {
                    touched.extend(row.replied_to().map(|(channel, _)| channel));
                }
            }
            kept.extend(rows);
            list.items = kept;
            list.unchecked.clear();
        } else {
            let listed: HashSet<MessageId> = list.items.iter().map(|row| row.id).collect();
            for row in rows {
                if !listed.contains(&row.id) {
                    let index = list.items.partition_point(|existing| existing.id > row.id);
                    list.items.insert(index, row);
                }
            }
        }
        let full = received >= usize::from(MENTIONS_PAGE);
        if full && oldest.is_none() {
            tracing::debug!(
                target: "akari_core::load",
                received,
                "a full page of mentions without one readable message ends the list"
            );
        }
        // Only a page that goes back pages on: another would ask for the same rows again.
        list.more =
            full && oldest.is_some_and(|oldest| ask.before.is_none_or(|before| oldest < before));
        list.reached = ask.before.into_iter().chain(oldest).min();
        list.fresh = true;
        list.settle(MentionsState::Loaded);
        touched.extend(list.trim().into_iter().flatten());
        events.push(StoreEvent::MentionsChanged);
        self.loosen_many(touched.into_iter().collect());
        took_reactions
    }

    pub(crate) fn fail_mentions(&mut self, ask: MentionsAsk, events: &mut Vec<StoreEvent>) {
        self.end_mentions(ask, MentionsState::Failed, events);
    }

    // The request was dropped before Discord answered: the page can be asked for again.
    pub(crate) fn abandon_mentions(&mut self, ask: MentionsAsk, events: &mut Vec<StoreEvent>) {
        let previous = self.mentions.previous;
        self.end_mentions(ask, previous, events);
    }

    fn end_mentions(
        &mut self,
        ask: MentionsAsk,
        state: MentionsState,
        events: &mut Vec<StoreEvent>,
    ) {
        if self.mentions.asked(&ask) {
            self.mentions.settle(state);
            events.push(StoreEvent::MentionsChanged);
        }
    }

    // Narrowing takes out the rows `keep` refuses; either way the list waits for a first page.
    pub(crate) fn set_mentions_filter(
        &mut self,
        filter: MentionsFilter,
        keep: impl FnMut(&Message) -> bool,
        events: &mut Vec<StoreEvent>,
    ) {
        let list = &mut self.mentions;
        if list.filter == filter {
            return;
        }
        let old = std::mem::replace(&mut list.filter, filter);
        let narrows = (filter.guild.is_some() && filter.guild != old.guild)
            || (old.everyone && !filter.everyone)
            || (old.roles && !filter.roles);
        list.fresh = false;
        list.previous = MentionsState::NotLoaded;
        list.settle(MentionsState::NotLoaded);
        if narrows {
            self.take_mentions(keep);
        }
        events.push(StoreEvent::MentionsChanged);
    }

    pub(crate) fn set_inbox_open(&mut self, open: bool, events: &mut Vec<StoreEvent>) {
        self.mentions.open = open;
        if let Some(answered) = self.mentions.trim() {
            events.push(StoreEvent::MentionsChanged);
            self.loosen_many(answered);
        }
    }

    // A new session may have missed mentions and their removals.
    pub(super) fn stale_mentions(&mut self, events: &mut Vec<StoreEvent>) {
        let list = &mut self.mentions;
        list.unchecked.extend(list.items.iter().map(|row| row.id));
        if list.state == MentionsState::NotLoaded {
            return;
        }
        list.fresh = false;
        list.previous = MentionsState::NotLoaded;
        list.settle(MentionsState::NotLoaded);
        events.push(StoreEvent::MentionsChanged);
    }

    // A live mention the filter takes goes in by its ID, the newest first, once.
    pub(crate) fn insert_mention(
        &mut self,
        mut message: Admitted,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        if self.mentions.items.iter().any(|row| row.id == message.id) {
            return;
        }
        let referenced = message.take_referenced();
        let recent = self.messages(message.channel_id);
        let message = Arc::new(Message::from_wire(message, &mut |user| {
            intern(user, users, recent)
        }));
        // Every target this list names stays until its row goes, so nothing needs loosening here.
        self.keep_referenced(&message, referenced, self.misses, users, events);
        self.targets.arrived(&message, events);
        let list = &mut self.mentions;
        list.unchecked.remove(&message.id);
        if list.loading() && list.first {
            list.inserted.push(message.id);
        }
        let index = list.items.partition_point(|row| row.id > message.id);
        list.items.insert(index, message);
        let cut = list.trim();
        events.push(StoreEvent::MentionsChanged);
        self.loosen_many(cut.unwrap_or_default());
    }

    pub(super) fn update_mentions(
        &mut self,
        update: &MessageUpdate,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        let list = &mut self.mentions;
        if list.loading() {
            list.note(update.channel_id, Missed::Updated(Box::new(update.clone())));
        }
        let Some(index) = list.position(update.channel_id, update.id) else {
            return;
        };
        let row = &list.items[index];
        if edit_is_newer(row.edited_timestamp, update) {
            return;
        }
        let next = row.patch(update.clone(), &mut |user| intern(user, users, &[]));
        if next != **row {
            list.items[index] = Arc::new(next);
            events.push(StoreEvent::MentionsChanged);
        }
    }

    pub(super) fn note_missed_mentions_reactions(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
    ) {
        if !self.mentions.loading() {
            return;
        }
        for change in changes {
            self.mentions
                .note(channel, Missed::Reacted(id, change.clone()));
        }
    }

    pub(crate) fn react_mentions(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
        events: &mut Vec<StoreEvent>,
    ) {
        let list = &mut self.mentions;
        if let Some(index) = list.position(channel, id)
            && react(&mut list.items[index], changes)
        {
            events.push(StoreEvent::MentionsChanged);
        }
    }

    // The message is gone.
    pub(super) fn delete_mention(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.mentions.note(channel, Missed::Deleted(id));
        self.retain_mentions(|row| row.id != id || row.channel_id != channel, events);
    }

    // Not for an outage, which only hides the rows.
    pub(crate) fn forget_mentions_in(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        if self.mentions.loading() {
            self.mentions.gone.insert(channel);
        }
        self.retain_mentions(|row| row.channel_id != channel, events);
    }

    pub(crate) fn mentions_gone_from(&self, channel: ChannelId) -> bool {
        self.mentions.gone.contains(&channel)
    }

    pub(crate) fn ignore_in_mentions(&mut self, user: UserId) {
        if self.mentions.loading() {
            self.mentions.ignored.insert(user);
        }
    }

    pub(crate) fn mentions_ignore(&self, user: UserId) -> bool {
        self.mentions.ignored.contains(&user)
    }

    // The ✓ here, or RECENT_MENTION_DELETE: only the list's row goes.
    pub(crate) fn remove_mention(&mut self, id: MessageId, events: &mut Vec<StoreEvent>) {
        if self.mentions.loading() {
            self.mentions.removed.insert(id);
        }
        self.retain_mentions(|row| row.id != id, events);
    }

    pub(crate) fn retain_mentions(
        &mut self,
        keep: impl FnMut(&Message) -> bool,
        events: &mut Vec<StoreEvent>,
    ) {
        if self.take_mentions(keep) {
            events.push(StoreEvent::MentionsChanged);
        }
    }

    fn take_mentions(&mut self, mut keep: impl FnMut(&Message) -> bool) -> bool {
        let before = self.mentions.items.len();
        let mut answered = Vec::new();
        let unchecked = &mut self.mentions.unchecked;
        self.mentions.items.retain(|row| {
            let kept = keep(row);
            if !kept {
                unchecked.remove(&row.id);
                answered.extend(row.replied_to().map(|(channel, _)| channel));
            }
            kept
        });
        let took = self.mentions.items.len() < before;
        self.loosen_many(answered);
        took
    }
}

// A reaction heard while the page loaded may or may not be in it: a window's current copy counts
// every one.
fn take_current_reactions(
    list: &MentionsList,
    windows: &HashMap<ChannelId, Window>,
    rows: &mut [Arc<Message>],
) -> HashSet<(ChannelId, MessageId)> {
    let reacted: HashSet<(ChannelId, MessageId)> = list
        .missed
        .iter()
        .filter_map(|(channel, missed)| match missed {
            Missed::Reacted(id, _) => Some((*channel, *id)),
            _ => None,
        })
        .collect();
    let mut took = HashSet::new();
    for row in rows
        .iter_mut()
        .filter(|row| reacted.contains(&(row.channel_id, row.id)))
    {
        let current = (!list.unchecked.contains(&row.id))
            .then(|| {
                list.position(row.channel_id, row.id)
                    .map(|index| &list.items[index])
            })
            .flatten()
            .or_else(|| {
                windows
                    .get(&row.channel_id)
                    .and_then(|window| window.current_copy(row.id))
            });
        if let Some(current) = current {
            if current.reactions != row.reactions {
                *row = Arc::new(Message {
                    reactions: current.reactions.clone(),
                    ..(**row).clone()
                });
            }
            took.insert((row.channel_id, row.id));
        }
    }
    took
}
