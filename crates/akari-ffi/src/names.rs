use std::sync::Arc;

use akari_core::model::{ChannelId, ChannelType, GuildId, Permissions, RoleId, UserId};
use akari_core::state;

use crate::formatted::MentionName;

// Looked up on every read, so a rename needs no invalidation (D58).
pub(crate) struct Names<'a> {
    store: Option<&'a state::Store>,
    current: Option<Arc<state::CurrentUser>>,
    guild_id: Option<GuildId>,
    guild: Option<Arc<state::Guild>>,
    // A notification names channels the user can't view, as the client does (module 451909).
    notification: bool,
}

// A message names the users it mentions; a preview without it only its author, not a webhook.
#[derive(Clone, Copy)]
pub(crate) enum Speaker<'a> {
    Message(&'a state::Message),
    Author(Option<&'a state::User>),
}

fn known(name: &str) -> MentionName {
    MentionName::Known {
        name: name.to_owned(),
    }
}

impl<'a> Names<'a> {
    pub(crate) fn new(store: &'a state::Store, channel: ChannelId) -> Self {
        Self::in_guild(store, channel, None, false)
    }

    pub(crate) fn in_guild(
        store: &'a state::Store,
        channel: ChannelId,
        guild_id: Option<GuildId>,
        notification: bool,
    ) -> Self {
        let guild_id = store
            .channel(channel)
            .and_then(|channel| channel.guild_id)
            .or(guild_id);
        Self {
            store: Some(store),
            current: store.current_user(),
            guild_id,
            guild: guild_id.and_then(|guild| store.guild(guild)),
            notification,
        }
    }

    pub(crate) fn for_notification(
        store: &'a state::Store,
        channel: ChannelId,
        guild_id: Option<GuildId>,
    ) -> Self {
        Self::in_guild(store, channel, guild_id, true)
    }

    pub(crate) fn none() -> Self {
        Self {
            store: None,
            current: None,
            guild_id: None,
            guild: None,
            notification: false,
        }
    }

    // Discord sends the mentioned users with the message; no nicknames until a member cache.
    pub(crate) fn user(&self, id: UserId, message: &state::Message) -> MentionName {
        if let Some(user) = message.mentions.iter().find(|user| user.id == id) {
            return known(user.display_name());
        }
        let (Some(store), Some(current)) = (self.store, &self.current) else {
            return MentionName::NotLoaded;
        };
        if current.user.id == id {
            return known(current.user.display_name());
        }
        if message.author.id == id && message.webhook_id.is_none() {
            return known(message.author.display_name());
        }
        if let Some(user) = store.user(id) {
            return known(user.display_name());
        }
        match message.delivery {
            state::Delivery::Sent => MentionName::Missing,
            _ => MentionName::NotLoaded,
        }
    }

    // Without the message that mentions them: the user themself, the author, or a user the
    // store keeps.
    pub(crate) fn stored_user(&self, id: UserId, author: Option<&state::User>) -> MentionName {
        let (Some(store), Some(current)) = (self.store, &self.current) else {
            return MentionName::NotLoaded;
        };
        if current.user.id == id {
            return known(current.user.display_name());
        }
        if let Some(author) = author.filter(|author| author.id == id) {
            return known(author.display_name());
        }
        store
            .user(id)
            .map_or(MentionName::NotLoaded, |user| known(user.display_name()))
    }

    pub(crate) fn role(&self, id: RoleId) -> (MentionName, u32) {
        if self.current.is_none() {
            return (MentionName::NotLoaded, 0);
        }
        match (self.guild_id, &self.guild) {
            (Some(_), Some(guild)) => guild
                .roles
                .iter()
                .find(|role| role.id == id)
                .map_or((MentionName::Missing, 0), |role| {
                    (known(&role.name), role.color)
                }),
            // The guild is unavailable, or not in the store yet.
            (Some(_), None) => (MentionName::NotLoaded, 0),
            (None, _) => (MentionName::Missing, 0),
        }
    }

    pub(crate) fn channel(&self, id: ChannelId) -> (MentionName, Option<ChannelType>) {
        let Some(store) = self.store else {
            return (MentionName::NotLoaded, None);
        };
        let Some(channel) = store.channel(id) else {
            return match self.current {
                Some(_) => (MentionName::Missing, None),
                None => (MentionName::NotLoaded, None),
            };
        };
        let hidden = if self.notification {
            channel.is_obfuscated()
        } else {
            !store
                .permissions(id)
                .is_none_or(|permissions| permissions.contains(Permissions::VIEW_CHANNEL))
        };
        let name = if hidden {
            MentionName::NoAccess
        } else if let Some(name) = &channel.name {
            known(name)
        } else {
            let recipients: Vec<String> = channel
                .recipients
                .iter()
                .filter_map(|&user| store.user(user))
                .map(|user| user.display_name().to_owned())
                .collect();
            if recipients.is_empty() {
                MentionName::Missing
            } else {
                known(&recipients.join(", "))
            }
        };
        (name, Some(channel.kind))
    }
}
