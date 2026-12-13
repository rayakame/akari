use std::sync::Arc;

use super::State;
use super::boxes::known_user;
use super::concern::{Concern, Place, Suppress};
use crate::gateway::PresenceStatus;
use crate::model::{
    self, ChannelId, ChannelType, MessageId, MessageReferenceType, MessageType, Timestamp,
};
use crate::state::edits::Admitted;
use crate::state::events::StoreEvent;
use crate::state::media::AgeGate;
use crate::state::notifications::{NotificationBody, NotificationKind, NotificationRecord};
use crate::state::settings::NotificationLevel;
use crate::state::types::{Channel, Message};

// The official client's `az` (module 551639): an empty part stays bare.
fn isolate(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("\u{2068}{text}\u{2069}")
    }
}

impl State {
    pub(crate) fn notification(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<Arc<NotificationRecord>> {
        self.notifications.get(channel, message)
    }

    pub(crate) fn notification_ids(&self, channel: ChannelId) -> Vec<MessageId> {
        self.notifications.ids(channel)
    }

    // A live message new to the user; `concern` is the message's in its channel.
    pub(super) fn notify_message(
        &mut self,
        message: &Admitted,
        concern: Option<Concern>,
        now: Timestamp,
        events: &mut Vec<StoreEvent>,
    ) {
        if !self.notifies(message, concern, now) {
            return;
        }
        let Some(channel) = self.entities.channels.get(&message.channel_id) else {
            return;
        };
        let users = &self.entities.users;
        let shown = Message::from_wire(message.clone(), &mut |user| known_user(user, users));
        let author = shown.author.clone();
        let record = NotificationRecord {
            message_id: message.id,
            channel_id: message.channel_id,
            guild_id: channel.guild_id,
            kind: NotificationKind::Message,
            title: self.notification_title(channel, message, author.display_name()),
            body: notification_body(message),
            author,
            message: Arc::new(shown),
        };
        self.notifications.arrive(record, message, events);
    }

    // RESUMED: what a resume replayed notifies if the rule still lets it, as things are now.
    pub(super) fn notify_replayed(&mut self, events: &mut Vec<StoreEvent>) {
        let now = Timestamp::from_unix_millis(self.now_millis());
        for replayed in self.notifications.end_replay() {
            let source = &replayed.source;
            let concern = self
                .entities
                .channels
                .get(&source.channel_id)
                .and_then(|channel| self.concern(channel, source, now));
            if self.notifies(source, concern, now) {
                self.notifications.deliver(replayed.record, events);
            }
        }
    }

    // The official client's `$` over its `K` (module 411238).
    fn notifies(&self, message: &model::Message, concern: Option<Concern>, now: Timestamp) -> bool {
        if message.flags & Message::SUPPRESS_NOTIFICATIONS != 0 {
            return false;
        }
        let channels = &self.entities.channels;
        let Some(channel) = channels.get(&message.channel_id) else {
            return false;
        };
        let (judged, concern) = if message.kind == MessageType::ThreadStarterMessage {
            let Some(parent) = channel.parent_id.and_then(|id| channels.get(&id)) else {
                return false;
            };
            (parent.id, self.concern(parent, message, now))
        } else {
            (channel.id, concern)
        };
        let Some(concern) = concern else {
            return false;
        };
        let held_back = concern.likely_spammer
            || self.age_gate(judged) != AgeGate::Open
            || self.status(now) == PresenceStatus::DoNotDisturb
            || self.quiet_mode(now)
            || concern.allows_no_messages()
            || concern.ignored_author
            || (self.focused && self.open.contains(&judged))
            || message.kind == MessageType::Changelog;
        if held_back {
            return false;
        }
        match concern.place {
            // Akari leaves out spam DMs too, which the official client lets through.
            Place::Dm { request, spam } if request || spam => return false,
            Place::GroupDm if concern.removal => return false,
            _ => {}
        }
        match concern.place {
            Place::Thread { joined, own, .. } => {
                if !joined || concern.muted.thread {
                    return false;
                }
                // Module 607508; a muted guild or channel stopped it above already.
                let inherited = if concern.muted.grandparent {
                    NotificationLevel::Nothing
                } else {
                    concern.level
                };
                match own.unwrap_or(inherited) {
                    NotificationLevel::AllMessages => true,
                    NotificationLevel::OnlyMentions => concern.mentions.any(Suppress::default()),
                    NotificationLevel::Nothing => false,
                }
            }
            // Every message only for those connected, which Akari never is.
            Place::Voice { .. } => concern.mentions.any(concern.suppress),
            Place::Dm { .. } | Place::GroupDm | Place::Channel { .. } => {
                concern.allows_all_messages() || concern.mentions.any(concern.suppress)
            }
        }
    }

    // The official client's `Z` (module 411238); a guild channel is only stored with its guild,
    // so a system message's place needs no check of its own.
    pub(super) fn notification_title(
        &self,
        channel: &Channel,
        message: &model::Message,
        name: &str,
    ) -> Box<str> {
        let channels = &self.entities.channels;
        let parent_of = |channel: &Channel| channel.parent_id.and_then(|id| channels.get(&id));
        let place = match channel.kind {
            ChannelType::GuildNews
            | ChannelType::GuildText
            | ChannelType::GuildVoice
            | ChannelType::NewsThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread => match parent_of(channel) {
                Some(parent) if message.kind == MessageType::ThreadStarterMessage => {
                    Some((&**parent, parent_of(parent)))
                }
                parent => Some((channel, parent)),
            },
            ChannelType::GroupDm => Some((channel, None)),
            _ => None,
        };
        let Some((place, parent)) = place else {
            return name.into();
        };
        let place = self.channel_name(place, true);
        if place.is_empty() {
            return name.into();
        }
        let parent = parent.map_or_else(String::new, |parent| {
            format!(", {}", isolate(&self.channel_name(parent, false)))
        });
        format!("{} ({}{parent})", isolate(name), isolate(&place)).into()
    }

    // The official client's `m1` (module 47167), with `#` and quotes where `prefixed`.
    fn channel_name(&self, channel: &Channel, prefixed: bool) -> String {
        let name = channel.name.as_deref().unwrap_or_default();
        match channel.kind {
            ChannelType::GroupDm if name.is_empty() => channel
                .recipients
                .iter()
                .filter_map(|id| self.entities.users.get(id))
                .map(|user| user.display_name())
                .collect::<Vec<_>>()
                .join(", "),
            ChannelType::GuildText | ChannelType::GuildNews if prefixed => format!("#{name}"),
            _ if prefixed && channel.is_thread() => format!("\"{name}\""),
            _ => name.to_owned(),
        }
    }
}

// The official client's order (module 411238): the first rule that applies.
pub(super) fn notification_body(message: &model::Message) -> NotificationBody {
    let forwarded = message
        .message_reference
        .as_ref()
        .is_some_and(|reference| reference.kind == MessageReferenceType::Forward);
    if forwarded {
        return NotificationBody::Forwarded;
    }
    if let Some(sticker) = message.sticker_items.first() {
        return NotificationBody::Sticker {
            name: sticker.name.as_str().into(),
        };
    }
    if let Some(poll) = &message.poll {
        return NotificationBody::Poll {
            question: poll.question.text.as_deref().unwrap_or_default().into(),
        };
    }
    if message.kind == MessageType::PollResult {
        let question = message
            .embeds
            .first()
            .and_then(|embed| {
                embed
                    .fields
                    .iter()
                    .find(|field| field.name == "poll_question_text")
            })
            .map_or("", |field| field.value.as_str());
        return NotificationBody::PollResult {
            question: question.into(),
        };
    }
    if !message.kind.is_user_message() {
        return NotificationBody::System;
    }
    if !message.content.is_empty() {
        return NotificationBody::Content;
    }
    if let Some(text) = message.embeds.first().and_then(embed_text) {
        return NotificationBody::Embed { text: text.into() };
    }
    if message.flags & Message::IS_VOICE_MESSAGE != 0 {
        return NotificationBody::VoiceMessage;
    }
    match message.attachments.first() {
        Some(attachment) => NotificationBody::Upload {
            file_name: upload_name(attachment).into(),
        },
        None => NotificationBody::Empty,
    }
}

fn embed_text(embed: &model::Embed) -> Option<String> {
    match (&embed.title, &embed.description) {
        (Some(title), Some(description)) => Some(format!("{title} {description}")),
        (None, Some(text)) | (Some(text), None) => Some(text.clone()),
        (None, None) => embed
            .fields
            .first()
            .map(|field| format!("{} {}", field.name, field.value)),
    }
}

// Module 465856: the title keeps the file's extension; a leading dot starts no extension.
fn upload_name(attachment: &model::Attachment) -> String {
    let Some(title) = &attachment.title else {
        return attachment.filename.clone();
    };
    let extension = attachment
        .filename
        .rfind('.')
        .filter(|at| *at > 0)
        .map_or("", |at| &attachment.filename[at..]);
    format!("{title}{extension}")
}
