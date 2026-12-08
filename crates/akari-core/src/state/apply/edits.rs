use std::sync::Arc;

use super::State;
use super::boxes::known_user;
use crate::gateway::MessageUpdate;
use crate::model::{self, ChannelId, MessageId, MessageType};
use crate::state::edits::{Ask, EditError, EditOutcome, MessageEdit, Shown, content_of};
use crate::state::events::StoreEvent;
use crate::state::replies::ReplyTarget;
use crate::state::types::{Delivery, Message};
use crate::state::windows::CachedMessages;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WantedEdit {
    pub(crate) channel: ChannelId,
    pub(crate) message: MessageId,
    // `false`: the message shows the text already; nothing to ask unless a request runs.
    pub(crate) changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditAsk {
    pub(crate) content: Box<str>,
    pub(crate) quiet_reply: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteStart {
    Request {
        channel: ChannelId,
        message: MessageId,
    },
    Discarded,
}

impl State {
    pub(crate) fn message_edit(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<MessageEdit> {
        self.edits.edit(channel, message)
    }

    pub(crate) fn deleting(&self, channel: ChannelId, message: MessageId) -> bool {
        self.edits.deleting(channel, message)
    }

    pub(crate) fn newest_editable_message(
        &self,
        channel: ChannelId,
        now_millis: i64,
    ) -> Option<MessageId> {
        let me = self.me()?;
        self.windows
            .messages(channel)
            .iter()
            .rev()
            .filter(|message| {
                message.author.id == me || message.kind == MessageType::ThreadStarterMessage
            })
            .find(|message| self.message_actions(channel, message.id, now_millis).edit)
            .map(|message| message.id)
    }

    // `None` where no row shows the message.
    pub(crate) fn edit_changes(
        &self,
        channel: ChannelId,
        row: MessageId,
        content: &str,
    ) -> Option<bool> {
        let shown = self
            .windows
            .shown_by_row(channel, row)
            .or_else(|| self.acted_on(channel, row))?;
        Some(self.edits.changes(&shown, content))
    }

    // `None` where the message's actions don't offer it, or for blank text on its own.
    pub(crate) fn want_edit(
        &mut self,
        channel: ChannelId,
        row: MessageId,
        content: &str,
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) -> Option<WantedEdit> {
        if !self.message_actions(channel, row, now_millis).edit {
            return None;
        }
        let shown = self
            .windows
            .shown_by_row(channel, row)
            .or_else(|| self.acted_on(channel, row))?;
        if content.trim().is_empty() && shown.attachments.is_empty() && shown.stickers.is_empty() {
            return None;
        }
        let (channel, message) = (shown.channel_id, shown.id);
        let failed = matches!(
            self.edits.edit(channel, message),
            Some(MessageEdit::Failed { .. })
        );
        let saved = self.edits.save(&shown, content);
        if let Some(text) = &saved.show {
            self.show_content(channel, message, text, events);
        }
        if saved.show.is_some() || failed {
            self.announce(channel, message, events);
        }
        Some(WantedEdit {
            channel,
            message,
            changed: saved.changed,
        })
    }

    // `None` when Discord has the saved text already, which ends the edit.
    pub(crate) fn ask_edit(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        events: &mut Vec<StoreEvent>,
    ) -> Option<EditAsk> {
        let shown = self.edits.edit(channel, message).is_some();
        match self.edits.ask(channel, message) {
            Ask::Send(content) => Some(EditAsk {
                content,
                quiet_reply: self.quiet_reply(channel, message),
            }),
            Ask::Settled(settled) => {
                self.show_settled(channel, message, &settled, events);
                if shown {
                    self.announce(channel, message, events);
                }
                None
            }
            Ask::Nothing => None,
        }
    }

    fn show_settled(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        settled: &Shown,
        events: &mut Vec<StoreEvent>,
    ) {
        match settled {
            Shown::Answer(update) => self.update_message((**update).clone(), events),
            Shown::Content(text, edited) => self.update_message(
                MessageUpdate {
                    edited_timestamp: edited.map(Some),
                    ..content_of(channel, message, text)
                },
                events,
            ),
        }
    }

    // The official client's rule (module 138399): a reply whose loaded target's author it
    // doesn't mention was sent without the ping.
    fn quiet_reply(&self, channel: ChannelId, message: MessageId) -> bool {
        let shown = self
            .windows
            .shown(channel, message)
            .or_else(|| self.windows.pinned(channel, message));
        let Some(shown) = shown else {
            return false;
        };
        let Some((target_channel, target)) = shown.replied_to() else {
            return false;
        };
        shown.kind == MessageType::Reply
            && match self.windows.reply_target(target_channel, target) {
                ReplyTarget::Loaded(preview) => !shown.mentions_user(preview.author.id),
                ReplyTarget::Deleted | ReplyTarget::NotLoaded => false,
            }
    }

    pub(crate) fn edit_answered(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        outcome: Result<Option<model::Message>, EditError>,
        events: &mut Vec<StoreEvent>,
    ) -> EditOutcome {
        let shown = self.edits.edit(channel, message).is_some();
        let answered = self.edits.answered(channel, message, outcome);
        match &answered {
            EditOutcome::Done(settled) => self.show_settled(channel, message, settled, events),
            // The gateway's MESSAGE_DELETE may have been missed; the thread's count waits for it.
            EditOutcome::Refused(EditError::Deleted, ..) => {
                self.remove_messages(channel, &[message], false, events);
                return answered;
            }
            EditOutcome::Refused(_, discord, gone) => {
                self.show_settled(channel, message, discord, events);
                if let Some((channel, message)) = *gone {
                    self.announce(channel, message, events);
                }
            }
            EditOutcome::Again | EditOutcome::Gone => return answered,
        }
        if shown {
            self.announce(channel, message, events);
        }
        answered
    }

    pub(crate) fn dismiss_edit(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        if self.edits.dismiss(channel, message) {
            self.announce(channel, message, events);
        }
    }

    // `None` where the message's actions don't offer it.
    pub(crate) fn begin_delete(
        &mut self,
        channel: ChannelId,
        row: MessageId,
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) -> Option<DeleteStart> {
        if !self.message_actions(channel, row, now_millis).delete {
            return None;
        }
        let failed = self
            .acted_on(channel, row)
            .is_some_and(|message| message.delivery == Delivery::Failed);
        if failed {
            self.windows.discard(channel, row, events);
            return Some(DeleteStart::Discarded);
        }
        let (channel, message) = self.shown_message(channel, row)?;
        self.edits.begin_delete(channel, message);
        self.announce(channel, message, events);
        Some(DeleteStart::Request { channel, message })
    }

    pub(crate) fn delete_answered(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        deleted: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        if !self.edits.end_delete(channel, message) {
            return;
        }
        if deleted {
            // The thread's count waits for the gateway's MESSAGE_DELETE, so it counts once.
            self.remove_messages(channel, &[message], false, events);
        } else {
            self.announce(channel, message, events);
        }
    }

    fn show_content(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        content: &str,
        events: &mut Vec<StoreEvent>,
    ) {
        // As of the edit the copies show, so a page newer than that keeps its own.
        let update = MessageUpdate {
            edited_timestamp: self.edits.edited_of(channel, message),
            ..content_of(channel, message, content)
        };
        self.update_message(update, events);
    }

    pub(super) fn update_message(&mut self, update: MessageUpdate, events: &mut Vec<StoreEvent>) {
        if self.update_latest(&update) {
            self.reread_boxes(update.channel_id, events);
        }
        self.update_first_message(&update, events);
        let channel = update.channel_id;
        self.windows.update(update, &self.entities.users, events);
        self.name_pin(channel, self.last_pin(channel), events);
    }

    pub(super) fn remove_messages(
        &mut self,
        channel: ChannelId,
        ids: &[MessageId],
        counted: bool,
        events: &mut Vec<StoreEvent>,
    ) {
        let mut boxes = counted && self.count_deleted(channel, ids);
        for id in ids {
            boxes |= self.delete_latest(channel, *id);
        }
        if boxes {
            self.reread_boxes(channel, events);
        }
        for id in ids {
            self.delete_first_message(channel, *id, events);
            self.windows.delete(channel, *id, events);
            self.edits.forget(channel, *id);
        }
    }

    // Only the message's edit or delete changed, which no copy shows.
    pub(super) fn announce(
        &self,
        channel: ChannelId,
        message: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        let rows = self
            .windows
            .message(channel, message)
            .into_iter()
            .chain(self.windows.starter_rows_showing(channel, message));
        for row in rows {
            let told = events.iter().any(|event| {
                matches!(event, StoreEvent::MessageUpdated(updated)
                    if updated.id == row.id && updated.channel_id == row.channel_id)
            });
            if !told {
                events.push(StoreEvent::MessageUpdated(row));
            }
        }
        let listed = self.windows.pinned(channel, message).is_some();
        let told = events.iter().any(|event| {
            matches!(event, StoreEvent::PinsChanged { channel_id } if *channel_id == channel)
        });
        if listed && !told {
            events.push(StoreEvent::PinsChanged {
                channel_id: channel,
            });
        }
    }

    // A page may have been read before Discord took the save, and its copies show the save.
    pub(super) fn show_saved_text(&mut self, message: &mut model::Message) {
        self.edits.newest_onto(message);
        self.edits.read(message);
        if let Some(text) = self.edits.saved_text(message.channel_id, message.id) {
            text.clone_into(&mut message.content);
        }
        if let Some(Some(referenced)) = &mut message.referenced_message {
            self.show_saved_text(referenced);
        }
    }

    // The disk has Discord's text, written while the save waited.
    pub(super) fn show_saved_text_in_cache(&self, cached: &mut CachedMessages) {
        let users = &self.entities.users;
        let mut intern = |user| known_user(user, users);
        for message in &mut cached.messages {
            // The file may be older than a save that settled since.
            if let Some(known) = self.edits.confirmed_of(message.channel_id, message.id)
                && known.edited_timestamp.flatten() > message.edited_timestamp
            {
                *message = Arc::new(message.patch(known.clone(), &mut intern));
            }
            if let Some(text) = self.edits.saved_text(message.channel_id, message.id)
                && *message.content != *text
            {
                Arc::make_mut(message).content = text.into();
            }
        }
        for (&(channel, message), target) in &mut cached.targets {
            if let ReplyTarget::Loaded(preview) = target
                && let Some(known) = self.edits.confirmed_of(channel, message)
            {
                *preview = Arc::new(preview.patch(known, &mut intern));
            }
            if let ReplyTarget::Loaded(preview) = target
                && let Some(text) = self.edits.saved_text(channel, message)
                && *preview.content != *text
            {
                Arc::make_mut(preview).content = text.into();
            }
        }
    }

    pub(super) fn target_with_discord_text(
        &self,
        channel: ChannelId,
        message: MessageId,
        target: &mut ReplyTarget,
    ) {
        if let ReplyTarget::Loaded(preview) = target
            && let Some(text) = self.edits.discord_text(channel, message)
            && *preview.content != *text
        {
            Arc::make_mut(preview).content = text.into();
        }
    }

    // A save Discord hasn't confirmed may still be refused.
    pub(super) fn with_discord_text(&self, message: &Arc<Message>) -> Arc<Message> {
        match self.edits.discord_text(message.channel_id, message.id) {
            Some(text) if *message.content != *text => {
                let mut cached = (**message).clone();
                cached.content = text.into();
                Arc::new(cached)
            }
            _ => message.clone(),
        }
    }
}
