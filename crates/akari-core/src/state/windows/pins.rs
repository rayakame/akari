use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Missed, Window, Windows, edit_is_newer, intern};
use crate::gateway::MessageUpdate;
use crate::model::{ChannelId, MessageId, MessageType, Timestamp, UserId};
use crate::state::apply::wall_millis;
use crate::state::edits::Admitted;
use crate::state::events::StoreEvent;
use crate::state::reactions::{Reaction, ReactionChange, ReactionEmoji, react};
use crate::state::types::{Message, User};

// The official client's page size.
pub(crate) const PINS_PAGE: u8 = 25;
const KEPT: usize = 10;
// Past this many changes heard while a page loads, the page fails rather than hold them all.
pub(crate) const MAX_MISSED: usize = 65_536;
const MISSED_SHRINK_THRESHOLD: usize = 1024;

/// A channel's pinned messages as loaded: see [`Store::pins`](crate::state::Store::pins).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PinsPage {
    /// The newest pin first, as Discord lists them.
    pub items: Vec<PinnedMessage>,
    /// Discord has pins after `items`, or hasn't said yet in this connection which of the last
    /// ones are still pinned: [`Account::load_more_pins`](crate::Account::load_more_pins) asks.
    pub has_more: bool,
    pub state: PinsState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PinnedMessage {
    /// Kept current by its edits and reactions, like a window's copy.
    pub message: Arc<Message>,
    /// When it was pinned; for a pin the gateway just brought, this device's clock until
    /// Discord names the time.
    pub pinned_at: Timestamp,
}

/// Where a channel's pins list stands in this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum PinsState {
    /// Not asked for in this connection, or Discord named a pin the list couldn't place
    /// ([`Account::load_pins`](crate::Account::load_pins) asks); items shown stay until the
    /// answer replaces them.
    #[default]
    NotLoaded,
    /// A page is on its way.
    Loading,
    /// As Discord listed them, kept current by the gateway.
    Loaded,
    /// The last page failed. Without items it isn't an empty list: nothing it shows is known.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinsLoad {
    First,
    More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PinsAsk {
    pub(crate) channel: ChannelId,
    pub(crate) before: Option<Timestamp>,
    ticket: u64,
    // The channel's newest pin when the first page was asked for, which its answer has seen.
    seen: Option<Timestamp>,
}

#[derive(Debug, Clone)]
#[cfg_attr(test, derive(PartialEq))]
struct Pin {
    message: Arc<Message>,
    pinned_at: Timestamp,
    // The gateway placed it and no page has listed it yet: a page without it predates the pin.
    live: bool,
    // `pinned_at` is Discord's, not this device's clock or the message's own time.
    named: bool,
    // Built from a copy that may have missed reactions, as a row from before the session.
    unchecked: bool,
}

#[derive(Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(super) struct PinsList {
    items: Vec<Pin>,
    // The first ones are this connection's; the rest an earlier one's until a page reaches them.
    confirmed: usize,
    more: bool,
    // Discord said no pins come after the last page.
    ended: bool,
    // A page of this connection landed.
    fresh: bool,
    state: PinsState,
    // Restored when the request is dropped.
    previous: PinsState,
    // The newest pin time of the channel's that the list has placed.
    newest: Option<Timestamp>,
    // The newest pin time Discord named since the last first page.
    heard: Option<Timestamp>,
    // Pin times heard that no pin the gateway placed took yet: each may be a pin the list lacks.
    waiting: u32,
    // How many of `waiting` were already pending when the in-flight first page began.
    covered_waiting: u32,
    // The page asked last: an answer to an earlier one is dropped.
    ticket: u64,
    // Changes while a page loads, which it may predate.
    missed: Vec<Missed>,
    // Set when `missed` hit `MAX_MISSED`: the in-flight page cannot be replayed accurately.
    missed_overflow: bool,
    used: u64,
}

impl PinsList {
    fn note_missed(&mut self, entry: Missed) {
        if self.missed_overflow {
            return;
        }
        if self.missed.len() >= MAX_MISSED {
            self.missed_overflow = true;
            self.missed = Vec::new();
            return;
        }
        self.missed.push(entry);
    }

    fn clear_missed(&mut self) {
        self.missed_overflow = false;
        self.missed.clear();
        if self.missed.capacity() > MISSED_SHRINK_THRESHOLD {
            self.missed.shrink_to_fit();
        }
    }

    pub(super) fn position(&self, id: MessageId) -> Option<usize> {
        self.items.iter().position(|pin| pin.message.id == id)
    }

    fn remove(&mut self, index: usize) -> Pin {
        let removed = self.items.remove(index);
        if index < self.confirmed {
            self.confirmed -= 1;
        }
        removed
    }

    fn wants(&self, load: PinsLoad, last_pin: Option<Timestamp>) -> bool {
        match (load, self.state) {
            (_, PinsState::Loading) => false,
            (PinsLoad::First, PinsState::NotLoaded) => true,
            // A later page is asked only with `more`, which a failure keeps: without it, a first
            // page failed.
            (PinsLoad::First, PinsState::Failed) if self.starts_over() || !self.more => true,
            (PinsLoad::First, _) => self.behind(last_pin),
            (PinsLoad::More, _) => self.more,
        }
    }

    // No page of this connection landed, or none of its pins is left to go on from.
    fn starts_over(&self) -> bool {
        !self.fresh || self.confirmed == 0
    }

    fn complete(&self) -> bool {
        self.fresh && self.ended && self.confirmed == self.items.len()
    }

    // Discord named a pin time the list hasn't placed: a pin the gateway never brought.
    fn behind(&self, last_pin: Option<Timestamp>) -> bool {
        self.waiting > 0 || last_pin.is_some_and(|pin| newer(pin, self.newest))
    }
}

fn newer(time: Timestamp, than: Option<Timestamp>) -> bool {
    than.is_none_or(|known| time.unix_millis() > known.unix_millis())
}

fn latest(times: impl IntoIterator<Item = Option<Timestamp>>) -> Option<Timestamp> {
    times
        .into_iter()
        .flatten()
        .max_by_key(|time| time.unix_millis())
}

impl Windows {
    // `last_pin`: the channel's newest pin time as Discord last said.
    pub(crate) fn pins(&self, channel: ChannelId, last_pin: Option<Timestamp>) -> PinsPage {
        let Some(list) = self.pins.get(&channel) else {
            return PinsPage::default();
        };
        let state = if self.reads_behind(channel, last_pin) {
            PinsState::NotLoaded
        } else {
            list.state
        };
        PinsPage {
            items: list
                .items
                .iter()
                .map(|pin| PinnedMessage {
                    message: pin.message.clone(),
                    pinned_at: pin.pinned_at,
                })
                .collect(),
            has_more: list.more,
            state,
        }
    }

    pub(crate) fn pinned(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        let list = self.pins.get(&channel)?;
        list.position(id)
            .map(|index| list.items[index].message.clone())
    }

    pub(crate) fn current_pinned(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        let list = self.pins.get(&channel)?;
        let index = list.position(id)?;
        (index < list.confirmed && !list.items[index].unchecked)
            .then(|| list.items[index].message.clone())
    }

    // Only this connection's pins outrank a copy, and an absence counts only in a complete list.
    pub(crate) fn listed_as_pinned(
        &self,
        channel: ChannelId,
        id: MessageId,
        last_pin: Option<Timestamp>,
    ) -> Option<bool> {
        let list = self.pins.get(&channel)?;
        match list.position(id) {
            Some(index) => (index < list.confirmed).then_some(true),
            None => (list.complete() && !list.behind(last_pin)).then_some(false),
        }
    }

    // `last_pin`: the channel's newest pin time as Discord last said.
    pub(crate) fn wants_pins(
        &self,
        channel: ChannelId,
        load: PinsLoad,
        last_pin: Option<Timestamp>,
    ) -> bool {
        match self.pins.get(&channel) {
            Some(list) => list.wants(load, last_pin),
            None => load == PinsLoad::First,
        }
    }

    pub(crate) fn begin_pins(
        &mut self,
        channel: ChannelId,
        load: PinsLoad,
        last_pin: Option<Timestamp>,
        events: &mut Vec<StoreEvent>,
    ) -> Option<PinsAsk> {
        if !self.wants_pins(channel, load, last_pin) {
            return None;
        }
        let list = match load {
            PinsLoad::First => self.pins.entry(channel).or_default(),
            PinsLoad::More => self.pins.get_mut(&channel)?,
        };
        let before = match load {
            PinsLoad::More if !list.starts_over() => list
                .items
                .iter()
                .take(list.confirmed)
                .rev()
                .find(|pin| pin.named && pin.pinned_at.iso_millis().is_some())
                .map(|pin| pin.pinned_at),
            _ => None,
        };
        self.pin_counter += 1;
        list.ticket = self.pin_counter;
        list.used = self.pin_counter;
        list.previous = list.state;
        list.state = PinsState::Loading;
        list.clear_missed();
        if before.is_none() {
            if list.fresh {
                if let Some(time) = last_pin.filter(|time| newer(*time, list.heard.or(list.newest)))
                {
                    list.heard = Some(time);
                    list.waiting += 1;
                }
            } else {
                list.heard = latest([list.heard, last_pin]);
            }
            list.covered_waiting = list.waiting;
        } else {
            list.covered_waiting = 0;
        }
        let ask = PinsAsk {
            channel,
            before,
            ticket: list.ticket,
            seen: last_pin.filter(|_| before.is_none()),
        };
        events.push(StoreEvent::PinsChanged {
            channel_id: channel,
        });
        self.evict_pins(channel, events);
        Some(ask)
    }

    fn evict_pins(&mut self, keep: ChannelId, events: &mut Vec<StoreEvent>) {
        while self.pins.len() > KEPT {
            let Some(oldest) = self
                .pins
                .iter()
                .filter(|(channel, _)| **channel != keep)
                .min_by_key(|(_, list)| list.used)
                .map(|(channel, _)| *channel)
            else {
                return;
            };
            self.drop_pins(oldest);
            events.push(StoreEvent::PinsChanged { channel_id: oldest });
        }
    }

    pub(crate) fn pins_asked(&self, ask: &PinsAsk) -> bool {
        self.asked(ask)
    }

    pub(crate) fn pins_missed_overflow(&self, ask: &PinsAsk) -> bool {
        self.asked(ask)
            && self
                .pins
                .get(&ask.channel)
                .is_some_and(|list| list.missed_overflow)
    }

    #[cfg(test)]
    pub(crate) fn pins_missed_capacity(&self, channel: ChannelId) -> usize {
        self.pins
            .get(&channel)
            .map_or(0, |list| list.missed.capacity())
    }

    fn asked(&self, ask: &PinsAsk) -> bool {
        self.pins
            .get(&ask.channel)
            .is_some_and(|list| list.ticket == ask.ticket && list.state == PinsState::Loading)
    }

    pub(crate) fn finish_pins(
        &mut self,
        ask: PinsAsk,
        items: Vec<(Admitted, Option<Timestamp>)>,
        has_more: bool,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) -> Vec<(MessageId, Option<ReactionEmoji>)> {
        if !self.asked(&ask) {
            return Vec::new();
        }
        if self.pins_missed_overflow(&ask) {
            self.end_pins(ask, None, events);
            return Vec::new();
        }
        let channel = ask.channel;
        let recent = self
            .windows
            .get(&channel)
            .map_or(&[][..], |window| window.messages.as_slice());
        let mut seen = HashSet::new();
        let mut arrived: Vec<_> = items
            .into_iter()
            .filter(|(message, _)| message.channel_id == channel && seen.insert(message.id))
            .map(|(mut wire, pinned_at)| {
                let referenced = wire.take_referenced();
                let message = Arc::new(Message::from_wire(wire, &mut |user| {
                    intern(user, users, recent)
                }));
                let pinned_at = pinned_at.filter(|ts| ts.iso_millis().is_some());
                let named = pinned_at.is_some();
                let pinned_at = pinned_at.unwrap_or(message.timestamp);
                (message, referenced, pinned_at, named)
            })
            .collect();
        // The edit times of the copies the page brought, a reply's message too.
        let mut brought: HashMap<MessageId, Option<Timestamp>> = arrived
            .iter()
            .map(|(message, ..)| (message.id, message.edited_timestamp))
            .collect();
        // Every reply names its message first, so one listed before it on the page answers it.
        let mut touched = HashSet::from([channel]);
        for (message, referenced, ..) in &mut arrived {
            if let Some(Some(original)) = referenced {
                brought
                    .entry(original.id)
                    .or_insert(original.edited_timestamp);
            }
            if message.kind != MessageType::ThreadStarterMessage
                && let Some(target_channel) =
                    self.keep_referenced(message, referenced.take(), self.misses, users, events)
            {
                touched.insert(target_channel);
            }
        }
        let mut page = Vec::with_capacity(arrived.len());
        for (message, _, pinned_at, named) in arrived {
            self.targets.arrived(&message, events);
            page.push(Pin {
                message,
                pinned_at,
                live: false,
                named,
                unchecked: false,
            });
        }
        let ended = !has_more;
        let cursor = page
            .iter()
            .rev()
            .find(|pin| pin.named)
            .map(|pin| pin.pinned_at);
        // Only a cursor that moves back pages on: another would ask for the same pins again.
        let more = !ended
            && cursor.is_some_and(|cursor| {
                ask.before
                    .is_none_or(|before| cursor.unix_millis() < before.unix_millis())
            });
        let window = self.windows.get(&channel);
        let Some(list) = self.pins.get_mut(&channel) else {
            return Vec::new();
        };
        let took = take_current_reactions(list, window, &mut page);
        let mut took_reactions: Vec<(MessageId, Option<ReactionEmoji>)> =
            took.iter().map(|&id| (id, None)).collect();
        let paged: HashSet<MessageId> = page.iter().map(|pin| pin.message.id).collect();
        let live: HashMap<MessageId, Pin> = list
            .items
            .iter()
            .filter(|pin| pin.live)
            .map(|pin| (pin.message.id, pin.clone()))
            .collect();
        touched.extend(
            list.items
                .iter()
                .filter_map(|pin| pin.message.replied_to().map(|(ch, _)| ch)),
        );
        reconcile(list, ask, page, more, ended, &paged);
        let mut listed: HashSet<MessageId> = list.items.iter().map(|pin| pin.message.id).collect();
        let mut missed = std::mem::take(&mut list.missed);
        list.missed_overflow = false;
        let mut newest_edit: HashMap<MessageId, Option<Timestamp>> = list
            .items
            .iter()
            .map(|pin| (pin.message.id, pin.message.edited_timestamp))
            .collect();
        let stale: Vec<bool> = missed
            .iter()
            .map(|missed| {
                let Missed::Updated(update) = missed else {
                    return false;
                };
                let Some(shown) = newest_edit.get_mut(&update.id) else {
                    return false;
                };
                if edit_is_newer(*shown, update) {
                    return true;
                }
                if let Some(Some(edit)) = update.edited_timestamp {
                    *shown = Some(edit);
                }
                false
            })
            .collect();
        // An unpin a repin follows: without the gateway's copy to put back, the page's stays.
        let mut repinned = HashSet::new();
        for (missed, is_stale) in missed.iter_mut().zip(stale).rev() {
            if is_stale {
                continue;
            }
            if let Missed::Updated(update) = missed {
                match update.pinned {
                    Some(true) => {
                        repinned.insert(update.id);
                    }
                    Some(false)
                        if repinned.contains(&update.id) && !live.contains_key(&update.id) =>
                    {
                        update.pinned = None;
                    }
                    _ => {}
                }
            }
        }
        let mut from_live = HashSet::new();
        for missed in missed {
            match &missed {
                Missed::Deleted(id) => self.targets.delete(channel, *id, events),
                Missed::Updated(update) => {
                    let page_is_newer = brought
                        .get(&update.id)
                        .is_some_and(|edit| edit_is_newer(*edit, update));
                    if !page_is_newer {
                        self.targets
                            .update(update, &mut |user| intern(user, users, &[]), events);
                    }
                }
                Missed::Reacted(..) => {}
            }
            replay(
                list,
                missed,
                &paged,
                &mut listed,
                &took,
                &mut from_live,
                &mut took_reactions,
                &live,
                users,
            );
        }
        list.state = PinsState::Loaded;
        events.push(StoreEvent::PinsChanged {
            channel_id: channel,
        });
        for target_channel in touched {
            self.loosen_targets(target_channel);
        }
        took_reactions
    }

    pub(crate) fn fail_pins(&mut self, ask: PinsAsk, events: &mut Vec<StoreEvent>) {
        self.end_pins(ask, None, events);
    }

    // The request was dropped before Discord answered: the page can be asked for again.
    pub(crate) fn abandon_pins(&mut self, ask: PinsAsk, events: &mut Vec<StoreEvent>) {
        let previous = self.pins.get(&ask.channel).map(|list| list.previous);
        self.end_pins(ask, previous, events);
    }

    fn end_pins(&mut self, ask: PinsAsk, state: Option<PinsState>, events: &mut Vec<StoreEvent>) {
        if !self.asked(&ask) {
            return;
        }
        if let Some(list) = self.pins.get_mut(&ask.channel) {
            list.state = state.unwrap_or(PinsState::Failed);
            list.covered_waiting = 0;
            list.clear_missed();
            events.push(StoreEvent::PinsChanged {
                channel_id: ask.channel,
            });
        }
    }

    pub(crate) fn name_pin(
        &mut self,
        channel: ChannelId,
        last_pin: Option<Timestamp>,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(list) = self.pins.get_mut(&channel) else {
            return;
        };
        if let Some(time) = last_pin.filter(|time| newer(*time, list.heard.or(list.newest))) {
            list.heard = Some(time);
            list.waiting += 1;
        }
        let Some(time) = last_pin.filter(|_| list.waiting > 0) else {
            return;
        };
        let index = list.items.iter().rposition(|pin| pin.live && !pin.named);
        let split = index.map(|index| list.items.split_at_mut(index));
        if let Some((newer, [pin, ..])) = split {
            pin.pinned_at = time;
            pin.named = true;
            // The unnamed pins before it came later: this device's clock may have put them earlier.
            for pin in newer
                .iter_mut()
                .filter(|pin| !pin.named && pin.pinned_at < time)
            {
                pin.pinned_at = time;
            }
            list.newest = latest([list.newest, Some(time)]);
            list.waiting -= 1;
            list.covered_waiting = list.covered_waiting.saturating_sub(1);
            events.push(StoreEvent::PinsChanged {
                channel_id: channel,
            });
        }
    }

    pub(crate) fn pins_channels(&self) -> impl Iterator<Item = ChannelId> + '_ {
        self.pins.keys().copied()
    }

    // `pins` reads such a list `NotLoaded`.
    pub(crate) fn reads_behind(&self, channel: ChannelId, last_pin: Option<Timestamp>) -> bool {
        self.pins
            .get(&channel)
            .is_some_and(|list| list.state == PinsState::Loaded && list.behind(last_pin))
    }

    // `known`: the window's, a held or a starter's copy of the message before the update, `true`
    // with a copy of this session.
    pub(super) fn update_pins(
        &mut self,
        update: &MessageUpdate,
        known: Option<(Arc<Message>, bool)>,
        users: &HashMap<UserId, Arc<User>>,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(list) = self.pins.get_mut(&update.channel_id) else {
            return;
        };
        if list.state == PinsState::Loading {
            list.note_missed(Missed::Updated(Box::new(update.clone())));
        }
        let mut interned = |user| intern(user, users, &[]);
        let mut removed_target = None;
        let changed = match (list.position(update.id), update.pinned) {
            (Some(index), Some(false)) => {
                if edited_after(&list.items[index].message, update) {
                    false
                } else {
                    removed_target = list.remove(index).message.replied_to().map(|(ch, _)| ch);
                    true
                }
            }
            (Some(index), _) => {
                let pin = &mut list.items[index];
                if edited_after(&pin.message, update) {
                    false
                } else {
                    let next = pin.message.patch(update.clone(), &mut interned);
                    let changed = next != *pin.message;
                    if changed {
                        pin.message = Arc::new(next);
                    }
                    changed
                }
            }
            // Pinned before and not listed: on a page not loaded yet.
            (None, Some(true)) => match known.filter(|(known, _)| {
                (!known.pinned || list.complete()) && !edited_after(known, update)
            }) {
                Some((known, current)) => {
                    let message = known.patch(update.clone(), &mut interned);
                    let now = Timestamp::from_unix_millis(wall_millis());
                    let front = list.items.first().map(|pin| pin.pinned_at);
                    list.items.insert(
                        0,
                        Pin {
                            message: Arc::new(message),
                            pinned_at: latest([Some(now), front]).unwrap_or(now),
                            live: true,
                            named: false,
                            unchecked: !current,
                        },
                    );
                    list.confirmed += 1;
                    true
                }
                None => false,
            },
            (None, _) => false,
        };
        if changed {
            events.push(StoreEvent::PinsChanged {
                channel_id: update.channel_id,
            });
        }
        if let Some(target_channel) = removed_target {
            self.loosen_targets(target_channel);
        }
    }

    pub(super) fn delete_pin(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(list) = self.pins.get_mut(&channel) else {
            return;
        };
        if list.state == PinsState::Loading {
            list.note_missed(Missed::Deleted(id));
        }
        let removed_target = if let Some(index) = list.position(id) {
            let removed = list.remove(index);
            events.push(StoreEvent::PinsChanged {
                channel_id: channel,
            });
            removed.message.replied_to().map(|(ch, _)| ch)
        } else {
            None
        };
        if let Some(target_channel) = removed_target {
            self.loosen_targets(target_channel);
        }
    }

    pub(super) fn note_missed_pins_reactions(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
    ) {
        let Some(list) = self.pins.get_mut(&channel) else {
            return;
        };
        if list.state == PinsState::Loading {
            for change in changes {
                list.note_missed(Missed::Reacted(id, change.clone()));
            }
        }
    }

    pub(crate) fn react_pins(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(list) = self.pins.get_mut(&channel) else {
            return;
        };
        if let Some(index) = list.position(id)
            && react(&mut list.items[index].message, changes)
        {
            events.push(StoreEvent::PinsChanged {
                channel_id: channel,
            });
        }
    }

    // A new session may have missed pins and unpins.
    pub(super) fn stale_pins(&mut self, events: &mut Vec<StoreEvent>) {
        let mut channels: Vec<ChannelId> = self.pins.keys().copied().collect();
        channels.sort_unstable();
        for channel in channels {
            let Some(list) = self.pins.get_mut(&channel) else {
                continue;
            };
            list.confirmed = 0;
            list.fresh = false;
            list.state = PinsState::NotLoaded;
            list.previous = PinsState::NotLoaded;
            list.waiting = 0;
            list.covered_waiting = 0;
            list.clear_missed();
            for pin in &mut list.items {
                pin.live = false;
            }
            events.push(StoreEvent::PinsChanged {
                channel_id: channel,
            });
        }
    }

    pub(super) fn drop_pins(&mut self, channel: ChannelId) {
        let Some(list) = self.pins.remove(&channel) else {
            return;
        };
        let answered: HashSet<ChannelId> = list
            .items
            .iter()
            .filter_map(|pin| pin.message.replied_to())
            .map(|(channel, _)| channel)
            .collect();
        for channel in answered {
            self.loosen_targets(channel);
        }
    }

    pub(crate) fn pinned_messages(&self) -> impl Iterator<Item = &Arc<Message>> {
        self.pins
            .values()
            .flat_map(|list| list.items.iter().map(|pin| &pin.message))
    }
}

// A copy of this session counted every reaction since; the page may or may not have them.
// Only for a message a reaction reached while the page loaded: the page is newer than any other
// copy, a history row unreconciled since a new session too.
fn take_current_reactions(
    list: &PinsList,
    window: Option<&Window>,
    page: &mut [Pin],
) -> HashSet<MessageId> {
    let reacted: HashSet<MessageId> = list
        .missed
        .iter()
        .filter_map(|missed| match missed {
            Missed::Reacted(id, _) => Some(*id),
            _ => None,
        })
        .collect();
    let current = |id: MessageId| -> Option<Option<Arc<[Reaction]>>> {
        let listed = list
            .items
            .iter()
            .take(list.confirmed)
            .find(|pin| pin.message.id == id)
            .filter(|pin| !pin.unchecked)
            .map(|pin| pin.message.reactions.clone());
        listed.or_else(|| Some(window?.current_copy(id)?.reactions.clone()))
    };
    let mut took = HashSet::new();
    for pin in page
        .iter_mut()
        .filter(|pin| reacted.contains(&pin.message.id))
    {
        if let Some(reactions) = current(pin.message.id) {
            if reactions != pin.message.reactions {
                pin.message = Arc::new(Message {
                    reactions,
                    ..(*pin.message).clone()
                });
            }
            took.insert(pin.message.id);
        }
    }
    took
}

// Pin times say which of the list's pins a page answers for.
fn reconcile(
    list: &mut PinsList,
    ask: PinsAsk,
    page: Vec<Pin>,
    more: bool,
    ended: bool,
    paged: &HashSet<MessageId>,
) {
    let was_complete = list.complete();
    let old = std::mem::take(&mut list.items);
    let confirmed = list.confirmed;
    let (newer, rest) = match ask.before {
        Some(_) => old.split_at(confirmed.min(old.len())),
        None => old.split_at(0),
    };
    let first = page.first().map(|pin| pin.pinned_at);
    let low = page
        .iter()
        .rev()
        .find(|pin| pin.named)
        .map(|pin| pin.pinned_at.unix_millis())
        .filter(|_| !ended);
    // Short of the page's last time, pins never held may lie between it and the old ones.
    let reached = low.is_some_and(|low| {
        rest.iter()
            .take(confirmed.saturating_sub(newer.len()))
            .any(|pin| !pin.live && pin.pinned_at.unix_millis() >= low)
    });
    let mut kept = Vec::new();
    let mut older = Vec::new();
    let mut older_confirmed = 0;
    for (index, pin) in rest.iter().enumerate() {
        if paged.contains(&pin.message.id) {
            continue;
        }
        // Short of the end, a page without a pin time covers none of the old pins.
        let below = !ended && low.is_none_or(|low| pin.pinned_at.unix_millis() < low);
        if pin.live && !(pin.named && below) {
            kept.push(pin.clone());
        } else if below {
            if reached && newer.len() + index < confirmed && older_confirmed == older.len() {
                older_confirmed += 1;
            }
            older.push(pin.clone());
        }
    }
    let newer: Vec<Pin> = newer
        .iter()
        .filter(|pin| !paged.contains(&pin.message.id))
        .cloned()
        .collect();
    list.confirmed = kept.len() + newer.len() + page.len() + older_confirmed;
    // Discord named their times: they go where those times are, not before newer pins.
    let (named, unnamed): (Vec<Pin>, Vec<Pin>) = kept.into_iter().partition(|pin| pin.named);
    let mut listed: Vec<Pin> = newer.into_iter().chain(page).collect();
    for pin in named {
        let at = listed
            .partition_point(|other| other.pinned_at.unix_millis() > pin.pinned_at.unix_millis());
        listed.insert(at, pin);
    }
    // In front, an unnamed pin's time is no earlier than the newest listed after it.
    let front = listed.first().map(|pin| pin.pinned_at);
    let unnamed = unnamed.into_iter().map(|mut pin| {
        pin.pinned_at = latest([Some(pin.pinned_at), front]).unwrap_or(pin.pinned_at);
        pin
    });
    let older_len = older.len();
    list.items = unnamed.chain(listed).chain(older).collect();
    let kept_end = was_complete && older_confirmed > 0 && older_confirmed == older_len;
    list.more = !kept_end && more;
    list.ended = ended || kept_end;
    list.fresh = true;
    list.newest = latest([list.newest, first, ask.seen]);
    if ask.before.is_none() {
        list.waiting = list.waiting.saturating_sub(list.covered_waiting);
        list.covered_waiting = 0;
        list.heard = if list.waiting == 0 {
            list.newest
        } else {
            latest([list.heard, list.newest])
        };
    }
}

// `live`: the pins the gateway had placed before the page landed.
#[allow(clippy::too_many_arguments)]
fn replay(
    list: &mut PinsList,
    missed: Missed,
    paged: &HashSet<MessageId>,
    listed: &mut HashSet<MessageId>,
    took: &HashSet<MessageId>,
    from_live: &mut HashSet<MessageId>,
    took_reactions: &mut Vec<(MessageId, Option<ReactionEmoji>)>,
    live: &HashMap<MessageId, Pin>,
    users: &HashMap<UserId, Arc<User>>,
) {
    match missed {
        Missed::Deleted(id) => {
            if listed.remove(&id)
                && let Some(index) = list.position(id)
            {
                list.remove(index);
            }
        }
        Missed::Reacted(id, change) => {
            if paged.contains(&id)
                && !took.contains(&id)
                && listed.contains(&id)
                && let Some(index) = list.position(id)
            {
                if !from_live.contains(&id) {
                    react(
                        &mut list.items[index].message,
                        std::slice::from_ref(&change),
                    );
                }
                if let Some(scope) = change.own_scope() {
                    took_reactions.push((id, scope.cloned()));
                }
            }
        }
        Missed::Updated(update) => {
            if !paged.contains(&update.id) {
                return;
            }
            let Some(index) = list.position(update.id) else {
                // An unpin replayed before took the page's copy: the gateway's repin after it stays.
                if update.pinned == Some(true)
                    && let Some(pin) = live.get(&update.id)
                {
                    let at = list.items.partition_point(|other| {
                        other.pinned_at.unix_millis() >= pin.pinned_at.unix_millis()
                    });
                    list.items.insert(at, pin.clone());
                    if at <= list.confirmed {
                        list.confirmed += 1;
                    }
                    listed.insert(update.id);
                    from_live.insert(update.id);
                }
                return;
            };
            if edited_after(&list.items[index].message, &update) {
                return;
            }
            if update.pinned == Some(false) {
                list.remove(index);
                listed.remove(&update.id);
                return;
            }
            let pin = &mut list.items[index];
            pin.message = Arc::new(
                pin.message
                    .patch(*update, &mut |user| intern(user, users, &[])),
            );
        }
    }
}

fn edited_after(message: &Message, update: &MessageUpdate) -> bool {
    edit_is_newer(message.edited_timestamp, update)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::model;
    use crate::state::windows::WindowLimits;

    const CH: ChannelId = ChannelId::new(1);
    const BASE_MILLIS: i64 = 1_790_000_000_000;

    fn ts(minute: u8) -> Timestamp {
        Timestamp::from_unix_millis(BASE_MILLIS + i64::from(minute) * 60_000)
    }

    const EDIT_BASE_MILLIS: i64 = 1_791_460_800_000; // 2026-10-08T12:00:00+00:00

    fn edit_ts(minute: u8) -> Timestamp {
        Timestamp::from_unix_millis(EDIT_BASE_MILLIS + i64::from(minute) * 60_000)
    }

    fn wire_author() -> model::User {
        model::User {
            id: UserId::new(7),
            username: "user7".to_owned(),
            discriminator: String::new(),
            global_name: None,
            avatar: None,
            avatar_decoration_data: None,
            primary_guild: None,
            bot: false,
            system: false,
            banner: None,
            accent_color: None,
            public_flags: 0,
        }
    }

    fn user7() -> Arc<User> {
        static USER7: std::sync::OnceLock<Arc<User>> = std::sync::OnceLock::new();
        USER7
            .get_or_init(|| Arc::new(User::from_wire(wire_author())))
            .clone()
    }

    fn wire_message(id: u64, pinned: bool, edited: Option<u8>) -> model::Message {
        model::Message {
            id: MessageId::new(id),
            channel_id: CH,
            guild_id: None,
            author: wire_author(),
            member: None,
            content: format!("m{id}"),
            timestamp: Timestamp::from_unix_millis(EDIT_BASE_MILLIS),
            edited_timestamp: edited.map(edit_ts),
            tts: false,
            mention_everyone: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            reactions: Vec::new(),
            sticker_items: Vec::new(),
            pinned,
            webhook_id: None,
            kind: MessageType::Default,
            flags: 0,
            message_reference: None,
            referenced_message: None,
            nonce: None,
            call: None,
            role_subscription_data: None,
            purchase_notification: None,
            actor: None,
            application: None,
            thread: None,
            poll: None,
            interaction_metadata: None,
        }
    }

    fn stored_message(id: u64, pinned: bool, edited: Option<u8>) -> Arc<Message> {
        Arc::new(Message::from_wire(
            wire_message(id, pinned, edited).into(),
            &mut |_| user7(),
        ))
    }

    fn pin_update(id: u64, pinned: bool, edited: Option<Option<u8>>) -> MessageUpdate {
        MessageUpdate {
            id: MessageId::new(id),
            channel_id: CH,
            guild_id: None,
            kind: None,
            author: None,
            webhook_id: None,
            content: None,
            edited_timestamp: edited.map(|inner| inner.map(edit_ts)),
            mention_everyone: None,
            mentions: None,
            mention_roles: None,
            attachments: None,
            embeds: None,
            sticker_items: None,
            pinned: Some(pinned),
            flags: None,
            call: None,
            thread: None,
        }
    }

    #[derive(Debug, Clone)]
    enum ReactKind {
        Add { mine: bool, burst: bool },
        Remove { mine: bool, burst: bool },
        RemoveEmoji,
        RemoveAll,
    }

    #[derive(Debug, Clone)]
    enum Op {
        BeginFirst(Option<u8>),
        BeginMore(Option<u8>),
        Finish {
            ask_pick: usize,
            items: Vec<(u8, Option<u8>, Option<u8>)>,
            has_more: bool,
        },
        Fail(usize),
        Abandon(usize),
        NamePin(Option<u8>),
        LivePin(u8, bool, Option<Option<u8>>),
        Edit(u8, Option<u8>),
        Unpin(u8, Option<Option<u8>>),
        React {
            id: u8,
            emoji_pick: u8,
            kind: ReactKind,
        },
        Delete(u8),
        Stale,
    }

    fn react_kind_strategy() -> impl Strategy<Value = ReactKind> {
        prop_oneof![
            (any::<bool>(), any::<bool>()).prop_map(|(mine, burst)| ReactKind::Add { mine, burst }),
            (any::<bool>(), any::<bool>())
                .prop_map(|(mine, burst)| ReactKind::Remove { mine, burst }),
            Just(ReactKind::RemoveEmoji),
            Just(ReactKind::RemoveAll),
        ]
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        let edited_field = prop::option::of(prop::option::of(1u8..=12));
        prop_oneof![
            prop::option::of(1u8..=12).prop_map(Op::BeginFirst),
            prop::option::of(1u8..=12).prop_map(Op::BeginMore),
            (
                0usize..4,
                prop::collection::vec(
                    (
                        1u8..=10,
                        prop::option::of(1u8..=12),
                        prop::option::of(1u8..=12)
                    ),
                    0..=4
                ),
                any::<bool>(),
            )
                .prop_map(|(ask_pick, items, has_more)| Op::Finish {
                    ask_pick,
                    items,
                    has_more,
                }),
            (0usize..4).prop_map(Op::Fail),
            (0usize..4).prop_map(Op::Abandon),
            prop::option::of(1u8..=12).prop_map(Op::NamePin),
            (1u8..=10, any::<bool>(), edited_field.clone())
                .prop_map(|(id, current, edited)| Op::LivePin(id, current, edited)),
            (1u8..=10, prop::option::of(1u8..=12)).prop_map(|(id, at)| Op::Edit(id, at)),
            (1u8..=10, edited_field).prop_map(|(id, edited)| Op::Unpin(id, edited)),
            (1u8..=10, 0u8..3, react_kind_strategy()).prop_map(|(id, emoji_pick, kind)| {
                Op::React {
                    id,
                    emoji_pick,
                    kind,
                }
            }),
            (1u8..=10).prop_map(Op::Delete),
            Just(Op::Stale),
        ]
    }

    fn assert_invariants(list: &PinsList) {
        assert!(list.confirmed <= list.items.len());
        assert!(list.covered_waiting <= list.waiting);
        if list.state != PinsState::Loading {
            assert_eq!(list.covered_waiting, 0);
            assert!(list.missed.is_empty());
            assert!(!list.missed_overflow);
        }
        let mut seen = HashSet::with_capacity(list.items.len());
        for pin in &list.items {
            assert!(
                seen.insert(pin.message.id),
                "duplicate pin id {}",
                pin.message.id.get()
            );
            if let Some(reactions) = pin.message.reactions.as_deref() {
                assert!(!reactions.is_empty());
                for reaction in reactions {
                    assert!(reaction.normal > 0 || reaction.burst > 0);
                    if reaction.me {
                        assert!(reaction.normal > 0);
                    }
                    if reaction.me_burst {
                        assert!(reaction.burst > 0);
                    }
                }
            }
        }
        if list.complete() {
            assert!(!list.more);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 512,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]
        #[test]
        fn pins_list_state_machine_invariants(ops in prop::collection::vec(op_strategy(), 1..40)) {
            let mut windows = Windows::new(WindowLimits { channels: 4, messages: 16 });
            let users = HashMap::new();
            let mut asks: Vec<PinsAsk> = Vec::new();
            let mut events = Vec::new();
            let emojis = [
                ReactionEmoji::unicode("👍"),
                ReactionEmoji::unicode("🔥"),
                ReactionEmoji::unicode("🎉"),
            ];

            for op in ops {
                events.clear();
                match op {
                    Op::BeginFirst(last) => {
                        if let Some(ask) = windows.begin_pins(CH, PinsLoad::First, last.map(ts), &mut events) {
                            asks.push(ask);
                        }
                    }
                    Op::BeginMore(last) => {
                        if let Some(ask) = windows.begin_pins(CH, PinsLoad::More, last.map(ts), &mut events) {
                            asks.push(ask);
                        }
                    }
                    Op::Finish { ask_pick, mut items, has_more } => {
                        if !asks.is_empty() {
                            let ask = asks[ask_pick % asks.len()];
                            items.sort_by_key(|a| std::cmp::Reverse(a.1));
                            let page = items
                                .into_iter()
                                .map(|(id, at, edited)| {
                                    (
                                        Admitted::from(wire_message(u64::from(id), true, edited)),
                                        at.map(ts),
                                    )
                                })
                                .collect();
                            windows.finish_pins(ask, page, has_more, &users, &mut events);
                        }
                    }
                    Op::Fail(pick) => {
                        if !asks.is_empty() {
                            let ask = asks[pick % asks.len()];
                            windows.fail_pins(ask, &mut events);
                        }
                    }
                    Op::Abandon(pick) => {
                        if !asks.is_empty() {
                            let ask = asks[pick % asks.len()];
                            windows.abandon_pins(ask, &mut events);
                        }
                    }
                    Op::NamePin(last) => {
                        windows.name_pin(CH, last.map(ts), &mut events);
                    }
                    Op::LivePin(id, current, edited) => {
                        let update = pin_update(u64::from(id), true, edited);
                        let known = Some((stored_message(u64::from(id), false, None), current));
                        windows.update_pins(&update, known, &users, &mut events);
                    }
                    Op::Edit(id, at) => {
                        let before = windows
                            .pins
                            .get(&CH)
                            .and_then(|list| list.items.iter().find(|p| p.message.id == MessageId::new(u64::from(id))))
                            .and_then(|pin| pin.message.edited_timestamp);
                        let update = MessageUpdate {
                            content: Some(format!("edited-{id}-{at:?}")),
                            pinned: None,
                            ..pin_update(u64::from(id), false, Some(at))
                        };
                        windows.update_pins(&update, None, &users, &mut events);
                        let after = windows
                            .pins
                            .get(&CH)
                            .and_then(|list| list.items.iter().find(|p| p.message.id == MessageId::new(u64::from(id))))
                            .and_then(|pin| pin.message.edited_timestamp);
                        if let Some(prev) = before {
                            assert!(after.is_some_and(|next| next >= prev));
                        }
                    }
                    Op::Unpin(id, edited) => {
                        let update = pin_update(u64::from(id), false, edited);
                        windows.update_pins(&update, None, &users, &mut events);
                    }
                    Op::React { id, emoji_pick, kind } => {
                        let emoji = emojis[usize::from(emoji_pick) % emojis.len()].clone();
                        let change = match kind {
                            ReactKind::Add { mine, burst } => ReactionChange::Add {
                                emoji,
                                burst,
                                mine,
                                only_once: false,
                            },
                            ReactKind::Remove { mine, burst } => ReactionChange::Remove {
                                emoji,
                                burst,
                                mine,
                            },
                            ReactKind::RemoveEmoji => ReactionChange::RemoveEmoji(emoji),
                            ReactKind::RemoveAll => ReactionChange::RemoveAll,
                        };
                        let mid = MessageId::new(u64::from(id));
                        windows.note_missed_pins_reactions(CH, mid, std::slice::from_ref(&change));
                        windows.react_pins(CH, mid, std::slice::from_ref(&change), &mut events);
                    }
                    Op::Delete(id) => {
                        windows.delete_pin(CH, MessageId::new(u64::from(id)), &mut events);
                    }
                    Op::Stale => {
                        windows.stale_pins(&mut events);
                        if let Some(list) = windows.pins.get(&CH) {
                            assert_eq!(list.waiting, 0);
                            assert_eq!(list.covered_waiting, 0);
                            assert_eq!(list.confirmed, 0);
                            assert!(!list.fresh);
                            assert_eq!(list.state, PinsState::NotLoaded);
                            assert!(list.items.iter().all(|pin| !pin.live));
                        }
                    }
                }
                if let Some(list) = windows.pins.get(&CH) {
                    assert_invariants(list);
                }
            }
        }
    }
}
