use std::collections::BTreeMap;

use serde::Serialize;

use crate::Token;
use crate::model::{ChannelId, GuildId, MessageId};
use crate::properties::ClientProperties;

/// A command for [`Gateway::send`](super::Gateway::send).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GatewayCommand {
    /// Sets this session's status, without activities. Discord allows 5 updates per 20 s.
    UpdatePresence { status: PresenceStatus },
    /// Op 37, as the official client sends it when a channel is opened: typing, activities
    /// and threads, and optionally member lists. Without it, large guilds send no live
    /// messages.
    SubscribeGuilds { guilds: Vec<GuildSubscription> },
    /// Op 28: asks how many messages each forum post has past the user's ack of it, at most
    /// 180 posts a command. FORUM_UNREADS answers.
    RequestForumUnreads {
        guild_id: GuildId,
        forum_id: ChannelId,
        /// Each post with the message the user read it up to.
        threads: Vec<(ChannelId, MessageId)>,
    },
}

/// The most posts the official client asks about in one op 28.
pub const FORUM_UNREADS_LIMIT: usize = 180;

/// One guild's entry in [`GatewayCommand::SubscribeGuilds`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GuildSubscription {
    pub guild_id: GuildId,
    /// `Some` also subscribes these member lists and drops all others in the guild, as the
    /// official client does for the channel it shows. Live messages don't need them.
    pub member_lists: Option<MemberLists>,
}

impl GuildSubscription {
    pub fn new(guild_id: GuildId) -> Self {
        Self {
            guild_id,
            member_lists: None,
        }
    }
}

/// Member lists to subscribe: the first 100 entries of each channel's list, as the official
/// client loads them, and each thread's list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemberLists {
    pub channels: Vec<ChannelId>,
    pub threads: Vec<ChannelId>,
}

impl MemberLists {
    pub fn new(channels: Vec<ChannelId>, threads: Vec<ChannelId>) -> Self {
        Self { channels, threads }
    }
}

/// A status the user can choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PresenceStatus {
    Online,
    Idle,
    #[serde(rename = "dnd")]
    DoNotDisturb,
    /// Shown to others as offline.
    Invisible,
}

impl GatewayCommand {
    pub(crate) fn to_payload(&self) -> String {
        match self {
            Self::UpdatePresence { status } => json(3, Presence::new(*status)),
            Self::SubscribeGuilds { guilds } => {
                let payload = json(
                    37,
                    Subscriptions {
                        subscriptions: guilds
                            .iter()
                            .map(|guild| (guild.guild_id.get().to_string(), Entry::new(guild)))
                            .collect(),
                    },
                );
                tracing::debug!(target: "akari_core::subscriptions", %payload, "sending op 37");
                payload
            }
            Self::RequestForumUnreads {
                guild_id,
                forum_id,
                threads,
            } => json(
                28,
                ForumUnreadsRequest {
                    guild_id: guild_id.get().to_string(),
                    channel_id: forum_id.get().to_string(),
                    threads: threads
                        .iter()
                        .take(FORUM_UNREADS_LIMIT)
                        .map(|(thread, ack)| AckedThread {
                            thread_id: thread.get().to_string(),
                            ack_message_id: ack.get().to_string(),
                        })
                        .collect(),
                },
            ),
        }
    }

    pub(crate) fn subscribe_guilds(guilds: &[GuildSubscription]) -> Vec<Self> {
        let mut commands = Vec::new();
        let mut batch = Vec::new();
        let mut size = EMPTY_SUBSCRIPTIONS;
        for guild in guilds {
            let entry = entry_size(guild);
            if size + entry > MAX_PAYLOAD && !batch.is_empty() {
                commands.push(Self::SubscribeGuilds {
                    guilds: std::mem::take(&mut batch),
                });
                size = EMPTY_SUBSCRIPTIONS;
            }
            batch.push(guild.clone());
            size += entry;
        }
        if !batch.is_empty() {
            commands.push(Self::SubscribeGuilds { guilds: batch });
        }
        commands
    }
}

// `{"op":37,"d":{"subscriptions":{}}}`
const EMPTY_SUBSCRIPTIONS: usize = 34;

// `"<guild id>":<entry>,`
fn entry_size(guild: &GuildSubscription) -> usize {
    let entry = serde_json::to_string(&Entry::new(guild)).map_or(0, |entry| entry.len());
    guild.guild_id.get().to_string().len() + entry + 4
}

#[derive(Serialize)]
struct ForumUnreadsRequest {
    guild_id: String,
    channel_id: String,
    threads: Vec<AckedThread>,
}

#[derive(Serialize)]
struct AckedThread {
    thread_id: String,
    ack_message_id: String,
}

#[derive(Serialize)]
struct Subscriptions {
    subscriptions: BTreeMap<String, Entry>,
}

#[derive(Serialize)]
struct Entry {
    typing: bool,
    activities: bool,
    threads: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<BTreeMap<String, [[u32; 2]; 1]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_member_lists: Option<Vec<String>>,
}

impl Entry {
    fn new(guild: &GuildSubscription) -> Self {
        let lists = guild.member_lists.as_ref();
        Self {
            typing: true,
            activities: true,
            threads: true,
            channels: lists.map(|lists| {
                lists
                    .channels
                    .iter()
                    .map(|channel| (channel.get().to_string(), FIRST_HUNDRED))
                    .collect()
            }),
            thread_member_lists: lists.map(|lists| {
                lists
                    .threads
                    .iter()
                    .map(|thread| thread.get().to_string())
                    .collect()
            }),
        }
    }
}

const FIRST_HUNDRED: [[u32; 2]; 1] = [[0, 99]];

const LAZY_USER_NOTES: u64 = 1 << 0;
const VERSIONED_READ_STATES: u64 = 1 << 2;
const VERSIONED_USER_GUILD_SETTINGS: u64 = 1 << 3;
const DEDUPE_USER_OBJECTS: u64 = 1 << 4;
const PRIORITIZED_READY_PAYLOAD: u64 = 1 << 5;
const MULTIPLE_GUILD_EXPERIMENT_POPULATIONS: u64 = 1 << 6;
const NON_CHANNEL_READ_STATES: u64 = 1 << 7;
const USER_SETTINGS_PROTO: u64 = 1 << 9;
const CLIENT_STATE_V2: u64 = 1 << 10;
const AUTO_CALL_CONNECT: u64 = 1 << 12;
const PASSIVE_GUILD_UPDATE_V2: u64 = 1 << 14;

// The shape READY's models expect, unread updates for guilds without a subscription, and the
// official client's bits that change nothing Akari reads; see docs/protocol/ready.md.
pub(crate) const CAPABILITIES: u64 = LAZY_USER_NOTES
    | VERSIONED_READ_STATES
    | VERSIONED_USER_GUILD_SETTINGS
    | DEDUPE_USER_OBJECTS
    | PRIORITIZED_READY_PAYLOAD
    | MULTIPLE_GUILD_EXPERIMENT_POPULATIONS
    | NON_CHANNEL_READ_STATES
    | USER_SETTINGS_PROTO
    | CLIENT_STATE_V2
    | AUTO_CALL_CONNECT
    | PASSIVE_GUILD_UPDATE_V2;

// Discord closes the connection with 4002 for anything larger.
pub(crate) const MAX_PAYLOAD: usize = 15 * 1024;

#[derive(Serialize)]
struct Payload<D> {
    op: u8,
    d: D,
}

#[derive(Serialize)]
struct Identify<'a> {
    token: &'a str,
    capabilities: u64,
    properties: IdentifyProperties<'a>,
    presence: Presence<&'static str>,
    compress: bool,
    client_state: ClientState,
}

// The client properties plus what only Identify carries; see docs/protocol/gateway.md.
#[derive(Serialize)]
struct IdentifyProperties<'a> {
    #[serde(flatten)]
    client: &'a ClientProperties,
    // The host doesn't report focus yet; "focused" is a launch the user started.
    client_app_state: &'static str,
    is_fast_connect: bool,
    gateway_connect_reasons: &'static str,
}

#[derive(Serialize)]
struct Presence<S> {
    status: S,
    since: u64,
    activities: [(); 0],
    afk: bool,
}

impl<S> Presence<S> {
    fn new(status: S) -> Self {
        Self {
            status,
            since: 0,
            activities: [],
            afk: false,
        }
    }
}

#[derive(Serialize)]
struct ClientState {
    guild_versions: BTreeMap<String, u64>,
    api_code_version: u8,
}

#[derive(Serialize)]
struct Resume<'a> {
    token: &'a str,
    session_id: &'a str,
    seq: u64,
}

fn json<D: Serialize>(op: u8, d: D) -> String {
    // Serializing strings, numbers and maps can't fail.
    serde_json::to_string(&Payload { op, d }).unwrap_or_default()
}

pub(crate) fn identify(token: &Token, properties: &ClientProperties) -> String {
    json(
        2,
        Identify {
            token: token.expose(),
            capabilities: CAPABILITIES,
            properties: IdentifyProperties {
                client: properties,
                client_app_state: "focused",
                is_fast_connect: false,
                gateway_connect_reasons: "AppSkeleton",
            },
            // "unknown" lets the gateway assign the initial status.
            presence: Presence::new("unknown"),
            compress: false,
            client_state: ClientState {
                guild_versions: BTreeMap::new(),
                api_code_version: 0,
            },
        },
    )
}

pub(crate) fn resume(token: &Token, session_id: &str, seq: u64) -> String {
    json(
        6,
        Resume {
            token: token.expose(),
            session_id,
            seq,
        },
    )
}

pub(crate) fn heartbeat(seq: Option<u64>) -> String {
    json(1, seq)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::model::Snowflake;
    use crate::properties::{Arch, ClientBuild, DesktopOs, HostInfo};

    fn properties() -> ClientProperties {
        let host = HostInfo {
            os: DesktopOs::Linux,
            os_version: "6.8.0".to_owned(),
            kernel_release: "6.8.0".to_owned(),
            arch: Arch::X64,
            system_locale: "en-US".to_owned(),
        };
        ClientProperties::desktop(&host, &ClientBuild::current(DesktopOs::Linux))
    }

    fn parse(payload: &str) -> Value {
        serde_json::from_str(payload).unwrap()
    }

    #[test]
    fn identify_presents_the_client_properties() {
        let properties = properties();

        let identify = parse(&identify(&Token::new("t0k".to_owned()), &properties));

        assert_eq!(identify["op"], 2);
        assert_eq!(identify["d"]["token"], "t0k");
        assert_eq!(identify["d"]["capabilities"], 22269);
        let mut expected = serde_json::to_value(&properties).unwrap();
        let extra = expected.as_object_mut().unwrap();
        extra.insert("client_app_state".to_owned(), json!("focused"));
        extra.insert("is_fast_connect".to_owned(), json!(false));
        extra.insert("gateway_connect_reasons".to_owned(), json!("AppSkeleton"));
        assert_eq!(identify["d"]["properties"], expected);
        assert_eq!(
            identify["d"]["presence"],
            json!({"status": "unknown", "since": 0, "activities": [], "afk": false})
        );
        assert_eq!(identify["d"]["compress"], false);
        assert_eq!(
            identify["d"]["client_state"],
            json!({"guild_versions": {}, "api_code_version": 0})
        );
    }

    #[test]
    fn identify_adds_its_own_fields_after_the_client_properties() {
        let identify = identify(&Token::new("t0k".to_owned()), &properties());

        let properties = identify.find("\"properties\":").unwrap();
        let last_shared = identify.find("\"client_event_source\":").unwrap();
        let state = identify.find("\"client_app_state\":").unwrap();
        let fast = identify.find("\"is_fast_connect\":").unwrap();
        let reasons = identify.find("\"gateway_connect_reasons\":").unwrap();
        let presence = identify.find("\"presence\":").unwrap();

        assert!(
            [properties, last_shared, state, fast, reasons, presence].is_sorted(),
            "{identify}"
        );
    }

    #[test]
    fn capabilities_are_the_ones_ready_md_lists() {
        assert_eq!(CAPABILITIES, 22269);
        for bit in [6, 7, 12] {
            assert_ne!(CAPABILITIES & (1 << bit), 0, "bit {bit}");
        }
        for bit in [13, 15] {
            assert_eq!(
                CAPABILITIES & (1 << bit),
                0,
                "bit {bit} changes what Akari decodes"
            );
        }
        assert_ne!(
            CAPABILITIES & (1 << 14),
            0,
            "PASSIVE_GUILD_UPDATE_V2 brings unread updates for unsubscribed guilds"
        );
        assert_eq!(
            CAPABILITIES & (1 << 8),
            0,
            "AUTH_TOKEN_REFRESH must stay off"
        );
    }

    #[test]
    fn resume_and_heartbeat_payloads() {
        assert_eq!(
            parse(&resume(&Token::new("t0k".to_owned()), "abc", 42)),
            json!({"op": 6, "d": {"token": "t0k", "session_id": "abc", "seq": 42}})
        );
        assert_eq!(parse(&heartbeat(None)), json!({"op": 1, "d": null}));
        assert_eq!(parse(&heartbeat(Some(7))), json!({"op": 1, "d": 7}));
    }

    #[test]
    fn presence_updates_carry_only_the_status() {
        for (status, name) in [
            (PresenceStatus::Online, "online"),
            (PresenceStatus::Idle, "idle"),
            (PresenceStatus::DoNotDisturb, "dnd"),
            (PresenceStatus::Invisible, "invisible"),
        ] {
            let command = GatewayCommand::UpdatePresence { status };

            assert_eq!(
                parse(&command.to_payload()),
                json!({"op": 3, "d": {"since": 0, "activities": [], "status": name, "afk": false}})
            );
        }
    }

    #[test]
    fn a_guild_subscription_matches_the_official_clients_shape() {
        let command = GatewayCommand::SubscribeGuilds {
            guilds: vec![GuildSubscription::new(Snowflake::new(
                200_000_000_000_000_001,
            ))],
        };

        let payload: Value = serde_json::from_str(&command.to_payload()).unwrap();

        assert_eq!(
            payload,
            json!({"op": 37, "d": {"subscriptions": {"200000000000000001": {
                "typing": true, "activities": true, "threads": true
            }}}})
        );
    }

    #[test]
    fn member_lists_ask_for_the_first_hundred_of_each_channel() {
        let mut lists = GuildSubscription::new(Snowflake::new(200_000_000_000_000_001));
        lists.member_lists = Some(MemberLists::new(
            vec![
                Snowflake::new(300_000_000_000_000_002),
                Snowflake::new(300_000_000_000_000_003),
            ],
            vec![Snowflake::new(300_000_000_000_000_020)],
        ));
        let mut cleared = GuildSubscription::new(Snowflake::new(200_000_000_000_000_002));
        cleared.member_lists = Some(MemberLists::default());
        let command = GatewayCommand::SubscribeGuilds {
            guilds: vec![lists, cleared],
        };

        let payload: Value = serde_json::from_str(&command.to_payload()).unwrap();

        assert_eq!(
            payload,
            json!({"op": 37, "d": {"subscriptions": {
                "200000000000000001": {
                    "typing": true, "activities": true, "threads": true,
                    "channels": {
                        "300000000000000002": [[0, 99]],
                        "300000000000000003": [[0, 99]]
                    },
                    "thread_member_lists": ["300000000000000020"]
                },
                "200000000000000002": {
                    "typing": true, "activities": true, "threads": true,
                    "channels": {},
                    "thread_member_lists": []
                }
            }}})
        );
    }

    #[test]
    fn guild_subscriptions_split_below_the_payload_limit() {
        let guilds: Vec<_> = (0..1000)
            .map(|index| {
                let mut guild =
                    GuildSubscription::new(Snowflake::new(200_000_000_000_000_000 + index));
                if index % 2 == 0 {
                    guild.member_lists = Some(MemberLists::new(
                        (0..10)
                            .map(|channel| Snowflake::new(300_000_000_000_000_000 + channel))
                            .collect(),
                        vec![Snowflake::new(300_000_000_000_000_100)],
                    ));
                }
                guild
            })
            .collect();

        let commands = GatewayCommand::subscribe_guilds(&guilds);

        assert!(commands.len() > 1);
        let mut seen = Vec::new();
        for command in &commands {
            let payload = command.to_payload();
            assert!(payload.len() <= MAX_PAYLOAD, "{} bytes", payload.len());
            let payload: Value = serde_json::from_str(&payload).unwrap();
            seen.extend(
                payload["d"]["subscriptions"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|id| id.parse::<u64>().unwrap()),
            );
        }
        seen.sort_unstable();
        assert_eq!(
            seen,
            guilds
                .iter()
                .map(|guild| guild.guild_id.get())
                .collect::<Vec<_>>()
        );
        assert!(GatewayCommand::subscribe_guilds(&[]).is_empty());
    }

    #[test]
    fn forum_unreads_are_asked_as_the_official_client_asks() {
        let command = GatewayCommand::RequestForumUnreads {
            guild_id: Snowflake::new(200_000_000_000_000_001),
            forum_id: Snowflake::new(300_000_000_000_000_050),
            threads: vec![
                (Snowflake::new(300_000_000_000_000_060), Snowflake::new(61)),
                (Snowflake::new(300_000_000_000_000_062), Snowflake::new(63)),
            ],
        };

        assert_eq!(
            parse(&command.to_payload()),
            json!({"op": 28, "d": {
                "guild_id": "200000000000000001",
                "channel_id": "300000000000000050",
                "threads": [
                    {"thread_id": "300000000000000060", "ack_message_id": "61"},
                    {"thread_id": "300000000000000062", "ack_message_id": "63"},
                ],
            }})
        );
    }

    #[test]
    fn a_forum_unreads_frame_never_names_more_than_180_posts() {
        let command = GatewayCommand::RequestForumUnreads {
            guild_id: Snowflake::new(1),
            forum_id: Snowflake::new(2),
            threads: (0..200)
                .map(|post| (Snowflake::new(10 + post), Snowflake::new(5)))
                .collect(),
        };

        let payload = parse(&command.to_payload());
        assert_eq!(payload["d"]["threads"].as_array().map(Vec::len), Some(180));
    }
}
