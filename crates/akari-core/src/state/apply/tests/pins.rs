use super::*;

const PINNED: &str = "2026-10-01T13:00:00+00:00";
const LATER: &str = "2026-10-02T09:30:00.250000+00:00";

fn unread(state: &State, channel: u64) -> bool {
    let now = Timestamp::from_unix_millis(state.now_millis());
    state.pins_unread(Snowflake::new(channel), now)
}

fn acked(state: &State, channel: u64) -> Option<Timestamp> {
    state
        .entities
        .read_states
        .pins_acked(Snowflake::new(channel))
}

fn changed(channel: u64) -> String {
    format!("PinsUnreadChanged({channel})")
}

fn pins_update(channel: u64, time: Value) -> Value {
    json!({
        "channel_id": channel.to_string(), "guild_id": G1.to_string(),
        "last_pin_timestamp": time,
    })
}

fn pins_ack(channel: u64, time: Value) -> Value {
    json!({"channel_id": channel.to_string(), "timestamp": time, "version": 4400})
}

// GENERAL pinned at PINNED, with what READY says the user acknowledged there.
fn pinned_ready(acked: Value) -> Value {
    let mut ready = ready_value();
    ready["guilds"][0]["channels"][1]["last_pin_timestamp"] = PINNED.into();
    ready["read_state"]["entries"][0]["last_pin_timestamp"] = acked;
    ready
}

#[test]
fn ready_says_which_channels_have_pins_the_user_hasnt_seen() {
    let never = state_from(&pinned_ready("1970-01-01T00:00:00+00:00".into()));
    let seen = state_from(&pinned_ready(PINNED.into()));
    let older = state_from(&pinned_ready("2026-09-30T08:00:00+00:00".into()));
    let no_entry = state_from(&pinned_ready(Value::Null));

    assert!(unread(&never, GENERAL));
    assert!(!unread(&seen, GENERAL));
    assert!(unread(&older, GENERAL));
    assert!(unread(&no_entry, GENERAL), "never acknowledged");
    assert!(!unread(&never, VOICE), "no pin");
    assert!(!unread(&never, 999), "no channel");
    assert_eq!(acked(&never, GENERAL), None, "Discord's epoch is never");
    assert!(acked(&seen, GENERAL).is_some());
}

// A server's oldest channel has the server's ID, which its other read states are filed under.
#[test]
fn only_channel_read_states_acknowledge_pins() {
    let mut ready = pinned_ready(Value::Null);
    ready["read_state"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": GENERAL.to_string(), "read_state_type": 1, "last_acked_id": "0",
            "badge_count": 0, "last_pin_timestamp": LATER,
        }));

    let state = state_from(&ready);

    assert_eq!(acked(&state, GENERAL), None);
    assert!(unread(&state, GENERAL));
}

#[test]
fn a_new_pin_shows_the_dot_and_an_ack_takes_it() {
    let mut state = state_from(&pinned_ready(PINNED.into()));

    let events = apply(
        &mut state,
        "CHANNEL_PINS_UPDATE",
        pins_update(GENERAL, LATER.into()),
    );
    assert_eq!(events, [changed(GENERAL)]);
    assert!(unread(&state, GENERAL));
    let repeated = apply(
        &mut state,
        "CHANNEL_PINS_UPDATE",
        pins_update(GENERAL, LATER.into()),
    );
    assert_eq!(repeated, [] as [&str; 0]);

    let events = apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(GENERAL, LATER.into()),
    );
    assert_eq!(events, [changed(GENERAL)]);
    assert!(!unread(&state, GENERAL));
    assert_eq!(
        apply(
            &mut state,
            "CHANNEL_PINS_ACK",
            pins_ack(GENERAL, LATER.into())
        ),
        [] as [&str; 0]
    );
}

// The official client takes an ack without a time to be for the channel's newest pin.
#[test]
fn an_ack_without_a_time_is_for_the_newest_pin() {
    let mut state = state_from(&pinned_ready(Value::Null));
    assert!(unread(&state, GENERAL));

    let events = apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(GENERAL, Value::Null),
    );

    assert_eq!(events, [changed(GENERAL)]);
    assert!(!unread(&state, GENERAL));
}

// Discord's epoch stands for no time, in an ack as in READY.
#[test]
fn an_ack_at_time_zero_is_for_the_newest_pin() {
    let mut state = state_from(&pinned_ready(Value::Null));

    let events = apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(GENERAL, "1970-01-01T00:00:00+00:00".into()),
    );

    assert_eq!(events, [changed(GENERAL)]);
    assert!(!unread(&state, GENERAL));
    assert_eq!(
        acked(&state, GENERAL),
        state
            .channel(Snowflake::new(GENERAL))
            .unwrap()
            .last_pin_timestamp
    );
}

#[test]
fn an_older_ack_leaves_the_dot() {
    let mut state = state_from(&pinned_ready(Value::Null));

    let events = apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(GENERAL, "2026-09-30T08:00:00+00:00".into()),
    );

    assert_eq!(events, [] as [&str; 0]);
    assert!(unread(&state, GENERAL));
}

#[test]
fn an_older_ack_after_the_newest_changes_nothing() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let before = acked(&state, GENERAL);

    let events = apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(GENERAL, "2026-09-30T08:00:00+00:00".into()),
    );

    assert_eq!(events, [] as [&str; 0]);
    assert!(!unread(&state, GENERAL));
    assert_eq!(acked(&state, GENERAL), before);
}

#[test]
fn a_pins_update_without_a_time_takes_the_dot() {
    let mut state = state_from(&pinned_ready(Value::Null));

    let events = apply(
        &mut state,
        "CHANNEL_PINS_UPDATE",
        pins_update(GENERAL, Value::Null),
    );

    assert_eq!(events, [changed(GENERAL)]);
    assert!(!unread(&state, GENERAL));
    assert_eq!(
        apply(
            &mut state,
            "CHANNEL_PINS_UPDATE",
            pins_update(999, LATER.into())
        ),
        [] as [&str; 0],
        "no channel"
    );
}

#[test]
fn a_channel_update_brings_its_pin_time() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let update = |time: Value| {
        json!({
            "id": GENERAL.to_string(), "guild_id": G1.to_string(), "last_pin_timestamp": time,
        })
    };

    let events = apply(&mut state, "CHANNEL_UPDATE", update(LATER.into()));
    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert!(unread(&state, GENERAL));

    let unchanged = apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string(), "name": "renamed"}),
    );
    assert!(!unchanged.contains(&changed(GENERAL)), "{unchanged:?}");
    assert!(
        unread(&state, GENERAL),
        "a missing time keeps the known one"
    );

    let events = apply(&mut state, "CHANNEL_UPDATE", update(Value::Null));
    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert!(!unread(&state, GENERAL));
}

#[test]
fn a_passive_update_brings_pin_times() {
    let mut state = state_from(&pinned_ready(PINNED.into()));

    let events = apply(
        &mut state,
        "PASSIVE_UPDATE_V2",
        json!({
            "guild_id": G1.to_string(),
            "updated_channels": [
                {"id": GENERAL.to_string(), "last_message_id": null, "last_pin_timestamp": LATER},
                {"id": VOICE.to_string(), "last_message_id": "400000000000000009"},
            ],
        }),
    );

    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert!(!events.contains(&changed(VOICE)), "{events:?}");
    assert!(unread(&state, GENERAL));
}

#[test]
fn a_passive_update_for_another_guilds_channel_changes_nothing() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let before = state.channel(Snowflake::new(GENERAL)).unwrap();

    let events = apply(
        &mut state,
        "PASSIVE_UPDATE_V2",
        json!({
            "guild_id": G3.to_string(),
            "updated_channels": [
                {"id": GENERAL.to_string(), "last_message_id": null, "last_pin_timestamp": LATER},
            ],
        }),
    );

    assert_eq!(events, [] as [&str; 0]);
    assert!(!unread(&state, GENERAL));
    assert_eq!(state.channel(Snowflake::new(GENERAL)).unwrap(), before);
}

#[test]
fn a_deleted_channel_takes_its_pin_ack() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    apply(
        &mut state,
        "CHANNEL_PINS_ACK",
        pins_ack(THREAD, LATER.into()),
    );
    assert!(acked(&state, GENERAL).is_some());
    assert!(acked(&state, THREAD).is_some());

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string()}),
    );

    assert_eq!(acked(&state, GENERAL), None);
    assert_eq!(acked(&state, THREAD), None, "its thread goes with it");
    let (entities, _) = state.cache_parts(50);
    assert!(
        entities.read_states.pin_acks().is_empty(),
        "nothing for the cache to keep"
    );
}

#[test]
fn leaving_a_server_takes_its_channels_pin_acks() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    assert!(acked(&state, GENERAL).is_some());

    apply(&mut state, "GUILD_DELETE", json!({"id": G1.to_string()}));

    assert_eq!(acked(&state, GENERAL), None);
}

// The channels are gone from the store while the server is down; what was read in them isn't,
// for when it comes back.
#[test]
fn leaving_a_server_while_it_is_down_takes_its_channels_pin_acks_and_read_states() {
    let down = |state: &mut State| {
        apply(
            state,
            "GUILD_DELETE",
            json!({"id": G1.to_string(), "unavailable": true}),
        );
    };
    let down_at_ready = |state: &mut State| {
        let mut ready = pinned_ready(PINNED.into());
        let guild = ready["guilds"].as_array_mut().unwrap().remove(0);
        assert_eq!(guild["id"], G1.to_string());
        ready["guilds"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": G1.to_string(), "unavailable": true}));
        apply(state, "READY", ready);
    };
    type GoesDown<'a> = &'a dyn Fn(&mut State);
    let cases: [(&str, GoesDown); 2] = [("outage", &down), ("READY", &down_at_ready)];

    for (name, goes_down) in cases {
        let mut state = state_from(&pinned_ready(PINNED.into()));
        let read = |state: &State| {
            state
                .entities
                .read_states
                .get(Snowflake::new(GENERAL))
                .is_some()
        };
        goes_down(&mut state);
        assert!(state.channel(Snowflake::new(GENERAL)).is_none(), "{name}");
        assert!(acked(&state, GENERAL).is_some(), "{name}: kept while down");
        assert!(read(&state), "{name}: kept while down");

        apply(&mut state, "GUILD_DELETE", json!({"id": G1.to_string()}));

        assert_eq!(acked(&state, GENERAL), None, "{name}");
        assert!(!read(&state), "{name}");
    }
}

// The official client's canBeUnread: a muted channel and a thread the user hasn't joined
// show no dot.
#[test]
fn a_muted_channel_and_an_unjoined_thread_have_no_dot() {
    let mut ready = pinned_ready(Value::Null);
    let general = &mut ready["user_guild_settings"]["entries"][0]["channel_overrides"][1];
    assert_eq!(general["channel_id"], GENERAL.to_string());
    general["muted"] = true.into();
    general["mute_config"] = Value::Null;
    let muted = state_from(&ready);
    assert!(!unread(&muted, GENERAL));

    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread.as_object_mut().unwrap().remove("member");
    thread["id"] = "300000000000000031".into();
    thread["last_pin_timestamp"] = PINNED.into();
    apply(&mut state, "THREAD_CREATE", thread.clone());
    assert!(!unread(&state, 300_000_000_000_000_031));

    thread["member"] = json!({"flags": 0, "join_timestamp": PINNED});
    apply(&mut state, "THREAD_CREATE", thread);
    assert!(unread(&state, 300_000_000_000_000_031));
}

// The official client tracks unreads in neither: an archived thread, a Server Guide resource channel.
#[test]
fn an_archived_thread_and_a_resource_channel_have_no_dot() {
    const SIDE: u64 = 300_000_000_000_000_032;
    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread["id"] = SIDE.to_string().into();
    thread["member"] = json!({"flags": 0, "join_timestamp": PINNED});
    thread["last_pin_timestamp"] = LATER.into();
    apply(&mut state, "THREAD_CREATE", thread.clone());
    assert!(unread(&state, SIDE));

    thread.as_object_mut().unwrap().remove("member");
    thread["thread_metadata"]["archived"] = true.into();
    let archived = apply(&mut state, "THREAD_UPDATE", thread.clone());
    assert!(!unread(&state, SIDE), "archived");
    assert!(archived.contains(&changed(SIDE)), "{archived:?}");

    thread["thread_metadata"]["archived"] = false.into();
    let active = apply(&mut state, "THREAD_UPDATE", thread);
    assert!(unread(&state, SIDE), "active again");
    assert!(active.contains(&changed(SIDE)), "{active:?}");

    let mut ready = pinned_ready(Value::Null);
    ready["guilds"][0]["channels"][1]["flags"] = 128.into();
    assert!(!unread(&state_from(&ready), GENERAL), "a resource channel");

    let mut state = state_from(&pinned_ready(Value::Null));
    let flagged = apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string(), "flags": 128}),
    );
    assert!(!unread(&state, GENERAL), "made a resource channel");
    assert!(flagged.contains(&changed(GENERAL)), "{flagged:?}");
}

#[test]
fn a_later_ready_says_which_dots_changed() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let mut later = pinned_ready(PINNED.into());
    later["guilds"][0]["channels"][1]["last_pin_timestamp"] = LATER.into();

    let events = apply(&mut state, "READY", later);

    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert!(unread(&state, GENERAL));
    let again = apply(&mut state, "READY", pinned_ready(LATER.into()));
    assert!(again.contains(&changed(GENERAL)), "{again:?}");
    assert!(!unread(&state, GENERAL));
}

// A channel that comes with a later READY is announced as added; its dot is read then.
#[test]
fn a_later_ready_with_a_new_pinned_channel_says_nothing_of_its_dot() {
    const NEW: u64 = 300_000_000_000_000_004;
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let mut later = pinned_ready(PINNED.into());
    later["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": NEW.to_string(), "type": 0, "name": "new", "position": 3,
            "permission_overwrites": [], "last_pin_timestamp": PINNED,
        }));

    let events = apply(&mut state, "READY", later);

    assert!(
        events.contains(&format!("ChannelAdded({NEW})")),
        "{events:?}"
    );
    assert!(!events.contains(&changed(NEW)), "{events:?}");
    assert!(unread(&state, NEW));
}

#[test]
fn a_pin_time_alone_is_no_channel_update_at_ready() {
    let mut state = state_from(&pinned_ready(PINNED.into()));
    let mut later = pinned_ready(PINNED.into());
    later["guilds"][0]["channels"][1]["last_pin_timestamp"] = LATER.into();

    let events = apply(&mut state, "READY", later);

    assert!(
        !events.contains(&format!("ChannelUpdated({GENERAL})")),
        "{events:?}"
    );
}

#[test]
fn a_thread_object_brings_its_pin_time_and_says_so() {
    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread["id"] = "300000000000000031".into();
    thread["member"] = json!({"flags": 0, "join_timestamp": PINNED});
    apply(&mut state, "THREAD_CREATE", thread.clone());
    assert!(!unread(&state, 300_000_000_000_000_031));

    thread["last_pin_timestamp"] = PINNED.into();
    let events = apply(&mut state, "THREAD_CREATE", thread.clone());

    assert!(
        events.contains(&changed(300_000_000_000_000_031)),
        "{events:?}"
    );
    assert!(unread(&state, 300_000_000_000_000_031));
}

// THREAD_LIST_SYNC and a message's `thread` leave the pin time out.
#[test]
fn a_thread_object_without_a_pin_time_keeps_the_known_one() {
    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread["id"] = "300000000000000031".into();
    thread["member"] = json!({"flags": 0, "join_timestamp": PINNED});
    thread["last_pin_timestamp"] = PINNED.into();
    apply(&mut state, "THREAD_CREATE", thread.clone());
    assert!(unread(&state, 300_000_000_000_000_031));

    thread.as_object_mut().unwrap().remove("last_pin_timestamp");
    let events = apply(&mut state, "THREAD_CREATE", thread);

    assert!(
        !events.contains(&changed(300_000_000_000_000_031)),
        "{events:?}"
    );
    assert!(unread(&state, 300_000_000_000_000_031));
}

const WELCOME: u64 = 300_000_000_000_000_031;

fn pinned_guild_create() -> Value {
    let mut guild = guild_create(G3);
    guild["channels"][0]["last_pin_timestamp"] = PINNED.into();
    guild
}

#[test]
fn a_repeated_guild_create_says_which_dots_changed() {
    let mut state = ready_state();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    assert!(!unread(&state, WELCOME));

    let events = apply(&mut state, "GUILD_CREATE", pinned_guild_create());
    let shown = unread(&state, WELCOME);
    let again = apply(&mut state, "GUILD_CREATE", guild_create(G3));

    assert!(shown && !unread(&state, WELCOME));
    assert_eq!(events, [changed(WELCOME)]);
    assert_eq!(again, [changed(WELCOME)]);
}

// A server that is new, and a channel that comes with a server sent again, are announced as
// added: their dots are read then.
#[test]
fn a_guild_create_says_nothing_of_the_dots_of_what_it_adds() {
    const NEW: u64 = 300_000_000_000_000_032;
    let mut state = ready_state();
    let mut pinned = pinned_guild_create();

    let added = apply(&mut state, "GUILD_CREATE", pinned.clone());
    let mut channel = pinned["channels"][0].clone();
    channel["id"] = NEW.to_string().into();
    pinned["channels"].as_array_mut().unwrap().push(channel);
    let again = apply(&mut state, "GUILD_CREATE", pinned);

    assert!(!added.contains(&changed(WELCOME)), "{added:?}");
    assert_eq!(again, [format!("ChannelAdded({NEW})")]);
    assert!(unread(&state, WELCOME) && unread(&state, NEW));
}

#[test]
fn message_request_and_spam_dms_have_no_pins_dot() {
    let mut ready = ready_value();
    let dm0_id: u64 = ready["private_channels"][0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let dm1_id: u64 = ready["private_channels"][1]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    ready["private_channels"][0]["is_message_request"] = true.into();
    ready["private_channels"][0]["last_pin_timestamp"] = PINNED.into();
    ready["private_channels"][1]["is_spam"] = true.into();
    ready["private_channels"][1]["last_pin_timestamp"] = PINNED.into();

    let state = state_from(&ready);
    assert!(!unread(&state, dm0_id), "message request DM");
    assert!(!unread(&state, dm1_id), "spam DM");
}
