use super::State;
use crate::model::{self, ChannelType, MessageReferenceType, MessageType};
use crate::state::notifications::NotificationBody;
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
    // The official client's `Z` (module 411238); a guild channel is only stored with its guild,
    // so a system message's place needs no check of its own.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the notification rule reads it")
    )]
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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the notification rule reads it")
)]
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
