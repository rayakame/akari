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
        self.keep_unsure(&gone);
        Some((gone.channel, gone.message))
    }

    // While the saved text is still to show, the copies keep it over Discord's.
    pub(crate) fn heard(&mut self, mut update: MessageUpdate) -> MessageUpdate {
        self.after_confirmed(&mut update);
        let Some(own) = self.find(update.channel_id, update.id) else {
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
        own.answer = Some(Box::new(edit_fields(&update)));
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
        let Some(own) = self.find(copy.channel_id, copy.id) else {
            return;
        };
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
    }

    // An edit that ends leaves the newest edit Discord took of its message for late copies.
    fn retire(&mut self, index: usize) -> OwnEdit {
        let own = self.edits.remove(index);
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
        let Some(Some(edited)) = update.edited_timestamp else {
            return;
        };
        let Some(known) = self.confirmed(update.channel_id, update.id) else {
            return;
        };
        if Some(edited) < known.edited_timestamp.flatten() {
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
            let gone = self.retire(index);
            self.keep_unsure(&gone);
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
        self.unsure.retain(|kept| *kept != (channel, message));
        self.deleting
            .retain(|deleting| *deleting != (channel, message));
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

fn edit_fields(update: &MessageUpdate) -> MessageUpdate {
    MessageUpdate {
        edited_timestamp: update.edited_timestamp,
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
