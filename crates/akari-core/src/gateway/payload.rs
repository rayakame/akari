use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;

use super::dispatch::{
    ChannelDelete, ForumUnreads, GuildDelete, GuildEmojisUpdate, GuildRoleDelete, GuildRoleEvent,
    MessageDelete, MessageDeleteBulk, MessageReaction, MessageReactionAddMany,
    MessageReactionRemoveAll, MessageReactionRemoveEmoji, ReadySupplemental, RecentMentionDelete,
    ThreadListSync, ThreadMemberUpdate, ThreadMembersUpdate,
};
use super::guild::GatewayGuild;
use super::hello::Hello;
use super::partial::{ChannelUpdate, GuildMemberUpdate, GuildUpdate, MessageUpdate, UserUpdate};
use super::read_state::{
    ChannelPinsAck, ChannelPinsUpdate, ChannelUnreadUpdate, MessageAck, PassiveUpdateV2,
};
use super::ready::Ready;
use super::relationship::{Relationship, RelationshipRemove, RelationshipUpdate};
use super::settings::{NotificationSettings, SettingsProtoUpdate, UserGuildSettings};
use crate::JsonError;
use crate::model::{Channel, GenericMarker, GuildId, Message, Snowflake};

/// A message received from the gateway.
#[derive(Debug, Clone, PartialEq)]
pub enum GatewayEvent {
    /// Opcode 0. Keep `seq` for heartbeats and resuming.
    Dispatch { seq: u64, event: DispatchEvent },
    /// Opcode 1: send a heartbeat now.
    Heartbeat,
    /// Opcode 7: reconnect and resume.
    Reconnect,
    /// Opcode 9.
    InvalidSession { resumable: bool },
    /// Opcode 10.
    Hello(Hello),
    /// Opcode 11.
    HeartbeatAck,
    /// An opcode Akari doesn't handle.
    Unknown { op: u16 },
}

/// The event inside a dispatch.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DispatchEvent {
    Ready(Box<Ready>),
    ReadySupplemental(Box<ReadySupplemental>),
    /// The replay after a resume is complete.
    Resumed,
    /// The user joined a guild, or it is available again.
    GuildCreate(Box<GatewayGuild>),
    GuildUpdate(Box<GuildUpdate>),
    GuildDelete(GuildDelete),
    GuildRoleCreate(Box<GuildRoleEvent>),
    GuildRoleUpdate(Box<GuildRoleEvent>),
    GuildRoleDelete(GuildRoleDelete),
    GuildEmojisUpdate(Box<GuildEmojisUpdate>),
    GuildMemberUpdate(Box<GuildMemberUpdate>),
    ChannelCreate(Box<Channel>),
    ChannelUpdate(Box<ChannelUpdate>),
    ChannelDelete(ChannelDelete),
    ThreadCreate(Box<Channel>),
    ThreadUpdate(Box<ChannelUpdate>),
    ThreadDelete(ChannelDelete),
    ThreadMemberUpdate(Box<ThreadMemberUpdate>),
    ThreadMembersUpdate(Box<ThreadMembersUpdate>),
    ThreadListSync(Box<ThreadListSync>),
    MessageCreate(Box<Message>),
    MessageUpdate(Box<MessageUpdate>),
    MessageDelete(MessageDelete),
    MessageDeleteBulk(MessageDeleteBulk),
    MessageReactionAdd(Box<MessageReaction>),
    MessageReactionRemove(Box<MessageReaction>),
    MessageReactionRemoveAll(MessageReactionRemoveAll),
    MessageReactionRemoveEmoji(Box<MessageReactionRemoveEmoji>),
    /// Reactions added to a busy message, sent only with a capability Akari doesn't name.
    MessageReactionAddMany(Box<MessageReactionAddMany>),
    ChannelPinsUpdate(ChannelPinsUpdate),
    /// The user saw a channel's pins, here or elsewhere.
    ChannelPinsAck(ChannelPinsAck),
    /// The answer to op 28.
    ForumUnreads(ForumUnreads),
    UserUpdate(Box<UserUpdate>),
    UserGuildSettingsUpdate(Box<UserGuildSettings>),
    UserSettingsProtoUpdate(Box<SettingsProtoUpdate>),
    NotificationSettingsUpdate(NotificationSettings),
    /// The user read a channel, here or elsewhere.
    MessageAck(MessageAck),
    ChannelUnreadUpdate(ChannelUnreadUpdate),
    /// Sent instead of CHANNEL_UNREAD_UPDATE for guilds without a subscription.
    PassiveUpdateV2(PassiveUpdateV2),
    RelationshipAdd(Relationship),
    RelationshipUpdate(RelationshipUpdate),
    RelationshipRemove(RelationshipRemove),
    /// A recent mention removed, here or on another device.
    RecentMentionDelete(RecentMentionDelete),
    /// An event Akari doesn't parse yet, by name.
    Other(String),
}

impl DispatchEvent {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Ready(_) => "READY",
            Self::ReadySupplemental(_) => "READY_SUPPLEMENTAL",
            Self::Resumed => "RESUMED",
            Self::GuildCreate(_) => "GUILD_CREATE",
            Self::GuildUpdate(_) => "GUILD_UPDATE",
            Self::GuildDelete(_) => "GUILD_DELETE",
            Self::GuildRoleCreate(_) => "GUILD_ROLE_CREATE",
            Self::GuildRoleUpdate(_) => "GUILD_ROLE_UPDATE",
            Self::GuildRoleDelete(_) => "GUILD_ROLE_DELETE",
            Self::GuildEmojisUpdate(_) => "GUILD_EMOJIS_UPDATE",
            Self::GuildMemberUpdate(_) => "GUILD_MEMBER_UPDATE",
            Self::ChannelCreate(_) => "CHANNEL_CREATE",
            Self::ChannelUpdate(_) => "CHANNEL_UPDATE",
            Self::ChannelDelete(_) => "CHANNEL_DELETE",
            Self::ThreadCreate(_) => "THREAD_CREATE",
            Self::ThreadUpdate(_) => "THREAD_UPDATE",
            Self::ThreadDelete(_) => "THREAD_DELETE",
            Self::ThreadMemberUpdate(_) => "THREAD_MEMBER_UPDATE",
            Self::ThreadMembersUpdate(_) => "THREAD_MEMBERS_UPDATE",
            Self::ThreadListSync(_) => "THREAD_LIST_SYNC",
            Self::MessageCreate(_) => "MESSAGE_CREATE",
            Self::MessageUpdate(_) => "MESSAGE_UPDATE",
            Self::MessageDelete(_) => "MESSAGE_DELETE",
            Self::MessageDeleteBulk(_) => "MESSAGE_DELETE_BULK",
            Self::MessageReactionAdd(_) => "MESSAGE_REACTION_ADD",
            Self::MessageReactionRemove(_) => "MESSAGE_REACTION_REMOVE",
            Self::MessageReactionRemoveAll(_) => "MESSAGE_REACTION_REMOVE_ALL",
            Self::MessageReactionRemoveEmoji(_) => "MESSAGE_REACTION_REMOVE_EMOJI",
            Self::MessageReactionAddMany(_) => "MESSAGE_REACTION_ADD_MANY",
            Self::ChannelPinsUpdate(_) => "CHANNEL_PINS_UPDATE",
            Self::ChannelPinsAck(_) => "CHANNEL_PINS_ACK",
            Self::ForumUnreads(_) => "FORUM_UNREADS",
            Self::UserUpdate(_) => "USER_UPDATE",
            Self::UserGuildSettingsUpdate(_) => "USER_GUILD_SETTINGS_UPDATE",
            Self::UserSettingsProtoUpdate(_) => "USER_SETTINGS_PROTO_UPDATE",
            Self::NotificationSettingsUpdate(_) => "NOTIFICATION_SETTINGS_UPDATE",
            Self::MessageAck(_) => "MESSAGE_ACK",
            Self::ChannelUnreadUpdate(_) => "CHANNEL_UNREAD_UPDATE",
            Self::PassiveUpdateV2(_) => "PASSIVE_UPDATE_V2",
            Self::RelationshipAdd(_) => "RELATIONSHIP_ADD",
            Self::RelationshipUpdate(_) => "RELATIONSHIP_UPDATE",
            Self::RelationshipRemove(_) => "RELATIONSHIP_REMOVE",
            Self::RecentMentionDelete(_) => "RECENT_MENTION_DELETE",
            Self::Other(_) => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("invalid gateway payload")]
    Json(#[source] JsonError),
    #[error("op {op} payload is missing `{field}`")]
    MissingField { op: u16, field: &'static str },
    /// A dispatch whose data didn't decode. `seq` still counts as received.
    #[error("invalid {event} dispatch")]
    Dispatch {
        seq: u64,
        event: String,
        #[source]
        source: JsonError,
    },
}

impl From<serde_json::Error> for DecodeError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err.into())
    }
}

impl DecodeError {
    pub(crate) fn dispatch(&self) -> Option<(u64, &str)> {
        match self {
            Self::Dispatch { seq, event, .. } => Some((*seq, event)),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct RawPayload<'a> {
    op: u16,
    #[serde(borrow)]
    d: Option<&'a RawValue>,
    s: Option<u64>,
    t: Option<String>,
}

/// Decodes one gateway message. `input` is JSON, already decompressed.
pub fn decode(input: &[u8]) -> Result<GatewayEvent, DecodeError> {
    let RawPayload { op, d, s, t } = serde_json::from_slice(input)?;
    let missing = |field| DecodeError::MissingField { op, field };
    Ok(match op {
        0 => {
            let seq = s.ok_or_else(|| missing("s"))?;
            let name = t.ok_or_else(|| missing("t"))?;
            let data = d.ok_or_else(|| missing("d"))?;
            GatewayEvent::Dispatch {
                seq,
                event: decode_dispatch(seq, name, data)?,
            }
        }
        1 => GatewayEvent::Heartbeat,
        7 => GatewayEvent::Reconnect,
        9 => GatewayEvent::InvalidSession {
            resumable: match d {
                Some(data) => serde_json::from_str(data.get())?,
                None => false,
            },
        },
        10 => GatewayEvent::Hello(serde_json::from_str(d.ok_or_else(|| missing("d"))?.get())?),
        11 => GatewayEvent::HeartbeatAck,
        op => GatewayEvent::Unknown { op },
    })
}

fn decode_dispatch(seq: u64, name: String, data: &RawValue) -> Result<DispatchEvent, DecodeError> {
    use DispatchEvent as E;

    let json = data.get();
    // Names and guild IDs only: payloads hold message content and personal data.
    if tracing::enabled!(target: "akari_core::dispatches", tracing::Level::DEBUG) {
        tracing::debug!(
            target: "akari_core::dispatches",
            event = %name,
            seq,
            guild_id = guild_of(&name, json),
            "dispatch"
        );
    }
    let event = match name.as_str() {
        "READY" => parse(json).map(|ready| E::Ready(Box::new(ready))),
        "READY_SUPPLEMENTAL" => parse(json).map(|data| E::ReadySupplemental(Box::new(data))),
        "RESUMED" => Ok(E::Resumed),
        "GUILD_CREATE" => parse(json).map(|guild| E::GuildCreate(Box::new(guild))),
        "GUILD_UPDATE" => parse(json).map(|update| E::GuildUpdate(Box::new(update))),
        "GUILD_DELETE" => parse(json).map(E::GuildDelete),
        "GUILD_ROLE_CREATE" => parse(json).map(|role| E::GuildRoleCreate(Box::new(role))),
        "GUILD_ROLE_UPDATE" => parse(json).map(|role| E::GuildRoleUpdate(Box::new(role))),
        "GUILD_ROLE_DELETE" => parse(json).map(E::GuildRoleDelete),
        "GUILD_EMOJIS_UPDATE" => parse(json).map(|update| E::GuildEmojisUpdate(Box::new(update))),
        "GUILD_MEMBER_UPDATE" => parse(json).map(|update| E::GuildMemberUpdate(Box::new(update))),
        "CHANNEL_CREATE" => parse(json).map(|channel| E::ChannelCreate(Box::new(channel))),
        "CHANNEL_UPDATE" => parse(json).map(|update| E::ChannelUpdate(Box::new(update))),
        "CHANNEL_DELETE" => parse(json).map(E::ChannelDelete),
        "THREAD_CREATE" => parse(json).map(|thread| E::ThreadCreate(Box::new(thread))),
        "THREAD_UPDATE" => parse(json).map(|update| E::ThreadUpdate(Box::new(update))),
        "THREAD_DELETE" => parse(json).map(E::ThreadDelete),
        "THREAD_MEMBER_UPDATE" => {
            thread_member_update(json).map(|update| E::ThreadMemberUpdate(Box::new(update)))
        }
        "THREAD_MEMBERS_UPDATE" => {
            parse(json).map(|update| E::ThreadMembersUpdate(Box::new(update)))
        }
        "THREAD_LIST_SYNC" => parse(json).map(|sync: ThreadListSync| {
            // Counts only: whether Discord sends the undocumented latest messages.
            tracing::debug!(
                target: "akari_core::dispatches",
                guild_id = sync.guild_id.map(GuildId::get),
                channels = sync.channel_ids.as_ref().map(Vec::len),
                threads = sync.threads.len(),
                members = sync.members.len(),
                latest_messages = sync.most_recent_messages.len(),
                "thread list sync"
            );
            E::ThreadListSync(Box::new(sync))
        }),
        "MESSAGE_CREATE" => parse(json).map(|message| E::MessageCreate(Box::new(message))),
        "MESSAGE_UPDATE" => parse(json).map(|update| E::MessageUpdate(Box::new(update))),
        "MESSAGE_DELETE" => parse(json).map(E::MessageDelete),
        "MESSAGE_DELETE_BULK" => parse(json).map(E::MessageDeleteBulk),
        "MESSAGE_REACTION_ADD" => {
            parse(json).map(|reaction| E::MessageReactionAdd(Box::new(reaction)))
        }
        "MESSAGE_REACTION_REMOVE" => {
            parse(json).map(|reaction| E::MessageReactionRemove(Box::new(reaction)))
        }
        "MESSAGE_REACTION_REMOVE_ALL" => parse(json).map(E::MessageReactionRemoveAll),
        "MESSAGE_REACTION_REMOVE_EMOJI" => {
            parse(json).map(|removal| E::MessageReactionRemoveEmoji(Box::new(removal)))
        }
        "MESSAGE_REACTION_ADD_MANY" => {
            parse(json).map(|many| E::MessageReactionAddMany(Box::new(many)))
        }
        "CHANNEL_PINS_UPDATE" => parse(json).map(E::ChannelPinsUpdate),
        "CHANNEL_PINS_ACK" => parse(json).map(E::ChannelPinsAck),
        "FORUM_UNREADS" => parse(json).map(E::ForumUnreads),
        "USER_UPDATE" => parse(json).map(|update| E::UserUpdate(Box::new(update))),
        "USER_GUILD_SETTINGS_UPDATE" => {
            parse(json).map(|settings| E::UserGuildSettingsUpdate(Box::new(settings)))
        }
        "USER_SETTINGS_PROTO_UPDATE" => {
            parse(json).map(|update| E::UserSettingsProtoUpdate(Box::new(update)))
        }
        "NOTIFICATION_SETTINGS_UPDATE" => parse(json).map(E::NotificationSettingsUpdate),
        "MESSAGE_ACK" => parse(json).map(E::MessageAck),
        "CHANNEL_UNREAD_UPDATE" => parse(json).map(E::ChannelUnreadUpdate),
        "PASSIVE_UPDATE_V2" => parse(json).map(E::PassiveUpdateV2),
        "RELATIONSHIP_ADD" => parse(json).map(E::RelationshipAdd),
        "RELATIONSHIP_UPDATE" => parse(json).map(E::RelationshipUpdate),
        "RELATIONSHIP_REMOVE" => parse(json).map(E::RelationshipRemove),
        "RECENT_MENTION_DELETE" => parse(json).map(E::RecentMentionDelete),
        _ => return Ok(E::Other(name)),
    };
    event.map_err(|source| DecodeError::Dispatch {
        seq,
        event: name,
        source: source.into(),
    })
}

// Parsed only for the dispatch log, so it costs nothing otherwise.
fn guild_of(name: &str, json: &str) -> Option<u64> {
    #[derive(Deserialize)]
    struct Guild {
        guild_id: Option<Snowflake<GenericMarker>>,
    }
    #[derive(Deserialize)]
    struct Own {
        id: Option<Snowflake<GenericMarker>>,
    }
    let id = match name {
        "GUILD_CREATE" | "GUILD_UPDATE" | "GUILD_DELETE" => parse::<Own>(json).ok()?.id,
        _ => parse::<Guild>(json).ok()?.guild_id,
    };
    id.map(Snowflake::get)
}

// Two passes instead of `flatten`, whose buffering the member's lenient fields can't read.
fn thread_member_update(json: &str) -> Result<ThreadMemberUpdate, serde_json::Error> {
    #[derive(Deserialize)]
    struct Guild {
        guild_id: Option<GuildId>,
    }
    Ok(ThreadMemberUpdate {
        guild_id: parse::<Guild>(json)?.guild_id,
        member: parse(json)?,
    })
}

fn parse<T: DeserializeOwned>(json: &str) -> Result<T, serde_json::Error> {
    serde_json::from_str(json)
}
