use std::ops::Deref;
use std::time::Duration;

use super::types::Message;
use crate::RequestError;
use crate::gateway::MessageUpdate;
use crate::model::{self, ChannelId, MessageId, Timestamp};

pub(crate) const FAILED_KEPT: usize = 16;
const CONFIRMED_KEPT: usize = 16;
const UNSURE_KEPT: usize = 64;

/// Why Discord didn't take an edit: see [`Account::edit_message`](crate::Account::edit_message).
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum EditError {
    /// AutoMod refused the new text (200000, 200001, 200002); `reason` is Discord's message.
    #[error("AutoMod refused the message")]
    MessageBlocked { reason: String },
    /// A published announcement may be edited three times an hour (20022).
    #[error("the message was edited as often as Discord allows for now")]
    TooManyEdits { retry_after: Option<Duration> },
    /// Discord refused for a missing permission or access, or for someone else's message.
    #[error("editing this message isn't allowed")]
    Forbidden,
    /// Discord doesn't know the message (10008): it was deleted.
    #[error("the message was deleted")]
    Deleted,
    /// Still rate limited after the one retry.
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    /// Anything else, also a refusal before asking (`InvalidRequest`, `TooLong`).
    #[error(transparent)]
    Request(RequestError),
}

/// The user's own edit of a message, while Discord hasn't taken it: see
/// [`Store::message_edit`](super::Store::message_edit).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum MessageEdit {
    /// The message shows the saved text, which Discord hasn't confirmed yet.
    Pending,
    /// Discord refused the edit: the message shows its text as Discord has it again, and
    /// `content` is the text the user saved, to edit again or dismiss.
    Failed { content: Box<str>, error: EditError },
}

#[derive(Debug, Clone)]
struct Asked {
    content: Box<str>,
    // The gateway showed it: Discord has it, whatever the answer says.
    seen: bool,
    // The gateway told of the message's text since it was asked.
    heard: bool,
    // `OwnEdit::unsure` before it was asked: a refusal changes nothing at Discord.
    was_unsure: bool,
    // `OwnEdit::saves` when it was asked.
    saves: u64,
}

#[derive(Debug, Clone)]
struct OwnEdit {
    channel: ChannelId,
    message: MessageId,
    // The text the user saved last.
    want: Box<str>,
    // A request may have changed Discord's text without word of it: `discord` can't be trusted.
    unsure: bool,
    // Discord's text and edit time as last heard, from the gateway or an answer.
    discord: Box<str>,
    edited: Option<Timestamp>,
    // The newest word's edit, an answer's, the gateway's or a page's, with its mentions: the
    // copies take it at the end, and it is kept as the message's confirmed edit.
    answer: Option<Box<MessageUpdate>>,
    asked: Option<Asked>,
    // The gateway showed `want`: the copies show what it says from then on.
    shown: bool,
    // Each save, also of the same text: one after the request was asked is a wish of its own.
    saves: u64,
    failed: Option<EditError>,
}

impl OwnEdit {
    fn is(&self, channel: ChannelId, message: MessageId) -> bool {
        self.channel == channel && self.message == message
    }

    fn shows_saved(&self) -> bool {
        self.failed.is_none() && !self.shown
    }

    fn settled(self) -> Shown {
        match self.answer {
            Some(answer) => Shown::Answer(answer),
            None => Shown::Content(self.discord, self.edited),
        }
    }
}

pub(crate) struct Saved {
    // `false`: nothing to ask, the message shows the text already.
    pub(crate) changed: bool,
    pub(crate) show: Option<Box<str>>,
}

pub(crate) enum Shown {
    Answer(Box<MessageUpdate>),
    // As of this edit time, none for a message never edited: a page newer than it keeps its own.
    Content(Box<str>, Option<Timestamp>),
}

pub(crate) enum Ask {
    Send(Box<str>),
    // Discord has the saved text already.
    Settled(Shown),
    Nothing,
}

pub(crate) enum EditOutcome {
    // A newer save goes next.
    Again,
    Done(Shown),
    // What Discord has, and the message whose refusal went for the limit.
    Refused(EditError, Shown, Option<(ChannelId, MessageId)>),
    // The message was deleted meanwhile.
    Gone,
}

// A wire message that shows the user's saves, as does the message it refers to. Only
// `Edits::admit` makes one, and a copy is converted from nothing else: no path can leave it out.
#[derive(Debug, Clone)]
pub(crate) struct Admitted(model::Message);

impl Admitted {
    pub(crate) fn into_inner(self) -> model::Message {
        self.0
    }

    pub(crate) fn take_referenced(&mut self) -> Option<Option<Admitted>> {
        let referenced = self.0.referenced_message.take()?;
        Some(referenced.map(|message| Admitted(*message)))
    }
}

impl Deref for Admitted {
    type Target = model::Message;

    fn deref(&self) -> &model::Message {
        &self.0
    }
}

#[cfg(test)]
impl From<model::Message> for Admitted {
    fn from(message: model::Message) -> Self {
        Self(message)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Edits {
    edits: Vec<OwnEdit>,
    deleting: Vec<(ChannelId, MessageId)>,
    // The newest edit Discord took of the last messages whose edit ended: a copy read or heard
    // before it, by a page, a fetch or a late gateway update, is older than what the user saw.
    confirmed: Vec<MessageUpdate>,
    // Messages whose refused edit went while a lost request may have reached Discord.
    unsure: Vec<(ChannelId, MessageId)>,
}

// The state's comparisons in tests; a refusal's error has no equality of its own.
#[cfg(test)]
impl PartialEq for Edits {
    fn eq(&self, other: &Self) -> bool {
        format!("{self:?}") == format!("{other:?}")
    }
}

impl Edits {
    fn find(&mut self, channel: ChannelId, message: MessageId) -> Option<&mut OwnEdit> {
        self.edits.iter_mut().find(|own| own.is(channel, message))
    }

    fn position(&self, channel: ChannelId, message: MessageId) -> Option<usize> {
        self.edits.iter().position(|own| own.is(channel, message))
    }

    pub(crate) fn edit(&self, channel: ChannelId, message: MessageId) -> Option<MessageEdit> {
        let own = self.edits.iter().find(|own| own.is(channel, message))?;
        match &own.failed {
            Some(error) => Some(MessageEdit::Failed {
                content: own.want.clone(),
                error: error.clone(),
            }),
            None => (!own.shown).then_some(MessageEdit::Pending),
        }
    }

    // Whether saving `content` would show anything or ask for anything: Discord may lack it.
    pub(crate) fn changes(&self, shown: &Message, content: &str) -> bool {
        let (channel, message) = (shown.channel_id, shown.id);
        match self.edits.iter().find(|own| own.is(channel, message)) {
            None => *shown.content != *content || self.unsure.contains(&(channel, message)),
            Some(own) if own.failed.is_some() => own.unsure || *own.discord != *content,
            // The copies show another device's edit since the gateway showed the saved text.
            Some(own) => *own.want != *content || (own.shown && *own.discord != *content),
        }
    }

    pub(crate) fn save(&mut self, shown: &Message, content: &str) -> Saved {
        let (channel, message) = (shown.channel_id, shown.id);
        let changed = self.changes(shown, content);
        let Some(index) = self.position(channel, message) else {
            if !changed {
                return Saved {
                    changed: false,
                    show: None,
                };
            }
            let unsure = self.unsure.contains(&(channel, message));
            self.unsure.retain(|kept| *kept != (channel, message));
            self.edits.push(OwnEdit {
                channel,
                message,
                want: content.into(),
                unsure,
                discord: shown.content.clone(),
                edited: shown.edited_timestamp,
                answer: None,
                asked: None,
                shown: false,
                saves: 0,
                failed: None,
            });
            return Saved {
                changed: true,
                show: Some(content.into()),
            };
        };
        let own = &mut self.edits[index];
        if own.failed.is_some() && !changed {
            self.retire(index);
            return Saved {
                changed: false,
                show: None,
            };
        }
        own.saves += 1;
        if changed {
            own.failed = None;
            own.want = content.into();
            own.shown = false;
        }
        Saved {
            changed,
            show: changed.then(|| content.into()),
        }
    }

    pub(crate) fn ask(&mut self, channel: ChannelId, message: MessageId) -> Ask {
        let Some(index) = self.position(channel, message) else {
            return Ask::Nothing;
        };
        let own = &mut self.edits[index];
        if own.failed.is_some() {
            return Ask::Nothing;
        }
        if !own.unsure && own.want == own.discord {
            return Ask::Settled(self.retire(index).settled());
        }
        own.asked = Some(Asked {
            content: own.want.clone(),
            seen: false,
            heard: false,
            was_unsure: own.unsure,
            saves: own.saves,
        });
        own.unsure = true;
        Ask::Send(own.want.clone())
    }

    pub(crate) fn answered(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        outcome: Result<Option<model::Message>, EditError>,
    ) -> EditOutcome {
        let Some(index) = self.position(channel, message) else {
            return EditOutcome::Gone;
        };
        let own = &mut self.edits[index];
        let Some(asked) = own.asked.take() else {
            return EditOutcome::Again;
        };
        // Whatever the gateway showed or a newer save wants, the message is gone.
        if let Err(EditError::Deleted) = outcome {
            let own = self.edits.remove(index);
            let gone = Shown::Content(own.discord, own.edited);
            return EditOutcome::Refused(EditError::Deleted, gone, None);
        }
        let outcome = match outcome {
            Err(_) if asked.seen => Ok(None),
            outcome => outcome,
        };
        match &outcome {
            Ok(answer) => {
                // Taken, but whether before or after what the gateway said since is unknown.
                own.unsure = answer.is_none() && asked.heard && !asked.seen;
                match answer {
                    Some(answer) if answer.edited_timestamp >= own.edited => {
                        own.discord = answer.content.as_str().into();
                        own.edited = answer.edited_timestamp;
                        own.answer = Some(Box::new(edit_of(answer.clone())));
                    }
                    Some(_) => {}
                    None if !asked.heard => {
                        own.discord.clone_from(&asked.content);
                        own.answer = None;
                        self.confirmed
                            .retain(|known| (known.channel_id, known.id) != (channel, message));
                    }
                    None => {}
                }
            }
            // A lost request may have reached Discord; a refusal changed nothing there.
            Err(EditError::Request(_)) => {}
            Err(_) => own.unsure = asked.was_unsure,
        }
        // The answer is for the newest save only: after another save, the next ask decides.
        if own.saves != asked.saves {
            return EditOutcome::Again;
        }
        match outcome {
            Ok(_) => EditOutcome::Done(self.retire(index).settled()),
            Err(error) => {
                own.failed = Some(error.clone());
                let discord = match &own.answer {
                    Some(answer) => Shown::Answer(answer.clone()),
                    None => Shown::Content(own.discord.clone(), own.edited),
                };
                // Last in line: the refusals past the limit go oldest first.
                let refused = self.edits.remove(index);
                self.edits.push(refused);
                let gone = self.keep_failed(channel, message);
                EditOutcome::Refused(error, discord, gone)
            }
        }
    }

    fn keep_failed(
        &mut self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<(ChannelId, MessageId)> {
        let failed = self.edits.iter().filter(|own| own.failed.is_some());
        if failed.count() <= FAILED_KEPT {
            return None;
        }
        let oldest = self
            .edits
            .iter()
            .position(|own| own.failed.is_some() && !own.is(channel, message))?;
        let gone = self.retire(oldest);
        Some((gone.channel, gone.message))
    }

    // While the saved text is still to show, the copies keep it over Discord's.
    pub(crate) fn heard(&mut self, mut update: MessageUpdate) -> MessageUpdate {
        let Some(own) = self.find(update.channel_id, update.id) else {
            self.after_confirmed(&mut update);
            return update;
        };
        let Some(content) = update.content.as_deref() else {
            return update;
        };
        let edited = update.edited_timestamp.unwrap_or(own.edited);
        // Older than an answer or a page already had: sent before this request was asked.
        if edited < own.edited {
            without_edit(&mut update);
            return update;
        }
        own.discord = content.into();
        own.edited = edited;
        own.answer = Some(Box::new(edit_fields(&update, edited)));
        if let Some(asked) = &mut own.asked {
            asked.heard = true;
            asked.seen |= *asked.content == *content;
        }
        own.shown |= *own.want == *content;
        if own.shows_saved() {
            update.content = Some(own.want.to_string());
        }
        update
    }

    // A copy may have been read before Discord took the save, and the copies show the save.
    pub(crate) fn admit(&mut self, mut message: model::Message) -> Admitted {
        if !self.is_empty() {
            self.show_saved_text(&mut message);
        }
        Admitted(message)
    }

    fn show_saved_text(&mut self, message: &mut model::Message) {
        self.newest_onto(message);
        self.read(message);
        if let Some(text) = self.saved_text(message.channel_id, message.id) {
            text.clone_into(&mut message.content);
        }
        if let Some(Some(referenced)) = &mut message.referenced_message {
            self.show_saved_text(referenced);
        }
    }

    // A copy read at any time, maybe before what the gateway said since: newer is Discord's.
    fn read(&mut self, copy: &model::Message) {
        if let Some(own) = self.find(copy.channel_id, copy.id) {
            let (content, edited) = (copy.content.as_str(), copy.edited_timestamp);
            if edited > own.edited {
                own.discord = content.into();
                own.edited = edited;
                own.answer = Some(Box::new(edit_of(copy.clone())));
                // As the gateway's word: what Discord had after the request went.
                if let Some(asked) = &mut own.asked {
                    asked.heard = true;
                    asked.seen |= *asked.content == *content;
                }
            }
            return;
        }
        // The disk's reply lines take the kept edit as it is: it is never older than a copy.
        if let Some(known) = self.confirmed(copy.channel_id, copy.id)
            && copy.edited_timestamp > known.edited_timestamp.flatten()
        {
            known.content = Some(copy.content.clone());
            known.edited_timestamp = Some(copy.edited_timestamp);
            known.mention_everyone = Some(copy.mention_everyone);
            known.mentions = Some(copy.mentions.clone());
            known.mention_roles = Some(copy.mention_roles.clone());
        }
    }

    // An edit that ends leaves the newest edit Discord took of its message for late copies.
    fn retire(&mut self, index: usize) -> OwnEdit {
        let own = self.edits.remove(index);
        self.keep_unsure(&own);
        let Some(newest) = own.answer.as_deref().cloned() else {
            return own;
        };
        self.confirmed
            .retain(|known| (known.channel_id, known.id) != (own.channel, own.message));
        if self.confirmed.len() == CONFIRMED_KEPT {
            self.confirmed.remove(0);
        }
        self.confirmed.push(newest);
        own
    }

    fn confirmed(&mut self, channel: ChannelId, message: MessageId) -> Option<&mut MessageUpdate> {
        self.confirmed
            .iter_mut()
            .find(|known| (known.channel_id, known.id) == (channel, message))
    }

    // Another device's edit that Discord took before a settled save may be heard after its answer.
    fn after_confirmed(&mut self, update: &mut MessageUpdate) {
        let Some(edited) = update.edited_timestamp else {
            return;
        };
        let Some(known) = self.confirmed(update.channel_id, update.id) else {
            return;
        };
        if edited < known.edited_timestamp.flatten() {
            without_edit(update);
        } else if update.content.is_some() {
            known.content.clone_from(&update.content);
            known.edited_timestamp = update.edited_timestamp;
            known.mention_everyone = update.mention_everyone;
            known.mentions.clone_from(&update.mentions);
            known.mention_roles.clone_from(&update.mention_roles);
        }
    }

    pub(crate) fn confirmed_of(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<&MessageUpdate> {
        // An edit that lasts, refused too, has the newest word itself.
        let live = self.edits.iter().find(|own| own.is(channel, message));
        live.and_then(|own| own.answer.as_deref()).or_else(|| {
            self.confirmed
                .iter()
                .find(|known| (known.channel_id, known.id) == (channel, message))
        })
    }

    // A copy read before the newest edit Discord took of a message the user saved gets that edit.
    fn newest_onto(&self, message: &mut model::Message) {
        let Some(known) = self.confirmed_of(message.channel_id, message.id) else {
            return;
        };
        let edited = known.edited_timestamp.flatten();
        if edited <= message.edited_timestamp {
            return;
        }
        message.edited_timestamp = edited;
        if let Some(content) = &known.content {
            content.clone_into(&mut message.content);
        }
        if let Some(everyone) = known.mention_everyone {
            message.mention_everyone = everyone;
        }
        if let Some(mentions) = &known.mentions {
            mentions.clone_into(&mut message.mentions);
        }
        if let Some(roles) = &known.mention_roles {
            roles.clone_into(&mut message.mention_roles);
        }
    }

    pub(crate) fn dismiss(&mut self, channel: ChannelId, message: MessageId) -> bool {
        let failed = self
            .edits
            .iter()
            .position(|own| own.is(channel, message) && own.failed.is_some());
        if let Some(index) = failed {
            let _ = self.retire(index);
        }
        failed.is_some()
    }

    fn keep_unsure(&mut self, gone: &OwnEdit) {
        if !gone.unsure {
            return;
        }
        if self.unsure.len() == UNSURE_KEPT {
            self.unsure.remove(0);
        }
        self.unsure.push((gone.channel, gone.message));
    }

    pub(crate) fn deleting(&self, channel: ChannelId, message: MessageId) -> bool {
        self.deleting.contains(&(channel, message))
    }

    pub(crate) fn begin_delete(&mut self, channel: ChannelId, message: MessageId) {
        if !self.deleting(channel, message) {
            self.deleting.push((channel, message));
        }
    }

    // Whether the delete was still on its way: not when the gateway's came first.
    pub(crate) fn end_delete(&mut self, channel: ChannelId, message: MessageId) -> bool {
        let before = self.deleting.len();
        self.deleting
            .retain(|deleting| *deleting != (channel, message));
        self.deleting.len() != before
    }

    pub(crate) fn forget(&mut self, channel: ChannelId, message: MessageId) {
        self.edits.retain(|own| !own.is(channel, message));
        self.confirmed
            .retain(|known| (known.channel_id, known.id) != (channel, message));
        self.unsure.retain(|kept| *kept != (channel, message));
        self.deleting
            .retain(|deleting| *deleting != (channel, message));
    }

    pub(crate) fn forget_channel(&mut self, channel: ChannelId) {
        self.edits.retain(|own| own.channel != channel);
        self.confirmed.retain(|known| known.channel_id != channel);
        self.unsure.retain(|(kept, _)| *kept != channel);
        self.deleting.retain(|(deleting, _)| *deleting != channel);
    }

    // What the disk cache writes instead of a save Discord hasn't confirmed.
    pub(crate) fn discord_text(&self, channel: ChannelId, message: MessageId) -> Option<&str> {
        self.showing_saved(channel, message)
            .map(|own| &*own.discord)
    }

    // The edit time Discord's text has, by what was heard.
    pub(crate) fn edited_of(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<Option<Timestamp>> {
        let own = self.edits.iter().find(|own| own.is(channel, message))?;
        Some(own.edited)
    }

    pub(crate) fn saved_text(&self, channel: ChannelId, message: MessageId) -> Option<&str> {
        self.showing_saved(channel, message).map(|own| &*own.want)
    }

    fn showing_saved(&self, channel: ChannelId, message: MessageId) -> Option<&OwnEdit> {
        self.edits
            .iter()
            .find(|own| own.is(channel, message) && own.shows_saved())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.confirmed.is_empty()
    }
}

// What an edit's answer changes on the copies; embeds, attachments and pins are the gateway's,
// which may have changed them since.
fn edit_of(message: model::Message) -> MessageUpdate {
    MessageUpdate {
        id: message.id,
        channel_id: message.channel_id,
        guild_id: None,
        kind: None,
        author: None,
        webhook_id: None,
        content: Some(message.content),
        edited_timestamp: Some(message.edited_timestamp),
        mention_everyone: Some(message.mention_everyone),
        mentions: Some(message.mentions),
        mention_roles: Some(message.mention_roles),
        attachments: None,
        embeds: None,
        sticker_items: None,
        pinned: None,
        flags: None,
        call: None,
        thread: None,
    }
}

fn edit_fields(update: &MessageUpdate, edited: Option<Timestamp>) -> MessageUpdate {
    MessageUpdate {
        edited_timestamp: Some(edited),
        mention_everyone: update.mention_everyone,
        mentions: update.mentions.clone(),
        mention_roles: update.mention_roles.clone(),
        ..content_of(
            update.channel_id,
            update.id,
            update.content.as_deref().unwrap_or(""),
        )
    }
}

// The rest of an update stays: embeds and the like are the gateway's whatever the edit's age.
fn without_edit(update: &mut MessageUpdate) {
    update.content = None;
    update.edited_timestamp = None;
    update.mention_everyone = None;
    update.mentions = None;
    update.mention_roles = None;
}

pub(crate) fn content_of(channel: ChannelId, message: MessageId, content: &str) -> MessageUpdate {
    MessageUpdate {
        id: message,
        channel_id: channel,
        guild_id: None,
        kind: None,
        author: None,
        webhook_id: None,
        content: Some(content.to_owned()),
        edited_timestamp: None,
        mention_everyone: None,
        mentions: None,
        mention_roles: None,
        attachments: None,
        embeds: None,
        sticker_items: None,
        pinned: None,
        flags: None,
        call: None,
        thread: None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use proptest::prelude::*;

    use super::*;
    use crate::model::Snowflake;
    use crate::state::User;

    const CH: ChannelId = Snowflake::new(10);
    const MSG: MessageId = Snowflake::new(100);

    const MSG_BASE_MILLIS: i64 = 1_794_740_400_000; // 2026-11-15T11:00:00+00:00
    const EDIT_BASE_MILLIS: i64 = 1_794_744_000_000; // 2026-11-15T12:00:00+00:00

    fn ts(step: u8) -> Timestamp {
        Timestamp::from_unix_millis(EDIT_BASE_MILLIS + i64::from(step) * 1_000)
    }

    fn wire_author() -> model::User {
        model::User {
            id: Snowflake::new(1),
            username: "alice".to_owned(),
            discriminator: "0".to_owned(),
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

    fn alice() -> Arc<User> {
        static ALICE: std::sync::OnceLock<Arc<User>> = std::sync::OnceLock::new();
        ALICE
            .get_or_init(|| Arc::new(User::from_wire(wire_author())))
            .clone()
    }

    fn wire_message(
        channel: ChannelId,
        id: MessageId,
        content: &str,
        edited: Option<u8>,
    ) -> model::Message {
        model::Message {
            id,
            channel_id: channel,
            guild_id: None,
            author: wire_author(),
            member: None,
            content: content.to_owned(),
            timestamp: Timestamp::from_unix_millis(MSG_BASE_MILLIS),
            edited_timestamp: edited.map(ts),
            tts: false,
            mention_everyone: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            reactions: Vec::new(),
            sticker_items: Vec::new(),
            pinned: false,
            webhook_id: None,
            kind: model::MessageType::Default,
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

    fn stored_message(
        channel: ChannelId,
        id: MessageId,
        content: &str,
        edited: Option<u8>,
    ) -> Message {
        let wire = wire_message(channel, id, content, edited);
        Message::from_wire(Admitted(wire), &mut |_| alice())
    }

    fn update_for(
        channel: ChannelId,
        id: MessageId,
        content: Option<&str>,
        edited: Option<Option<Timestamp>>,
    ) -> MessageUpdate {
        MessageUpdate {
            id,
            channel_id: channel,
            guild_id: None,
            kind: None,
            author: None,
            webhook_id: None,
            content: content.map(str::to_owned),
            edited_timestamp: edited,
            mention_everyone: None,
            mentions: None,
            mention_roles: None,
            attachments: None,
            embeds: None,
            sticker_items: None,
            pinned: None,
            flags: None,
            call: None,
            thread: None,
        }
    }

    // What callers see of each message, and the bounds on what is kept.
    fn check_invariants(edits: &Edits, keys: &[(ChannelId, MessageId)]) {
        let failed = edits.edits.iter().filter(|own| own.failed.is_some());
        assert!(
            failed.count() <= FAILED_KEPT,
            "failed edits past FAILED_KEPT"
        );
        assert!(
            edits.confirmed.len() <= CONFIRMED_KEPT,
            "confirmed past CONFIRMED_KEPT"
        );
        assert!(edits.unsure.len() <= UNSURE_KEPT, "unsure past UNSURE_KEPT");

        fn distinct(keys: &[(ChannelId, MessageId)]) -> bool {
            keys.iter()
                .enumerate()
                .all(|(i, key)| !keys[..i].contains(key))
        }
        let own: Vec<_> = edits
            .edits
            .iter()
            .map(|own| (own.channel, own.message))
            .collect();
        assert!(distinct(&own), "two edits of one message");
        let known: Vec<_> = edits
            .confirmed
            .iter()
            .map(|known| (known.channel_id, known.id))
            .collect();
        assert!(distinct(&known), "two confirmed edits of one message");
        assert!(distinct(&edits.unsure), "a message unsure twice");
        assert!(distinct(&edits.deleting), "a message deleting twice");

        for &(channel, message) in keys {
            let pending = matches!(edits.edit(channel, message), Some(MessageEdit::Pending));
            assert_eq!(edits.saved_text(channel, message).is_some(), pending);
            assert_eq!(edits.discord_text(channel, message).is_some(), pending);
        }
    }

    #[derive(Debug, Clone)]
    enum Op {
        Save(u8),
        Ask,
        AnswerSome {
            text: u8,
            ts: Option<u8>,
        },
        AnswerNone,
        Refused(u8),
        AnswerDeleted,
        Heard {
            text: Option<u8>,
            edited: Option<Option<u8>>,
        },
        Admit {
            text: u8,
            ts: Option<u8>,
        },
        AdmitReferenced {
            text: u8,
            ts: Option<u8>,
        },
        Dismiss,
        BeginDelete,
        EndDelete,
        Forget,
        ForgetChannel,
    }

    fn text_of(code: u8) -> &'static str {
        match code % 4 {
            0 => "alpha",
            1 => "beta",
            2 => "gamma",
            _ => "delta",
        }
    }

    fn refusal(code: u8) -> EditError {
        match code % 5 {
            0 => EditError::Forbidden,
            1 => EditError::MessageBlocked {
                reason: "blocked".to_owned(),
            },
            2 => EditError::TooManyEdits { retry_after: None },
            3 => EditError::RateLimited { retry_after: None },
            _ => EditError::Request(RequestError::UnexpectedResponse),
        }
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        prop_oneof![
            3 => any::<u8>().prop_map(Op::Save),
            3 => Just(Op::Ask),
            2 => (any::<u8>(), prop::option::of(1u8..=10)).prop_map(|(text, ts)| Op::AnswerSome { text, ts }),
            2 => Just(Op::AnswerNone),
            5 => any::<u8>().prop_map(Op::Refused),
            1 => Just(Op::AnswerDeleted),
            3 => (
                prop::option::of(any::<u8>()),
                prop::option::of(prop::option::of(1u8..=10)),
            )
                .prop_map(|(text, edited)| Op::Heard { text, edited }),
            2 => (any::<u8>(), prop::option::of(1u8..=10)).prop_map(|(text, ts)| Op::Admit { text, ts }),
            2 => (any::<u8>(), prop::option::of(1u8..=10))
                .prop_map(|(text, ts)| Op::AdmitReferenced { text, ts }),
            1 => Just(Op::Dismiss),
            1 => Just(Op::BeginDelete),
            1 => Just(Op::EndDelete),
            1 => Just(Op::Forget),
            1 => Just(Op::ForgetChannel),
        ]
    }

    fn apply_shown(shown: &mut Message, update: &Shown) {
        match update {
            Shown::Answer(answer) => {
                if let Some(content) = &answer.content {
                    shown.content = content.as_str().into();
                }
                if let Some(edited) = answer.edited_timestamp {
                    shown.edited_timestamp = edited;
                }
            }
            Shown::Content(content, edited) => {
                shown.content = content.clone();
                shown.edited_timestamp = *edited;
            }
        }
    }

    fn apply_outcome(shown: &mut Message, outcome: &EditOutcome) {
        if let EditOutcome::Done(settled) | EditOutcome::Refused(_, settled, _) = outcome {
            apply_shown(shown, settled);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 512,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn single_message_state_machine_invariants_and_drain(ops in prop::collection::vec(op_strategy(), 1..50)) {
            let mut edits = Edits::default();
            let mut shown = stored_message(CH, MSG, "alpha", None);
            let keys = [(CH, MSG)];

            for op in ops {
                match op {
                    Op::Save(code) => {
                        let candidate = text_of(code);
                        let changes = edits.changes(&shown, candidate);
                        let saved = edits.save(&shown, candidate);
                        prop_assert_eq!(saved.changed, changes);
                        if let Some(text) = saved.show {
                            shown.content = text;
                        }
                    }
                    Op::Ask => {
                        if let Ask::Settled(settled) = edits.ask(CH, MSG) {
                            apply_shown(&mut shown, &settled);
                        }
                    }
                    Op::AnswerSome { text, ts: stamp } => {
                        let answer = wire_message(CH, MSG, text_of(text), stamp);
                        apply_outcome(&mut shown, &edits.answered(CH, MSG, Ok(Some(answer))));
                    }
                    Op::AnswerNone => {
                        apply_outcome(&mut shown, &edits.answered(CH, MSG, Ok(None)));
                    }
                    Op::Refused(code) => {
                        apply_outcome(&mut shown, &edits.answered(CH, MSG, Err(refusal(code))));
                    }
                    Op::AnswerDeleted => {
                        let _ = edits.answered(CH, MSG, Err(EditError::Deleted));
                    }
                    Op::Heard { text, edited } => {
                        let out = edits.heard(update_for(
                            CH,
                            MSG,
                            text.map(text_of),
                            edited.map(|inner| inner.map(ts)),
                        ));
                        if let Some(content) = out.content {
                            shown.content = content.into();
                        }
                        if let Some(stamp) = out.edited_timestamp {
                            shown.edited_timestamp = stamp;
                        }
                    }
                    Op::Admit { text, ts: stamp } => {
                        let admitted = edits.admit(wire_message(CH, MSG, text_of(text), stamp));
                        let next = Message::from_wire(admitted, &mut |_| alice());
                        if next.edited_timestamp >= shown.edited_timestamp {
                            shown = next;
                        }
                    }
                    Op::AdmitReferenced { text, ts: stamp } => {
                        let mut outer = wire_message(CH, Snowflake::new(MSG.get() + 1), "reply", None);
                        outer.referenced_message =
                            Some(Some(Box::new(wire_message(CH, MSG, text_of(text), stamp))));
                        let mut admitted = edits.admit(outer);
                        let referenced = admitted
                            .take_referenced()
                            .flatten()
                            .expect("referenced message must be preserved");
                        if let Some(saved) = edits.saved_text(CH, MSG) {
                            prop_assert_eq!(referenced.content.as_str(), saved);
                        }
                    }
                    Op::Dismiss => {
                        let _ = edits.dismiss(CH, MSG);
                    }
                    Op::BeginDelete => edits.begin_delete(CH, MSG),
                    Op::EndDelete => {
                        let _ = edits.end_delete(CH, MSG);
                    }
                    Op::Forget => {
                        edits.forget(CH, MSG);
                        prop_assert!(edits.edit(CH, MSG).is_none());
                        prop_assert!(edits.is_empty());
                        prop_assert!(!edits.deleting(CH, MSG));
                    }
                    Op::ForgetChannel => {
                        edits.forget_channel(CH);
                        prop_assert!(edits.edit(CH, MSG).is_none());
                        prop_assert!(edits.is_empty());
                        prop_assert!(!edits.deleting(CH, MSG));
                    }
                }
                check_invariants(&edits, &keys);
            }

            // Discord answers the request on its way, if any, then each one still asked for.
            if !matches!(edits.edit(CH, MSG), Some(MessageEdit::Failed { .. })) {
                let in_flight = wire_message(CH, MSG, "alpha", Some(20));
                let _ = edits.answered(CH, MSG, Ok(Some(in_flight)));
                let mut answers = 0;
                while let Ask::Send(want) = edits.ask(CH, MSG) {
                    answers += 1;
                    prop_assert!(answers <= 2, "drain took more than 2 answers");
                    let answer = wire_message(CH, MSG, &want, Some(20 + answers));
                    let _ = edits.answered(CH, MSG, Ok(Some(answer)));
                }
                prop_assert!(edits.edit(CH, MSG).is_none());
                check_invariants(&edits, &keys);
            }
        }

        #[test]
        fn multi_message_capacity_bounds_hold(
            steps in prop::collection::vec((0u8..80, 0u8..10), 1..200)
        ) {
            let mut edits = Edits::default();
            let mut keys = Vec::new();
            for (i, kind) in steps {
                let id = Snowflake::new(1000 + u64::from(i));
                if !keys.contains(&(CH, id)) {
                    keys.push((CH, id));
                }
                match kind {
                    0 => {
                        let shown = stored_message(CH, id, "orig", None);
                        let _ = edits.save(&shown, "edited");
                    }
                    1 => {
                        let _ = edits.ask(CH, id);
                    }
                    2 => {
                        let answer = wire_message(CH, id, "edited", Some(5));
                        let _ = edits.answered(CH, id, Ok(Some(answer)));
                    }
                    3 => {
                        let _ = edits.answered(CH, id, Err(EditError::Request(RequestError::UnexpectedResponse)));
                    }
                    4 => {
                        let _ = edits.answered(CH, id, Err(EditError::Forbidden));
                    }
                    5 => {
                        let _ = edits.answered(
                            CH,
                            id,
                            Err(EditError::MessageBlocked {
                                reason: "blocked".to_owned(),
                            }),
                        );
                    }
                    6 => {
                        let _ = edits.heard(update_for(CH, id, Some("heard"), Some(Some(ts(6)))));
                    }
                    7 => {
                        let _ = edits.admit(wire_message(CH, id, "admitted", Some(7)));
                    }
                    8 => {
                        edits.begin_delete(CH, id);
                        let _ = edits.end_delete(CH, id);
                    }
                    _ => {
                        let _ = edits.dismiss(CH, id);
                    }
                }
                check_invariants(&edits, &keys);
            }
        }
    }
}
