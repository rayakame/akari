use super::*;
use crate::state::{NotificationLevel, ThreadMembership};

// From thread_create.json: created in GENERAL by Mira, with the user's member.
const CREATED: u64 = 300_000_000_000_000_021;
// The fixture's member joined G1 on 2024-01-01; this ID is from 2024-10.
const AFTER_JOIN: u64 = 1_300_000_000_000_000_000;

fn membership(state: &State, thread: u64) -> Option<ThreadMembership> {
    state
        .channel(Snowflake::new(thread))
        .and_then(|channel| channel.thread.as_deref().map(|info| info.member))
        .expect("a known thread")
}

fn joined(state: &State, thread: u64) -> bool {
    membership(state, thread).is_some()
}

fn created() -> Value {
    thread_create_value()
}

fn created_unjoined() -> Value {
    let mut thread = created();
    thread.as_object_mut().unwrap().remove("member");
    thread
}

// `member`'s join_timestamp.
const MEMBER_JOINED: i64 = 1_791_461_100_000;

fn member(user: u64, flags: u64) -> Value {
    json!({
        "id": CREATED.to_string(), "user_id": user.to_string(),
        "join_timestamp": "2026-10-08T12:05:00.000000+00:00",
        "flags": flags, "muted": false, "mute_config": null
    })
}

fn members_update(thread: u64, added: Vec<Value>, removed: &[u64]) -> Value {
    json!({
        "id": thread.to_string(), "guild_id": G1.to_string(), "member_count": 7,
        "added_members": added,
        "removed_member_ids": removed.iter().map(u64::to_string).collect::<Vec<_>>()
    })
}

fn mute_ending(end: &str) -> Value {
    json!({"selected_time_window": 900, "end_time": end})
}

fn at(unix_millis: i64) -> Option<Timestamp> {
    Some(Timestamp::from_unix_millis(unix_millis))
}

#[test]
fn a_ready_thread_is_joined_with_its_members_mute() {
    let state = ready_where(|ready| {
        let member = &mut ready["guilds"][0]["threads"][0]["member"];
        member["muted"] = true.into();
        member["mute_config"] = mute_ending("2026-10-20T00:00:00.000000+00:00");
        member["flags"] = (1 | 4).into();
    });

    assert_eq!(
        membership(&state, THREAD),
        Some(ThreadMembership {
            muted: true,
            mute_ends: at(1_792_454_400_000),
            level: Some(NotificationLevel::OnlyMentions),
            joined_at: at(1_709_281_800_250),
        })
    );
}

#[test]
fn a_ready_thread_without_a_member_is_joined() {
    let state = ready_where(|ready| {
        ready["guilds"][0]["threads"][0]
            .as_object_mut()
            .unwrap()
            .remove("member");
    });

    assert_eq!(
        membership(&state, THREAD),
        Some(ThreadMembership::default())
    );
}

#[test]
fn a_thread_create_with_our_member_joins() {
    let mut state = ready_state();

    apply(&mut state, "THREAD_CREATE", created());

    assert_eq!(
        membership(&state, CREATED),
        Some(ThreadMembership {
            joined_at: at(1_791_460_800_000),
            ..ThreadMembership::default()
        })
    );
}

#[test]
fn a_thread_create_without_a_member_keeps_the_membership() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    let mut renamed = created_unjoined();
    renamed["name"] = "Renamed".into();
    apply(&mut state, "THREAD_CREATE", renamed);

    assert!(joined(&state, CREATED));
}

#[test]
fn a_members_update_with_our_id_joins_the_thread() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created_unjoined());
    assert!(!joined(&state, CREATED));

    let events = apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 2)], &[]),
    );

    assert_eq!(
        membership(&state, CREATED),
        Some(ThreadMembership {
            level: Some(NotificationLevel::AllMessages),
            joined_at: at(MEMBER_JOINED),
            ..ThreadMembership::default()
        })
    );
    assert!(
        events.contains(&format!("ChannelUpdated({CREATED})")),
        "{events:?}"
    );
}

#[test]
fn our_removal_unjoins_it() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    let events = apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, Vec::new(), &[ME]),
    );

    assert!(!joined(&state, CREATED));
    assert!(
        events.contains(&format!("ChannelUpdated({CREATED})")),
        "{events:?}"
    );
}

#[test]
fn others_in_a_members_update_change_nothing() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    let events = apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(MIRA, 2)], &[100_000_000_000_000_003]),
    );

    assert!(events.is_empty(), "{events:?}");
    assert!(joined(&state, CREATED));
    let info = state
        .channel(Snowflake::new(CREATED))
        .unwrap()
        .thread
        .clone();
    assert_eq!(info.and_then(|info| info.member_count), Some(1));
}

#[test]
fn a_member_update_sets_our_mute_and_level() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created_unjoined());
    let mut update = member(ME, 1 | 4);
    update["guild_id"] = G1.to_string().into();
    update["muted"] = true.into();
    update["mute_config"] = mute_ending("2026-10-08T12:15:00.000000+00:00");

    let events = apply(&mut state, "THREAD_MEMBER_UPDATE", update);

    assert_eq!(
        membership(&state, CREATED),
        Some(ThreadMembership {
            muted: true,
            mute_ends: at(1_791_461_700_000),
            level: Some(NotificationLevel::OnlyMentions),
            joined_at: at(MEMBER_JOINED),
        })
    );
    assert!(
        events.contains(&format!("ChannelUpdated({CREATED})")),
        "{events:?}"
    );
}

#[test]
fn a_member_update_for_someone_else_is_skipped() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created_unjoined());
    let mut update = member(MIRA, 4);
    update["guild_id"] = G1.to_string().into();

    let events = apply(&mut state, "THREAD_MEMBER_UPDATE", update);

    assert!(events.is_empty(), "{events:?}");
    assert!(!joined(&state, CREATED));
}

#[test]
fn membership_events_for_an_unknown_thread_are_skipped() {
    let mut state = ready_state();
    let mut update = member(ME, 2);
    update["id"] = "300000000000000099".into();
    update["guild_id"] = G1.to_string().into();

    let mut events = apply(&mut state, "THREAD_MEMBER_UPDATE", update);
    events.extend(apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(300_000_000_000_000_099, vec![member(ME, 2)], &[]),
    ));

    assert!(events.is_empty(), "{events:?}");
    assert!(
        state
            .channel(Snowflake::new(300_000_000_000_000_099))
            .is_none()
    );
}

// A thread made, and joined, at 2024-06-01T00:00:00Z, after the guild join.
const NEW_THREAD: i64 = 1_717_200_000_000;

fn new_thread(joined: bool) -> Value {
    let mut thread = if joined {
        created()
    } else {
        created_unjoined()
    };
    thread["thread_metadata"]["archive_timestamp"] = "2024-06-01T00:00:00.000000+00:00".into();
    if joined {
        thread["member"]["join_timestamp"] = "2024-06-01T00:00:00.000000+00:00".into();
    }
    thread
}

#[test]
fn a_new_thread_is_unread_from_its_start() {
    let mut before = new_thread(true);
    before["last_message_id"] = snowflake_at(NEW_THREAD - 1_000).to_string().into();
    let mut after = new_thread(true);
    after["last_message_id"] = snowflake_at(NEW_THREAD + 1_000).to_string().into();

    assert!(!unread_with(before));
    assert!(unread_with(after));
}

#[test]
fn a_mention_starts_a_threads_read_state_at_its_start() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", new_thread(false));
    apply(&mut state, "MESSAGE_CREATE", plain(AFTER_JOIN + 1, CREATED));

    apply(
        &mut state,
        "MESSAGE_CREATE",
        message(AFTER_JOIN + 2, CREATED),
    );

    let read = state.read_state(Snowflake::new(CREATED)).expect("started");
    // The last ID before the thread's start, as the line above its first message shows.
    assert_eq!(
        read.acked.map(|id| id.get()),
        Some(snowflake_at(NEW_THREAD) - 1)
    );
    assert_eq!(read.mentions, 1);
    assert!(state.unread(Snowflake::new(CREATED)));
}

// thread_create.json's member joined at 2026-10-08T12:00:00Z.
const JOINED_THREAD: i64 = 1_791_460_800_000;

// The thread with its newest message at `last`, last archived or unarchived at `archived`.
fn thread_at(archived: &str, joined: bool, last: i64) -> Value {
    let mut thread = if joined {
        created()
    } else {
        created_unjoined()
    };
    thread["thread_metadata"]["archive_timestamp"] = archived.into();
    thread["last_message_id"] = snowflake_at(last).to_string().into();
    thread
}

fn unread_with(thread: Value) -> bool {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", thread);
    state.unread(Snowflake::new(CREATED))
}

// Discord's start without a read state (`getAckTimestamp`): 5 s before the user joined.
#[test]
fn a_joined_thread_is_read_up_to_five_seconds_before_the_join() {
    let archived = "2026-10-01T00:00:00.000000+00:00";

    assert!(!unread_with(thread_at(
        archived,
        true,
        JOINED_THREAD - 6_000
    )));
    assert!(unread_with(thread_at(
        archived,
        true,
        JOINED_THREAD - 4_000
    )));
}

// What was said before its last archive change counts as read.
#[test]
fn an_unjoined_thread_is_read_up_to_its_last_archive_change() {
    let archived = "2026-10-08T12:00:00.000000+00:00";

    assert!(!unread_with(thread_at(
        archived,
        false,
        JOINED_THREAD - 1_000
    )));
    assert!(unread_with(thread_at(
        archived,
        false,
        JOINED_THREAD + 1_000
    )));
}

// The fixture's member joined G1 at 2024-01-01T12:00:00Z; a forum post isn't bound by it.
#[test]
fn a_thread_is_read_up_to_the_guild_join() {
    let before_join = 1_704_067_200_000;

    assert!(!unread_with(thread_at(
        "2023-06-01T00:00:00.000000+00:00",
        false,
        before_join
    )));
}

const MINUTE: i64 = 60_000;

fn snowflake_at(unix_millis: i64) -> u64 {
    Snowflake::<model::GenericMarker>::from_unix_millis(unix_millis, 0).get()
}

fn listed(state: &State, thread: u64) -> bool {
    state.listed(Snowflake::new(thread))
}

// READY's thread with its newest message `minutes_ago`, read up to it, hidden after an hour.
fn ready_thread(minutes_ago: i64, edit: impl FnOnce(&mut Value)) -> State {
    let last = snowflake_at(wall_millis() - minutes_ago * MINUTE);
    ready_where(|ready| {
        let thread = &mut ready["guilds"][0]["threads"][0];
        thread["last_message_id"] = last.to_string().into();
        thread["thread_metadata"]["auto_archive_duration"] = 60.into();
        ready["read_state"]["entries"][1]["last_message_id"] = last.to_string().into();
        edit(ready);
    })
}

fn listing_events(events: &[String]) -> Vec<&String> {
    events
        .iter()
        .filter(|event| event.starts_with("ThreadListingChanged"))
        .collect()
}

#[test]
fn a_thread_inside_its_window_is_listed() {
    let state = ready_thread(30, |_| {});

    assert!(listed(&state, THREAD));
}

#[test]
fn a_read_thread_past_its_window_isnt() {
    let state = ready_thread(61, |_| {});

    assert!(!listed(&state, THREAD));
}

#[test]
fn an_unread_thread_stays_listed_past_its_window() {
    let state = ready_thread(120, |ready| {
        let older = snowflake_at(wall_millis() - 130 * MINUTE);
        ready["read_state"]["entries"][1]["last_message_id"] = older.to_string().into();
    });

    assert!(listed(&state, THREAD));
}

#[test]
fn a_mentioned_thread_stays_listed_past_its_window() {
    let state = ready_thread(120, |ready| {
        ready["read_state"]["entries"][1]["mention_count"] = 1.into();
    });

    assert!(listed(&state, THREAD));
}

#[test]
fn reading_a_thread_past_its_window_unlists_it() {
    let mut last = Value::Null;
    let mut state = ready_thread(120, |ready| {
        last = ready["guilds"][0]["threads"][0]["last_message_id"].clone();
        let older = snowflake_at(wall_millis() - 130 * MINUTE);
        ready["read_state"]["entries"][1]["last_message_id"] = older.to_string().into();
    });

    let events = apply(
        &mut state,
        "MESSAGE_ACK",
        json!({"channel_id": THREAD.to_string(), "message_id": last, "version": 2}),
    );

    assert!(!listed(&state, THREAD));
    assert_eq!(
        listing_events(&events),
        [&format!("ThreadListingChanged({THREAD})")]
    );
}

#[test]
fn a_message_past_the_window_lists_it_again() {
    let mut state = ready_thread(120, |_| {});
    assert!(!listed(&state, THREAD));

    let events = apply(
        &mut state,
        "MESSAGE_CREATE",
        plain(snowflake_at(wall_millis()), THREAD),
    );

    assert!(listed(&state, THREAD));
    assert_eq!(
        listing_events(&events),
        [&format!("ThreadListingChanged({THREAD})")]
    );
}

#[test]
fn an_own_message_past_the_window_lists_it_again() {
    let mut state = ready_thread(120, |_| {});
    let mut own = plain(snowflake_at(wall_millis()), THREAD);
    own["author"]["id"] = ME.to_string().into();

    let events = apply(&mut state, "MESSAGE_CREATE", own);

    assert!(!state.unread(Snowflake::new(THREAD)));
    assert!(listed(&state, THREAD));
    assert_eq!(listing_events(&events).len(), 1, "{events:?}");
}

#[test]
fn a_pinned_post_has_no_window() {
    let state = ready_thread(10_000, |ready| {
        ready["guilds"][0]["threads"][0]["flags"] = 2.into();
    });

    assert!(listed(&state, THREAD));
}

#[test]
fn the_window_counts_from_the_later_of_message_and_archive_timestamp() {
    let state = ready_thread(120, |ready| {
        ready["guilds"][0]["threads"][0]["thread_metadata"]["archive_timestamp"] =
            model::iso(wall_millis() - 30 * MINUTE).into();
    });

    assert!(listed(&state, THREAD));
}

// The message a thread started from carries the thread as Discord has it now.
#[test]
fn a_fetched_starter_that_brings_its_thread_back_into_its_window_lists_it() {
    let mut thread = Value::Null;
    let mut state = ready_thread(120, |ready| {
        thread = ready["guilds"][0]["threads"][0].clone();
    });
    let id = Snowflake::new(THREAD);
    state.view_channel(id, &mut Vec::new());
    let mut row = message(400_000_000_000_000_021, THREAD);
    row["type"] = 21.into();
    row["message_reference"] = json!({
        "message_id": THREAD.to_string(), "channel_id": GENERAL.to_string(),
    });
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id, LoadKind::Latest, 1, &mut events)
        .unwrap();
    let page = vec![serde_json::from_str(&row.to_string()).unwrap()];
    state.finish_load(ticket, page, true, &mut events);
    let ask = state.starter_to_fetch(id).unwrap();
    assert!(!listed(&state, THREAD));

    thread["thread_metadata"]["archive_timestamp"] = model::iso(wall_millis()).into();
    let mut origin = message(THREAD, GENERAL);
    origin["thread"] = thread;
    let origin = serde_json::from_str(&origin.to_string()).unwrap();
    let mut events = Vec::new();
    state.settle_starter(
        ask,
        crate::state::windows::StarterFetch::Found(Box::new(origin)),
        &mut events,
    );

    let events: Vec<String> = events.iter().map(describe).collect();
    assert!(listed(&state, THREAD), "{events:?}");
    assert_eq!(
        listing_events(&events),
        [&format!("ThreadListingChanged({THREAD})")]
    );
}

// READY's muted member, joined when ready.json says.
fn muted_member() -> Option<ThreadMembership> {
    Some(ThreadMembership {
        muted: true,
        joined_at: at(1_709_281_800_250),
        ..ThreadMembership::default()
    })
}

fn ready_with_a_muted_thread() -> State {
    ready_where(|ready| {
        ready["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
    })
}

// READY's guild as GUILD_CREATE sends it, its thread without the user's member.
fn guild_create_without_members() -> Value {
    let mut guild = ready_value()["guilds"][0].clone();
    guild["threads"][0]
        .as_object_mut()
        .unwrap()
        .remove("member");
    guild
}

#[test]
fn a_guild_create_after_an_outage_keeps_a_threads_own_mute() {
    let mut state = ready_with_a_muted_thread();
    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G1.to_string(), "unavailable": true}),
    );

    apply(&mut state, "GUILD_CREATE", guild_create_without_members());

    assert_eq!(membership(&state, THREAD), muted_member());
}

#[test]
fn a_repeated_guild_create_keeps_a_threads_own_mute() {
    let mut state = ready_with_a_muted_thread();

    apply(&mut state, "GUILD_CREATE", guild_create_without_members());

    assert_eq!(membership(&state, THREAD), muted_member());
}

#[test]
fn a_ready_without_the_member_keeps_a_threads_own_mute() {
    let mut state = ready_with_a_muted_thread();
    let mut ready = ready_value();
    ready["guilds"][0]["threads"][0]
        .as_object_mut()
        .unwrap()
        .remove("member");

    apply(&mut state, "READY", ready);

    assert_eq!(membership(&state, THREAD), muted_member());
}

#[test]
fn a_guild_down_at_ready_keeps_its_threads_mutes_for_its_return() {
    let mut state = ready_with_a_muted_thread();
    let mut ready = ready_value();
    ready["guilds"][0] = json!({"id": G1.to_string(), "unavailable": true});
    apply(&mut state, "READY", ready);

    apply(&mut state, "GUILD_CREATE", guild_create_without_members());

    assert_eq!(membership(&state, THREAD), muted_member());
}

#[test]
fn a_join_for_a_thread_the_store_doesnt_know_waits_for_it() {
    let mut state = ready_state();
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1 | 4)], &[]),
    );
    assert!(state.channel(Snowflake::new(CREATED)).is_none());

    apply(&mut state, "THREAD_CREATE", created_unjoined());

    assert_eq!(
        membership(&state, CREATED),
        Some(ThreadMembership {
            level: Some(NotificationLevel::OnlyMentions),
            joined_at: at(MEMBER_JOINED),
            ..ThreadMembership::default()
        })
    );
}

// thread_create.json's member joined then.
const CREATE_JOINED: i64 = 1_791_460_800_000;

fn without_join_time(mut member: Value) -> Value {
    member.as_object_mut().unwrap().remove("join_timestamp");
    member
}

fn muted_without_join_time() -> Value {
    let mut member = without_join_time(member(ME, 1));
    member["muted"] = true.into();
    member
}

fn joined_at_of(state: &State, thread: u64) -> Option<Timestamp> {
    membership(state, thread).and_then(|member| member.joined_at)
}

#[test]
fn a_member_update_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());
    let mut update = muted_without_join_time();
    update["guild_id"] = G1.to_string().into();

    apply(&mut state, "THREAD_MEMBER_UPDATE", update);

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(CREATE_JOINED));
}

#[test]
fn a_members_update_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![muted_without_join_time()], &[]),
    );

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(CREATE_JOINED));
}

#[test]
fn a_sync_member_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    apply(
        &mut state,
        "THREAD_LIST_SYNC",
        json!({"guild_id": G1.to_string(), "members": [muted_without_join_time()]}),
    );

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(CREATE_JOINED));
}

#[test]
fn a_waiting_join_keeps_its_time_through_a_member_without_one() {
    let mut state = ready_state();
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1)], &[]),
    );
    let mut update = muted_without_join_time();
    update["guild_id"] = G1.to_string().into();
    apply(&mut state, "THREAD_MEMBER_UPDATE", update);

    apply(&mut state, "THREAD_CREATE", created_unjoined());

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(MEMBER_JOINED));
}

// READY's thread, its member muted and without a join time.
fn ready_thread_without_join_time(ready: &mut Value) {
    let member = &mut ready["guilds"][0]["threads"][0]["member"];
    member.as_object_mut().unwrap().remove("join_timestamp");
    member["muted"] = true.into();
}

fn created_without_join_time() -> Value {
    let mut thread = created();
    thread["member"] = muted_without_join_time();
    thread
}

#[test]
fn a_ready_member_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    let mut ready = ready_value();
    ready_thread_without_join_time(&mut ready);

    apply(&mut state, "READY", ready);

    assert!(membership(&state, THREAD).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, THREAD), at(1_709_281_800_250));
}

#[test]
fn a_guild_create_member_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    let mut ready = ready_value();
    ready_thread_without_join_time(&mut ready);

    apply(&mut state, "GUILD_CREATE", ready["guilds"][0].clone());

    assert!(membership(&state, THREAD).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, THREAD), at(1_709_281_800_250));
}

#[test]
fn a_thread_create_member_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    apply(&mut state, "THREAD_CREATE", created_without_join_time());

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(CREATE_JOINED));
}

#[test]
fn a_thread_create_member_without_a_join_time_takes_the_waiting_joins() {
    let mut state = ready_state();
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1)], &[]),
    );

    apply(&mut state, "THREAD_CREATE", created_without_join_time());

    assert!(membership(&state, CREATED).is_some_and(|member| member.muted));
    assert_eq!(joined_at_of(&state, CREATED), at(MEMBER_JOINED));
}

#[test]
fn a_thread_update_member_without_a_join_time_keeps_the_stored_one() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());

    apply(&mut state, "THREAD_UPDATE", created_without_join_time());

    assert_eq!(joined_at_of(&state, CREATED), at(CREATE_JOINED));
}

#[test]
fn only_a_leave_clears_the_join_time() {
    let mut state = ready_state();
    apply(&mut state, "THREAD_CREATE", created());
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![], &[ME]),
    );

    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![without_join_time(member(ME, 1))], &[]),
    );

    assert!(membership(&state, CREATED).is_some());
    assert_eq!(joined_at_of(&state, CREATED), None);
}

#[test]
fn a_leave_cancels_a_join_that_waits() {
    let mut state = ready_state();
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1)], &[]),
    );
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, Vec::new(), &[ME]),
    );

    apply(&mut state, "THREAD_CREATE", created_unjoined());

    assert!(!joined(&state, CREATED));
}

// The mention that adds the user can come before the thread does, in either order with the join.
#[test]
fn a_mention_before_the_thread_arrives_still_counts() {
    let mut state = ready_where(|ready| {
        ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    });
    let mention = AFTER_JOIN + 5;
    apply(&mut state, "MESSAGE_CREATE", message(mention, CREATED));
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1)], &[]),
    );
    let mut thread = created_unjoined();
    thread["last_message_id"] = mention.to_string().into();

    apply(&mut state, "THREAD_CREATE", thread);

    let read = state.read_state(Snowflake::new(CREATED)).expect("counted");
    assert_eq!(
        (read.acked.map(|id| id.get()), read.mentions),
        (Some(CREATED - 1), 1)
    );
    assert!(state.listed(Snowflake::new(CREATED)));
    assert_eq!(state.guild_badge(Snowflake::new(G1)).mentions, 1);
}

// Module 448761 judges the user's own poll's result as anyone's, in a thread not stored yet too.
#[test]
fn the_users_own_poll_result_before_the_thread_arrives_counts() {
    let mut state = ready_where(|ready| {
        ready["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
        ready["read_state"]["entries"][0]["mention_count"] = 0.into();
    });
    let result = AFTER_JOIN + 5;
    let mut own = message(result, CREATED);
    own["author"]["id"] = ME.to_string().into();
    own["type"] = 46.into();
    apply(&mut state, "MESSAGE_CREATE", own);
    apply(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        members_update(CREATED, vec![member(ME, 1)], &[]),
    );
    let mut thread = created_unjoined();
    thread["last_message_id"] = result.to_string().into();

    apply(&mut state, "THREAD_CREATE", thread);

    let read = state.read_state(Snowflake::new(CREATED)).expect("counted");
    assert_eq!(read.mentions, 1);
    assert_eq!(state.guild_badge(Snowflake::new(G1)).mentions, 1);
}

#[test]
fn the_next_window_end_follows_the_threads() {
    let mut state = ready_thread(30, |_| {});
    let now = Timestamp::from_unix_millis(wall_millis());
    let end = state.next_window_end(now).expect("the thread's");
    assert!((end.unix_millis() - (wall_millis() + 30 * MINUTE)).abs() < 2_000);

    let mut own = plain(snowflake_at(wall_millis()), THREAD);
    own["author"]["id"] = ME.to_string().into();
    apply(&mut state, "MESSAGE_CREATE", own);
    let moved = state.next_window_end(now).expect("moved");
    assert!(moved.unix_millis() - end.unix_millis() > 29 * MINUTE);

    apply(
        &mut state,
        "THREAD_DELETE",
        json!({"id": THREAD.to_string(), "guild_id": G1.to_string(), "parent_id": GENERAL.to_string(), "type": 11}),
    );
    assert_eq!(state.next_window_end(now), None);
}
