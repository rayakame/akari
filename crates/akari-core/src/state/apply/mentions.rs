use std::collections::HashMap;
use std::sync::Arc;

use super::concern::{Concern, Mentions, Suppress, senders};
use super::{Entities, State};
use crate::model::{self, ChannelId, ChannelType, MessageId, MessageType, Permissions, UserId};
use crate::state::edits::Admitted;
use crate::state::events::StoreEvent;
use crate::state::types::{Channel, Message};
use crate::state::windows::{MentionsAsk, MentionsFilter, MentionsLoad, MentionsPage};

// What the official client's `G` (module 849171) reads of a message.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    kind: MessageType,
    author: UserId,
    mentions: Mentions,
    ignored: bool,
}

impl Candidate {
    // A listed row keeps no app command's user: only its author is checked.
    fn of_row(entities: &Entities, channel: &Channel, row: &Message) -> Self {
        Self {
            kind: row.kind,
            author: row.author.id,
            mentions: Mentions {
                direct: entities
                    .me()
                    .is_some_and(|me| row.mentions.iter().any(|user| user.id == me)),
                reply: false,
                everyone: row.mention_everyone,
                role: entities.mentions_my_role(channel.guild_id, &row.mention_roles),
            },
            ignored: entities.read_states.ignores(row.author.id),
        }
    }
}

// The official client's `G`: the mentions the list takes under its filter. No mute is checked.
fn takes(
    entities: &Entities,
    filter: MentionsFilter,
    channel: &Channel,
    candidate: Candidate,
) -> bool {
    // A poll's result can name the user's own poll (module 448761's SELF_MENTIONABLE_SYSTEM).
    let poll_result = candidate.kind == MessageType::PollResult;
    if !candidate.kind.is_user_message() && !poll_result {
        return false;
    }
    if channel.kind == ChannelType::Dm
        || filter
            .guild
            .is_some_and(|guild| channel.guild_id != Some(guild))
        || candidate.ignored
        || (!poll_result && entities.me() == Some(candidate.author))
    {
        return false;
    }
    candidate.mentions.any(Suppress {
        everyone: !filter.everyone,
        roles: !filter.roles,
    })
}

impl State {
    pub(crate) fn mentions(&self) -> MentionsPage {
        let mut page = self.windows.mentions();
        let mut visible = HashMap::new();
        page.items.retain(|row| {
            *visible
                .entry(row.channel_id)
                .or_insert_with(|| self.shows_mention(row))
        });
        page
    }

    // At the end of a write: one `MentionsChanged` at most, and one whenever the rows `mentions`
    // shows changed, as when a channel they wait for comes or goes with its server.
    pub(crate) fn note_mentions(&mut self, events: &mut Vec<StoreEvent>) {
        let mut told = false;
        events.retain(|event| {
            !matches!(event, StoreEvent::MentionsChanged) || !std::mem::replace(&mut told, true)
        });
        if !told && !self.mentions_dirty && !self.has_mention_timeout() {
            return;
        }
        self.mentions_dirty = false;
        let mut visible = HashMap::new();
        let shown: Vec<MessageId> = self
            .windows
            .mention_messages()
            .filter(|row| {
                *visible
                    .entry(row.channel_id)
                    .or_insert_with(|| self.shows_mention(row))
            })
            .map(|row| row.id)
            .collect();
        if shown == self.shown_mentions {
            return;
        }
        self.shown_mentions = shown;
        if !told {
            events.push(StoreEvent::MentionsChanged);
        }
    }

    fn has_mention_timeout(&self) -> bool {
        self.windows.mention_messages().any(|row| {
            self.entities
                .channels
                .get(&row.channel_id)
                .filter(|channel| channel.kind == ChannelType::PrivateThread)
                .and_then(|channel| channel.guild_id)
                .and_then(|guild| self.entities.members.get(&guild))
                .is_some_and(|member| member.communication_disabled_until.is_some())
        })
    }

    // Module 713024 draws no row for a channel it doesn't know, nor where module 874850's `$v`
    // holds: an age-restricted channel or server while the user may not see NSFW content.
    pub(super) fn shows_mention(&self, row: &Message) -> bool {
        let Some(channel) = self.entities.channels.get(&row.channel_id) else {
            return false;
        };
        let (restricted, server) = self.age_restricted(channel);
        self.may_view(channel) && (!(restricted || server) || self.nsfw_allowed() == Some(true))
    }

    // Akari's own: the client's row checks no permission.
    fn may_view(&self, channel: &Channel) -> bool {
        channel.guild_id.is_none()
            || self
                .permissions(channel.id, self.now_millis())
                .is_some_and(|permissions| permissions.contains(Permissions::VIEW_CHANNEL))
    }

    // A copy of the message the store has anywhere, the mentions list's too: images ask for it.
    pub(crate) fn stored_message(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.message(channel, id)
            .or_else(|| self.windows.listed_mention(channel, id))
    }

    pub(crate) fn wants_mentions(&self, load: MentionsLoad) -> bool {
        self.windows.wants_mentions(load)
    }

    pub(crate) fn begin_mentions(
        &mut self,
        load: MentionsLoad,
        events: &mut Vec<StoreEvent>,
    ) -> Option<MentionsAsk> {
        self.windows.begin_mentions(load, events)
    }

    pub(crate) fn finish_mentions(
        &mut self,
        ask: MentionsAsk,
        mut messages: Vec<model::Message>,
        received: usize,
        events: &mut Vec<StoreEvent>,
    ) {
        if !self.windows.mentions_asked(&ask) {
            return;
        }
        if self.windows.mentions_overflowed(&ask) {
            self.windows.fail_mentions(ask, events);
            return;
        }
        let oldest = messages.iter().map(|message| message.id).min();
        let (windows, read_states) = (&self.windows, &self.entities.read_states);
        messages.retain(|message| {
            !windows.mentions_gone_from(message.channel_id)
                && !senders(message)
                    .any(|user| read_states.ignores(user) || windows.mentions_ignore(user))
        });
        // As a history page does: a message that started a thread brings it.
        self.put_threads_of(&messages, events);
        let mut channels: Vec<ChannelId> =
            messages.iter().map(|message| message.channel_id).collect();
        channels.sort_unstable();
        channels.dedup();
        let wire: Vec<_> = channels
            .into_iter()
            .map(|channel| {
                let reactions = messages
                    .iter()
                    .filter(|message| message.channel_id == channel)
                    .map(|message| (message.id, message.reactions.as_slice()));
                (channel, self.snapshot_wire_reactions(channel, reactions))
            })
            .filter(|(_, wire)| !wire.is_empty())
            .collect();
        let admitted = messages
            .into_iter()
            .map(|message| self.edits.admit(message))
            .collect();
        // The rows that took a window's reactions, which the user's wishes then go over.
        let took = self.windows.finish_mentions(
            ask,
            admitted,
            received,
            oldest,
            &self.entities.users,
            events,
        );
        for (channel, wire) in wire {
            let took: Vec<_> = took
                .iter()
                .filter(|(took_channel, _, _)| *took_channel == channel)
                .map(|(_, id, scope)| (*id, scope.clone()))
                .collect();
            self.reconcile_reacting_after_mentions(channel, &wire, &took, events);
        }
        self.mentions_dirty = true;
        self.settle(self.now_millis(), events);
    }

    pub(crate) fn fail_mentions(&mut self, ask: MentionsAsk, events: &mut Vec<StoreEvent>) {
        self.windows.fail_mentions(ask, events);
    }

    pub(crate) fn abandon_mentions(&mut self, ask: MentionsAsk, events: &mut Vec<StoreEvent>) {
        self.windows.abandon_mentions(ask, events);
    }

    pub(crate) fn remove_mention(&mut self, message: MessageId, events: &mut Vec<StoreEvent>) {
        self.mentions_dirty = true;
        self.windows.remove_mention(message, events);
    }

    pub(crate) fn set_mentions_filter(
        &mut self,
        filter: MentionsFilter,
        events: &mut Vec<StoreEvent>,
    ) {
        self.mentions_dirty = true;
        let entities = &self.entities;
        self.windows.set_mentions_filter(
            filter,
            |row| {
                entities
                    .channels
                    .get(&row.channel_id)
                    .is_some_and(|channel| {
                        takes(
                            entities,
                            filter,
                            channel,
                            Candidate::of_row(entities, channel, row),
                        )
                    })
            },
            events,
        );
    }

    pub(crate) fn set_inbox_open(&mut self, open: bool, events: &mut Vec<StoreEvent>) {
        self.mentions_dirty = true;
        self.windows.set_inbox_open(open, events);
    }

    // Before the window takes the message: `concern` is `None` for a channel the store lacks.
    pub(super) fn live_mention(&self, message: &model::Message, concern: Option<Concern>) -> bool {
        let Some(concern) =
            concern.filter(|concern| concern.visible && self.windows.takes_mentions())
        else {
            return false;
        };
        let Some(channel) = self.entities.channels.get(&message.channel_id) else {
            return false;
        };
        let candidate = Candidate {
            kind: message.kind,
            author: message.author.id,
            mentions: concern.mentions,
            ignored: concern.ignored_author,
        };
        takes(
            &self.entities,
            self.windows.mentions_filter(),
            channel,
            candidate,
        )
    }

    pub(super) fn insert_mention(&mut self, message: Admitted, events: &mut Vec<StoreEvent>) {
        self.windows
            .insert_mention(message, &self.entities.users, events);
    }

    // A RELATIONSHIP_* that blocks or ignores the user also keeps them out of a page on its way.
    pub(super) fn relationship_changed(&mut self, user: UserId, events: &mut Vec<StoreEvent>) {
        if self.entities.read_states.ignores(user) {
            self.windows.ignore_in_mentions(user);
        }
        self.drop_ignored_mentions(events);
    }

    // A block or an ignore takes the author's rows, as the client's RELATIONSHIP_* do.
    pub(super) fn drop_ignored_mentions(&mut self, events: &mut Vec<StoreEvent>) {
        let read_states = &self.entities.read_states;
        self.windows
            .retain_mentions(|row| !read_states.ignores(row.author.id), events);
    }
}
