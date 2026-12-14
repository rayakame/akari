use super::State;
use crate::model::{self, ChannelId, ChannelType, GuildId, MessageType, Permissions, Timestamp};
use crate::state::badges::{opt_in_enabled, opted_in};
use crate::state::settings::NotificationLevel;
use crate::state::types::{Channel, User};

/// What a message is to the user: why it might concern them, where it is, and what mutes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Concern {
    pub(crate) mentions: Mentions,
    pub(crate) place: Place,
    pub(crate) muted: Muted,
    /// The badge's level: a thread's goes through its channel's category.
    pub(crate) level: NotificationLevel,
    /// The official client's `resolvedMessageNotifications` (module 543465): own, the direct
    /// parent's, the guild's.
    pub(crate) gate_level: NotificationLevel,
    pub(crate) suppress: Suppress,
    /// The author, or the user who ran the app's command, is blocked or ignored (module 994500).
    pub(crate) ignored_author: bool,
    /// The author has Discord's SPAMMER flag.
    pub(crate) likely_spammer: bool,
    /// The user may view the channel; always in DMs.
    pub(crate) visible: bool,
    /// Opt-in channels are on and neither the channel nor its parent is picked (module 543465).
    pub(crate) unpicked: bool,
    /// A group's RECIPIENT_REMOVE line.
    pub(crate) removal: bool,
    /// A thread whose parent channel isn't in the store.
    pub(crate) orphan: bool,
}

/// The mention tests before any suppression (module 451919).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Mentions {
    pub(crate) direct: bool,
    /// `direct` because it replies to the user's own message with the ping on.
    pub(crate) reply: bool,
    /// @everyone or @here.
    pub(crate) everyone: bool,
    /// One of the user's roles; never without their member.
    pub(crate) role: bool,
}

impl Mentions {
    // The official client's `bG` (module 451919).
    pub(crate) fn any(self, suppress: Suppress) -> bool {
        self.direct || (self.everyone && !suppress.everyone) || (self.role && !suppress.roles)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Suppress {
    pub(crate) everyone: bool,
    pub(crate) roles: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Dm {
        request: bool,
        spam: bool,
    },
    GroupDm {
        request: bool,
        spam: bool,
    },
    /// Text, announcement, forum and media channels.
    Channel {
        guild: GuildId,
    },
    /// Voice and stage chats: all messages notify only those connected (module 411238).
    Voice {
        guild: GuildId,
    },
    Thread {
        guild: GuildId,
        joined: bool,
        /// The member's own level.
        own: Option<NotificationLevel>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Muted {
    pub(crate) guild: bool,
    /// A channel's category, a thread's channel: `isCategoryMuted` (module 543465).
    pub(crate) parent: bool,
    /// The channel's own override; a DM's own mute.
    pub(crate) channel: bool,
    /// The thread member's own mute.
    pub(crate) thread: bool,
    /// A thread's channel's category, which only the thread's inheritance sees (module 607508).
    pub(crate) grandparent: bool,
}

/// Why a message adds to the red count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counted {
    Mention,
    /// Only because every message counts here: low importance, off the Dock (module 217366).
    EveryMessage,
}

impl Concern {
    // Mutes take no mention away, as in the official client.
    pub(crate) fn counts(&self, every_message: bool) -> Option<Counted> {
        if self.ignored_author {
            return None;
        }
        let muted_here = self.muted.channel || self.muted.thread;
        let (joined, voice) = match self.place {
            Place::Dm { .. } | Place::GroupDm { .. } => {
                return (!self.removal && (self.mentions.any(self.suppress) || !muted_here))
                    .then_some(Counted::Mention);
            }
            Place::Thread { joined, .. } => (joined, false),
            Place::Voice { .. } => (true, true),
            Place::Channel { .. } => (true, false),
        };
        let all_messages = match self.place {
            Place::Thread {
                own: Some(level), ..
            } => level == NotificationLevel::AllMessages,
            Place::Thread { own: None, .. } => {
                !self.orphan
                    && !self.muted.parent
                    && !self.muted.grandparent
                    && self.level == NotificationLevel::AllMessages
            }
            _ => self.level == NotificationLevel::AllMessages,
        };
        let every = every_message && !voice && !muted_here && !self.muted.guild && all_messages;
        if !self.visible {
            None
        } else if self.mentions.direct || (joined && self.mentions.any(self.suppress)) {
            Some(Counted::Mention)
        } else {
            (joined && every).then_some(Counted::EveryMessage)
        }
    }

    /// The official client's `allowNoMessages` (module 543465): nothing here may notify.
    pub(crate) fn allows_no_messages(&self) -> bool {
        self.muted.guild
            || self.muted.parent
            || self.muted.channel
            || self.gate_level == NotificationLevel::Nothing
            || self.unpicked
    }

    /// The official client's `allowAllMessages` (module 543465): every message here may notify.
    pub(crate) fn allows_all_messages(&self) -> bool {
        !(self.muted.guild || self.muted.parent || self.muted.channel)
            && self.gate_level == NotificationLevel::AllMessages
            && !self.unpicked
    }
}

impl State {
    pub(super) fn channel_visible(&self, channel: &Channel, now_millis: i64) -> bool {
        let Some(guild) = channel.guild_id else {
            return true;
        };
        let timeout_sensitive = channel.kind == ChannelType::PrivateThread
            && !channel.thread.as_deref().is_some_and(|info| info.joined())
            && self
                .entities
                .members
                .get(&guild)
                .is_some_and(|member| member.communication_disabled_until.is_some());
        if !timeout_sensitive
            && !self.dirty.touches(channel.id, Some(guild))
            && let Some(visible) = self.badges.visible(channel.id)
        {
            return visible;
        }
        self.entities
            .permissions(channel.id, now_millis)
            .is_some_and(|permissions| permissions.contains(Permissions::VIEW_CHANNEL))
    }

    // `None` without the current user, whom a message would concern.
    pub(super) fn concern(
        &self,
        channel: &Channel,
        message: &model::Message,
        now: Timestamp,
    ) -> Option<Concern> {
        let me = self.entities.me()?;
        let entities = &self.entities;
        let settings = entities.settings.guild(channel.guild_id);
        let muted = |id: Option<ChannelId>| {
            id.and_then(|id| settings?.channels.get(&id))
                .is_some_and(|own| own.muted_now(now))
        };
        let thread = channel.thread.as_deref();
        let member = thread.and_then(|info| info.member);
        let grandparent = thread
            .and(channel.parent_id)
            .and_then(|parent| entities.channels.get(&parent)?.parent_id);
        let place = match (channel.guild_id, thread) {
            (None, _) if channel.kind == ChannelType::GroupDm => Place::GroupDm {
                request: channel.message_request,
                spam: channel.spam,
            },
            (None, _) => Place::Dm {
                request: channel.message_request,
                spam: channel.spam,
            },
            (Some(guild), Some(info)) => Place::Thread {
                guild,
                joined: info.joined(),
                own: member.and_then(|member| member.level),
            },
            (Some(guild), None)
                if matches!(
                    channel.kind,
                    ChannelType::GuildVoice | ChannelType::GuildStageVoice
                ) =>
            {
                Place::Voice { guild }
            }
            (Some(guild), None) => Place::Channel { guild },
        };
        let direct = message.mentions.iter().any(|user| user.id == me);
        let replies_to_me = message.kind == MessageType::Reply
            && message
                .referenced_message
                .as_ref()
                .and_then(Option::as_deref)
                .is_some_and(|replied| replied.author.id == me);
        let role = channel
            .guild_id
            .and_then(|guild| entities.members.get(&guild))
            .is_some_and(|member| {
                member
                    .roles
                    .iter()
                    .any(|role| message.mention_roles.contains(role))
            });
        let visible = self.channel_visible(channel, now.unix_millis());
        Some(Concern {
            mentions: Mentions {
                direct,
                reply: direct && replies_to_me,
                everyone: message.mention_everyone,
                role,
            },
            place,
            muted: Muted {
                guild: settings.is_some_and(|settings| settings.muted_now(now)),
                parent: muted(channel.parent_id),
                channel: muted(Some(channel.id)),
                thread: member.is_some_and(|member| member.muted_now(now)),
                grandparent: muted(grandparent),
            },
            level: entities.notification_level(channel.id),
            gate_level: entities.gate_level(channel),
            suppress: settings.map_or_else(Suppress::default, |settings| Suppress {
                everyone: settings.suppress_everyone,
                roles: settings.suppress_roles,
            }),
            ignored_author: entities.read_states.ignores(message.author.id)
                || message
                    .interaction_metadata
                    .as_ref()
                    .is_some_and(|ran| entities.read_states.ignores(ran.user.id)),
            likely_spammer: message.author.public_flags & User::SPAMMER != 0,
            visible,
            unpicked: channel
                .guild_id
                .is_some_and(|guild| opt_in_enabled(entities, guild))
                && !opted_in(entities, channel),
            removal: message.kind == MessageType::RecipientRemove,
            orphan: thread.is_some()
                && channel
                    .parent_id
                    .and_then(|parent| entities.channels.get(&parent))
                    .is_none(),
        })
    }
}
