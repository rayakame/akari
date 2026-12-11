use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::*;
use crate::gateway::{GatewayEvent, decode};
use crate::model::{self, Permissions, Snowflake};
use crate::state::{PostCount, wall_millis};

const G1: u64 = 200_000_000_000_000_001;
const G3: u64 = 200_000_000_000_000_003;
const GENERAL: u64 = 300_000_000_000_000_002;
const WAIT: Duration = Duration::from_secs(5);

fn dispatch(name: &str, data: &Value) -> DispatchEvent {
    let payload = json!({"op": 0, "s": 1, "t": name, "d": data});
    match decode(payload.to_string().as_bytes()) {
        Ok(GatewayEvent::Dispatch { event, .. }) => event,
        other => panic!("expected a dispatch, got {other:?}"),
    }
}

fn fixture(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

fn ready() -> DispatchEvent {
    dispatch(
        "READY",
        &fixture(include_str!("../../../tests/fixtures/ready.json"))["d"],
    )
}

fn ready_store() -> Store {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready());
    store
}

fn rename(channel: u64, name: &str) -> DispatchEvent {
    dispatch(
        "CHANNEL_UPDATE",
        &json!({"id": channel.to_string(), "name": name}),
    )
}

fn describe(event: &StoreEvent) -> String {
    match event {
        StoreEvent::Ready => "Ready".to_owned(),
        StoreEvent::GuildUpdated(guild) => format!("GuildUpdated({})", guild.id.get()),
        StoreEvent::ChannelUpdated(channel) => format!("ChannelUpdated({})", channel.id.get()),
        StoreEvent::Connection(state) => format!("Connection({state:?})"),
        StoreEvent::MessageInserted(message) => format!("MessageInserted({})", message.id.get()),
        other => format!("{other:?}"),
    }
}

async fn next(subscription: &Subscription) -> Option<String> {
    tokio::time::timeout(WAIT, subscription.next())
        .await
        .expect("no event arrived")
        .map(|event| describe(&event))
}

fn message_create(template: &model::Message, id: u64) -> DispatchEvent {
    let mut message = template.clone();
    message.id = Snowflake::new(id);
    DispatchEvent::MessageCreate(Box::new(message))
}

fn message_template() -> model::Message {
    let mut message: model::Message =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    message.channel_id = Snowflake::new(GENERAL);
    message
}

#[tokio::test]
async fn subscribers_get_events_in_order() {
    let store = Store::new(DEFAULT_LIMITS);
    let first = store.subscribe();
    let second = store.subscribe();

    store.apply(ready());
    store.apply(dispatch(
        "GUILD_UPDATE",
        &json!({"id": G1.to_string(), "name": "New"}),
    ));
    store.apply(rename(GENERAL, "renamed"));

    for subscription in [&first, &second] {
        assert_eq!(next(subscription).await.as_deref(), Some("Ready"));
        assert_eq!(
            next(subscription).await,
            Some(format!("GuildUpdated({G1})"))
        );
        assert_eq!(
            next(subscription).await,
            Some(format!("ChannelUpdated({GENERAL})"))
        );
    }
}

#[tokio::test]
async fn a_subscriber_sees_only_changes_after_subscribing() {
    let store = ready_store();
    let subscription = store.subscribe();

    store.apply(rename(GENERAL, "renamed"));

    assert_eq!(
        next(&subscription).await,
        Some(format!("ChannelUpdated({GENERAL})"))
    );
}

#[test]
fn a_dropped_subscription_is_forgotten() {
    let store = ready_store();
    let kept = store.subscribe();
    drop(store.subscribe());

    store.apply(rename(GENERAL, "renamed"));

    assert_eq!(store.subscriber_count(), 1);
    drop(kept);
}

#[tokio::test]
async fn a_stalled_subscriber_never_blocks_the_store() {
    let store = ready_store();
    store.view_channel(Snowflake::new(GENERAL));
    let stalled = store.subscribe();
    let reader = store.subscribe();
    // Mentions would add badge events to every message.
    let mut template = message_template();
    template.mentions.clear();
    let last = 400_000_000_000_020_000;
    let reading = tokio::spawn(async move {
        let mut seen = 0_usize;
        while let Some(event) = reader.next().await {
            seen += 1;
            if let StoreEvent::MessageInserted(message) = event
                && message.id.get() == last
            {
                return seen;
            }
        }
        seen
    });

    let writing = thread::spawn(move || {
        for id in (last - 19_999)..=last {
            store.apply(message_create(&template, id));
        }
        store
    });
    let store = writing.join().unwrap();
    let seen = tokio::time::timeout(Duration::from_secs(30), reading)
        .await
        .expect("the reading subscriber fell behind for good")
        .unwrap();

    // 20,000 inserts, and a trim for each one past the first 200.
    assert_eq!(stalled.buffered(), 39_800);
    assert_eq!(seen, 39_799);
    assert_eq!(
        store
            .messages(Snowflake::new(GENERAL))
            .unwrap()
            .messages
            .len(),
        200
    );
    assert_eq!(
        next(&stalled).await,
        Some(format!("MessageInserted({})", last - 19_999))
    );
}

#[test]
fn snapshots_never_change_and_reads_stay_consistent() {
    let store = ready_store();
    store.view_channel(Snowflake::new(GENERAL));
    store.apply(message_create(&message_template(), 10));
    let channel = store.channel(Snowflake::new(GENERAL)).unwrap();
    let channel_copy = (*channel).clone();
    let window = store.messages(Snowflake::new(GENERAL)).unwrap();
    let window_ids: Vec<_> = window.messages.iter().map(|message| message.id).collect();

    store.apply(rename(GENERAL, "renamed"));
    store.apply(dispatch(
        "MESSAGE_DELETE",
        &json!({"id": "10", "channel_id": GENERAL.to_string()}),
    ));

    assert_eq!(*channel, channel_copy);
    assert_eq!(
        window
            .messages
            .iter()
            .map(|message| message.id)
            .collect::<Vec<_>>(),
        window_ids
    );

    let guild = fixture(include_str!("../../../tests/fixtures/guild_create.json"));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let store = store.clone();
            thread::spawn(move || {
                for _ in 0..2_000 {
                    for id in [G1, G3] {
                        let channels = store.guild_channels(Snowflake::new(id));
                        let mut ids: Vec<_> = channels.iter().map(|channel| channel.id).collect();
                        assert!(
                            channels
                                .iter()
                                .all(|channel| channel.guild_id == Some(Snowflake::new(id)))
                        );
                        ids.sort_unstable();
                        ids.dedup();
                        assert_eq!(ids.len(), channels.len());
                    }
                    if let Some(channel) = store.channel(Snowflake::new(GENERAL)) {
                        assert_eq!(channel.id, Snowflake::new(GENERAL));
                    }
                }
            })
        })
        .collect();
    for round in 0..500 {
        store.apply(dispatch("GUILD_CREATE", &guild));
        store.apply(rename(GENERAL, &format!("round {round}")));
        store.apply(dispatch("GUILD_DELETE", &json!({"id": G3.to_string()})));
    }
    for reader in readers {
        reader.join().unwrap();
    }
}

#[tokio::test]
async fn finish_ends_subscriptions_after_their_buffered_events() {
    let store = ready_store();
    let subscription = store.subscribe();
    store.apply(rename(GENERAL, "renamed"));

    store.finish();

    assert_eq!(
        next(&subscription).await,
        Some(format!("ChannelUpdated({GENERAL})"))
    );
    assert_eq!(next(&subscription).await, None);
}

#[tokio::test]
async fn subscribing_after_finish_ends_at_once() {
    let store = ready_store();
    store.finish();

    let subscription = store.subscribe();
    store.apply(rename(GENERAL, "renamed"));

    assert_eq!(next(&subscription).await, None);
    assert_eq!(
        store
            .channel(Snowflake::new(GENERAL))
            .and_then(|channel| channel.name.clone()),
        Some("renamed".into())
    );
}

#[tokio::test]
async fn connection_changes_are_state_and_events() {
    let store = Store::new(DEFAULT_LIMITS);
    let subscription = store.subscribe();

    store.set_connection(ConnectionState::Connecting);
    store.set_connection(ConnectionState::Connecting);
    store.set_connection(ConnectionState::Online);

    assert!(matches!(store.connection(), ConnectionState::Online));
    assert_eq!(
        next(&subscription).await.as_deref(),
        Some("Connection(Connecting)")
    );
    assert_eq!(
        next(&subscription).await.as_deref(),
        Some("Connection(Online)")
    );
}

#[test]
fn a_ready_is_built_and_diffed_outside_the_lock() {
    let store = ready_store();
    let (parked, release) = store.park_next_conversion();
    let applying = {
        let store = store.clone();
        thread::spawn(move || store.apply(ready()))
    };
    parked
        .recv_timeout(WAIT)
        .expect("READY never reached the build");

    let (read, done) = std_mpsc::channel();
    {
        let store = store.clone();
        thread::spawn(move || {
            let _ = read.send(store.guilds().len());
        });
    }
    let guilds = done.recv_timeout(WAIT);
    release.send(()).unwrap();
    applying.join().unwrap();

    assert_eq!(guilds, Ok(1), "a read waited for the READY build");
}

#[test]
fn a_later_ready_is_diffed_outside_the_lock() {
    let store = ready_store();
    let (parked, on_parked) = std_mpsc::channel();
    let (release, on_release) = std_mpsc::channel::<()>();
    let applying = {
        let store = store.clone();
        thread::spawn(move || {
            crate::state::apply::tests::on_next_diff(move || {
                let _ = parked.send(());
                let _ = on_release.recv();
            });
            store.apply(ready());
        })
    };
    on_parked
        .recv_timeout(WAIT)
        .expect("READY never reached the diff");

    let (read, done) = std_mpsc::channel();
    {
        let store = store.clone();
        thread::spawn(move || {
            let _ = read.send(store.guilds().len());
        });
    }
    let guilds = done.recv_timeout(WAIT);
    release.send(()).unwrap();
    applying.join().unwrap();

    assert_eq!(guilds, Ok(1), "a read waited for the READY diff");
}

fn guild_create() -> DispatchEvent {
    dispatch(
        "GUILD_CREATE",
        &fixture(include_str!("../../../tests/fixtures/guild_create.json")),
    )
}

#[test]
fn a_guild_create_is_converted_outside_the_lock() {
    let store = ready_store();
    let (parked, release) = store.park_next_conversion();
    let applying = {
        let store = store.clone();
        thread::spawn(move || store.apply(guild_create()))
    };
    parked
        .recv_timeout(WAIT)
        .expect("GUILD_CREATE never reached the conversion");

    let (read, done) = std_mpsc::channel();
    {
        let store = store.clone();
        thread::spawn(move || {
            let _ = read.send(store.guilds().len());
        });
    }
    let guilds = done.recv_timeout(WAIT);
    release.send(()).unwrap();
    applying.join().unwrap();

    assert_eq!(
        guilds,
        Ok(1),
        "a read waited for the GUILD_CREATE conversion"
    );
    assert_eq!(store.guilds().len(), 2);
}

#[test]
fn a_long_write_warns_with_its_event_name_only() {
    let store = ready_store();
    store.delay_next_write(Duration::from_millis(5));

    store.apply(guild_create());

    let long = store.long_holds();
    assert!(
        long.iter()
            .any(|(event, held)| *event == "GUILD_CREATE" && *held > Duration::from_millis(4)),
        "{long:?}"
    );
}

fn raw_list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn raw_id(value: &Value) -> u64 {
    value["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .or_else(|| {
            value["properties"]["id"]
                .as_str()
                .and_then(|id| id.parse().ok())
        })
        .expect("a guild without an id")
}

// Run on a real READY with:
// AKARI_READY_FIXTURE="$PWD/captures/ready-<unix time>.json" \
//   cargo test -p akari-core --lib -- --ignored captured_ready_builds_the_store --nocapture
#[test]
#[ignore = "needs AKARI_READY_FIXTURE, a READY captured with `akari-cli connect --capture`"]
fn captured_ready_builds_the_store() {
    let path = std::env::var("AKARI_READY_FIXTURE")
        .expect("AKARI_READY_FIXTURE must point to a captured READY message");
    let json = std::fs::read_to_string(&path).expect("AKARI_READY_FIXTURE is not readable");
    let raw: Value = serde_json::from_str(&json).expect("AKARI_READY_FIXTURE is not JSON");
    let ready = match decode(json.as_bytes()) {
        Ok(GatewayEvent::Dispatch { event, .. }) => event,
        Ok(_) => panic!("AKARI_READY_FIXTURE is not a dispatch"),
        Err(err) => {
            let mut text = err.to_string();
            let mut source = std::error::Error::source(&err);
            while let Some(cause) = source {
                text = format!("{text}: {cause}");
                source = cause.source();
            }
            panic!("READY didn't decode: {text}");
        }
    };
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready);
    let data = &raw["d"];

    let (unavailable, available): (Vec<&Value>, Vec<&Value>) = raw_list(&data["guilds"])
        .iter()
        .partition(|guild| guild["unavailable"].as_bool() == Some(true));
    let mut marked: Vec<u64> = unavailable.iter().map(|guild| raw_id(guild)).collect();
    marked.sort_unstable();
    let mut found: Vec<u64> = store
        .unavailable_guilds()
        .iter()
        .map(|id| id.get())
        .collect();
    found.sort_unstable();
    assert_eq!(
        found, marked,
        "guilds became unavailable that READY didn't mark"
    );
    assert_eq!(
        store.guilds().len(),
        available.len(),
        "available guilds were lost"
    );

    let (mut channels, mut visible, mut threads) = (0, 0, 0);
    for raw_guild in available {
        let id = Snowflake::new(raw_id(raw_guild));
        assert!(store.guild(id).is_some(), "guild {} is missing", id.get());
        assert!(
            store.current_member(id).is_some(),
            "guild {} has no current member",
            id.get()
        );
        let guild_channels = store.guild_channels(id);
        let guild_threads = store.threads(id);
        assert_eq!(
            guild_channels.len() + guild_threads.len(),
            raw_list(&raw_guild["channels"]).len() + raw_list(&raw_guild["threads"]).len(),
            "guild {} lost channels or threads",
            id.get()
        );
        for channel in guild_channels.iter().chain(&guild_threads) {
            let permissions = store.permissions(channel.id).unwrap_or_else(|| {
                panic!(
                    "no permissions for channel {} in guild {}",
                    channel.id.get(),
                    id.get()
                )
            });
            if !channel.is_thread() && permissions.contains(Permissions::VIEW_CHANNEL) {
                visible += 1;
            }
        }
        channels += guild_channels.len();
        threads += guild_threads.len();
    }

    let private_channels = store.private_channels();
    assert_eq!(
        private_channels.len(),
        raw_list(&data["private_channels"]).len(),
        "private channels were lost"
    );
    for channel in &private_channels {
        for recipient in &channel.recipients {
            assert!(
                store.user(*recipient).is_some(),
                "a recipient of private channel {} doesn't resolve",
                channel.id.get()
            );
        }
    }

    println!(
        "guilds: {}, channels: {channels}, visible channels: {visible}, threads: {threads}, DMs: {}",
        store.guilds().len(),
        private_channels.len()
    );
}

#[tokio::test]
async fn next_batch_returns_buffered_events_in_order_up_to_max() {
    let store = ready_store();
    let subscription = store.subscribe();
    for name in ["a", "b", "c", "d", "e"] {
        store.apply(rename(GENERAL, name));
    }

    let first = subscription.next_batch(3).await;
    let second = subscription.next_batch(3).await;

    let names = |batch: &[StoreEvent]| -> Vec<String> {
        batch
            .iter()
            .map(|event| match event {
                StoreEvent::ChannelUpdated(channel) => {
                    channel.name.as_deref().unwrap_or_default().to_owned()
                }
                other => describe(other),
            })
            .collect()
    };
    assert_eq!(names(&first), ["a", "b", "c"]);
    assert_eq!(names(&second), ["d", "e"]);
}

#[tokio::test]
async fn next_batch_waits_for_the_first_event() {
    let store = ready_store();
    let subscription = store.subscribe();

    let (batch, ()) = tokio::join!(
        tokio::time::timeout(WAIT, subscription.next_batch(10)),
        async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            store.apply(rename(GENERAL, "late"));
        }
    );

    let batch = batch.expect("the batch never arrived");
    assert_eq!(batch.len(), 1);
    assert_eq!(describe(&batch[0]), format!("ChannelUpdated({GENERAL})"));
}

#[tokio::test]
async fn next_batch_of_zero_takes_one() {
    let store = ready_store();
    let subscription = store.subscribe();
    store.apply(rename(GENERAL, "a"));
    store.apply(rename(GENERAL, "b"));

    assert_eq!(subscription.next_batch(0).await.len(), 1);
    assert_eq!(subscription.next_batch(0).await.len(), 1);
}

#[tokio::test]
async fn next_batch_is_empty_once_finished_and_drained() {
    let store = ready_store();
    let subscription = store.subscribe();
    store.apply(rename(GENERAL, "a"));
    store.apply(rename(GENERAL, "b"));
    store.finish();

    assert_eq!(subscription.next_batch(10).await.len(), 2);
    assert!(subscription.next_batch(10).await.is_empty());
    assert!(subscription.next_batch(10).await.is_empty());
}

#[tokio::test]
async fn next_batch_lowers_the_backlog() {
    let store = ready_store();
    let subscription = store.subscribe();
    for name in ["a", "b", "c", "d"] {
        store.apply(rename(GENERAL, name));
    }
    assert_eq!(subscription.buffered(), 4);

    let _ = subscription.next_batch(3).await;

    assert_eq!(subscription.buffered(), 1);
}

const CATEGORY: u64 = 300_000_000_000_000_001;
const VOICE: u64 = 300_000_000_000_000_003;

fn ids<M>(list: &[Arc<impl HasId<M>>]) -> Vec<u64> {
    list.iter().map(|item| item.id().get()).collect()
}

trait HasId<M> {
    fn id(&self) -> Snowflake<M>;
}

impl HasId<model::ChannelMarker> for Channel {
    fn id(&self) -> ChannelId {
        self.id
    }
}

impl HasId<model::GuildMarker> for Guild {
    fn id(&self) -> GuildId {
        self.id
    }
}

// The fixture's user owns G1 and is a moderator there; both would show every channel.
fn ready_as_member(general_overwrites: Value) -> DispatchEvent {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    let guild = &mut data["guilds"][0];
    guild["properties"]["owner_id"] = "100000000000000099".into();
    for channel in guild["channels"].as_array_mut().unwrap() {
        if channel["id"].as_str().and_then(|id| id.parse().ok()) == Some(GENERAL) {
            channel["permission_overwrites"] = general_overwrites.clone();
        }
    }
    data["merged_members"][0][0]["roles"] = json!([]);
    dispatch("READY", &data)
}

#[test]
fn channel_list_shows_what_the_user_can_view() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_as_member(json!([])));

    assert_eq!(
        ids(&store.channel_list(Snowflake::new(G1))),
        [VOICE, CATEGORY, GENERAL]
    );
}

#[test]
fn channel_list_applies_permissions() {
    let store = Store::new(DEFAULT_LIMITS);
    let deny_view = json!([{
        "id": G1.to_string(),
        "type": 0,
        "allow": "0",
        "deny": Permissions::VIEW_CHANNEL.0.to_string(),
    }]);
    store.apply(ready_as_member(deny_view));

    assert_eq!(ids(&store.channel_list(Snowflake::new(G1))), [VOICE]);
}

#[test]
fn channel_list_of_an_unknown_guild_is_empty() {
    let store = ready_store();

    assert!(store.channel_list(Snowflake::new(G3)).is_empty());
}

const MINUTE: i64 = 60_000;

fn snowflake_at(unix_millis: i64) -> String {
    Snowflake::<model::GenericMarker>::from_unix_millis(unix_millis, 0)
        .get()
        .to_string()
}

// A joined thread in GENERAL whose newest message is `minutes_ago`, hidden after an hour.
fn thread_in_general(id: u64, minutes_ago: i64) -> Value {
    json!({
        "id": id.to_string(), "type": 11, "name": format!("t{id}"),
        "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(),
        "owner_id": "100000000000000002",
        "last_message_id": snowflake_at(wall_millis() - minutes_ago * MINUTE),
        "message_count": 1, "member_count": 1, "rate_limit_per_user": 0, "flags": 0,
        "thread_metadata": {"archived": false, "auto_archive_duration": 60,
                            "archive_timestamp": "2024-03-01T08:30:00.250000+00:00", "locked": false},
        "member": {"flags": 1, "muted": false, "mute_config": null}
    })
}

fn read_up_to_its_newest(data: &mut Value, thread: &Value) {
    data["read_state"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": thread["id"], "last_message_id": thread["last_message_id"], "mention_count": 0}));
}

// READY as a member whose guild has `threads` (replacing the fixture's), each read.
fn ready_with_threads(
    general_overwrites: Value,
    threads: Vec<Value>,
    edit: impl FnOnce(&mut Value),
) -> DispatchEvent {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    let guild = &mut data["guilds"][0];
    guild["properties"]["owner_id"] = "100000000000000099".into();
    for channel in guild["channels"].as_array_mut().unwrap() {
        if channel["id"].as_str().and_then(|id| id.parse().ok()) == Some(GENERAL) {
            channel["permission_overwrites"] = general_overwrites.clone();
        }
    }
    data["merged_members"][0][0]["roles"] = json!([]);
    for thread in &threads {
        read_up_to_its_newest(&mut data, thread);
    }
    data["guilds"][0]["threads"] = Value::Array(threads);
    edit(&mut data);
    dispatch("READY", &data)
}

#[test]
fn muted_channels_includes_muted_threads() {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    data["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &data));
    let thread = Snowflake::new(300_000_000_000_000_020);

    assert!(store.channel_muted(thread));
    assert_eq!(
        store.muted_channels(&[thread, Snowflake::new(GENERAL)]),
        [thread]
    );
}

#[test]
fn a_ready_without_the_member_keeps_a_threads_own_mute() {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    data["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &data));
    data["guilds"][0]["threads"][0]
        .as_object_mut()
        .unwrap()
        .remove("member");

    store.apply(dispatch("READY", &data));

    assert!(store.channel_muted(Snowflake::new(300_000_000_000_000_020)));
}

fn joined_at(mut thread: Value, at: &str) -> Value {
    thread["member"]["join_timestamp"] = at.into();
    thread
}

fn member_of(thread: u64, at: &str) -> Value {
    json!({
        "id": thread.to_string(), "user_id": ME.to_string(), "join_timestamp": at,
        "flags": 1, "muted": false, "mute_config": null
    })
}

// Three threads joined in another order than they were created: 022 last, 025 first.
fn ready_with_joins() -> DispatchEvent {
    ready_with_threads(
        json!([]),
        vec![
            joined_at(
                thread_in_general(300_000_000_000_000_022, 5),
                "2026-10-17T15:50:54.000000+00:00",
            ),
            joined_at(
                thread_in_general(300_000_000_000_000_025, 50),
                "2026-10-17T14:00:30.000000+00:00",
            ),
            joined_at(
                thread_in_general(300_000_000_000_000_020, 1),
                "2026-10-17T14:15:07.000000+00:00",
            ),
        ],
        |_| {},
    )
}

fn threads_listed(store: &Store) -> Vec<u64> {
    ids(&store.channel_list(Snowflake::new(G1)))
        .into_iter()
        .filter(|id| ![VOICE, CATEGORY, GENERAL].contains(id))
        .collect()
}

#[test]
fn threads_follow_their_parent_last_joined_first() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());

    assert_eq!(
        ids(&store.channel_list(Snowflake::new(G1))),
        [
            VOICE,
            CATEGORY,
            GENERAL,
            300_000_000_000_000_022,
            300_000_000_000_000_020,
            300_000_000_000_000_025
        ]
    );
}

#[test]
fn equal_join_times_put_the_newest_thread_first() {
    let at = "2026-10-17T14:00:30.000000+00:00";
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(
        json!([]),
        vec![
            joined_at(thread_in_general(300_000_000_000_000_022, 5), at),
            joined_at(thread_in_general(300_000_000_000_000_025, 50), at),
            joined_at(thread_in_general(300_000_000_000_000_020, 1), at),
        ],
        |_| {},
    ));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_025,
            300_000_000_000_000_022,
            300_000_000_000_000_020
        ]
    );
}

#[test]
fn a_thread_without_a_join_time_follows_those_with_one() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(
        json!([]),
        vec![
            thread_in_general(300_000_000_000_000_025, 50),
            joined_at(
                thread_in_general(300_000_000_000_000_020, 1),
                "2026-10-17T14:15:07.000000+00:00",
            ),
        ],
        |_| {},
    ));

    assert_eq!(
        threads_listed(&store),
        [300_000_000_000_000_020, 300_000_000_000_000_025]
    );
}

#[test]
fn a_rejoin_moves_the_thread_to_the_top() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());
    let update = |added: Vec<Value>, removed: Vec<String>| {
        dispatch(
            "THREAD_MEMBERS_UPDATE",
            &json!({
                "id": "300000000000000020", "guild_id": G1.to_string(), "member_count": 1,
                "added_members": added, "removed_member_ids": removed
            }),
        )
    };

    store.apply(update(vec![], vec![ME.to_string()]));
    store.apply(update(
        vec![member_of(
            300_000_000_000_000_020,
            "2026-10-19T19:00:00.000000+00:00",
        )],
        vec![],
    ));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_020,
            300_000_000_000_000_022,
            300_000_000_000_000_025
        ]
    );
}

#[test]
fn a_member_update_with_a_later_join_moves_the_thread_up() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());

    store.apply(dispatch(
        "THREAD_MEMBER_UPDATE",
        &json!({
            "guild_id": G1.to_string(),
            "id": "300000000000000020", "user_id": ME.to_string(),
            "join_timestamp": "2026-10-18T10:00:00.000000+00:00",
            "flags": 1, "muted": false, "mute_config": null
        }),
    ));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_020,
            300_000_000_000_000_022,
            300_000_000_000_000_025
        ]
    );
}

#[test]
fn a_thread_payload_without_the_member_keeps_its_join_time() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());
    let mut renamed = thread_in_general(300_000_000_000_000_025, 50);
    renamed.as_object_mut().unwrap().remove("member");
    renamed["name"] = "renamed".into();

    store.apply(dispatch("THREAD_UPDATE", &renamed));
    store.apply(dispatch("THREAD_CREATE", &renamed));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_022,
            300_000_000_000_000_020,
            300_000_000_000_000_025
        ]
    );
}

#[test]
fn a_thread_list_sync_brings_join_times_of_joined_threads() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());

    store.apply(dispatch(
        "THREAD_LIST_SYNC",
        &json!({
            "guild_id": G1.to_string(),
            "threads": [],
            "members": [member_of(300_000_000_000_000_020, "2026-10-18T10:33:21.000000+00:00")]
        }),
    ));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_020,
            300_000_000_000_000_022,
            300_000_000_000_000_025
        ]
    );
}

// The official client reads a sync's members as the user's memberships.
#[test]
fn a_thread_list_sync_member_joins_its_thread() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_joins());
    let mut unjoined = thread_in_general(300_000_000_000_000_027, 1);
    unjoined.as_object_mut().unwrap().remove("member");
    store.apply(dispatch("THREAD_CREATE", &unjoined));

    store.apply(dispatch(
        "THREAD_LIST_SYNC",
        &json!({
            "guild_id": G1.to_string(),
            "members": [
                member_of(300_000_000_000_000_027, "2026-10-18T10:33:21.000000+00:00"),
                member_of(300_000_000_000_000_029, "2026-10-18T10:33:21.000000+00:00")
            ]
        }),
    ));

    assert_eq!(
        threads_listed(&store),
        [
            300_000_000_000_000_027,
            300_000_000_000_000_022,
            300_000_000_000_000_020,
            300_000_000_000_000_025
        ]
    );
}

#[test]
fn a_parent_without_view_channel_hides_its_threads() {
    let deny_view = json!([{
        "id": G1.to_string(), "type": 0, "allow": "0",
        "deny": Permissions::VIEW_CHANNEL.0.to_string(),
    }]);
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(
        deny_view,
        vec![thread_in_general(300_000_000_000_000_022, 5)],
        |_| {},
    ));

    assert_eq!(ids(&store.channel_list(Snowflake::new(G1))), [VOICE]);
}

#[test]
fn a_muted_parent_and_hide_muted_channels_dont_change_what_is_listed() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(
        json!([]),
        vec![thread_in_general(300_000_000_000_000_022, 5)],
        |data| {
            let settings = &mut data["user_guild_settings"]["entries"][0];
            settings["hide_muted_channels"] = true.into();
            for channel in settings["channel_overrides"].as_array_mut().unwrap() {
                channel["muted"] = true.into();
                channel["mute_config"] = Value::Null;
            }
        },
    ));
    assert!(store.channel_muted(Snowflake::new(GENERAL)));
    assert!(store.channel_muted(Snowflake::new(CATEGORY)));

    assert_eq!(
        ids(&store.channel_list(Snowflake::new(G1))),
        [VOICE, CATEGORY, GENERAL, 300_000_000_000_000_022]
    );
}

#[test]
fn unjoined_archived_and_read_threads_past_their_window_are_never_listed() {
    let mut archived = thread_in_general(300_000_000_000_000_022, 5);
    archived["thread_metadata"]["archived"] = true.into();
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(
        json!([]),
        vec![archived, thread_in_general(300_000_000_000_000_023, 61)],
        |_| {},
    ));
    let mut unjoined = thread_in_general(300_000_000_000_000_024, 5);
    unjoined.as_object_mut().unwrap().remove("member");
    store.apply(dispatch("THREAD_CREATE", &unjoined));

    assert_eq!(
        ids(&store.channel_list(Snowflake::new(G1))),
        [VOICE, CATEGORY, GENERAL]
    );
}

#[test]
fn a_private_thread_is_listed_only_when_joined() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_with_threads(json!([]), Vec::new(), |_| {}));
    let mut joined = thread_in_general(300_000_000_000_000_022, 5);
    joined["type"] = 12.into();
    let mut unjoined = thread_in_general(300_000_000_000_000_023, 5);
    unjoined["type"] = 12.into();
    unjoined.as_object_mut().unwrap().remove("member");
    store.apply(dispatch("THREAD_CREATE", &joined));
    store.apply(dispatch("THREAD_CREATE", &unjoined));

    assert_eq!(
        ids(&store.channel_list(Snowflake::new(G1))),
        [VOICE, CATEGORY, GENERAL, 300_000_000_000_000_022]
    );
}

#[test]
fn guild_list_reads_join_dates_from_the_current_member() {
    let store = ready_store();
    store.apply(dispatch(
        "GUILD_CREATE",
        &fixture(include_str!("../../../tests/fixtures/guild_create.json")),
    ));

    assert_eq!(ids(&store.guild_list()), [G3, G1]);
}

// Synthetic IDs, small and unique per guild; snowflake values don't matter here.
fn generated_guild(guild: u64, channels: u64, roles: u64, threads: u64) -> Value {
    let mut data = fixture(include_str!("../../../tests/fixtures/guild_create.json"));
    let channel = data["channels"][0].clone();
    let role = data["roles"][0].clone();
    let thread = fixture(include_str!("../../../tests/fixtures/thread_create.json"));
    let base = guild * 1_000_000;
    data["id"] = guild.to_string().into();
    data["properties"]["id"] = guild.to_string().into();
    let mut category = base;
    data["channels"] = (0..channels)
        .map(|i| {
            let mut next = channel.clone();
            let id = base + 1 + i;
            next["id"] = id.to_string().into();
            next["position"] = i.into();
            if i % 20 == 0 {
                next["type"] = 4.into();
                category = id;
            } else {
                next["parent_id"] = category.to_string().into();
            }
            next["permission_overwrites"] = json!([
                {"id": guild.to_string(), "type": 0, "allow": "0", "deny": "2048"},
                {"id": (base + 500_001).to_string(), "type": 0, "allow": "2048", "deny": "0"},
            ]);
            next
        })
        .collect();
    data["roles"] = (0..roles)
        .map(|i| {
            let mut next = role.clone();
            let id = if i == 0 { guild } else { base + 500_000 + i };
            next["id"] = id.to_string().into();
            next["position"] = i.into();
            next
        })
        .collect();
    data["threads"] = (0..threads)
        .map(|i| {
            let mut next = thread.clone();
            next["id"] = (base + 800_000 + i).to_string().into();
            next["guild_id"] = guild.to_string().into();
            next["parent_id"] = (base + 2).to_string().into();
            next
        })
        .collect();
    data
}

fn generated_ready(guilds: u64, channels: u64, roles: u64, threads: u64) -> DispatchEvent {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    let member = data["merged_members"][0][0].clone();
    data["guilds"] = (1..=guilds)
        .map(|guild| generated_guild(guild, channels, roles, threads))
        .collect();
    data["merged_members"] = (1..=guilds).map(|_| json!([member.clone()])).collect();
    dispatch("READY", &data)
}

fn page(template: &model::Message, first: u64, count: u64) -> Vec<model::Message> {
    (first..first + count)
        .map(|id| {
            let mut message = template.clone();
            message.id = Snowflake::new(id);
            message
        })
        .collect()
}

#[test]
#[ignore = "prints write-lock hold times; run in release with --nocapture"]
fn report_write_lock_hold_times() {
    let mut longest = std::collections::BTreeMap::<String, Duration>::new();
    let mut note = |label: &str, store: &Store| {
        for (event, held) in store.take_holds() {
            let entry = longest.entry(format!("{label}: {event}")).or_default();
            *entry = (*entry).max(held);
        }
    };
    let template = message_template();

    let store = Store::new(DEFAULT_LIMITS);
    store.record_holds();
    store.apply(ready());
    store.apply(ready());
    store.apply(guild_create());
    store.apply(rename(GENERAL, "renamed"));
    store.view_channel(Snowflake::new(GENERAL));
    store.apply(message_create(&template, 400_000_000_000_000_100));
    let fixture_page: Vec<model::Message> =
        serde_json::from_str(include_str!("../../../tests/fixtures/messages_page.json")).unwrap();
    let ticket = store
        .begin_load(Snowflake::new(GENERAL), LoadKind::Older, None)
        .unwrap();
    store.finish_load(ticket, fixture_page, false);
    note("fixtures", &store);

    let store = Store::new(DEFAULT_LIMITS);
    store.record_holds();
    store.apply(generated_ready(100, 100, 50, 20));
    let DispatchEvent::Ready(second) = generated_ready(100, 100, 50, 20) else {
        unreachable!()
    };
    let started = std::time::Instant::now();
    let prepared = store.prepare_ready(*second);
    let outside = started.elapsed();
    store.replace(prepared);
    println!(
        "{:>8.3} ms  outside the lock: converting and diffing the generated READY",
        outside.as_secs_f64() * 1000.0
    );
    let started = std::time::Instant::now();
    store.apply(dispatch(
        "GUILD_CREATE",
        &generated_guild(500, 500, 250, 100),
    ));
    println!(
        "{:>8.3} ms  GUILD_CREATE of the 500-channel guild, all of it",
        started.elapsed().as_secs_f64() * 1000.0
    );
    assert_eq!(store.guilds().len(), 101);
    assert_eq!(store.guild_channels(Snowflake::new(500)).len(), 500);
    assert_eq!(store.threads(Snowflake::new(500)).len(), 100);
    assert_eq!(store.guild_channels(Snowflake::new(42)).len(), 100);
    let channel = Snowflake::new(1_000_002);
    store.view_channel(channel);
    let mut template = template;
    template.channel_id = channel;
    let ticket = store.begin_load(channel, LoadKind::Latest, None).unwrap();
    store.finish_load(ticket, page(&template, 10_000, 100), false);
    store.apply(message_create(&template, 20_000));
    note(
        "generated (100 guilds x 100 channels; one 500-channel guild; 100 messages)",
        &store,
    );

    for (event, held) in longest {
        println!("{:>8.3} ms  {event}", held.as_secs_f64() * 1000.0);
    }
}

#[test]
fn a_window_opened_between_prepare_and_swap_is_dropped_with_its_channel() {
    let store = ready_store();
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    data["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .retain(|channel| channel["id"].as_str().and_then(|id| id.parse().ok()) != Some(GENERAL));
    let DispatchEvent::Ready(ready) = dispatch("READY", &data) else {
        unreachable!()
    };

    let prepared = store.prepare_ready(*ready);
    store.view_channel(Snowflake::new(GENERAL));
    assert!(store.messages(Snowflake::new(GENERAL)).is_some());
    store.replace(prepared);

    assert!(store.channel(Snowflake::new(GENERAL)).is_none());
    assert!(store.messages(Snowflake::new(GENERAL)).is_none());
}

#[test]
fn private_channel_list_follows_the_latest_message() {
    let store = ready_store();
    let dm = 300_000_000_000_000_010;
    let group = 300_000_000_000_000_011;
    let mut message = message_template();
    message.channel_id = Snowflake::new(dm);
    message.guild_id = None;

    let before = ids(&store.private_channel_list());
    store.apply(message_create(&message, 400_000_000_000_000_030));

    assert_eq!(before, [group, dm]);
    assert_eq!(ids(&store.private_channel_list()), [dm, group]);
}

const ME: u64 = 100_000_000_000_000_001;
const DM: u64 = 300_000_000_000_000_010;

// The fixture's user owns guild 1 and holds an administrator role; slowmode applies only to a
// plain member.
fn member_ready(slowmode: u32, roles: Value, member_roles: &[&str]) -> DispatchEvent {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    let guild = &mut data["guilds"][0];
    guild["properties"]["owner_id"] = "100000000000000099".into();
    guild["channels"][1]["rate_limit_per_user"] = slowmode.into();
    if let Value::Array(extra) = roles {
        guild["roles"].as_array_mut().unwrap().extend(extra);
    }
    data["merged_members"][0][0]["roles"] = json!(member_roles);
    dispatch("READY", &data)
}

fn role(id: u64, permissions: u64) -> Value {
    json!({"id": id.to_string(), "name": "r", "permissions": permissions.to_string(), "position": 2})
}

fn slowmode_store(roles: Value, member_roles: &[&str]) -> Store {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(member_ready(30, roles, member_roles));
    store
}

#[test]
fn slowmode_is_none_without_it_in_dms_and_for_unknown_channels() {
    let store = ready_store();
    assert_eq!(store.slowmode(Snowflake::new(GENERAL)), None);
    assert_eq!(store.slowmode(Snowflake::new(DM)), None);
    assert_eq!(store.slowmode(Snowflake::new(1)), None);

    let store = slowmode_store(json!([]), &[]);
    let slowmode = store.slowmode(Snowflake::new(GENERAL)).unwrap();
    assert_eq!(slowmode.interval, Duration::from_secs(30));
    assert!(!slowmode.exempt);
    assert_eq!(slowmode.until, None);
}

#[test]
fn bypass_slowmode_owners_and_admins_are_exempt_and_managers_arent() {
    let view_and_send = Permissions::VIEW_CHANNEL.0 | Permissions::SEND_MESSAGES.0;
    let bypass = slowmode_store(
        json!([role(600, view_and_send | Permissions::BYPASS_SLOWMODE.0)]),
        &["600"],
    );
    let managers = slowmode_store(
        json!([role(600, view_and_send | 1 << 13 | 1 << 4)]),
        &["600"],
    );
    let admin = slowmode_store(json!([]), &["500000000000000002"]);
    let owner = Store::new(DEFAULT_LIMITS);
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    data["guilds"][0]["channels"][1]["rate_limit_per_user"] = 30.into();
    owner.apply(dispatch("READY", &data));

    let exempt = |store: &Store| store.slowmode(Snowflake::new(GENERAL)).unwrap().exempt;
    assert!(exempt(&bypass));
    assert!(exempt(&admin));
    assert!(exempt(&owner));
    assert!(!exempt(&managers));
}

#[test]
fn the_limit_reads_the_current_user() {
    assert_eq!(Store::new(DEFAULT_LIMITS).message_length_limit(), 2000);
    assert_eq!(ready_store().message_length_limit(), 2000);
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    data["user"]["premium_type"] = 2.into();
    let nitro = Store::new(DEFAULT_LIMITS);
    nitro.apply(dispatch("READY", &data));
    assert_eq!(nitro.message_length_limit(), 4000);
}

#[test]
fn a_message_from_another_device_starts_the_cooldown() {
    let store = slowmode_store(json!([]), &[]);
    let mut theirs = message_template();
    theirs.author.id = Snowflake::new(ME + 5);
    store.apply(message_create(&theirs, 400_000_000_000_000_100));
    assert_eq!(store.slowmode(Snowflake::new(GENERAL)).unwrap().until, None);

    let before = SystemTime::now();
    let mut mine = message_template();
    mine.author.id = Snowflake::new(ME);
    mine.nonce = None;
    store.apply(message_create(&mine, 400_000_000_000_000_101));
    let until = store
        .slowmode(Snowflake::new(GENERAL))
        .unwrap()
        .until
        .unwrap();
    assert!(until > before + Duration::from_secs(29), "{until:?}");
    assert!(
        until <= SystemTime::now() + Duration::from_secs(30),
        "{until:?}"
    );

    let mut in_dm = message_template();
    in_dm.author.id = Snowflake::new(ME);
    in_dm.channel_id = Snowflake::new(DM);
    store.apply(message_create(&in_dm, 400_000_000_000_000_102));
    assert_eq!(store.slowmode(Snowflake::new(DM)), None);
}

#[test]
fn queueing_or_retrying_a_send_starts_its_cooldown_in_the_same_write() {
    let store = slowmode_store(json!([]), &[]);
    let general = Snowflake::new(GENERAL);
    let me = store.current_user().unwrap();
    let pending = Snowflake::new(500);
    store.view_channel(general);

    store.queue_message(
        general,
        Message::pending(
            pending,
            general,
            Arc::new(me.user.clone()),
            "hi".to_owned(),
            0,
        ),
        None,
    );
    assert!(store.slowmode(general).unwrap().until.is_some());

    store.fail_message(general, pending);
    store.drop_cooldown(general, pending);
    assert_eq!(store.slowmode(general).unwrap().until, None);
    store.retry_message(general, pending).unwrap();
    assert!(store.slowmode(general).unwrap().until.is_some());
}

#[test]
fn a_send_into_a_channel_without_a_window_is_refused_and_starts_no_cooldown() {
    let store = slowmode_store(json!([]), &[]);
    let general = Snowflake::new(GENERAL);
    let me = store.current_user().unwrap();

    let queued = store.queue_message(
        general,
        Message::pending(
            Snowflake::new(500),
            general,
            Arc::new(me.user.clone()),
            "hi".to_owned(),
            0,
        ),
        None,
    );

    assert!(!queued);
    assert_eq!(store.slowmode(general).unwrap().until, None);
}

fn ready_of(guilds: &[u64], edit: impl FnOnce(&mut Value)) -> DispatchEvent {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    let member = data["merged_members"][0][0].clone();
    data["guilds"] = guilds
        .iter()
        .map(|guild| generated_guild(*guild, 3, 2, 0))
        .collect();
    data["merged_members"] = guilds.iter().map(|_| json!([member.clone()])).collect();
    edit(&mut data);
    dispatch("READY", &data)
}

fn cached(ready: DispatchEvent) -> Entities {
    match ready {
        DispatchEvent::Ready(ready) => Entities::from_ready(*ready),
        other => panic!("not a READY: {other:?}"),
    }
}

fn changes(subscription: &Subscription) -> Vec<String> {
    let mut changes = Vec::new();
    while subscription.buffered() > 0 {
        let Some(event) = futures_util::FutureExt::now_or_never(subscription.next()).flatten()
        else {
            break;
        };
        changes.push(match event {
            StoreEvent::GuildAdded(guild) => format!("GuildAdded({})", guild.id.get()),
            StoreEvent::GuildUpdated(guild) => format!("GuildUpdated({})", guild.id.get()),
            StoreEvent::GuildRemoved { guild_id } => format!("GuildRemoved({})", guild_id.get()),
            other => describe(&other),
        });
    }
    changes
}

#[tokio::test]
async fn a_restore_before_ready_fills_the_store_once() {
    let store = Store::new(DEFAULT_LIMITS);
    let subscription = store.subscribe();

    assert!(store.restore(cached(ready_of(&[1, 2], |_| {}))));

    assert_eq!(changes(&subscription), ["Restored"]);
    assert_eq!(store.guild_list().len(), 2);
    assert!(!store.channel_list(Snowflake::new(1)).is_empty());
    assert_eq!(store.private_channel_list().len(), 2);
    assert!(store.current_user().is_some());

    assert!(!store.restore(cached(ready_of(&[3], |_| {}))));
    assert_eq!(store.guild_list().len(), 2);
    assert!(changes(&subscription).is_empty());
}

#[test]
fn a_ready_that_comes_first_wins_over_the_cache() {
    let store = ready_store();
    let subscription = store.subscribe();

    assert!(!store.restore(cached(ready_of(&[7], |_| {}))));

    assert!(store.guild(Snowflake::new(7)).is_none());
    assert!(store.guild(Snowflake::new(G1)).is_some());
    assert!(changes(&subscription).is_empty());
}

#[test]
fn the_first_ready_after_a_restore_reports_only_changes() {
    let store = Store::new(DEFAULT_LIMITS);
    store.restore(cached(ready_of(&[1, 2, 3], |_| {})));
    let subscription = store.subscribe();

    store.apply(ready_of(&[1, 2, 4], |data| {
        data["guilds"][1]["name"] = "Renamed".into();
        data["guilds"][1]["properties"]["name"] = "Renamed".into();
    }));

    assert_eq!(
        changes(&subscription),
        [
            "GuildUpdated(2)",
            "GuildRemoved(3)",
            "GuildAdded(4)",
            "ServerListChanged",
            "Ready"
        ]
    );
}

fn load_page(store: &Store, channel: u64, first: u64) {
    let ticket = store
        .begin_load(Snowflake::new(channel), LoadKind::Latest, None)
        .unwrap();
    let mut template = message_template();
    template.channel_id = Snowflake::new(channel);
    store.finish_load(ticket, page(&template, first, 3), true);
}

#[test]
fn windows_before_ready_are_never_written() {
    let store = Store::new(DEFAULT_LIMITS);
    store.restore(cached(ready_of(&[1], |_| {})));

    load_page(&store, 1_000_002, 10);

    assert!(store.messages(Snowflake::new(1_000_002)).is_some());
    assert!(store.cache_parts(50).1.is_empty());
}

#[test]
fn a_ready_after_a_restore_marks_earlier_windows_stale() {
    let store = Store::new(DEFAULT_LIMITS);
    store.restore(cached(ready_of(&[1], |_| {})));
    load_page(&store, 1_000_002, 10);
    let subscription = store.subscribe();

    store.apply(ready_of(&[1], |_| {}));

    assert!(store.messages(Snowflake::new(1_000_002)).unwrap().stale);
    assert!(
        changes(&subscription)
            .iter()
            .any(|event| event.contains("MessagesStale"))
    );
}

#[test]
fn a_restore_is_refused_while_a_ready_is_prepared() {
    let store = Store::new(DEFAULT_LIMITS);
    let (parked, release) = store.park_next_conversion();
    let applying = {
        let store = store.clone();
        thread::spawn(move || store.apply(ready_of(&[1, 2], |_| {})))
    };
    parked.recv_timeout(WAIT).unwrap();

    let restored = store.restore(cached(ready_of(&[1, 3], |_| {})));
    release.send(()).unwrap();
    applying.join().unwrap();

    assert!(!restored);
    assert!(store.guild(Snowflake::new(3)).is_none());
    assert!(store.guild(Snowflake::new(2)).is_some());
}

const MODERATORS: u64 = 500_000_000_000_000_002;

// The fixture's message mentions the current user, who holds the Moderators role in guild 1.
fn mentioning(edit: impl FnOnce(&mut model::Message)) -> Message {
    let mut wire = message_template();
    edit(&mut wire);
    Message::from_wire(wire.into(), &mut |user| Arc::new(User::from_wire(user)))
}

fn mentioning_nobody(edit: impl FnOnce(&mut model::Message)) -> Message {
    mentioning(|wire| {
        wire.mentions.clear();
        edit(wire);
    })
}

#[test]
fn a_user_mention_mentions_me() {
    assert!(ready_store().mentions_me(&mentioning(|_| {})));
    assert!(!ready_store().mentions_me(&mentioning_nobody(|_| {})));
}

// Guild 1's settings with only the suppress settings changed.
fn suppressing(store: &Store, everyone: bool, roles: bool) {
    store.apply(dispatch(
        "USER_GUILD_SETTINGS_UPDATE",
        &json!({
            "guild_id": G1.to_string(),
            "muted": false,
            "message_notifications": 3,
            "suppress_everyone": everyone,
            "suppress_roles": roles,
            "channel_overrides": [],
        }),
    ));
}

#[test]
fn everyone_mentions_me() {
    let message = mentioning_nobody(|wire| wire.mention_everyone = true);
    assert!(ready_store().mentions_me(&message));
}

#[test]
fn a_role_i_have_mentions_me() {
    let message = mentioning_nobody(|wire| wire.mention_roles = vec![Snowflake::new(MODERATORS)]);
    assert!(ready_store().mentions_me(&message));
}

// The official client still tints such rows; suppressing only drops the badge.
#[test]
fn the_highlight_ignores_suppress_settings() {
    let store = ready_store();
    suppressing(&store, true, true);

    let everyone = mentioning_nobody(|wire| wire.mention_everyone = true);
    let role = mentioning_nobody(|wire| wire.mention_roles = vec![Snowflake::new(MODERATORS)]);
    assert!(store.mentions_me(&everyone));
    assert!(store.mentions_me(&role));
}

#[test]
fn a_role_i_lack_does_not() {
    let message = mentioning_nobody(|wire| wire.mention_roles = vec![Snowflake::new(1)]);
    assert!(!ready_store().mentions_me(&message));
}

#[test]
fn role_mentions_in_a_dm_do_not() {
    let message = mentioning_nobody(|wire| {
        wire.channel_id = Snowflake::new(DM);
        wire.mention_roles = vec![Snowflake::new(MODERATORS)];
    });
    assert!(!ready_store().mentions_me(&message));
}

#[test]
fn nothing_mentions_me_before_ready() {
    let everyone = mentioning(|wire| wire.mention_everyone = true);
    assert!(!Store::new(DEFAULT_LIMITS).mentions_me(&everyone));
}

#[test]
fn an_unknown_channel_counts_users_and_everyone_only() {
    let unknown = |edit: fn(&mut model::Message)| {
        mentioning_nobody(|wire| {
            wire.channel_id = Snowflake::new(1);
            edit(wire);
        })
    };
    let store = ready_store();
    assert!(!store.mentions_me(&unknown(|wire| {
        wire.mention_roles = vec![Snowflake::new(MODERATORS)];
    })));
    assert!(store.mentions_me(&unknown(|wire| wire.mention_everyone = true)));
    let user = mentioning(|wire| wire.channel_id = Snowflake::new(1));
    assert!(store.mentions_me(&user));
}

#[test]
fn a_pending_message_mentions_nobody() {
    let store = ready_store();
    let me = Arc::new(store.current_user().unwrap().user.clone());
    let pending = Message::pending(
        Snowflake::new(9),
        Snowflake::new(GENERAL),
        me,
        format!("<@{ME}> @everyone <@&{MODERATORS}>"),
        0,
    );
    assert!(!store.mentions_me(&pending));
}

#[test]
fn the_store_reads_a_channels_read_state() {
    let store = ready_store();

    let general = store.read_state(Snowflake::new(300_000_000_000_000_002));
    let group = store.read_state(Snowflake::new(300_000_000_000_000_011));

    assert_eq!(
        general.map(|state| (state.acked.map(|id| id.get()), state.mentions)),
        Some((Some(400_000_000_000_000_002), 2))
    );
    assert_eq!(group, None);
}

#[test]
fn badges_cross_the_store() {
    let store = ready_store();

    assert_eq!(
        store.channel_badge(Snowflake::new(300_000_000_000_000_002)),
        Badge {
            unread: true,
            mentions: 2,
            posts: PostCount::None,
        }
    );
    assert_eq!(
        store.guild_badge(Snowflake::new(200_000_000_000_000_001)),
        Badge {
            unread: true,
            mentions: 2,
            posts: PostCount::None,
        }
    );
    assert!(store.unread_private_channels().is_empty());
}

#[test]
fn the_index_builds_off_the_lock_with_ready() {
    let store = Store::new(DEFAULT_LIMITS);
    let before = crate::state::badges::hooks::locked_builds();

    store.apply(ready());
    store.apply(ready());

    assert_eq!(crate::state::badges::hooks::locked_builds(), before);
    assert_eq!(
        store
            .guild_badge(Snowflake::new(200_000_000_000_000_001))
            .mentions,
        2
    );
}

#[test]
fn a_rail_read_takes_no_permission_check() {
    let store = ready_store();
    let before = crate::state::permissions::computed();

    for _ in 0..10 {
        store.guild_badge(Snowflake::new(200_000_000_000_000_001));
        store.channel_badge(Snowflake::new(300_000_000_000_000_002));
        store.unread_private_channels();
    }

    assert_eq!(crate::state::permissions::computed(), before);
}

#[test]
fn a_mute_ending_restores_the_guilds_dot() {
    let mut ready = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
    ready["user_guild_settings"]["entries"][0]["mute_config"] =
        json!({"end_time": "2030-03-17T17:46:40.000000+00:00", "selected_time_window": 3600});
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &ready));
    let guild = Snowflake::new(200_000_000_000_000_001);
    assert!(!store.guild_badge(guild).unread);

    store.end_deadlines(
        Timestamp::from_unix_millis(1_899_999_999_000),
        Timestamp::from_unix_millis(1_900_000_000_000),
    );

    assert!(store.guild_badge(guild).unread);
}

#[test]
fn marking_a_guild_read_is_one_change_batch() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(ready_of(&[1], |data| {
        data["notification_settings"]["flags"] = 0.into();
        data["guilds"][0] = generated_guild(1, 60, 2, 0);
        for (n, channel) in data["guilds"][0]["channels"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            channel["last_message_id"] = (1_300_000_000_000_000_000 + n as u64).to_string().into();
        }
    }));
    let guild = Snowflake::new(1);
    let unread: Vec<ChannelId> = store
        .guild_channels(guild)
        .iter()
        .filter(|channel| store.channel_badge(channel.id).unread)
        .map(|channel| channel.id)
        .collect();
    assert!(unread.len() > 50, "{}", unread.len());
    let subscription = store.subscribe();
    store.record_holds();

    let acks = store.mark_guilds_read(&[guild], &[]);

    assert_eq!(acks.len(), unread.len());
    assert_eq!(store.guild_badge(guild), Badge::default());
    let writes: Vec<&str> = store.take_holds().iter().map(|(event, _)| *event).collect();
    assert_eq!(writes, ["mark read"]);
    let events = changes(&subscription);
    let guild_events = events
        .iter()
        .filter(|event| event.starts_with("GuildBadgeChanged"))
        .count();
    let channel_events = events
        .iter()
        .filter(|event| event.starts_with("BadgeChanged"))
        .count();
    assert_eq!(guild_events, 1, "{events:?}");
    assert_eq!(channel_events, unread.len());
}

#[test]
fn badge_batches_read_in_the_order_given() {
    let store = ready_store();
    let unread = Badge {
        unread: true,
        mentions: 2,
        posts: PostCount::None,
    };

    let channels = store.channel_badges(&[
        Snowflake::new(300_000_000_000_000_003),
        Snowflake::new(300_000_000_000_000_002),
        Snowflake::new(1),
    ]);
    let guilds = store.guild_badges(&[Snowflake::new(200_000_000_000_000_001), Snowflake::new(1)]);

    assert_eq!(channels, [Badge::default(), unread, Badge::default()]);
    assert_eq!(guilds, [unread, Badge::default()]);
}

#[test]
fn message_requests_and_spam_stay_out_of_the_dm_list() {
    let mut ready = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    ready["private_channels"][0]["is_spam"] = true.into();
    ready["private_channels"][1]["is_message_request"] = true.into();
    let store = Store::new(DEFAULT_LIMITS);

    store.apply(dispatch("READY", &ready));

    assert!(store.private_channel_list().is_empty());
    assert_eq!(
        store.private_channels().len(),
        2,
        "the store still has them"
    );
}

#[test]
fn a_notification_flags_change_builds_badges_off_the_lock() {
    let mut ready = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    // GENERAL then shows unread only without USE_NEW_NOTIFICATIONS: G1 notifies mentions only.
    ready["user_guild_settings"]["entries"][0]["flags"] = 0.into();
    ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["flags"] = 0.into();
    ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
        3.into();
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &ready));
    let guild = Snowflake::new(200_000_000_000_000_001);
    assert!(!store.guild_badge(guild).unread);
    let subscription = store.subscribe();
    let before = crate::state::badges::hooks::locked_builds();

    store.apply(dispatch(
        "NOTIFICATION_SETTINGS_UPDATE",
        &json!({"flags": 0}),
    ));

    assert!(store.guild_badge(guild).unread);
    assert_eq!(crate::state::badges::hooks::locked_builds(), before);
    let mut events = Vec::new();
    while let Some(event) = futures_util::FutureExt::now_or_never(subscription.next()).flatten() {
        events.push(describe(&event));
    }
    assert!(
        events
            .iter()
            .any(|event| event.contains("GuildBadgeChanged")),
        "{events:?}"
    );
}

fn ready_where(edit: impl FnOnce(&mut Value)) -> Ready {
    let mut data = fixture(include_str!("../../../tests/fixtures/ready.json"))["d"].clone();
    edit(&mut data);
    match dispatch("READY", &data) {
        DispatchEvent::Ready(ready) => *ready,
        other => panic!("not a READY: {other:?}"),
    }
}

fn general() -> ChannelId {
    Snowflake::new(GENERAL)
}

#[test]
fn a_mark_read_during_ready_preparation_survives_the_swap() {
    let store = ready_store();
    assert!(store.channel_badge(general()).unread);
    let prepared = store.prepare_ready(ready_where(|_| {}));
    assert!(store.mark_read(general()).is_some());
    let subscription = store.subscribe();

    store.replace(prepared);

    let read = store.read_state(general()).unwrap();
    assert_eq!(
        (read.acked, read.mentions),
        (Some(Snowflake::new(400_000_000_000_000_003)), 0)
    );
    assert_eq!(store.channel_badge(general()), Badge::default());
    assert_eq!(store.guild_badge(Snowflake::new(G1)), Badge::default());
    assert_eq!(changes(&subscription), ["Ready"]);

    // READY reads the channel already; the diff made before the mark read says so.
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    }));
    store.mark_read(general());
    let subscription = store.subscribe();

    store.replace(prepared);

    assert_eq!(store.channel_badge(general()), Badge::default());
    assert_eq!(changes(&subscription), ["Ready"], "a stale badge event");
}

// A mention posted while Akari was away, past what the user marked read, stays.
#[test]
fn a_mark_read_during_ready_preparation_leaves_later_messages_unread() {
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["guilds"][0]["channels"][1]["last_message_id"] = "400000000000000009".into();
        ready["read_state"]["entries"][0]["mention_count"] = 3.into();
    }));
    store.mark_read(general());

    store.replace(prepared);

    let read = store.read_state(general()).unwrap();
    assert_eq!(
        (read.acked, read.mentions),
        (Some(Snowflake::new(400_000_000_000_000_003)), 3)
    );
    assert!(store.channel_badge(general()).unread);
}

#[test]
fn a_mark_read_behind_ready_changes_nothing() {
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["guilds"][0]["channels"][1]["last_message_id"] = "400000000000000009".into();
        ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000005".into();
        ready["read_state"]["entries"][0]["mention_count"] = 1.into();
    }));
    store.mark_read(general());

    store.replace(prepared);

    let read = store.read_state(general()).unwrap();
    assert_eq!(
        (read.acked, read.mentions),
        (Some(Snowflake::new(400_000_000_000_000_005)), 1)
    );
}

#[test]
fn mark_unread_during_ready_preparation_drops_earlier_mark_read() {
    let store = ready_store();
    store.view_channel(general());
    let ticket = store.begin_load(general(), LoadKind::Latest, None).unwrap();
    let message: model::Message =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    let id = message.id;
    store.finish_load(ticket, vec![message], true);

    let prepared = store.prepare_ready(ready_where(|_| {}));
    store.mark_read(general());
    assert!(store.mark_unread(general(), id).is_some());

    store.replace(prepared);

    assert!(store.channel_badge(general()).unread);
    assert_eq!(
        store.read_state(general()).and_then(|read| read.acked),
        Some(Snowflake::new(400_000_000_000_000_002))
    );
}

#[tokio::test]
async fn mark_unread_during_ready_preparation_emits_badge_change_on_swap() {
    let store = ready_store();
    store.view_channel(general());
    let ticket = store.begin_load(general(), LoadKind::Latest, None).unwrap();
    let message: model::Message =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    let id = message.id;
    store.finish_load(ticket, vec![message], true);
    store.mark_read(general());
    assert!(!store.channel_badge(general()).unread);

    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["guilds"][0]["channels"][0]["last_message_id"] = id.get().to_string().into();
        ready["read_state"]["entries"][0]["last_message_id"] = id.get().to_string().into();
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    }));
    assert!(store.mark_unread(general(), id).is_some());
    assert!(store.channel_badge(general()).unread);

    let subscription = store.subscribe();
    store.replace(prepared);

    assert!(!store.channel_badge(general()).unread);
    let events = subscription.next_batch(1000).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            StoreEvent::BadgeChanged { channel_id, .. } if *channel_id == general()
        )),
        "expected BadgeChanged on swap after mark_unread during READY preparation: {events:?}"
    );
}

#[test]
fn an_abandoned_preparation_drops_its_journal() {
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|_| {}));
    store.mark_read(general());
    assert!(store.journaling());
    drop(prepared);

    assert!(!store.journaling());
    store.apply(ready());
    assert!(store.channel_badge(general()).unread);

    let store = Store::new(DEFAULT_LIMITS);
    drop(store.prepare_ready(ready_where(|_| {})));
    assert!(
        store.restore(cached(ready_of(&[1], |_| {}))),
        "still counted as preparing a READY"
    );
}

#[test]
fn reading_and_marking_guilds_read_during_ready_preparation_survive_the_swap() {
    let thread = Snowflake::new(300_000_000_000_000_020);
    let thread_unread = |ready: &mut Value| {
        ready["read_state"]["entries"][1]["last_message_id"] = "400000000000000029".into();
    };
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(DispatchEvent::Ready(Box::new(ready_where(thread_unread))));
    load_page(&store, GENERAL, 400_000_000_000_000_003);
    let prepared = store.prepare_ready(ready_where(thread_unread));

    assert!(!store.set_reading(&[general()]).is_empty());
    assert!(
        !store
            .mark_guilds_read(&[Snowflake::new(G1)], &[])
            .is_empty()
    );
    store.replace(prepared);

    let read = store.read_state(general()).unwrap();
    assert_eq!(read.acked, Some(Snowflake::new(400_000_000_000_000_005)));
    assert_eq!(store.channel_badge(general()), Badge::default());
    assert_eq!(store.channel_badge(thread), Badge::default());
}

#[test]
fn a_refused_ack_during_ready_preparation_isnt_replayed() {
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|_| {}));
    let ack = store.mark_read(general()).unwrap();

    assert!(store.undo_ack(ack.channel, ack.before, ack.after, false));
    store.replace(prepared);

    assert!(store.channel_badge(general()).unread);
}

// The replay kept READY's count, past what the user read; Discord's echo of the ack has the real one.
#[test]
fn the_echo_of_a_replayed_ack_sets_the_count_ready_kept() {
    let store = ready_store();
    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["guilds"][0]["channels"][1]["last_message_id"] = "400000000000000009".into();
        ready["read_state"]["entries"][0]["mention_count"] = 3.into();
    }));
    store.mark_read(general());
    store.replace(prepared);
    assert_eq!(store.read_state(general()).unwrap().mentions, 3);
    let echo = |count: u32| {
        dispatch(
            "MESSAGE_ACK",
            &json!({"channel_id": GENERAL.to_string(), "message_id": "400000000000000003",
                    "mention_count": count, "version": 7}),
        )
    };

    store.apply(echo(0));

    let read = store.read_state(general()).unwrap();
    assert_eq!(
        (read.acked, read.mentions),
        (Some(Snowflake::new(400_000_000_000_000_003)), 0)
    );
    assert_eq!(store.channel_badge(general()).mentions, 0);
    store.apply(echo(2));
    assert_eq!(
        store.read_state(general()).unwrap().mentions,
        0,
        "a later echo at the position is one again"
    );
}

// READY's diff was made while the channel showed read; the undo showed it unread since.
#[test]
fn an_ack_undone_while_ready_is_prepared_still_gets_its_badge_event() {
    let store = ready_store();
    let ack = store.mark_read(general()).unwrap();
    let prepared = store.prepare_ready(ready_where(|ready| {
        ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    }));
    assert!(store.undo_ack(ack.channel, ack.before, ack.after, false));
    assert!(store.channel_badge(general()).unread);
    let subscription = store.subscribe();

    store.replace(prepared);

    assert_eq!(store.channel_badge(general()), Badge::default());
    assert_eq!(
        changes(&subscription),
        [
            format!(
                "BadgeChanged {{ channel_id: Snowflake({GENERAL}), guild_id: Some(Snowflake({G1})) }}"
            ),
            format!("GuildBadgeChanged {{ guild_id: Snowflake({G1}) }}"),
            "Ready".to_owned()
        ]
    );
}

// A thread under #general that READY doesn't bring, as Get Channel answers it.
const FETCHED: u64 = 300_000_000_000_000_040;

fn fetched(archived: bool, member: bool) -> model::Channel {
    serde_json::from_str(&fetched_value(archived, member).to_string()).unwrap()
}

fn fetched_value(archived: bool, member: bool) -> Value {
    let mut thread = json!({
        "id": FETCHED.to_string(),
        "type": 11,
        "name": "old plans",
        "guild_id": G1.to_string(),
        "parent_id": GENERAL.to_string(),
        "owner_id": "100000000000000002",
        "last_message_id": "400000000000000041",
        "thread_metadata": {
            "archived": archived,
            "auto_archive_duration": 1440,
            "archive_timestamp": "2024-03-02T08:30:00.250000+00:00",
            "locked": false
        }
    });
    if member {
        thread["member"] = json!({
            "join_timestamp": "2024-03-01T08:30:00.250000+00:00", "flags": 1, "muted": false
        });
    }
    thread
}

fn fetched_id() -> ChannelId {
    Snowflake::new(FETCHED)
}

// READY lists only joined threads, so a reconnect says nothing about one the user opened.
#[tokio::test]
async fn a_fetched_thread_survives_a_later_ready() {
    let store = ready_store();
    assert!(matches!(
        store.learn_thread(fetched(true, false)),
        Learned::Kept
    ));
    let subscription = store.subscribe();

    store.apply(ready());

    assert!(store.channel(fetched_id()).is_some());
    let events = subscription.next_batch(1000).await;
    assert!(!events.iter().any(|event| matches!(
        event,
        StoreEvent::ChannelRemoved { channel_id, .. } if *channel_id == fetched_id()
    )));
}

#[test]
fn a_thread_fetched_while_a_ready_is_prepared_survives_its_swap() {
    let store = ready_store();
    let (parked, release) = store.park_next_conversion();
    let applying = {
        let store = store.clone();
        thread::spawn(move || store.apply(ready()))
    };
    parked
        .recv_timeout(WAIT)
        .expect("READY never reached the build");

    assert!(matches!(
        store.learn_thread(fetched(true, false)),
        Learned::Kept
    ));
    release.send(()).unwrap();
    applying.join().unwrap();

    assert!(store.channel(fetched_id()).is_some());
}

// The gateway's copy is newer than an answer to a request sent before it.
#[test]
fn a_fetch_keeps_what_the_gateway_brought_meanwhile() {
    let store = ready_store();
    store.apply(dispatch(
        "THREAD_CREATE",
        &json!({
            "id": FETCHED.to_string(), "type": 11, "name": "old plans",
            "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(),
            "thread_metadata": {"archived": false, "auto_archive_duration": 1440,
                "archive_timestamp": "2024-03-03T08:30:00.250000+00:00", "locked": false}
        }),
    ));

    assert!(matches!(
        store.learn_thread(fetched(true, false)),
        Learned::Kept
    ));

    let thread = store.channel(fetched_id()).unwrap();
    assert!(!thread.thread.as_deref().unwrap().archived);
}

#[test]
fn a_fetched_joined_thread_is_listed_at_once() {
    let store = ready_store();

    // Its newest message came after the join, long ago: it's listed for being unread.
    let mut thread = fetched_value(false, true);
    thread["last_message_id"] = "1300000000000000000".into();
    let thread = serde_json::from_str(&thread.to_string()).unwrap();

    assert!(matches!(store.learn_thread(thread), Learned::Kept));

    assert!(
        store
            .channel_list(Snowflake::new(G1))
            .iter()
            .any(|channel| channel.id == fetched_id())
    );
}

#[tokio::test]
async fn a_thread_fetched_between_readys_build_and_diff_isnt_reported_removed() {
    let store = ready_store();
    let subscription = store.subscribe();
    let (parked, release) = store.park_next_diff();
    let applying = {
        let store = store.clone();
        thread::spawn(move || store.apply(ready()))
    };
    parked
        .recv_timeout(WAIT)
        .expect("READY never reached its diff");

    assert!(matches!(
        store.learn_thread(fetched(true, false)),
        Learned::Kept
    ));
    release.send(()).unwrap();
    applying.join().unwrap();

    assert!(store.channel(fetched_id()).is_some());
    let events = subscription.next_batch(1000).await;
    assert!(!events.iter().any(|event| matches!(
        event,
        StoreEvent::ChannelRemoved { channel_id, .. } if *channel_id == fetched_id()
    )));
}

#[tokio::test]
async fn a_thread_kept_during_swap_keeps_its_window_and_emits_no_channel_removed() {
    let store = ready_store();
    // Put an unjoined archived thread in the store without viewing or fetching it yet.
    store.apply(dispatch(
        "THREAD_CREATE",
        &json!({
            "id": FETCHED.to_string(), "type": 11, "name": "archived plans",
            "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(),
            "thread_metadata": {"archived": true, "auto_archive_duration": 1440,
                "archive_timestamp": "2024-03-03T08:30:00.250000+00:00", "locked": false}
        }),
    ));
    assert!(store.channel(fetched_id()).is_some());

    // Prepare READY before the user opens/fetches the thread: diff marks it removed.
    let prepared = store.prepare_ready(ready_where(|_| {}));

    // Before swap, the user fetches and opens the thread with a loaded message window.
    assert!(matches!(
        store.learn_thread(fetched(true, false)),
        Learned::Kept
    ));
    let ticket = store
        .begin_load(fetched_id(), LoadKind::Latest, Some(1))
        .expect("load ticket");
    let page = vec![
        serde_json::from_str(&json!({
            "id": "500000000000000001", "channel_id": FETCHED.to_string(), "type": 0,
            "content": "still here", "timestamp": "2024-03-03T09:00:00+00:00",
            "author": {"id": "100000000000000001", "username": "akari_tester", "discriminator": "0"},
            "attachments": [], "embeds": [], "mentions": []
        }).to_string()).unwrap(),
    ];
    store.finish_load(ticket, page, true);
    assert_eq!(store.messages(fetched_id()).unwrap().messages.len(), 1);
    assert!(store.latest_message(fetched_id()).is_some());

    let subscription = store.subscribe();
    store.replace(prepared);

    assert!(store.channel(fetched_id()).is_some());
    assert_eq!(
        store
            .messages(fetched_id())
            .expect("kept thread window must survive swap")
            .messages
            .len(),
        1
    );
    assert!(
        store.latest_message(fetched_id()).is_some(),
        "kept thread latest message must survive swap"
    );
    let events = subscription.next_batch(1000).await;
    assert!(!events.iter().any(|event| matches!(
        event,
        StoreEvent::ChannelRemoved { channel_id, .. } if *channel_id == fetched_id()
    )));
}

fn nsfw_general(data: &mut Value) {
    for channel in data["guilds"][0]["channels"].as_array_mut().unwrap() {
        if channel["id"].as_str().and_then(|id| id.parse().ok()) == Some(GENERAL) {
            channel["nsfw"] = true.into();
        }
    }
}

// Review: the pump's READY (prepared, then swapped in) keeps the user's agreements, one given
// while it was being prepared too.
#[test]
fn age_agreements_outlive_the_pumps_ready() {
    let store = Store::new(DEFAULT_LIMITS);
    store.replace(store.prepare_ready(ready_where(nsfw_general)));
    assert!(matches!(store.age_gate(general()), AgeGate::Ask { .. }));

    let prepared = store.prepare_ready(ready_where(nsfw_general));
    store.agree_to_age_restricted(Snowflake::new(G1));
    store.replace(prepared);
    assert_eq!(store.age_gate(general()), AgeGate::Open);

    store.apply(DispatchEvent::Ready(Box::new(ready_where(nsfw_general))));
    assert_eq!(store.age_gate(general()), AgeGate::Open);
}

// Review: a READY that beats the restore keeps the cached agreements, which the flusher would
// otherwise erase.
#[test]
fn a_ready_before_the_restore_keeps_the_cached_agreements() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(DispatchEvent::Ready(Box::new(ready_where(nsfw_general))));
    let subscription = store.subscribe();
    let mut cache = Entities::from_ready(ready_where(nsfw_general));
    Arc::make_mut(&mut cache.settings.age_agreements).insert(Snowflake::new(G1));

    assert!(!store.restore(cache));

    assert_eq!(store.age_gate(general()), AgeGate::Open);
    assert_eq!(
        changes(&subscription),
        [format!(
            "{:?}",
            StoreEvent::AgeGateChanged {
                guild_id: Snowflake::new(G1)
            }
        )]
    );
}

// Cards ask on every scroll: a post that's asked or waits out its retry takes no write, which
// would make the cache flusher snapshot for nothing.
#[test]
fn asking_for_post_previews_again_writes_nothing() {
    let store = Store::new(DEFAULT_LIMITS);
    let forum = Snowflake::new(300_000_000_000_000_050);
    let posts = [
        Snowflake::new(300_000_000_000_000_100),
        Snowflake::new(300_000_000_000_000_101),
    ];
    assert!(store.want_post_previews(forum, &posts));
    let asked = store.changes();
    assert!(!store.want_post_previews(forum, &posts));
    assert_eq!(store.changes(), asked, "asked");

    let (_, batch) = store.next_post_batch().unwrap();
    store.finish_post_batch(forum, &batch, None);
    let failed = store.changes();
    assert!(!store.want_post_previews(forum, &posts));
    assert_eq!(store.changes(), failed, "waiting out the retry");
}

#[test]
fn message_actions_answers_by_id_and_for_a_held_message() {
    let store = ready_store();
    let general = Snowflake::new(GENERAL);
    store.view_channel(general);
    let ticket = store.begin_load(general, LoadKind::Latest, None).unwrap();
    let message: model::Message =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    let id = message.id;
    store.finish_load(ticket, vec![message], true);

    let actions = store.message_actions(general, id);
    assert!(actions.reply && actions.mention_toggle && actions.delete && !actions.edit);
    let held = store.message(general, id).unwrap();
    assert_eq!(store.message_actions_of(&held), actions);
    assert_eq!(
        store.message_actions(general, Snowflake::new(1)),
        MessageActions::default()
    );
}

fn note_reaction(store: &Store, emoji: &str) {
    let now = store.now_millis();
    store.write("test", |inner, _| {
        inner
            .state
            .note_reaction(&ReactionEmoji::unicode(emoji), now);
    });
}

fn picker_names(emojis: &[PickerEmoji]) -> Vec<String> {
    emojis
        .iter()
        .map(|emoji| emoji.name().into_owned())
        .collect()
}

fn quick_names(store: &Store) -> Vec<String> {
    picker_names(&store.quick_reactions(general(), crate::emoji::EmojiVersion::NEWEST))
}

// The emoji the user reacts with are Akari's, not READY's: the pump's READY keeps them, one noted
// while it was being prepared too.
#[test]
fn reaction_uses_outlive_the_pumps_ready() {
    let store = Store::new(DEFAULT_LIMITS);
    store.replace(store.prepare_ready(ready_where(|_| {})));

    let prepared = store.prepare_ready(ready_where(|_| {}));
    note_reaction(&store, "🔥");
    store.replace(prepared);
    assert_eq!(quick_names(&store), ["fire", "100", "laughing"]);

    store.apply(DispatchEvent::Ready(Box::new(ready_where(|_| {}))));
    assert_eq!(quick_names(&store), ["fire", "100", "laughing"]);
}

// A READY that beats the restore: uses noted since add to the cached ones, which the flusher
// would otherwise erase.
#[test]
fn a_ready_before_the_restore_adds_the_cached_reaction_uses() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(DispatchEvent::Ready(Box::new(ready_where(|_| {}))));
    note_reaction(&store, "👍");
    let mut cache = Entities::from_ready(ready_where(|_| {}));
    let now = store.now_millis();
    let uses = Arc::make_mut(&mut cache.settings.reaction_uses);
    for emoji in ["🔥", "🔥", "🔥", "👍", "😂"] {
        uses.note(&ReactionEmoji::unicode(emoji), now);
    }

    assert!(!store.restore(cache));

    assert_eq!(quick_names(&store), ["fire", "thumbsup", "joy"]);
}

const OTHER: u64 = 100_000_000_000_000_009;

// `user`'s cache: an agreement for G1 and 🔥 reacted with.
fn cache_of(user: u64, now: i64) -> Entities {
    let mut cache = Entities::from_ready(ready_where(|data| {
        nsfw_general(data);
        data["user"]["id"] = user.to_string().into();
    }));
    Arc::make_mut(&mut cache.settings.age_agreements).insert(Snowflake::new(G1));
    Arc::make_mut(&mut cache.settings.reaction_uses).note(&ReactionEmoji::unicode("🔥"), now);
    cache
}

fn lent_nothing(store: &Store) {
    assert!(matches!(store.age_gate(general()), AgeGate::Ask { .. }));
    assert_eq!(quick_names(store), ["100", "thumbsup", "thumbsdown"]);
}

// The host may name another account than READY's (`DiscordClient::account`): that account's
// agreements and reactions stay its own, whichever comes first.
#[test]
fn another_accounts_restored_cache_lends_readys_account_nothing() {
    let store = Store::new(DEFAULT_LIMITS);
    assert!(store.restore(cache_of(OTHER, store.now_millis())));

    store.apply(DispatchEvent::Ready(Box::new(ready_where(nsfw_general))));

    lent_nothing(&store);
}

#[test]
fn another_accounts_cache_after_ready_lends_it_nothing() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(DispatchEvent::Ready(Box::new(ready_where(nsfw_general))));

    assert!(!store.restore(cache_of(OTHER, store.now_millis())));

    lent_nothing(&store);
}

#[test]
fn a_cache_read_while_ready_is_prepared_adds_only_to_its_own_account() {
    let store = Store::new(DEFAULT_LIMITS);
    let prepared = store.prepare_ready(ready_where(nsfw_general));
    assert!(!store.restore(cache_of(OTHER, store.now_millis())));
    store.replace(prepared);
    lent_nothing(&store);

    let store = Store::new(DEFAULT_LIMITS);
    let prepared = store.prepare_ready(ready_where(nsfw_general));
    assert!(!store.restore(cache_of(ME, store.now_millis())));
    store.replace(prepared);
    assert_eq!(store.age_gate(general()), AgeGate::Open);
    assert_eq!(quick_names(&store), ["fire", "100", "laughing"]);
}

#[test]
fn search_finds_the_users_custom_emoji_and_unicodes() {
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(DispatchEvent::Ready(Box::new(ready_where(|data| {
        data["guilds"][0]["emojis"] = json!([{"id": "700000000000000001", "name": "wave_blob"}]);
    }))));

    let found: Vec<String> = store
        .search_emoji(general(), "wave", crate::emoji::EmojiVersion::NEWEST, 10)
        .iter()
        .map(|emoji| emoji.name().into_owned())
        .collect();

    assert_eq!(found[..2], ["wave".to_owned(), "wave_blob".to_owned()]);
    assert!(
        store
            .search_emoji(general(), "::", crate::emoji::EmojiVersion::NEWEST, 10)
            .is_empty()
    );
}

// 🫩 came with Emoji 16.0: a host whose font stops at 15.1 never gets it, one at 16.0 does.
#[test]
fn the_hosts_version_reaches_every_read() {
    let store = ready_store();
    note_reaction(&store, "🫩");
    let bags = "face_with_bags_under_eyes";

    let older = crate::emoji::EmojiVersion::new(15, 1);
    assert_eq!(
        picker_names(&store.quick_reactions(general(), older)),
        ["100", "laughing", "sparkling_heart"]
    );
    assert!(store.recent_reactions(general(), older).is_empty());
    assert!(store.search_emoji(general(), bags, older, 10).is_empty());

    let drawn = crate::emoji::EmojiVersion::new(16, 0);
    assert_eq!(
        picker_names(&store.quick_reactions(general(), drawn))[0],
        bags
    );
    assert_eq!(
        picker_names(&store.recent_reactions(general(), drawn)),
        [bags]
    );
    assert_eq!(
        picker_names(&store.search_emoji(general(), bags, drawn, 10)),
        [bags]
    );
}
