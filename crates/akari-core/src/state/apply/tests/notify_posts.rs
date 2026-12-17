use std::time::Duration;

use super::notify::{NEW, added, cleared, kept, notified, notifying, overrides, read_to};
use super::status::{proto, quiet_field, status_field};
use super::*;
use crate::state::{NotificationBody, NotificationKind};

const FORUM: u64 = 300_000_000_000_000_007;
const POST: u64 = NEW + 500;
const JUN: u64 = 100_000_000_000_000_003;
const SPAMMER: u64 = 1 << 20;

// A forum in the category that notifies every message, so every new post.
fn with_forum(ready: &mut Value) {
    ready["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": FORUM.to_string(), "type": 15, "name": "ideas", "position": 4,
            "parent_id": "300000000000000001", "permission_overwrites": [],
        }));
    overrides(ready).as_array_mut().unwrap().push(json!({
        "channel_id": FORUM.to_string(), "message_notifications": 0, "muted": false,
        "mute_config": null, "flags": 0, "collapsed": false,
    }));
}

fn forum_state(edit: impl FnOnce(&mut Value)) -> State {
    notifying(|ready| {
        with_forum(ready);
        edit(ready);
    })
}

fn forum_override(ready: &mut Value) -> &mut Value {
    overrides(ready).as_array_mut().unwrap().last_mut().unwrap()
}

fn new_post(owner: u64) -> Value {
    let mut post = thread_create_value();
    post["id"] = POST.to_string().into();
    post["parent_id"] = FORUM.to_string().into();
    post["owner_id"] = owner.to_string().into();
    post.as_object_mut().unwrap().remove("member");
    post
}

// Mira's first message, which has the post's ID.
fn first_message() -> Value {
    let mut first = message(POST, POST);
    first["mentions"] = json!([]);
    first
}

fn resumed(state: &mut State) -> Vec<String> {
    notified(state, "RESUMED", json!({}))
}

// Whether a new post by `owner` notified once its first message came.
fn post_notifies(state: &mut State, owner: u64, first: Value) -> bool {
    let created = notified(state, "THREAD_CREATE", new_post(owner));
    assert!(created.is_empty(), "{created:?}");
    notified(state, "MESSAGE_CREATE", first) == [added(POST, POST)]
}

fn record(state: &State) -> Arc<crate::state::NotificationRecord> {
    state
        .notification(Snowflake::new(POST), Snowflake::new(POST))
        .unwrap()
}

#[test]
fn a_new_post_notifies_once_its_first_message_names_the_author() {
    let mut state = forum_state(|_| {});

    assert!(post_notifies(&mut state, MIRA, first_message()));
    let post = record(&state);
    assert_eq!(post.kind, NotificationKind::ForumPost);
    assert_eq!(post.guild_id, Some(Snowflake::new(G1)));
    assert_eq!(&*post.title, "Akari \u{2728} Lab (#ideas)");
    assert_eq!(
        post.body,
        NotificationBody::ForumPost {
            post_name: "Bug triage".into(),
            author_name: "Mimi".into()
        }
    );
    assert_eq!(post.author.id.get(), MIRA);
    assert_eq!(post.message.id.get(), POST);
    assert!(
        notified(&mut state, "MESSAGE_CREATE", first_message()).is_empty(),
        "once"
    );

    let mut early = forum_state(|_| {});
    apply(&mut early, "THREAD_CREATE", new_post(MIRA));
    let mut reply = first_message();
    reply["id"] = (POST + 1).to_string().into();
    let before = notified(&mut early, "MESSAGE_CREATE", reply);
    let first = notified(&mut early, "MESSAGE_CREATE", first_message());
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(
        first,
        [added(POST, POST)],
        "only the first message names it"
    );

    let mut memberless = forum_state(|_| {});
    let mut first = first_message();
    first.as_object_mut().unwrap().remove("member");
    assert!(post_notifies(&mut memberless, MIRA, first));
    assert_eq!(
        record(&memberless).body,
        NotificationBody::ForumPost {
            post_name: "Bug triage".into(),
            author_name: "mira".into()
        },
        "the username without a nickname"
    );

    let mut joined = forum_state(|_| {});
    let mut post = new_post(MIRA);
    post["member"] = json!({
        "id": POST.to_string(), "user_id": ME.to_string(),
        "join_timestamp": "2026-10-08T12:00:00.000000+00:00", "flags": 1 | 2,
    });
    apply(&mut joined, "THREAD_CREATE", post);
    assert_eq!(
        notified(&mut joined, "MESSAGE_CREATE", first_message()),
        [added(POST, POST)],
        "the message's own rule agrees: one notification"
    );
    assert_eq!(record(&joined).kind, NotificationKind::ForumPost);
}

#[test]
fn a_new_post_follows_the_forums_choice_and_the_users_gates() {
    let forum = |flags: u64, level: u8| {
        forum_state(move |ready| {
            forum_override(ready)["flags"] = flags.into();
            forum_override(ready)["message_notifications"] = level.into();
        })
    };
    let notifies = |mut state: State, owner: u64| post_notifies(&mut state, owner, first_message());
    let gated = |edit: fn(&mut Value)| notifies(forum_state(edit), MIRA);
    let mut spam = first_message();
    spam["author"]["public_flags"] = (64 | SPAMMER).into();

    assert!(!notifies(forum(1 << 13, 0), MIRA), "New Posts Created off");
    assert!(notifies(forum(1 << 14, 1), MIRA), "on, at only mentions");
    assert!(notifies(forum(1 << 14 | 1 << 13, 1), MIRA), "on before off");
    assert!(!notifies(forum(0, 1), MIRA), "only mentions");
    assert!(!notifies(forum_state(|_| {}), ME), "the user's own");
    assert!(!notifies(forum_state(|_| {}), JUN), "an ignored owner");
    let mut ownerless = forum_state(|_| {});
    let mut post = new_post(MIRA);
    post.as_object_mut().unwrap().remove("owner_id");
    apply(&mut ownerless, "THREAD_CREATE", post);
    let first = notified(&mut ownerless, "MESSAGE_CREATE", first_message());
    assert!(first.is_empty(), "no owner");
    assert!(
        !post_notifies(&mut forum_state(|_| {}), MIRA, spam),
        "a spammer"
    );
    assert!(
        !gated(|ready| forum_override(ready)["muted"] = true.into()),
        "the forum muted"
    );
    assert!(
        !gated(|ready| overrides(ready)[0]["muted"] = true.into()),
        "its category muted"
    );
    assert!(
        !gated(|ready| ready["user_guild_settings"]["entries"][0]["muted"] = true.into()),
        "its guild muted"
    );
    assert!(
        !gated(|ready| {
            let channels = ready["guilds"][0]["channels"].as_array_mut().unwrap();
            channels.last_mut().unwrap()["nsfw"] = true.into();
        }),
        "age-restricted"
    );
    assert!(
        !gated(|ready| ready["user_settings_proto"] = proto(&[status_field("dnd", 0)]).into()),
        "do not disturb"
    );
    assert!(
        !gated(|ready| ready["user_settings_proto"] = proto(&[quiet_field(true, 0)]).into()),
        "quiet mode"
    );

    let mut open = forum_state(|_| {});
    open.set_open(&[Snowflake::new(FORUM)], &mut Vec::new());
    assert!(
        !post_notifies(&mut open, MIRA, first_message()),
        "the forum open"
    );
    let mut away = forum_state(|_| {});
    away.set_open(&[Snowflake::new(FORUM)], &mut Vec::new());
    away.set_focused(false, &mut Vec::new());
    assert!(
        post_notifies(&mut away, MIRA, first_message()),
        "the window unfocused"
    );
}

#[test]
fn a_post_whose_first_message_is_silent_shows_nothing() {
    let mut state = forum_state(|_| {});
    let mut silent = first_message();
    silent["flags"] = (1 << 12).into();

    assert!(!post_notifies(&mut state, MIRA, silent));
    assert_eq!(state.notifications.waiting_posts(), 0, "its wait ended");
}

#[test]
fn a_waiting_post_is_judged_again_when_its_first_message_comes() {
    let after = |change: &dyn Fn(&mut State)| {
        let mut state = forum_state(|_| {});
        apply(&mut state, "THREAD_CREATE", new_post(MIRA));
        change(&mut state);
        notified(&mut state, "MESSAGE_CREATE", first_message())
    };
    let settings = |state: &mut State, fields: Vec<u8>| {
        let update = json!({"settings": {"type": 1, "proto": proto(&[fields])}, "partial": true});
        apply(state, "USER_SETTINGS_PROTO_UPDATE", update);
    };

    assert!(
        after(&|state| settings(state, status_field("dnd", 0))).is_empty(),
        "do not disturb"
    );
    assert!(
        after(&|state| settings(state, quiet_field(true, 0))).is_empty(),
        "quiet mode"
    );
    assert!(
        after(&|state| state.set_open(&[Snowflake::new(FORUM)], &mut Vec::new())).is_empty(),
        "the forum opened"
    );
    assert!(
        after(&|state| {
            let mut settings = ready_value()["user_guild_settings"]["entries"][0].clone();
            settings["muted"] = true.into();
            apply(state, "USER_GUILD_SETTINGS_UPDATE", settings);
        })
        .is_empty(),
        "the guild muted"
    );
    assert_eq!(after(&|_| {}), [added(POST, POST)]);
}

#[test]
fn a_waiting_post_read_opened_or_focused_shows_nothing() {
    let post = Snowflake::new(POST);
    let after = |before: &dyn Fn(&mut State), change: &dyn Fn(&mut State)| {
        let mut state = forum_state(|_| {});
        before(&mut state);
        apply(&mut state, "THREAD_CREATE", new_post(MIRA));
        change(&mut state);
        notified(&mut state, "MESSAGE_CREATE", first_message())
    };
    let in_the_background = |state: &mut State| {
        state.set_focused(false, &mut Vec::new());
        state.set_open(&[post], &mut Vec::new());
    };

    assert!(
        after(&|_| {}, &|state| {
            apply(state, "MESSAGE_ACK", ack(POST, POST));
        })
        .is_empty(),
        "acked in any session"
    );
    assert!(
        after(&|_| {}, &|state| state.set_open(&[post], &mut Vec::new())).is_empty(),
        "opened"
    );
    assert!(
        after(&in_the_background, &|state| state
            .set_focused(true, &mut Vec::new()))
        .is_empty(),
        "focused with the post open"
    );
    assert_eq!(
        after(&in_the_background, &|_| {}),
        [added(POST, POST)],
        "open while the window is in the background"
    );
}

#[tokio::test(start_paused = true)]
async fn a_post_whose_first_message_never_comes_shows_nothing() {
    let mut late = forum_state(|_| {});
    let mut in_time = forum_state(|_| {});
    apply(&mut late, "THREAD_CREATE", new_post(MIRA));
    apply(&mut in_time, "THREAD_CREATE", new_post(MIRA));

    // The store's clock also follows the wall clock forward, so neither side sits on the edge.
    tokio::time::advance(Duration::from_secs(29)).await;
    let first = notified(&mut in_time, "MESSAGE_CREATE", first_message());
    tokio::time::advance(Duration::from_secs(2)).await;
    let too_late = notified(&mut late, "MESSAGE_CREATE", first_message());

    assert_eq!(first, [added(POST, POST)], "within 30 s");
    assert!(too_late.is_empty(), "{too_late:?}");
}

#[test]
fn a_new_post_during_a_replay_waits_for_resumed() {
    let mut state = forum_state(|_| {});
    let mut opened = forum_state(|_| {});
    let mut joined = forum_state(|_| {});
    let mut post = new_post(MIRA);
    post["member"] = json!({
        "id": POST.to_string(), "user_id": ME.to_string(),
        "join_timestamp": "2026-10-08T12:00:00.000000+00:00", "flags": 1 | 2,
    });
    for (state, post) in [
        (&mut state, new_post(MIRA)),
        (&mut opened, new_post(MIRA)),
        (&mut joined, post),
    ] {
        state.connection_lost();
        apply(state, "THREAD_CREATE", post);
        let first = notified(state, "MESSAGE_CREATE", first_message());
        assert!(first.is_empty(), "{first:?}");
    }
    opened.set_open(&[Snowflake::new(FORUM)], &mut Vec::new());

    assert_eq!(resumed(&mut state), [added(POST, POST)]);
    assert!(
        resumed(&mut opened).is_empty(),
        "the forum was opened meanwhile"
    );
    assert_eq!(resumed(&mut joined), [added(POST, POST)]);
    assert_eq!(
        record(&joined).kind,
        NotificationKind::ForumPost,
        "the post's"
    );
}

#[test]
fn a_new_session_forgets_a_waiting_post() {
    let mut state = forum_state(|_| {});
    apply(&mut state, "THREAD_CREATE", new_post(MIRA));
    apply(&mut state, "READY", ready_value());

    let first = notified(&mut state, "MESSAGE_CREATE", first_message());

    assert!(first.is_empty(), "{first:?}");
}

#[test]
fn a_new_session_clears_a_post_by_the_posts_own_read_state() {
    let mut state = forum_state(|_| {});
    assert!(post_notifies(&mut state, MIRA, first_message()));
    let mut ready = ready_value();
    with_forum(&mut ready);
    read_to(&mut ready, FORUM, POST);

    let forum_read = notified(&mut state, "READY", ready.clone());
    read_to(&mut ready, POST, POST);
    let post_read = notified(&mut state, "READY", ready);

    assert!(forum_read.is_empty(), "the forum's: {forum_read:?}");
    assert_eq!(post_read, [cleared(POST)]);
    assert!(kept(&state, POST).is_empty());
}

#[test]
fn a_wait_that_ended_is_let_go_when_another_post_waits() {
    let waiting = |post: &str| crate::state::notifications::PendingPost {
        asked_at: 0,
        guild: Snowflake::new(G1),
        title: "Guild (#forum)".into(),
        post_name: post.into(),
    };
    let mut notifications = crate::state::notifications::Notifications::default();

    notifications.wait_for_post(Snowflake::new(POST), waiting("a"), 0);
    notifications.wait_for_post(Snowflake::new(POST + 1), waiting("b"), 30_001);

    assert_eq!(notifications.waiting_posts(), 1);
}
