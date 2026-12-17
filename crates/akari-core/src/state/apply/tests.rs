use serde_json::{Value, json};

use super::*;
use crate::gateway::{GatewayEvent, decode};
use crate::model::{Permissions, Snowflake};

const ME: u64 = 100_000_000_000_000_001;
const MIRA: u64 = 100_000_000_000_000_002;
const G1: u64 = 200_000_000_000_000_001;
const G2: u64 = 200_000_000_000_000_002;
const G3: u64 = 200_000_000_000_000_003;
const GENERAL: u64 = 300_000_000_000_000_002;
const THREAD: u64 = 300_000_000_000_000_020;
const VOICE: u64 = 300_000_000_000_000_003;
const DM: u64 = 300_000_000_000_000_010;
const GROUP: u64 = 300_000_000_000_000_011;

pub(crate) fn dispatch(name: &str, data: &Value) -> DispatchEvent {
    let payload = json!({"op": 0, "s": 1, "t": name, "d": data});
    match decode(payload.to_string().as_bytes()) {
        Ok(GatewayEvent::Dispatch { event, .. }) => event,
        other => panic!("expected a dispatch, got {other:?}"),
    }
}

pub(crate) fn fixture(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

// When the 300_000_000_000_000_0xx thread IDs were made.
const THREADS_MADE: &str = "2017-04-07T20:12:53.730000+00:00";

// A thread fixture archived and joined when its ID was made: without a read state a thread is
// read up to those, and the fixtures' own are later than the IDs most tests send.
fn started_when_made(mut thread: Value) -> Value {
    thread["thread_metadata"]["archive_timestamp"] = THREADS_MADE.into();
    if let Some(member) = thread.get_mut("member").filter(|member| member.is_object()) {
        member["join_timestamp"] = THREADS_MADE.into();
    }
    thread
}

pub(crate) fn ready_value() -> Value {
    static READY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    READY
        .get_or_init(|| fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone())
        .clone()
}

pub(crate) fn guild_create_value() -> Value {
    static GUILD_CREATE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    GUILD_CREATE
        .get_or_init(|| fixture(include_str!("../../../tests/fixtures/guild_create.json")))
        .clone()
}

pub(crate) fn thread_create_value() -> Value {
    static THREAD_CREATE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    THREAD_CREATE
        .get_or_init(|| fixture(include_str!("../../../tests/fixtures/thread_create.json")))
        .clone()
}

pub(crate) fn channel_guild_text_value() -> Value {
    static CHANNEL_GUILD_TEXT: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    CHANNEL_GUILD_TEXT
        .get_or_init(|| {
            fixture(include_str!(
                "../../../tests/fixtures/channel_guild_text.json"
            ))
        })
        .clone()
}

pub(crate) fn channel_thread_value() -> Value {
    static CHANNEL_THREAD: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    CHANNEL_THREAD
        .get_or_init(|| fixture(include_str!("../../../tests/fixtures/channel_thread.json")))
        .clone()
}

pub(crate) fn thread_object(id: u64) -> Value {
    let mut thread = thread_create_value();
    let object = thread.as_object_mut().unwrap();
    object.remove("member");
    object.remove("newly_created");
    object.insert("id".to_owned(), id.to_string().into());
    thread
}

fn ready_where(edit: impl FnOnce(&mut Value)) -> State {
    let mut ready = ready_value();
    edit(&mut ready);
    state_from(&ready)
}

fn read_state(state: &State, channel: u64) -> Option<(Option<u64>, u32)> {
    state
        .read_state(Snowflake::new(channel))
        .map(|read| (read.acked.map(|id| id.get()), read.mentions))
}

// A message from Mira that mentions nobody.
fn plain(id: u64, channel: u64) -> Value {
    let mut message = message(id, channel);
    message["mentions"] = json!([]);
    message
}

fn ack(channel: u64, message: u64) -> Value {
    json!({"channel_id": channel.to_string(), "message_id": message.to_string(), "version": 1})
}

fn state_from(ready: &Value) -> State {
    let mut state = State::new();
    state.apply(dispatch("READY", ready), &mut Vec::new());
    state
}

fn ready_state() -> State {
    state_from(&ready_value())
}

fn viewing(channel: u64) -> State {
    let mut state = ready_state();
    state.view_channel(Snowflake::new(channel), &mut Vec::new());
    state
}

fn message_page(messages: &[Value]) -> Vec<model::Message> {
    messages
        .iter()
        .map(|message| serde_json::from_str(&message.to_string()).unwrap())
        .collect()
}

fn apply(state: &mut State, name: &str, data: Value) -> Vec<String> {
    let mut events = Vec::new();
    state.apply(dispatch(name, &data), &mut events);
    events.iter().map(describe).collect()
}

fn describe(event: &StoreEvent) -> String {
    match event {
        StoreEvent::Ready => "Ready".to_owned(),
        StoreEvent::CurrentUserUpdated(user) => {
            format!("CurrentUserUpdated({})", user.user.id.get())
        }
        StoreEvent::UserUpdated(user) => format!("UserUpdated({})", user.id.get()),
        StoreEvent::GuildAdded(guild) => format!("GuildAdded({})", guild.id.get()),
        StoreEvent::GuildUpdated(guild) => format!("GuildUpdated({})", guild.id.get()),
        StoreEvent::GuildRemoved { guild_id } => format!("GuildRemoved({})", guild_id.get()),
        StoreEvent::GuildUnavailable { guild_id } => {
            format!("GuildUnavailable({})", guild_id.get())
        }
        StoreEvent::CurrentMemberUpdated(member) => {
            format!("CurrentMemberUpdated({})", member.guild_id.get())
        }
        StoreEvent::ChannelAdded(channel) => format!("ChannelAdded({})", channel.id.get()),
        StoreEvent::ChannelUpdated(channel) => format!("ChannelUpdated({})", channel.id.get()),
        StoreEvent::ChannelRemoved { channel_id, .. } => {
            format!("ChannelRemoved({})", channel_id.get())
        }
        StoreEvent::MessageInserted(message) => format!("MessageInserted({})", message.id.get()),
        StoreEvent::MessageUpdated(message) => format!("MessageUpdated({})", message.id.get()),
        StoreEvent::AgeGateChanged { guild_id } => format!("AgeGateChanged({})", guild_id.get()),
        StoreEvent::GuildEmojisChanged { guild_id } => {
            format!("GuildEmojisChanged({})", guild_id.get())
        }
        StoreEvent::MessageDeleted { message_id, .. } => {
            format!("MessageDeleted({})", message_id.get())
        }
        StoreEvent::MessagesStale { channel_id } => format!("MessagesStale({})", channel_id.get()),
        StoreEvent::BadgeChanged { channel_id, .. } => {
            format!("BadgeChanged({})", channel_id.get())
        }
        StoreEvent::GuildBadgeChanged { guild_id } => {
            format!("GuildBadgeChanged({})", guild_id.get())
        }
        StoreEvent::ThreadListingChanged { thread_id, .. } => {
            format!("ThreadListingChanged({})", thread_id.get())
        }
        StoreEvent::ThreadActivity {
            parent_id,
            thread_id,
            ..
        } => format!("ThreadActivity({}, {})", parent_id.get(), thread_id.get()),
        StoreEvent::ForumPostsChanged { forum_id } => {
            format!("ForumPostsChanged({})", forum_id.get())
        }
        StoreEvent::PostPreviewChanged { post_id } => {
            format!("PostPreviewChanged({})", post_id.get())
        }
        StoreEvent::PostCountsChanged { forum_id } => {
            format!("PostCountsChanged({})", forum_id.get())
        }
        StoreEvent::MessageReactionsChanged {
            channel_id,
            message_id,
        } => format!(
            "MessageReactionsChanged({}, {})",
            channel_id.get(),
            message_id.get()
        ),
        StoreEvent::ReplyTargetChanged {
            channel_id,
            target_id,
        } => format!(
            "ReplyTargetChanged({}, {})",
            channel_id.get(),
            target_id.get()
        ),
        StoreEvent::PinsUnreadChanged { channel_id } => {
            format!("PinsUnreadChanged({})", channel_id.get())
        }
        StoreEvent::PinsChanged { channel_id } => format!("PinsChanged({})", channel_id.get()),
        StoreEvent::OlderThreadsChanged { parent_id } => {
            format!("OlderThreadsChanged({})", parent_id.get())
        }
        StoreEvent::NotificationAdded {
            channel_id,
            message_id,
        } => format!(
            "NotificationAdded({}, {})",
            channel_id.get(),
            message_id.get()
        ),
        StoreEvent::NotificationsCleared { channel_id } => {
            format!("NotificationsCleared({})", channel_id.get())
        }
        other => format!("{other:?}"),
    }
}

fn ids<T>(items: Vec<Arc<T>>, id: impl Fn(&T) -> u64) -> Vec<u64> {
    let mut ids: Vec<u64> = items.iter().map(|item| id(item)).collect();
    ids.sort_unstable();
    ids
}

fn channel_ids(channels: Vec<Arc<Channel>>) -> Vec<u64> {
    ids(channels, |channel| channel.id.get())
}

fn guild_create(id: u64) -> Value {
    let mut guild = guild_create_value();
    guild["id"] = id.to_string().into();
    guild["properties"]["id"] = id.to_string().into();
    guild
}

#[test]
fn the_first_ready_emits_only_ready() {
    let mut state = State::new();

    let events = apply(&mut state, "READY", ready_value());

    assert_eq!(events, ["Ready"]);
    assert_eq!(
        state.current_user().map(|user| user.user.id.get()),
        Some(ME)
    );
    assert_eq!(ids(state.guilds(), |guild| guild.id.get()), [G1]);
    assert_eq!(state.unavailable_guilds(), [Snowflake::new(G2)]);
    assert_eq!(
        channel_ids(state.guild_channels(Snowflake::new(G1))),
        [300_000_000_000_000_001, GENERAL, 300_000_000_000_000_003]
    );
    assert_eq!(channel_ids(state.threads(Snowflake::new(G1))), [THREAD]);
    assert_eq!(
        channel_ids(state.private_channels()),
        [300_000_000_000_000_010, 300_000_000_000_000_011]
    );
    assert_eq!(
        state
            .channel(Snowflake::new(GENERAL))
            .and_then(|channel| channel.guild_id),
        Some(Snowflake::new(G1))
    );
    assert_eq!(
        state
            .user(Snowflake::new(MIRA))
            .map(|user| user.username.clone()),
        Some("mira".into())
    );
    assert!(
        state
            .user(Snowflake::new(100_000_000_000_000_003))
            .is_some()
    );
    assert_eq!(
        state
            .current_member(Snowflake::new(G1))
            .and_then(|member| member.nick.clone()),
        Some("Tester".into())
    );
}

#[test]
fn a_later_ready_emits_only_the_differences() {
    let mut state = ready_state();
    let mut next = ready_value();
    next["guilds"].as_array_mut().unwrap().remove(1);
    next["merged_members"].as_array_mut().unwrap().remove(1);
    next["guilds"][0]["channels"][1]["name"] = "renamed".into();
    let mut added = next["guilds"][0]["channels"][1].clone();
    added["id"] = "300000000000000004".into();
    next["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(added);
    next["users"][0]["global_name"] = "Mira Two".into();
    next["merged_members"][0][0]["nick"] = "New nick".into();

    let events = apply(&mut state, "READY", next);

    assert_eq!(
        events,
        [
            format!("UserUpdated({MIRA})"),
            format!("GuildRemoved({G2})"),
            format!("CurrentMemberUpdated({G1})"),
            format!("ChannelUpdated({GENERAL})"),
            "ChannelAdded(300000000000000004)".to_owned(),
            "Ready".to_owned(),
        ]
    );
    assert!(state.unavailable_guilds().is_empty());
}

#[test]
fn an_identical_ready_emits_only_ready() {
    let mut state = ready_state();

    assert_eq!(apply(&mut state, "READY", ready_value()), ["Ready"]);
}

#[test]
fn guild_create_adds_a_guild_with_its_channels_and_member() {
    let mut state = ready_state();

    let events = apply(&mut state, "GUILD_CREATE", guild_create(G3));

    assert_eq!(
        events,
        [format!("GuildAdded({G3})"), "ServerListChanged".to_owned()]
    );
    assert_eq!(
        channel_ids(state.guild_channels(Snowflake::new(G3))),
        [300_000_000_000_000_031]
    );
    assert!(state.current_member(Snowflake::new(G3)).is_some());
}

#[test]
fn an_unavailable_guild_comes_back_with_guild_create() {
    let mut state = ready_state();

    let events = apply(&mut state, "GUILD_CREATE", guild_create(G2));

    assert_eq!(
        events,
        [format!("GuildAdded({G2})"), "ServerListChanged".to_owned()]
    );
    assert!(state.unavailable_guilds().is_empty());
    assert!(state.guild(Snowflake::new(G2)).is_some());
}

#[test]
fn a_repeated_guild_create_replaces_the_guild() {
    let mut state = ready_state();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let mut changed = guild_create(G3);
    changed["properties"]["name"] = "Garden 2".into();
    changed["channels"][0]["name"] = "hello".into();

    let identical = apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let events = apply(&mut state, "GUILD_CREATE", changed);

    assert!(identical.is_empty(), "{identical:?}");
    assert_eq!(
        events,
        [
            format!("GuildUpdated({G3})"),
            "ChannelUpdated(300000000000000031)".to_owned()
        ]
    );
    assert_eq!(state.guild_channels(Snowflake::new(G3)).len(), 1);
}

#[test]
fn guild_delete_tells_leaving_from_an_outage() {
    let mut state = ready_state();

    let down = apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G1.to_string(), "unavailable": true}),
    );

    assert_eq!(
        down,
        [
            format!("GuildUnavailable({G1})"),
            "ServerListChanged".to_owned()
        ]
    );
    assert!(state.guild(Snowflake::new(G1)).is_none());
    assert!(state.channel(Snowflake::new(GENERAL)).is_none());
    assert!(state.channel(Snowflake::new(THREAD)).is_none());
    assert!(state.current_member(Snowflake::new(G1)).is_none());
    assert!(state.unavailable_guilds().contains(&Snowflake::new(G1)));

    let left = apply(&mut state, "GUILD_DELETE", json!({"id": G1.to_string()}));

    assert_eq!(left, [format!("GuildRemoved({G1})")]);
    assert!(!state.unavailable_guilds().contains(&Snowflake::new(G1)));
}

#[test]
fn leaving_an_available_guild_removes_everything_in_it() {
    let mut state = ready_state();

    let events = apply(&mut state, "GUILD_DELETE", json!({"id": G1.to_string()}));

    assert_eq!(
        events,
        [
            format!("GuildRemoved({G1})"),
            "ServerListChanged".to_owned()
        ]
    );
    assert!(state.guild_channels(Snowflake::new(G1)).is_empty());
    assert!(state.threads(Snowflake::new(G1)).is_empty());
    assert!(!state.unavailable_guilds().contains(&Snowflake::new(G1)));
}

#[test]
fn guild_update_merges_and_keeps_roles_unless_sent() {
    let mut state = ready_state();

    let renamed = apply(
        &mut state,
        "GUILD_UPDATE",
        json!({"id": G1.to_string(), "name": "New"}),
    );
    let same = apply(
        &mut state,
        "GUILD_UPDATE",
        json!({"id": G1.to_string(), "name": "New"}),
    );

    assert_eq!(renamed, [format!("GuildUpdated({G1})")]);
    assert!(same.is_empty(), "{same:?}");
    let guild = state.guild(Snowflake::new(G1)).unwrap();
    assert_eq!(&*guild.name, "New");
    assert_eq!(guild.roles.len(), 2);
}

#[test]
fn role_events_update_the_guild() {
    let mut state = ready_state();
    let role =
        |id: &str, name: &str| json!({"id": id, "name": name, "permissions": "0", "position": 2});
    let guild_id = G1.to_string();
    let roles = |state: &State| {
        state
            .guild(Snowflake::new(G1))
            .unwrap()
            .roles
            .iter()
            .map(|role| role.name.to_string())
            .collect::<Vec<_>>()
    };

    let created = apply(
        &mut state,
        "GUILD_ROLE_CREATE",
        json!({"guild_id": guild_id, "role": role("500000000000000003", "Helpers")}),
    );
    let updated = apply(
        &mut state,
        "GUILD_ROLE_UPDATE",
        json!({"guild_id": guild_id, "role": role("500000000000000002", "Mods")}),
    );
    let deleted = apply(
        &mut state,
        "GUILD_ROLE_DELETE",
        json!({"guild_id": guild_id, "role_id": "500000000000000003"}),
    );

    for events in [created, updated, deleted] {
        assert_eq!(events, [format!("GuildUpdated({G1})")]);
    }
    assert_eq!(roles(&state), ["@everyone", "Mods"]);
}

#[test]
fn channel_events_add_update_and_remove() {
    let mut state = ready_state();
    let mut channel = fixture(include_str!("../../../tests/fixtures/channel_update.json"));
    channel["id"] = "300000000000000005".into();

    let created = apply(&mut state, "CHANNEL_CREATE", channel.clone());
    channel["name"] = "other".into();
    let recreated = apply(&mut state, "CHANNEL_CREATE", channel);
    let updated = apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({"id": "300000000000000005", "topic": "news"}),
    );
    let parent_deleted = apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "type": 0, "guild_id": G1.to_string()}),
    );
    let dm = apply(
        &mut state,
        "CHANNEL_CREATE",
        fixture(include_str!(
            "../../../tests/fixtures/channel_create_dm.json"
        )),
    );
    let dm_deleted = apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": "300000000000000010", "type": 1}),
    );

    assert_eq!(created, ["ChannelAdded(300000000000000005)"]);
    assert_eq!(recreated, ["ChannelUpdated(300000000000000005)"]);
    assert_eq!(updated, ["ChannelUpdated(300000000000000005)"]);
    assert_eq!(
        state
            .channel(Snowflake::new(300_000_000_000_000_005))
            .and_then(|channel| channel.topic.clone()),
        Some("news".into())
    );
    assert_eq!(
        parent_deleted,
        [
            format!("ChannelRemoved({GENERAL})"),
            format!("ChannelRemoved({THREAD})"),
            format!("GuildBadgeChanged({G1})")
        ]
    );
    assert_eq!(dm, ["ChannelAdded(300000000000000013)"]);
    assert!(
        state
            .user(Snowflake::new(100_000_000_000_000_005))
            .is_some()
    );
    assert_eq!(dm_deleted, ["ChannelRemoved(300000000000000010)"]);
}

#[test]
fn thread_events_add_update_and_remove() {
    let mut state = ready_state();
    let thread = thread_create_value();
    let mut archived = thread.clone();
    archived["thread_metadata"]["archived"] = true.into();

    let created = apply(&mut state, "THREAD_CREATE", thread);
    let threads = channel_ids(state.threads(Snowflake::new(G1)));
    let updated = apply(&mut state, "THREAD_UPDATE", archived);
    let is_archived = state
        .channel(Snowflake::new(300_000_000_000_000_021))
        .and_then(|channel| channel.thread.as_ref().map(|info| info.archived));
    let deleted = apply(
        &mut state,
        "THREAD_DELETE",
        json!({"id": "300000000000000021", "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(), "type": 11}),
    );

    assert_eq!(created, ["ChannelAdded(300000000000000021)"]);
    assert_eq!(threads, [THREAD, 300_000_000_000_000_021]);
    assert_eq!(updated, ["ChannelUpdated(300000000000000021)"]);
    assert_eq!(is_archived, Some(true));
    assert_eq!(deleted, ["ChannelRemoved(300000000000000021)"]);
}

#[test]
fn dm_recipients_are_stored_and_updated() {
    let mut state = ready_state();
    let ready = ready_value();
    let mut group = ready["private_channels"][1].clone();
    let mut mira = ready["users"][0].clone();
    mira["global_name"] = "Mira Two".into();
    group["recipients"] = json!([mira, ready["users"][1]]);
    group.as_object_mut().unwrap().remove("recipient_ids");

    let events = apply(&mut state, "CHANNEL_CREATE", group);

    assert_eq!(events, [format!("UserUpdated({MIRA})")]);
    assert_eq!(
        state
            .user(Snowflake::new(MIRA))
            .and_then(|user| user.global_name.clone()),
        Some("Mira Two".into())
    );
}

#[test]
fn guild_member_update_for_the_current_user_updates_the_member() {
    let mut state = ready_state();

    let events = apply(
        &mut state,
        "GUILD_MEMBER_UPDATE",
        fixture(include_str!(
            "../../../tests/fixtures/guild_member_update.json"
        )),
    );

    assert_eq!(events, [format!("CurrentMemberUpdated({G1})")]);
    let member = state.current_member(Snowflake::new(G1)).unwrap();
    assert!(member.communication_disabled_until.is_some());
    assert_eq!(member.nick.as_deref(), Some("Tester"));
}

#[test]
fn user_update_updates_the_current_user() {
    let mut state = ready_state();

    let events = apply(
        &mut state,
        "USER_UPDATE",
        fixture(include_str!("../../../tests/fixtures/user_update.json")),
    );

    assert_eq!(events, [format!("CurrentUserUpdated({ME})")]);
    assert_eq!(
        state
            .current_user()
            .and_then(|user| user.user.global_name.clone()),
        Some("Akari".into())
    );
}

#[test]
fn ready_supplemental_adds_lazy_private_channels() {
    let mut state = ready_state();

    let events = apply(
        &mut state,
        "READY_SUPPLEMENTAL",
        fixture(include_str!(
            "../../../tests/fixtures/ready_supplemental.json"
        )),
    );

    assert_eq!(events, ["ChannelAdded(300000000000000012)"]);
    assert!(
        state
            .user(Snowflake::new(100_000_000_000_000_004))
            .is_some()
    );
}

#[test]
fn updates_for_unknown_entities_change_nothing() {
    let mut state = ready_state();
    let mut other_member = fixture(include_str!(
        "../../../tests/fixtures/guild_member_update.json"
    ));
    other_member["user"]["id"] = MIRA.to_string().into();
    let mut foreign_channel = fixture(include_str!("../../../tests/fixtures/channel_update.json"));
    foreign_channel["id"] = "300000000000000099".into();
    foreign_channel["guild_id"] = "200000000000000099".into();
    let unknown = [
        (
            "MESSAGE_UPDATE",
            json!({"id": "400000000000000001", "channel_id": GENERAL.to_string(), "content": "x"}),
        ),
        (
            "MESSAGE_DELETE",
            json!({"id": "400000000000000001", "channel_id": GENERAL.to_string()}),
        ),
        (
            "CHANNEL_UPDATE",
            json!({"id": "300000000000000099", "name": "x"}),
        ),
        (
            "THREAD_UPDATE",
            json!({"id": "300000000000000099", "name": "x"}),
        ),
        ("CHANNEL_DELETE", json!({"id": "300000000000000099"})),
        (
            "THREAD_DELETE",
            json!({"id": "300000000000000099", "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(), "type": 11}),
        ),
        ("CHANNEL_CREATE", foreign_channel),
        ("GUILD_MEMBER_UPDATE", other_member),
        // Plain: a mention there is kept for a thread that may still arrive.
        ("MESSAGE_CREATE", {
            let mut plain = message(400_000_000_000_000_090, 300_000_000_000_000_099);
            plain["mentions"] = json!([]);
            plain
        }),
        (
            "GUILD_ROLE_DELETE",
            json!({"guild_id": G1.to_string(), "role_id": "500000000000000099"}),
        ),
        (
            "GUILD_ROLE_CREATE",
            json!({"guild_id": "200000000000000099", "role": {"id": "1", "permissions": "0", "position": 0}}),
        ),
        (
            "GUILD_UPDATE",
            json!({"id": "200000000000000099", "name": "x"}),
        ),
        ("GUILD_DELETE", json!({"id": "200000000000000099"})),
        (
            "USER_UPDATE",
            json!({"id": MIRA.to_string(), "username": "x"}),
        ),
    ];
    let before = ready_state();

    for (name, data) in unknown {
        let events = apply(&mut state, name, data);
        assert!(events.is_empty(), "{name}: {events:?}");
        assert!(state == before, "{name} changed the state");
    }
}

#[test]
fn resumed_and_other_dispatches_change_nothing() {
    let mut state = ready_state();
    let before = ready_state();

    assert!(apply(&mut state, "RESUMED", json!({})).is_empty());
    assert!(
        apply(
            &mut state,
            "TYPING_START",
            json!({"channel_id": GENERAL.to_string()})
        )
        .is_empty()
    );
    assert!(state == before);
}

#[test]
fn permissions_follow_role_and_member_changes() {
    let mut ready = ready_value();
    ready["guilds"][0]["properties"]["owner_id"] = MIRA.to_string().into();
    let mut state = state_from(&ready);
    let now = 0;
    let general = Snowflake::new(GENERAL);

    let as_moderator = state.permissions(general, now);
    apply(
        &mut state,
        "GUILD_MEMBER_UPDATE",
        json!({"guild_id": G1.to_string(), "user": {"id": ME.to_string(), "username": "akari_tester"}, "roles": []}),
    );
    let as_everyone = state.permissions(general, now);
    apply(
        &mut state,
        "GUILD_ROLE_UPDATE",
        json!({"guild_id": G1.to_string(), "role": {"id": G1.to_string(), "name": "@everyone", "permissions": "0", "position": 0}}),
    );
    let as_nobody = state.permissions(general, now);

    assert_eq!(as_moderator, Some(Permissions::ALL));
    let everyone = as_everyone.unwrap();
    assert!(everyone.contains(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES));
    assert!(!everyone.contains(Permissions::ADMINISTRATOR));
    assert_eq!(as_nobody, Some(Permissions::NONE));
    assert_eq!(
        state.permissions(Snowflake::new(THREAD), now),
        Some(Permissions::NONE)
    );
    assert_eq!(
        state.permissions(Snowflake::new(300_000_000_000_000_010), now),
        None
    );
    assert_eq!(
        state.permissions(Snowflake::new(300_000_000_000_000_099), now),
        None
    );
}

#[test]
fn a_later_ready_implies_the_channels_of_guilds_that_go_away() {
    let mut gone = ready_state();
    let mut down = ready_state();
    let mut without = ready_value();
    without["guilds"].as_array_mut().unwrap().remove(0);
    without["merged_members"].as_array_mut().unwrap().remove(0);
    let mut unavailable = ready_value();
    unavailable["guilds"][0] = json!({"id": G1.to_string(), "unavailable": true});

    let gone = apply(&mut gone, "READY", without);
    let down = apply(&mut down, "READY", unavailable);

    assert_eq!(
        gone,
        [
            format!("GuildRemoved({G1})"),
            "ServerListChanged".to_owned(),
            "Ready".to_owned()
        ]
    );
    assert_eq!(
        down,
        [
            format!("GuildUnavailable({G1})"),
            "ServerListChanged".to_owned(),
            "Ready".to_owned()
        ]
    );
}

fn message(id: u64, channel: u64) -> Value {
    static MESSAGE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let mut message = MESSAGE
        .get_or_init(|| fixture(include_str!("../../../tests/fixtures/message_create.json")))
        .clone();
    message["id"] = id.to_string().into();
    message["channel_id"] = channel.to_string().into();
    message
}

fn viewing_general() -> State {
    let mut state = ready_state();
    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    state
}

fn message_ids(state: &State, channel: u64) -> Option<Vec<u64>> {
    let window = state.messages(Snowflake::new(channel))?;
    Some(
        window
            .messages
            .iter()
            .map(|message| message.id.get())
            .collect(),
    )
}

#[test]
fn message_create_reaches_only_viewed_channels() {
    let mut state = viewing_general();

    let viewed = apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let other = apply(
        &mut state,
        "MESSAGE_CREATE",
        message(11, 300_000_000_000_000_003),
    );

    assert_eq!(viewed, ["MessageInserted(10)"]);
    assert!(other.is_empty(), "{other:?}");
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10]));
    assert!(
        state
            .message(Snowflake::new(GENERAL), Snowflake::new(10))
            .is_some()
    );
}

#[test]
fn bulk_delete_removes_only_stored_messages() {
    let mut state = viewing_general();
    for id in 10..13 {
        apply(&mut state, "MESSAGE_CREATE", message(id, GENERAL));
    }

    let events = apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["10", "11", "99"], "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(events, ["MessageDeleted(10)", "MessageDeleted(11)"]);
    assert_eq!(message_ids(&state, GENERAL), Some(vec![12]));
}

#[test]
fn removing_a_channel_or_guild_drops_its_window() {
    let mut channel_gone = viewing_general();
    apply(&mut channel_gone, "MESSAGE_CREATE", message(10, GENERAL));
    let mut guild_gone = viewing_general();
    apply(&mut guild_gone, "MESSAGE_CREATE", message(10, GENERAL));

    let deleted = apply(
        &mut channel_gone,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string(), "type": 0}),
    );
    let left = apply(
        &mut guild_gone,
        "GUILD_DELETE",
        json!({"id": G1.to_string()}),
    );

    assert_eq!(
        deleted,
        [
            format!("ChannelRemoved({GENERAL})"),
            format!("ChannelRemoved({THREAD})"),
            format!("GuildBadgeChanged({G1})")
        ]
    );
    assert_eq!(
        left,
        [
            format!("GuildRemoved({G1})"),
            "ServerListChanged".to_owned()
        ]
    );
    assert_eq!(message_ids(&channel_gone, GENERAL), None);
    assert_eq!(message_ids(&guild_gone, GENERAL), None);
}

#[test]
fn a_new_session_marks_windows_stale_and_keeps_their_messages() {
    let mut state = viewing_general();
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let events = apply(&mut state, "READY", ready_value());
    let late = apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));

    assert_eq!(
        events,
        [format!("MessagesStale({GENERAL})"), "Ready".to_owned()]
    );
    let window = state.messages(Snowflake::new(GENERAL)).unwrap();
    assert!(window.stale);
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10]));
    assert!(late.is_empty(), "{late:?}");
}

#[test]
fn a_new_session_drops_the_windows_of_channels_that_are_gone() {
    let mut state = viewing_general();
    let mut next = ready_value();
    next["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    next["guilds"][0]["threads"] = json!([]);

    let events = apply(&mut state, "READY", next);

    assert_eq!(
        events,
        [
            format!("ChannelRemoved({GENERAL})"),
            format!("ChannelRemoved({THREAD})"),
            format!("GuildBadgeChanged({G1})"),
            "Ready".to_owned()
        ]
    );
    assert_eq!(message_ids(&state, GENERAL), None);
}

#[test]
fn a_repeated_guild_create_keeps_its_windows_and_member() {
    let mut state = ready_state();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let welcome = 300_000_000_000_000_031;
    state.view_channel(Snowflake::new(welcome), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, welcome));
    let mut without_member = guild_create(G3);
    without_member["members"] = json!([]);

    let repeated = apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let memberless = apply(&mut state, "GUILD_CREATE", without_member);
    let live = apply(&mut state, "MESSAGE_CREATE", message(11, welcome));

    assert!(repeated.is_empty(), "{repeated:?}");
    assert!(memberless.is_empty(), "{memberless:?}");
    assert_eq!(live, ["MessageInserted(11)"]);
    assert_eq!(message_ids(&state, welcome), Some(vec![10, 11]));
    assert!(state.current_member(Snowflake::new(G3)).is_some());
}

thread_local! {
    static DIFF_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

thread_local! {
    static THREAD_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn scanned_for_threads() {
    THREAD_SCANS.with(|count| count.set(count.get() + 1));
}

fn thread_scans() -> usize {
    THREAD_SCANS.with(std::cell::Cell::get)
}

#[test]
fn channel_writes_find_threads_without_scanning_every_channel() {
    let mut state = ready_state();
    let before = thread_scans();

    apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({"id": GENERAL.to_string(), "topic": "changed"}),
    );
    let mut created = channel_guild_text_value();
    created["id"] = "300000000000000040".into();
    apply(&mut state, "CHANNEL_CREATE", created);
    apply(&mut state, "THREAD_CREATE", thread_create_value());

    assert_eq!(thread_scans(), before);
}

pub(crate) fn on_next_diff(hook: impl FnOnce() + 'static) {
    DIFF_HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(super) fn run_diff_hook() {
    if let Some(hook) = DIFF_HOOK.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

fn last_message(state: &State, channel: u64) -> Option<u64> {
    state
        .channel(Snowflake::new(channel))
        .and_then(|channel| channel.last_message_id)
        .map(|id| id.get())
}

// A history page of the fixture's message, oldest first, as a load of `kind` brings it.
fn load_page(
    state: &mut State,
    channel: u64,
    kind: LoadKind,
    ids: &[u64],
    reached_end: bool,
) -> Vec<String> {
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(channel), kind, 1, &mut events)
        .unwrap();
    let page = ids
        .iter()
        .map(|id| serde_json::from_str(&message(*id, channel).to_string()).unwrap())
        .collect();
    state.finish_load(ticket, page, reached_end, &mut events);
    events.iter().map(describe).collect()
}

fn pinned_only(state: &mut State, channel: u64, messages: &[Value]) {
    let items: Vec<Value> = messages
        .iter()
        .map(|message| {
            let mut message = message.clone();
            message["pinned"] = true.into();
            json!({"pinned_at": "2026-10-02T09:30:00+00:00", "message": message})
        })
        .collect();
    let page = json!({"items": items, "has_more": false}).to_string();
    let ask = state
        .begin_pins(
            Snowflake::new(channel),
            crate::state::PinsLoad::First,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_pins(ask, serde_json::from_str(&page).unwrap(), &mut Vec::new());
}

fn dm_message(id: u64, channel: u64) -> Value {
    let mut message = message(id, channel);
    let fields = message.as_object_mut().unwrap();
    fields.remove("guild_id");
    fields.remove("member");
    message
}

#[test]
fn channels_keep_their_last_message_from_ready_create_and_update() {
    let mut state = ready_state();
    let mut created = fixture(include_str!("../../../tests/fixtures/channel_update.json"));
    created["id"] = "300000000000000005".into();
    created["last_message_id"] = "400000000000000040".into();
    let mut repeated_dm = fixture(include_str!(
        "../../../tests/fixtures/channel_create_dm.json"
    ));
    repeated_dm["id"] = DM.to_string().into();
    repeated_dm["last_message_id"] = "400000000000000010".into();
    let update = |last: Value| json!({"id": GENERAL.to_string(), "last_message_id": last});

    assert_eq!(last_message(&state, DM), Some(400_000_000_000_000_020));
    assert_eq!(last_message(&state, GROUP), Some(400_000_000_000_000_021));
    apply(&mut state, "CHANNEL_CREATE", created);
    let raised = apply(
        &mut state,
        "CHANNEL_UPDATE",
        update("400000000000000050".into()),
    );
    let older = apply(
        &mut state,
        "CHANNEL_UPDATE",
        update("400000000000000045".into()),
    );
    let cleared = apply(&mut state, "CHANNEL_UPDATE", update(Value::Null));
    apply(&mut state, "CHANNEL_CREATE", repeated_dm);

    assert_eq!(
        last_message(&state, 300_000_000_000_000_005),
        Some(400_000_000_000_000_040)
    );
    assert_eq!(raised, [format!("ChannelUpdated({GENERAL})")]);
    assert!(older.is_empty(), "{older:?}");
    assert!(cleared.is_empty(), "{cleared:?}");
    assert_eq!(last_message(&state, GENERAL), Some(400_000_000_000_000_050));
    assert_eq!(last_message(&state, DM), Some(400_000_000_000_000_020));
}

#[test]
fn a_dm_message_raises_its_last_message_and_reports_it() {
    let mut state = ready_state();

    let events = apply(
        &mut state,
        "MESSAGE_CREATE",
        dm_message(400_000_000_000_000_030, DM),
    );

    assert_eq!(
        events,
        [
            format!("ChannelUpdated({DM})"),
            format!("BadgeChanged({DM})")
        ],
        "the message mentions the user"
    );
    assert_eq!(last_message(&state, DM), Some(400_000_000_000_000_030));
}

#[test]
fn a_viewed_dm_reports_the_message_first() {
    let mut state = ready_state();
    state.view_channel(Snowflake::new(DM), &mut Vec::new());

    let events = apply(
        &mut state,
        "MESSAGE_CREATE",
        dm_message(400_000_000_000_000_030, DM),
    );

    assert_eq!(
        events,
        [
            "MessageInserted(400000000000000030)".to_owned(),
            format!("ChannelUpdated({DM})"),
            format!("BadgeChanged({DM})")
        ]
    );
}

#[test]
fn a_message_in_a_guild_channel_changes_it_silently() {
    let mut state = ready_state();
    let mut plain = message(400_000_000_000_000_030, GENERAL);
    plain["mentions"] = json!([]);

    let events = apply(&mut state, "MESSAGE_CREATE", plain);

    assert!(events.is_empty(), "{events:?}");
    assert_eq!(last_message(&state, GENERAL), Some(400_000_000_000_000_030));
}

#[test]
fn an_older_message_leaves_the_last_message() {
    let mut state = ready_state();

    let events = apply(
        &mut state,
        "MESSAGE_CREATE",
        dm_message(400_000_000_000_000_015, DM),
    );

    assert!(events.is_empty(), "{events:?}");
    assert_eq!(last_message(&state, DM), Some(400_000_000_000_000_020));
}

#[test]
fn a_later_ready_reports_guild_channels_only_beyond_their_last_message() {
    let mut state = ready_state();
    let mut next = ready_value();
    let channels = &mut next["guilds"][0]["channels"];
    assert_eq!(channels[1]["id"], GENERAL.to_string());
    assert_eq!(channels[2]["id"], VOICE.to_string());
    channels[1]["last_message_id"] = "400000000000000099".into();
    channels[2]["name"] = "Voice 2".into();
    assert_eq!(next["private_channels"][0]["id"], DM.to_string());
    next["private_channels"][0]["last_message_id"] = "400000000000000098".into();

    let events = apply(&mut state, "READY", next);

    assert_eq!(
        events,
        [
            format!("ChannelUpdated({VOICE})"),
            format!("ChannelUpdated({DM})"),
            "Ready".to_owned()
        ]
    );
    assert_eq!(last_message(&state, GENERAL), Some(400_000_000_000_000_099));
}

#[test]
fn a_components_v2_message_keeps_its_flag() {
    let mut state = viewing_general();
    let mut v2 = message(400_000_000_000_000_030, GENERAL);
    v2["flags"] = (1u64 << 15).into();
    v2["content"] = "".into();

    apply(&mut state, "MESSAGE_CREATE", v2);
    apply(
        &mut state,
        "MESSAGE_CREATE",
        message(400_000_000_000_000_031, GENERAL),
    );

    let stored = |id| {
        state
            .message(Snowflake::new(GENERAL), Snowflake::new(id))
            .unwrap()
    };
    assert!(stored(400_000_000_000_000_030).uses_components_v2());
    assert!(!stored(400_000_000_000_000_031).uses_components_v2());
}

#[test]
fn a_window_opened_before_the_first_ready_survives_it() {
    let mut state = State::new();
    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    let ticket = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    let page = message_page(&[message(10, GENERAL), message(11, GENERAL)]);
    state.finish_load(ticket, page, true, &mut Vec::new());

    let events = apply(&mut state, "READY", ready_value());

    assert_eq!(
        events,
        [format!("MessagesStale({GENERAL})"), "Ready".into()]
    );
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10, 11]));
}

#[test]
fn a_window_loaded_before_first_ready_is_marked_stale() {
    let mut state = State::new();
    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    let ticket = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    let page = message_page(&[message(10, GENERAL), message(11, GENERAL)]);
    state.finish_load(ticket, page, true, &mut Vec::new());

    let events = apply(&mut state, "READY", ready_value());

    assert!(
        events.contains(&format!("MessagesStale({GENERAL})")),
        "expected MessagesStale for pre-READY window: {events:?}"
    );
    assert_eq!(state.stale_channels(), vec![Snowflake::new(GENERAL)]);
}

#[test]
fn an_empty_window_opened_before_first_ready_is_not_marked_stale() {
    let mut state = State::new();
    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());

    let events = apply(&mut state, "READY", ready_value());

    assert_eq!(events, ["Ready"]);
    assert!(state.stale_channels().is_empty());
}

mod acks;
mod actions;
mod app_badge;
mod badges;
mod concern;
mod edits;
mod embeds;
mod expressions;
mod forum;
mod media;
mod mention_list;
mod notify;
mod notify_posts;
mod notify_replay;
mod notify_store;
mod notify_text;
mod picker;
mod pin_list;
mod pins;
mod reactions;
mod read_states;
mod replies;
mod requests;
mod status;
mod thread_boxes;
mod thread_browser;
mod thread_create;
mod thread_levels;
mod thread_sync;
mod threads;
