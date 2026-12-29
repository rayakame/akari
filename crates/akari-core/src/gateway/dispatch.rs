use serde::Deserialize;

use crate::lenient::{default_on_error, skip_invalid, skip_invalid_in_each, skip_invalid_or_empty};
use crate::model::{
    Channel, ChannelId, GuildEmoji, GuildId, GuildMember, Message, MessageId, PartialEmoji,
    ReactionType, Role, RoleId, ThreadMember, UserId,
};

/// READY_SUPPLEMENTAL: what READY leaves out, sent right after it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadySupplemental {
    pub guilds: Vec<SupplementalGuild>,
    /// One list per entry in `guilds`, in the same order: members of voice users, friends
    /// and DM partners. Not the current user's, which READY carries.
    #[serde(default, deserialize_with = "skip_invalid_in_each")]
    pub merged_members: Vec<Vec<GuildMember>>,
    /// DMs left out of READY. Only sent when Identify names a `private_channels_version`.
    #[serde(default, deserialize_with = "skip_invalid")]
    pub lazy_private_channels: Vec<Channel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SupplementalGuild {
    pub id: GuildId,
}

/// GUILD_DELETE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct GuildDelete {
    pub id: GuildId,
    /// `true` for an outage; `false` when the user left or was removed.
    #[serde(default)]
    pub unavailable: bool,
}

/// GUILD_ROLE_CREATE and GUILD_ROLE_UPDATE.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GuildRoleEvent {
    pub guild_id: GuildId,
    pub role: Role,
}

/// GUILD_EMOJIS_UPDATE: the guild's whole emoji list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GuildEmojisUpdate {
    pub guild_id: GuildId,
    #[serde(deserialize_with = "skip_invalid")]
    pub emojis: Vec<GuildEmoji>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct GuildRoleDelete {
    pub guild_id: GuildId,
    pub role_id: RoleId,
}

/// CHANNEL_DELETE, which is partial for DMs, and THREAD_DELETE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ChannelDelete {
    pub id: ChannelId,
    pub guild_id: Option<GuildId>,
    pub parent_id: Option<ChannelId>,
}

/// THREAD_MEMBER_UPDATE: the current user's member of a thread changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMemberUpdate {
    pub guild_id: Option<GuildId>,
    pub member: ThreadMember,
}

/// THREAD_MEMBERS_UPDATE: members were added to or removed from a thread.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadMembersUpdate {
    /// The thread.
    pub id: ChannelId,
    pub guild_id: Option<GuildId>,
    pub member_count: Option<u32>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub added_members: Vec<ThreadMember>,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub removed_member_ids: Vec<UserId>,
}

/// THREAD_LIST_SYNC: the active threads of some of a guild's channels, sent when the user
/// subscribes to them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ThreadListSync {
    pub guild_id: Option<GuildId>,
    /// The parent channels synced, which may have no active thread left; `None`: the whole guild.
    #[serde(default, deserialize_with = "default_on_error")]
    pub channel_ids: Option<Vec<ChannelId>>,
    /// Every active thread in those channels the user can see.
    #[serde(default, deserialize_with = "skip_invalid_or_empty")]
    pub threads: Vec<Channel>,
    /// The current user's members of the synced threads it joined.
    #[serde(default, deserialize_with = "skip_invalid")]
    pub members: Vec<ThreadMember>,
    /// The newest message of each synced thread that has one; undocumented, read by
    /// discord.py-self.
    #[serde(default, deserialize_with = "skip_invalid_or_empty")]
    pub most_recent_messages: Vec<Message>,
}

/// FORUM_UNREADS: the answer to op 28.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ForumUnreads {
    /// The forum.
    pub channel_id: ChannelId,
    #[serde(default, deserialize_with = "skip_invalid")]
    pub threads: Vec<ForumUnread>,
    /// Discord answered nothing: the user may not read the forum.
    #[serde(default, deserialize_with = "default_on_error")]
    pub permission_denied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ForumUnread {
    pub thread_id: ChannelId,
    #[serde(default, deserialize_with = "default_on_error")]
    pub missing: bool,
    /// The messages past the ack the request named; `None` when Discord gave no count.
    #[serde(default, deserialize_with = "default_on_error")]
    pub count: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MessageDelete {
    pub id: MessageId,
    pub channel_id: ChannelId,
    pub guild_id: Option<GuildId>,
}

/// A recent mention removed, here or on another device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct RecentMentionDelete {
    pub message_id: MessageId,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageDeleteBulk {
    pub ids: Vec<MessageId>,
    pub channel_id: ChannelId,
    pub guild_id: Option<GuildId>,
}

/// MESSAGE_REACTION_ADD and MESSAGE_REACTION_REMOVE: one user's reaction. The member, the
/// message's author and the burst colors aren't read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageReaction {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub guild_id: Option<GuildId>,
    pub user_id: UserId,
    pub emoji: PartialEmoji,
    #[serde(rename = "type", default, deserialize_with = "default_on_error")]
    pub kind: ReactionType,
    /// The older way to say `type` 1.
    #[serde(default, deserialize_with = "default_on_error")]
    pub burst: bool,
}

/// MESSAGE_REACTION_REMOVE_ALL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MessageReactionRemoveAll {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub guild_id: Option<GuildId>,
}

/// MESSAGE_REACTION_REMOVE_EMOJI: every reaction with one emoji, normal and burst.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageReactionRemoveEmoji {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub guild_id: Option<GuildId>,
    pub emoji: PartialEmoji,
}

/// MESSAGE_REACTION_ADD_MANY: a busy message's reactions in one dispatch, for sessions with
/// the `DEBOUNCE_MESSAGE_REACTIONS` capability.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageReactionAddMany {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub guild_id: Option<GuildId>,
    #[serde(default, deserialize_with = "skip_invalid_or_empty")]
    pub reactions: Vec<DebouncedReaction>,
}

/// The users who added one emoji, as normal reactions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DebouncedReaction {
    #[serde(default, deserialize_with = "skip_invalid_or_empty")]
    pub users: Vec<UserId>,
    pub emoji: PartialEmoji,
}
