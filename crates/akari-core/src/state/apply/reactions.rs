use std::collections::VecDeque;
use std::sync::{Arc, LazyLock};

use super::State;
use crate::gateway::{MessageReaction, MessageReactionAddMany};
use crate::model::{ChannelId, ChannelType, MessageId, MessageType, ReactionType};
use crate::state::events::StoreEvent;
use crate::state::reactions::{self, Reaction, ReactionChange, ReactionEmoji};
use crate::state::types::Message;

static NONE: LazyLock<Arc<[Reaction]>> = LazyLock::new(|| Arc::new([]));

// Reactions that wait for late echoes once their requests are over; past it the oldest's show.
pub(super) const SETTLED_KEPT: usize = 16;

// What Discord has of the user's reactions with one emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Mine {
    normal: bool,
    burst: bool,
}

impl Mine {
    fn has(self, burst: bool) -> bool {
        if burst { self.burst } else { self.normal }
    }

    fn set(&mut self, burst: bool, mine: bool) {
        if burst {
            self.burst = mine;
        } else {
            self.normal = mine;
        }
    }

    fn any(self) -> bool {
        self.normal || self.burst
    }
}

// What the user does to their own reaction with an emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnChange {
    React,
    // The kind the store shows as theirs, the plain one first.
    Unreact,
    Remove { burst: bool },
}

impl OwnChange {
    // The kind taken back; `None` for a reaction.
    fn taken(self, shown: Mine) -> Option<bool> {
        match self {
            Self::React => None,
            Self::Unreact => Some(!shown.normal && shown.burst),
            Self::Remove { burst } => Some(burst),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Want {
    // A click added it and none took the plain one back since: met by either kind.
    mine: bool,
    // Every kind taken back since the requests began, wanted gone unless `mine`.
    taken: Mine,
}

impl Want {
    fn change(&mut self, taken: Option<bool>, changed: bool) {
        match taken {
            None => self.mine |= changed,
            Some(burst) => {
                self.taken.set(burst, true);
                if !burst {
                    self.mine = false;
                }
            }
        }
    }

    // Discord took the request: what it was asked for is no longer wanted.
    fn granted(&mut self, ask: ReactionAsk) {
        if ask.add {
            *self = Self::default();
        } else {
            self.taken.set(ask.burst, false);
        }
    }
}

// A request for the user's own reaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReactionAsk {
    pub(crate) add: bool,
    pub(crate) burst: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    ask: ReactionAsk,
    // The gateway told of it already.
    echoed: bool,
    // The echo arrived in an earlier gateway session, so a post-READY load may supersede `discord`.
    stale_echo: bool,
    // A click changed the wish since it was asked.
    clicked: bool,
}

// The user's reaction while requests for it run (the store shows their wish, the gateway's word
// is kept here), and after them while echoes of requests answered before them are due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnReaction {
    channel: ChannelId,
    message: MessageId,
    emoji: ReactionEmoji,
    // `None` once the requests are over.
    want: Option<Want>,
    discord: Mine,
    // The request on its way.
    asked: Option<Asked>,
    // Answered requests whose echoes are still to come, which then say nothing new.
    owed: VecDeque<ReactionAsk>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnHeard {
    Other,
    Active,
    Owed,
}

impl OwnReaction {
    fn is(&self, channel: ChannelId, message: MessageId, emoji: &ReactionEmoji) -> bool {
        self.channel == channel && self.message == message && self.emoji.same(emoji)
    }

    // `had` is what the store shows, which is what Discord has once the requests are over.
    fn click(&mut self, taken: Option<bool>, changed: bool, had: Mine) {
        if self.want.is_none() {
            self.discord = had;
        }
        self.want.get_or_insert_default().change(taken, changed);
        if let Some(asked) = &mut self.asked {
            asked.clicked = true;
        }
    }

    fn shown(&self) -> Mine {
        let Some(want) = self.want else {
            return self.discord;
        };
        let burst = self.discord.burst && !want.taken.burst;
        let normal = (self.discord.normal && !want.taken.normal) || (want.mine && !burst);
        Mine { normal, burst }
    }

    fn next(&self) -> Option<ReactionAsk> {
        let want = self.want?;
        if want.mine {
            return (!self.discord.any()).then_some(ReactionAsk {
                add: true,
                burst: false,
            });
        }
        [false, true]
            .into_iter()
            .find(|&burst| want.taken.has(burst) && self.discord.has(burst))
            .map(|burst| ReactionAsk { add: false, burst })
    }

    // How a gateway change relates to the user's own reaction slot for this emoji.
    fn hear(&mut self, change: &ReactionChange) -> OwnHeard {
        match change {
            ReactionChange::Add {
                emoji,
                burst,
                mine: true,
                ..
            } if self.emoji.same(emoji) => {
                if self.emoji.name.is_none() {
                    self.emoji.name.clone_from(&emoji.name);
                }
                let owed = self.told(ReactionAsk {
                    add: true,
                    burst: *burst,
                });
                if owed {
                    OwnHeard::Owed
                } else if self.want.is_some() {
                    OwnHeard::Active
                } else {
                    OwnHeard::Other
                }
            }
            ReactionChange::Remove {
                emoji,
                burst,
                mine: true,
            } if self.emoji.same(emoji) => {
                let owed = self.told(ReactionAsk {
                    add: false,
                    burst: *burst,
                });
                if owed {
                    OwnHeard::Owed
                } else if self.want.is_some() {
                    OwnHeard::Active
                } else {
                    OwnHeard::Other
                }
            }
            ReactionChange::RemoveEmoji(emoji) if self.emoji.same(emoji) => {
                self.cleared();
                OwnHeard::Other
            }
            ReactionChange::RemoveAll => {
                self.cleared();
                OwnHeard::Other
            }
            _ => OwnHeard::Other,
        }
    }

    // Whether it is the echo owed next for its kind, which says nothing new.
    fn told(&mut self, said: ReactionAsk) -> bool {
        let owed = self.owed.iter().position(|owed| owed.burst == said.burst);
        if let Some(index) = owed
            && self.owed[index] == said
        {
            self.owed.remove(index);
            return true;
        }
        self.owed.retain(|owed| owed.burst != said.burst);
        self.discord.set(said.burst, said.add);
        if let Some(asked) = &mut self.asked
            && asked.ask == said
        {
            asked.echoed = true;
            asked.stale_echo = false;
        }
        false
    }

    fn cleared(&mut self) {
        // Echoes still owed are of requests Discord made after the sweep: a kind they leave added
        // has to show them.
        for burst in [false, true] {
            let last = self.owed.iter().rev().find(|owed| owed.burst == burst);
            if last.is_some_and(|owed| owed.add) {
                self.owed.retain(|owed| owed.burst != burst);
            }
        }
        self.discord = Mine::default();
        if let Some(asked) = &mut self.asked
            && !asked.ask.add
        {
            asked.echoed = true;
            asked.stale_echo = false;
        }
    }

    // Whether Discord refused what would be asked for again, and any server-confirmed change
    // whose gateway echo has not arrived yet.
    fn answered(&mut self, done: bool, only_once: bool) -> (bool, Option<ReactionChange>) {
        let Some(Asked {
            ask,
            echoed,
            clicked,
            ..
        }) = self.asked.take()
        else {
            return (false, None);
        };
        // An echo before the answer is followed by everything the gateway said after it.
        let confirmed = if done && !echoed {
            self.discord.set(ask.burst, ask.add);
            self.owed.push_back(ask);
            Some(if ask.add {
                ReactionChange::Add {
                    emoji: self.emoji.clone(),
                    burst: ask.burst,
                    mine: true,
                    only_once,
                }
            } else {
                ReactionChange::Remove {
                    emoji: self.emoji.clone(),
                    burst: ask.burst,
                    mine: true,
                }
            })
        } else {
            None
        };
        // One request per click, as in the official client: what others did after its echo stands.
        if done
            && echoed
            && !clicked
            && let Some(want) = &mut self.want
        {
            want.granted(ask);
        }
        (!done && self.next() == Some(ask), confirmed)
    }

    fn fill_name(&mut self, name: Option<&str>) {
        if self.emoji.name.is_none()
            && let Some(name) = name
        {
            self.emoji.name = Some(name.into());
        }
    }

    fn sync_discord(&mut self, name: Option<&str>, wire: Mine) {
        self.fill_name(name);
        if self.owed.is_empty()
            && self
                .asked
                .is_none_or(|asked| !asked.echoed || asked.stale_echo)
        {
            self.discord = wire;
        }
    }

    fn push_wish_diff(&mut self, message: &Message, changes: &mut Vec<ReactionChange>) {
        let known = message
            .reactions()
            .iter()
            .find(|known| known.emoji.same(&self.emoji));
        if let Some(known) = known {
            self.fill_name(known.emoji.name.as_deref());
        }
        let current = known.map_or(Mine::default(), |known| Mine {
            normal: known.me,
            burst: known.me_burst,
        });
        let shown = self.shown();
        for burst in [false, true] {
            if shown.has(burst) == current.has(burst) {
                continue;
            }
            changes.push(if shown.has(burst) {
                ReactionChange::Add {
                    emoji: self.emoji.clone(),
                    burst,
                    mine: true,
                    only_once: false,
                }
            } else {
                ReactionChange::Remove {
                    emoji: self.emoji.clone(),
                    burst,
                    mine: true,
                }
            });
        }
    }

    // What is added goes first: an emoji that keeps a count keeps its place in the row.
    fn sort_changes(changes: &mut [ReactionChange]) {
        changes.sort_by_key(|change| matches!(change, ReactionChange::Remove { .. }));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    // The message the row shows.
    pub(crate) channel: ChannelId,
    pub(crate) message: MessageId,
    // With the name the message has it under.
    pub(crate) emoji: ReactionEmoji,
    // `false`: the store showed it as wanted already.
    pub(crate) changed: bool,
}

pub(super) struct WireReactions {
    message: MessageId,
    entries: Vec<(ReactionEmoji, Mine)>,
}

impl State {
    pub(crate) fn reactions(&self, channel: ChannelId, id: MessageId) -> Arc<[Reaction]> {
        let message = if !self.windows.is_checked(channel, id)
            && let Some(fresh) = self
                .fresh_preview_message(channel, id)
                .or_else(|| self.windows.current_pinned(channel, id).map(Some))
        {
            fresh
        } else {
            self.windows
                .message(channel, id)
                .or_else(|| self.windows.starter_of(channel, id))
                .or_else(|| self.preview_message(channel, id))
                .or_else(|| {
                    self.latest
                        .get(&channel)
                        .filter(|known| known.id == id)
                        .cloned()
                })
                .or_else(|| self.windows.pinned(channel, id))
                .or_else(|| self.windows.listed_mention(channel, id))
        };
        message
            // The client draws a thread's starter row without reactions (module 875282).
            .filter(|message| message.kind != MessageType::ThreadStarterMessage)
            .and_then(|message| message.reactions.clone())
            .unwrap_or_else(|| NONE.clone())
    }

    pub(crate) fn reactions_of(
        &self,
        channel: ChannelId,
        ids: &[MessageId],
    ) -> Vec<(MessageId, Arc<[Reaction]>)> {
        ids.iter()
            .map(|id| (*id, self.reactions(channel, *id)))
            .filter(|(_, reactions)| !reactions.is_empty())
            .collect()
    }
}

impl State {
    // The user reacts or takes their reaction back: every copy has it at once, as their own
    // dispatch would leave it. `None` where the message's actions don't offer it.
    pub(crate) fn want_reaction(
        &mut self,
        channel: ChannelId,
        row: MessageId,
        asked: &ReactionEmoji,
        change: OwnChange,
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) -> Option<Wanted> {
        if !asked.is_valid() {
            return None;
        }
        let actions = self.message_actions(channel, row, now_millis);
        let (shown, message) = self.shown_message(channel, row)?;
        let reactions = self.reactions(channel, row);
        let known = reactions.iter().find(|known| known.emoji.same(asked));
        let allowed = match known {
            Some(_) => actions.toggle_reaction,
            None => actions.react,
        };
        if !allowed {
            return None;
        }
        let had = known.map_or(Mine::default(), |known| Mine {
            normal: known.me,
            burst: known.me_burst,
        });
        let mut emoji = known.map_or(asked, |known| &known.emoji).clone();
        if emoji.name.is_none() {
            emoji.name.clone_from(&asked.name);
        }
        self.name_custom_emoji(&mut emoji);
        let taken = change.taken(had);
        let changed = taken.map_or(!had.any(), |burst| had.has(burst));
        let open = self
            .reacting
            .iter_mut()
            .find(|own| own.is(shown, message, &emoji));
        match open {
            Some(own) if own.want.is_some() || changed => own.click(taken, changed, had),
            None if changed => {
                let mut own = OwnReaction {
                    channel: shown,
                    message,
                    emoji: emoji.clone(),
                    want: None,
                    discord: had,
                    asked: None,
                    owed: VecDeque::new(),
                };
                own.click(taken, changed, had);
                self.reacting.push(own);
            }
            _ => {}
        }
        if changed && change == OwnChange::React {
            self.note_reaction(&emoji, now_millis);
        }
        if changed {
            let change = match taken {
                None => ReactionChange::Add {
                    emoji: emoji.clone(),
                    burst: false,
                    mine: true,
                    only_once: false,
                },
                Some(burst) => ReactionChange::Remove {
                    emoji: emoji.clone(),
                    burst,
                    mine: true,
                },
            };
            self.apply_reactions(shown, message, &[change], events);
        }
        Some(Wanted {
            channel: shown,
            message,
            emoji,
            changed,
        })
    }

    // The request that brings Discord to the user's wish, now on its way; `None` when Discord
    // has it so or granted it.
    pub(crate) fn ask_reaction(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
    ) -> Option<ReactionAsk> {
        let own = self
            .reacting
            .iter_mut()
            .find(|own| own.is(channel, message, emoji))?;
        let ask = own.next()?;
        own.asked = Some(Asked {
            ask,
            echoed: false,
            stale_echo: false,
            clicked: false,
        });
        Some(ask)
    }

    // `true`: Discord refused the user's wish as it stands, and asking again would repeat it.
    pub(crate) fn reaction_answered(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        done: bool,
    ) -> bool {
        let only_once = self.is_dm(channel);
        let Some((refused, confirmed)) = self
            .reacting
            .iter_mut()
            .find(|own| own.is(channel, message, emoji))
            .map(|own| own.answered(done, only_once))
        else {
            return false;
        };
        if let Some(confirmed) = confirmed {
            self.note_missed_reactions(channel, message, &[confirmed]);
        }
        refused
    }

    // The requests for the reaction are over: the store shows what Discord has.
    pub(crate) fn settle_reaction(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        events: &mut Vec<StoreEvent>,
    ) {
        let Some(index) = self
            .reacting
            .iter()
            .position(|own| own.is(channel, message, emoji))
        else {
            return;
        };
        let mut own = self.reacting.remove(index);
        own.want = None;
        own.asked = None;
        let change = |burst: bool| {
            if own.discord.has(burst) {
                ReactionChange::Add {
                    emoji: own.emoji.clone(),
                    burst,
                    mine: true,
                    only_once: false,
                }
            } else {
                ReactionChange::Remove {
                    emoji: own.emoji.clone(),
                    burst,
                    mine: true,
                }
            }
        };
        // What is added goes first: an emoji that keeps a count keeps its place in the row.
        let mut changes = [change(false), change(true)];
        OwnReaction::sort_changes(&mut changes);
        if !own.owed.is_empty() {
            self.reacting.push(own);
            let settled = self.reacting.iter().filter(|own| own.want.is_none());
            if settled.count() > SETTLED_KEPT
                && let Some(oldest) = self.reacting.iter().position(|own| own.want.is_none())
            {
                self.reacting.remove(oldest);
            }
        }
        self.apply_reactions(channel, message, &changes, events);
    }

    // A new session never brings the last one's echoes.
    pub(super) fn forget_echoes(&mut self) {
        self.reacting.retain(|own| own.want.is_some());
        for own in &mut self.reacting {
            own.owed.clear();
            if let Some(asked) = &mut own.asked
                && asked.echoed
            {
                asked.stale_echo = true;
            }
        }
    }

    pub(super) fn has_active_reactions(&self, channel: ChannelId) -> bool {
        self.reacting
            .iter()
            .any(|own| own.channel == channel && own.want.is_some())
    }

    pub(super) fn snapshot_wire_reactions<'a>(
        &self,
        channel: ChannelId,
        messages: impl Iterator<Item = (MessageId, &'a [crate::model::Reaction])>,
    ) -> Vec<WireReactions> {
        if !self.has_active_reactions(channel) {
            return Vec::new();
        }
        messages
            .filter(|(id, _)| {
                self.reacting
                    .iter()
                    .any(|own| own.channel == channel && own.want.is_some() && own.message == *id)
            })
            .map(|(message, reactions)| WireReactions {
                message,
                entries: reactions
                    .iter()
                    .filter_map(|known| {
                        let emoji = ReactionEmoji::from_wire(known.emoji.clone())?;
                        Some((
                            emoji,
                            Mine {
                                normal: known.me,
                                burst: known.me_burst,
                            },
                        ))
                    })
                    .collect(),
            })
            .collect()
    }

    // A page replaces the window's copy: wishes still asked show again so no pill flickers.
    pub(super) fn reconcile_reacting_after_load(
        &mut self,
        channel: ChannelId,
        wire_page: &[WireReactions],
        took_reactions: &[(MessageId, Option<ReactionEmoji>)],
        events: &mut Vec<StoreEvent>,
    ) {
        let windows = &self.windows;
        let reapply = collect_reacting_reapply(
            &mut self.reacting,
            channel,
            wire_page,
            took_reactions,
            |id| windows.message(channel, id),
        );
        for (message, changes) in reapply {
            self.apply_reactions(channel, message, &changes, events);
        }
    }

    pub(super) fn show_reacting_in_cache(
        &mut self,
        channel: ChannelId,
        messages: &mut [Arc<Message>],
    ) {
        if self.reacting.is_empty() {
            return;
        }
        for message in messages {
            let mut changes = Vec::new();
            for own in &mut self.reacting {
                if own.channel == channel && own.message == message.id && own.want.is_some() {
                    own.push_wish_diff(message, &mut changes);
                }
            }
            if !changes.is_empty() {
                OwnReaction::sort_changes(&mut changes);
                reactions::react(message, &changes);
            }
        }
    }

    // A preview replaces the post's copy: wishes still asked show again so no pill flickers.
    pub(super) fn reconcile_reacting_for_post_preview(
        &mut self,
        post: ChannelId,
        message: &mut Arc<Message>,
        reacted: Option<&[ReactionChange]>,
    ) {
        let id = post.cast();
        let affects_own = |emoji: &ReactionEmoji| {
            reacted.is_some_and(|changes| {
                changes.iter().any(|change| {
                    change
                        .own_scope()
                        .is_some_and(|scope| scope.is_none_or(|changed| changed.same(emoji)))
                })
            })
        };
        for own in &mut self.reacting {
            if own.channel != post || own.message != id || own.want.is_none() {
                continue;
            }
            let known = message
                .reactions()
                .iter()
                .find(|known| known.emoji.same(&own.emoji));
            let name = known.and_then(|known| known.emoji.name.as_deref());
            if affects_own(&own.emoji) {
                own.fill_name(name);
            } else {
                let loaded = known.map_or(Mine::default(), |known| Mine {
                    normal: known.me,
                    burst: known.me_burst,
                });
                own.sync_discord(name, loaded);
            }
        }
        if let Some(changes) = reacted {
            reactions::react(message, changes);
        }
        let mut changes = Vec::new();
        for own in &mut self.reacting {
            if own.channel != post || own.message != id || own.want.is_none() {
                continue;
            }
            own.push_wish_diff(message, &mut changes);
        }
        if !changes.is_empty() {
            OwnReaction::sort_changes(&mut changes);
            reactions::react(message, &changes);
        }
    }

    // As `reconcile_reacting_after_load`, on the pin copies alone.
    pub(super) fn reconcile_reacting_after_pins(
        &mut self,
        channel: ChannelId,
        wire_page: &[WireReactions],
        took_reactions: &[(MessageId, Option<ReactionEmoji>)],
        events: &mut Vec<StoreEvent>,
    ) {
        let windows = &self.windows;
        let reapply = collect_reacting_reapply(
            &mut self.reacting,
            channel,
            wire_page,
            took_reactions,
            |id| windows.pinned(channel, id),
        );
        for (message, changes) in reapply {
            self.windows.react_pins(channel, message, &changes, events);
        }
    }

    // As `reconcile_reacting_after_pins`, on the recent mentions' copies of one channel.
    pub(super) fn reconcile_reacting_after_mentions(
        &mut self,
        channel: ChannelId,
        wire_page: &[WireReactions],
        took_reactions: &[(MessageId, Option<ReactionEmoji>)],
        events: &mut Vec<StoreEvent>,
    ) {
        let windows = &self.windows;
        let reapply = collect_reacting_reapply(
            &mut self.reacting,
            channel,
            wire_page,
            took_reactions,
            |id| windows.listed_mention(channel, id),
        );
        for (message, changes) in reapply {
            self.windows
                .react_mentions(channel, message, &changes, events);
        }
    }

    fn reaction_change(&self, reaction: MessageReaction, add: bool) -> Option<ReactionChange> {
        // A poll vote (2), a sound (3) or a later type has no pill (module 225123).
        if let ReactionType::Unknown(_) = reaction.kind {
            return None;
        }
        let emoji = ReactionEmoji::from_wire(reaction.emoji)?;
        let burst = reaction.burst || reaction.kind == ReactionType::Burst;
        let mine = self.entities.me() == Some(reaction.user_id);
        Some(if add {
            ReactionChange::Add {
                emoji,
                burst,
                mine,
                only_once: self.is_dm(reaction.channel_id),
            }
        } else {
            ReactionChange::Remove { emoji, burst, mine }
        })
    }

    fn is_dm(&self, channel: ChannelId) -> bool {
        self.entities
            .channels
            .get(&channel)
            .is_some_and(|channel| channel.kind == ChannelType::Dm)
    }

    pub(super) fn reaction_event(
        &mut self,
        reaction: MessageReaction,
        add: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        let (channel, id) = (reaction.channel_id, reaction.message_id);
        if let Some(change) = self.reaction_change(reaction, add) {
            self.react(channel, id, &[change], events);
        }
    }

    pub(super) fn reactions_added(
        &mut self,
        many: MessageReactionAddMany,
        events: &mut Vec<StoreEvent>,
    ) {
        let me = self.entities.me();
        let only_once = self.is_dm(many.channel_id);
        let changes: Vec<ReactionChange> = many
            .reactions
            .into_iter()
            .filter_map(|item| Some((ReactionEmoji::from_wire(item.emoji)?, item.users)))
            .flat_map(|(emoji, users)| {
                users.into_iter().map(move |user| ReactionChange::Add {
                    emoji: emoji.clone(),
                    burst: false,
                    mine: me == Some(user),
                    only_once,
                })
            })
            .collect();
        self.react(many.channel_id, many.message_id, &changes, events);
    }

    pub(super) fn react(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
        events: &mut Vec<StoreEvent>,
    ) {
        let mut open: Vec<&mut OwnReaction> = self
            .reacting
            .iter_mut()
            .filter(|own| own.channel == channel && own.message == id)
            .collect();
        if open.is_empty() {
            self.note_missed_reactions(channel, id, changes);
            self.apply_reactions(channel, id, changes, events);
            return;
        }
        let mut missed = Vec::new();
        let mut shown = Vec::new();
        for change in changes {
            let mut heard = OwnHeard::Other;
            for slot in &mut open {
                match slot.hear(change) {
                    OwnHeard::Owed => heard = OwnHeard::Owed,
                    OwnHeard::Active if heard == OwnHeard::Other => heard = OwnHeard::Active,
                    _ => {}
                }
            }
            if heard != OwnHeard::Owed {
                missed.push(change.clone());
            }
            match change {
                change if heard == OwnHeard::Other => shown.push(change.clone()),
                ReactionChange::Add { emoji, .. } => {
                    shown.push(ReactionChange::Named(emoji.clone()));
                }
                _ => {}
            }
        }
        self.reacting
            .retain(|own| own.want.is_some() || !own.owed.is_empty());
        if !missed.is_empty() {
            self.note_missed_reactions(channel, id, &missed);
        }
        self.apply_reactions(channel, id, &shown, events);
    }

    fn note_missed_reactions(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
    ) {
        self.windows.note_missed_reactions(channel, id, changes);
        self.note_missed_first_message_reactions(channel, id, changes);
    }

    // Every copy of the message takes the changes; only what shows one says so.
    fn apply_reactions(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        changes: &[ReactionChange],
        events: &mut Vec<StoreEvent>,
    ) {
        if let Some(latest) = self.latest.get_mut(&channel).filter(|known| known.id == id) {
            reactions::react(latest, changes);
        }
        let row = self.windows.react(channel, id, changes, events);
        self.react_to_first_message(channel, id, changes, row, events);
    }
}

fn collect_reacting_reapply(
    reacting: &mut [OwnReaction],
    channel: ChannelId,
    wire_page: &[WireReactions],
    took_reactions: &[(MessageId, Option<ReactionEmoji>)],
    lookup: impl Fn(MessageId) -> Option<Arc<Message>>,
) -> Vec<(MessageId, Vec<ReactionChange>)> {
    let mut reapply = Vec::new();
    for own in reacting {
        if own.channel != channel || own.want.is_none() {
            continue;
        }
        let Some(wire_entry) = wire_page.iter().find(|entry| entry.message == own.message) else {
            continue;
        };
        let Some(message) = lookup(own.message) else {
            continue;
        };
        let wire_known = wire_entry
            .entries
            .iter()
            .find(|(emoji, _)| emoji.same(&own.emoji));
        let wire_name = wire_known.and_then(|(emoji, _)| emoji.name.as_deref());
        let kept_live = took_reactions.iter().any(|(id, emoji)| {
            *id == own.message && emoji.as_ref().is_none_or(|emoji| emoji.same(&own.emoji))
        });
        if kept_live {
            own.fill_name(wire_name);
        } else {
            let wire_mine = wire_known.map_or(Mine::default(), |(_, mine)| *mine);
            own.sync_discord(wire_name, wire_mine);
        }
        let mut changes = Vec::new();
        own.push_wish_diff(&message, &mut changes);
        if !changes.is_empty() {
            OwnReaction::sort_changes(&mut changes);
            reapply.push((own.message, changes));
        }
    }
    reapply
}

#[cfg(test)]
mod proptests;
