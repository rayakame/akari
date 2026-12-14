use futures_util::FutureExt as _;

use super::notify::{chat, mention};
use super::*;
use crate::state::{AppBadge, DEFAULT_LIMITS, Store, Subscription};

const G3_TEXT: u64 = 300_000_000_000_000_031;
const REQUEST: u64 = 300_000_000_000_000_012;
const SPAM: u64 = 300_000_000_000_000_013;
const ASKS: u64 = 100_000_000_000_000_011;

fn app_badge(state: &State) -> (u32, bool) {
    let AppBadge { count, dot } = state.app_badge();
    (count, dot)
}

fn read_general(ready: &mut Value) {
    ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
    ready["read_state"]["entries"][0]["mention_count"] = 0.into();
}

fn unmute_dm(ready: &mut Value) {
    ready["user_guild_settings"]["entries"][1]["channel_overrides"][0]["muted"] = false.into();
}

// G1's settings from the fixture, changed by `edit`, as USER_GUILD_SETTINGS_UPDATE.
fn g1_settings(state: &mut State, edit: impl FnOnce(&mut Value)) {
    let mut settings = ready_value()["user_guild_settings"]["entries"][0].clone();
    edit(&mut settings);
    apply(state, "USER_GUILD_SETTINGS_UPDATE", settings);
}

fn mute_general(settings: &mut Value) {
    settings["channel_overrides"][1]["muted"] = true.into();
    settings["channel_overrides"][1]["mute_config"] = Value::Null;
}

// Two more DMs: a message request and one Discord marked as spam.
fn with_requests(ready: &mut Value) {
    for (id, flag) in [(REQUEST, "is_message_request"), (SPAM, "is_spam")] {
        let mut dm = ready["private_channels"][0].clone();
        dm["id"] = id.to_string().into();
        dm[flag] = true.into();
        ready["private_channels"].as_array_mut().unwrap().push(dm);
    }
}

fn dm_chat(n: u64, channel: u64) -> Value {
    let mut message = dm_message(super::notify::NEW + n, channel);
    message["mentions"] = json!([]);
    message
}

fn incoming(user: u64) -> Value {
    json!({"id": user.to_string(), "type": 3, "nickname": null, "user_ignored": false})
}

fn rail(state: &State) -> u32 {
    [G1, G3]
        .iter()
        .map(|guild| state.guild_badge(Snowflake::new(*guild)).mentions)
        .sum()
}

#[test]
fn the_app_badge_counts_every_guilds_mentions_muted_ones_included() {
    let mut state = ready_state();
    assert_eq!(app_badge(&state), (2, false), "#general's two");

    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let mut elsewhere = mention(1, G3_TEXT);
    elsewhere["guild_id"] = G3.to_string().into();
    apply(&mut state, "MESSAGE_CREATE", elsewhere);
    assert_eq!(app_badge(&state), (3, false), "another guild's");

    apply(&mut state, "MESSAGE_CREATE", mention(2, THREAD));
    assert_eq!(app_badge(&state), (4, false), "a joined thread's");

    g1_settings(&mut state, |settings| settings["muted"] = true.into());
    assert_eq!(app_badge(&state), (4, false), "a muted guild's");

    g1_settings(&mut state, |settings| {
        settings["hide_muted_channels"] = false.into();
        mute_general(settings);
    });
    assert_eq!(
        app_badge(&state),
        (4, false),
        "a muted channel the rail counts"
    );

    g1_settings(&mut state, mute_general);
    assert_eq!(
        app_badge(&state),
        (2, false),
        "a muted channel the guild hides"
    );
    assert_eq!(app_badge(&state).0, rail(&state));
}

// "Mention on all messages" on, with #general read, unmuted and at all messages.
fn every_message_counts(ready: &mut Value) {
    read_general(ready);
    ready["notification_settings"]["flags"] = (16 | 1 << 5).into();
    let general = &mut ready["user_guild_settings"]["entries"][0]["channel_overrides"][1];
    general["message_notifications"] = 0.into();
    general["muted"] = false.into();
}

#[test]
fn mentions_counted_only_because_every_message_counts_stay_off_the_dock() {
    let mut state = ready_where(every_message_counts);
    apply(&mut state, "MESSAGE_CREATE", chat(1, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", chat(2, GENERAL));
    assert_eq!(rail(&state), 2, "the rail counts them");
    assert_eq!(app_badge(&state), (0, true), "the Dock doesn't");

    apply(&mut state, "MESSAGE_CREATE", mention(3, GENERAL));
    assert_eq!(
        app_badge(&state),
        (3, false),
        "a mention makes the count high"
    );
    apply(&mut state, "MESSAGE_CREATE", chat(4, GENERAL));
    assert_eq!(app_badge(&state), (4, false), "and it stays high");

    apply(
        &mut state,
        "MESSAGE_ACK",
        ack(GENERAL, super::notify::NEW + 4),
    );
    apply(&mut state, "MESSAGE_CREATE", chat(5, GENERAL));
    assert_eq!(app_badge(&state), (0, true), "low again after a read");

    let mut flagged = ready_where(|ready| ready["read_state"]["entries"][0]["flags"] = 5.into());
    assert_eq!(rail(&flagged), 2);
    assert_eq!(app_badge(&flagged), (0, true), "READY's low importance");
    let mut unread = ack(GENERAL, 400_000_000_000_000_002);
    unread["manual"] = true.into();
    unread["mention_count"] = 1.into();
    apply(&mut flagged, "MESSAGE_ACK", unread);
    assert_eq!(
        (rail(&flagged), app_badge(&flagged)),
        (1, (0, true)),
        "marked unread elsewhere"
    );
}

#[test]
fn a_refused_ack_keeps_the_importance_of_what_came_meanwhile() {
    let general = Snowflake::new(GENERAL);
    let mut state = ready_where(every_message_counts);
    apply(&mut state, "MESSAGE_CREATE", chat(1, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", chat(2, GENERAL));
    let ack = state.mark_read(general, &mut Vec::new()).unwrap();
    apply(&mut state, "MESSAGE_CREATE", mention(3, GENERAL));
    state.undo_ack(general, ack.before, ack.after, false, &mut Vec::new());
    assert_eq!(
        app_badge(&state),
        (3, false),
        "a mention made the count high"
    );

    let mut state = ready_where(|ready| {
        every_message_counts(ready);
        ready["read_state"]["entries"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        ready["guilds"][0]["channels"][1]["last_message_id"] =
            super::notify::NEW.to_string().into();
    });
    let ack = state.mark_read(general, &mut Vec::new()).unwrap();
    assert_eq!(ack.before, None);
    apply(&mut state, "MESSAGE_CREATE", chat(1, GENERAL));
    state.undo_ack(general, ack.before, ack.after, false, &mut Vec::new());
    assert_eq!(
        (rail(&state), app_badge(&state)),
        (1, (0, true)),
        "without a read state before"
    );
}

#[test]
fn every_unread_message_of_an_unmuted_dm_counts_and_requests_and_spam_dont() {
    let mut state = ready_where(|ready| {
        read_general(ready);
        unmute_dm(ready);
        with_requests(ready);
    });
    assert_eq!(app_badge(&state), (0, false));

    apply(&mut state, "MESSAGE_CREATE", chat(1, DM));
    apply(&mut state, "MESSAGE_CREATE", chat(2, DM));
    apply(&mut state, "MESSAGE_CREATE", chat(3, GROUP));
    assert_eq!(app_badge(&state), (3, false), "each message, not each DM");

    apply(&mut state, "MESSAGE_CREATE", dm_chat(4, REQUEST));
    apply(&mut state, "MESSAGE_CREATE", dm_chat(5, SPAM));
    assert_eq!(app_badge(&state), (3, false), "a request and spam");

    let accepted = json!({"id": REQUEST.to_string(), "type": 1, "is_message_request": false});
    apply(&mut state, "CHANNEL_UPDATE", accepted);
    assert_eq!(app_badge(&state), (4, false), "an accepted request");

    apply(&mut state, "MESSAGE_ACK", ack(DM, super::notify::NEW + 2));
    assert_eq!(app_badge(&state), (2, false), "read");

    let mut muted = ready_where(read_general);
    apply(&mut muted, "MESSAGE_CREATE", chat(1, DM));
    assert_eq!(app_badge(&muted), (0, false), "a muted DM");
}

#[test]
fn pending_incoming_friend_requests_add_to_the_count() {
    let mut state = ready_state();
    assert_eq!(app_badge(&state), (2, false));

    apply(&mut state, "RELATIONSHIP_ADD", incoming(ASKS));
    assert_eq!(app_badge(&state), (3, false), "a request");

    let mut spam = incoming(ASKS + 1);
    spam["is_spam_request"] = true.into();
    apply(&mut state, "RELATIONSHIP_ADD", spam);
    let mut ignored = incoming(ASKS + 2);
    ignored["user_ignored"] = true.into();
    apply(&mut state, "RELATIONSHIP_ADD", ignored);
    assert_eq!(app_badge(&state), (3, false), "spam and ignored ones");

    apply(
        &mut state,
        "RELATIONSHIP_REMOVE",
        json!({"id": ASKS.to_string(), "type": 3}),
    );
    assert_eq!(app_badge(&state), (2, false), "answered");

    let mut alone = ready_where(read_general);
    apply(&mut alone, "RELATIONSHIP_ADD", incoming(ASKS));
    assert_eq!(app_badge(&alone), (1, false), "a request alone");
}

#[test]
fn the_dot_shows_only_without_a_count_for_an_unmuted_unread_guild() {
    let unread_general = |ready: &mut Value| {
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    };
    let mut state = ready_where(unread_general);
    assert!(state.guild_badge(Snowflake::new(G1)).unread);
    assert_eq!(app_badge(&state), (0, true), "an unread guild");

    apply(&mut state, "RELATIONSHIP_ADD", incoming(ASKS));
    assert_eq!(app_badge(&state), (1, false), "a count instead");

    let mut muted = ready_where(unread_general);
    g1_settings(&mut muted, |settings| settings["muted"] = true.into());
    assert_eq!(app_badge(&muted), (0, false), "a muted guild");

    let mut private = ready_where(|ready| {
        read_general(ready);
        with_requests(ready);
    });
    apply(&mut private, "MESSAGE_CREATE", dm_chat(1, REQUEST));
    assert!(private.channel_badge(Snowflake::new(REQUEST)).unread);
    assert_eq!(app_badge(&private), (0, false), "an unread DM");
}

fn badge(count: u32, dot: bool) -> AppBadge {
    AppBadge { count, dot }
}

// The `AppBadgeChanged` events among those buffered.
fn changes(subscription: &Subscription) -> usize {
    let mut count = 0;
    while subscription.buffered() > 0 {
        let Some(event) = subscription.next().now_or_never().flatten() else {
            break;
        };
        count += usize::from(matches!(event, StoreEvent::AppBadgeChanged));
    }
    count
}

#[test]
fn app_badge_changes_come_as_one_event_per_write() {
    let store = Store::new(DEFAULT_LIMITS);
    let subscription = store.subscribe();

    store.apply(dispatch("READY", &ready_value()));
    assert_eq!(changes(&subscription), 1, "READY");
    assert_eq!(store.app_badge(), badge(2, false));

    store.apply(dispatch("MESSAGE_CREATE", &mention(1, GENERAL)));
    assert_eq!(changes(&subscription), 1, "a mention");

    store.apply(dispatch("RELATIONSHIP_ADD", &incoming(ASKS)));
    assert_eq!(changes(&subscription), 1, "a request");
    assert_eq!(store.app_badge(), badge(4, false));

    store.apply(dispatch(
        "CHANNEL_UPDATE",
        &json!({"id": GENERAL.to_string(), "name": "renamed"}),
    ));
    store.apply(dispatch("MESSAGE_CREATE", &chat(2, GENERAL)));
    assert_eq!(changes(&subscription), 0, "nothing moved it");

    let restored = Store::new(DEFAULT_LIMITS);
    let subscription = restored.subscribe();
    let DispatchEvent::Ready(ready) = dispatch("READY", &ready_value()) else {
        unreachable!("a READY");
    };
    assert!(restored.restore(Entities::from_ready(*ready)));
    assert_eq!(changes(&subscription), 1, "the cache's restore");
    assert_eq!(restored.app_badge(), badge(2, false));
}

#[test]
fn a_mute_ending_moves_the_app_badge_with_its_event() {
    let mut ready = ready_value();
    ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    let entry = &mut ready["user_guild_settings"]["entries"][0];
    entry["muted"] = true.into();
    entry["mute_config"] =
        json!({"end_time": "2030-03-17T17:46:40.000000+00:00", "selected_time_window": 3600});
    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &ready));
    assert_eq!(store.app_badge(), badge(0, false), "a muted guild");
    let subscription = store.subscribe();

    store.end_deadlines(
        Timestamp::from_unix_millis(1_899_999_999_000),
        Timestamp::from_unix_millis(1_900_000_000_000),
    );

    assert_eq!(changes(&subscription), 1);
    assert_eq!(store.app_badge(), badge(0, true));
}

#[test]
fn the_users_own_poll_result_counts_on_the_channel_and_app_badge() {
    let mut state = ready_where(read_general);
    let mut poll = mention(1, GENERAL);
    poll["author"]["id"] = ME.to_string().into();
    poll["type"] = 46.into();

    apply(&mut state, "MESSAGE_CREATE", poll);
    assert_eq!(state.channel_badge(Snowflake::new(GENERAL)).mentions, 1);
    assert_eq!(app_badge(&state), (1, false));

    let mut group_poll = dm_chat(2, GROUP);
    group_poll["author"]["id"] = ME.to_string().into();
    group_poll["type"] = 46.into();
    apply(&mut state, "MESSAGE_CREATE", group_poll);
    assert!(state.channel_badge(Snowflake::new(GROUP)).unread);
    assert_eq!(state.channel_badge(Snowflake::new(GROUP)).mentions, 1);
    assert_eq!(app_badge(&state), (2, false));
}

#[test]
fn reading_a_low_importance_channel_lets_a_later_marked_unread_mention_reach_the_dock() {
    let mut state = ready_where(|ready| ready["read_state"]["entries"][0]["flags"] = 5.into());
    assert_eq!(app_badge(&state), (0, true), "low importance from READY");

    apply(
        &mut state,
        "MESSAGE_ACK",
        ack(GENERAL, 400_000_000_000_000_003),
    );
    assert_eq!(app_badge(&state), (0, false), "read");

    let mut marked = ack(GENERAL, 400_000_000_000_000_002);
    marked["manual"] = true.into();
    marked["mention_count"] = 1.into();
    apply(&mut state, "MESSAGE_ACK", marked);

    assert_eq!(rail(&state), 1);
    assert_eq!(
        app_badge(&state),
        (1, false),
        "a read ended the low-importance flag"
    );
}

#[test]
fn updating_a_parent_channel_keeps_its_threads_indexed_for_badges_and_notifications() {
    let mut state = super::notify::notifying(|ready| {
        read_general(ready);
        ready["guilds"][0]["properties"]["owner_id"] = MIRA.to_string().into();
        ready["merged_members"][0][0]["roles"] = json!([]);
    });
    apply(&mut state, "MESSAGE_CREATE", mention(1, THREAD));
    assert_eq!(app_badge(&state), (1, false));

    apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({
            "id": GENERAL.to_string(),
            "permission_overwrites": [{"id": G1.to_string(), "type": 0, "allow": "0", "deny": "1024"}],
        }),
    );
    assert_eq!(app_badge(&state), (0, false));

    apply(
        &mut state,
        "CHANNEL_UPDATE",
        json!({
            "id": GENERAL.to_string(),
            "permission_overwrites": [{"id": G1.to_string(), "type": 0, "allow": "0", "deny": "0"}],
        }),
    );
    assert_eq!(app_badge(&state), (1, false));

    let events = apply(&mut state, "MESSAGE_CREATE", mention(2, THREAD));
    assert!(
        events
            .iter()
            .any(|event| event.starts_with("NotificationAdded(")),
        "{events:?}"
    );
}
