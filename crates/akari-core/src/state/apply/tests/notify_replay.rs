use super::notify::{NEW, added, chat, kept, mention, notified, notifying, overrides};
use super::status::{proto, status_field};
use super::*;

fn create(state: &mut State, message: Value) -> Vec<String> {
    notified(state, "MESSAGE_CREATE", message)
}

fn resumed(state: &mut State) -> Vec<String> {
    notified(state, "RESUMED", json!({}))
}

#[test]
fn a_resume_replay_notifies_the_newest_message_per_channel_after_resumed() {
    let mut state = notifying(|_| {});
    state.connection_lost();

    let mut replayed = Vec::new();
    for (n, channel) in [
        (1, GENERAL),
        (1, VOICE),
        (2, GENERAL),
        (2, VOICE),
        (3, GENERAL),
    ] {
        replayed.extend(create(&mut state, mention(n, channel)));
    }

    assert!(replayed.is_empty(), "nothing before RESUMED: {replayed:?}");
    assert!(kept(&state, GENERAL).is_empty());
    assert_eq!(
        resumed(&mut state),
        [added(GENERAL, NEW + 3), added(VOICE, NEW + 2)]
    );
    assert_eq!(kept(&state, GENERAL), [NEW + 3]);
    assert_eq!(kept(&state, VOICE), [NEW + 2]);
    assert!(resumed(&mut state).is_empty(), "the replay is over");
    assert_eq!(
        create(&mut state, mention(4, GENERAL)),
        [added(GENERAL, NEW + 4)],
        "live again"
    );
}

#[test]
fn an_ack_an_opened_channel_or_dnd_during_the_replay_drops_its_notification() {
    let mut state = notifying(|_| {});
    state.connection_lost();
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(1, VOICE));
    create(&mut state, chat(1, GROUP));

    let acked = notified(&mut state, "MESSAGE_ACK", ack(GENERAL, NEW + 1));
    let mut events = Vec::new();
    state.set_open(&[Snowflake::new(VOICE)], &mut events);

    assert!(acked.is_empty() && events.is_empty(), "nothing was shown");
    assert_eq!(resumed(&mut state), [added(GROUP, NEW + 1)]);

    state.connection_lost();
    create(&mut state, chat(2, GROUP));
    let dnd = proto(&[status_field("dnd", 0)]);
    apply(
        &mut state,
        "USER_SETTINGS_PROTO_UPDATE",
        json!({"settings": {"type": 1, "proto": dnd}, "partial": true}),
    );
    assert!(resumed(&mut state).is_empty(), "do not disturb since");
    assert_eq!(kept(&state, GROUP), [NEW + 1]);
}

#[test]
fn focus_regained_during_the_replay_drops_the_open_channels_notification() {
    let mut state = notifying(|_| {});
    let mut events = Vec::new();
    state.set_open(&[Snowflake::new(GENERAL)], &mut events);
    state.set_focused(false, &mut events);
    state.connection_lost();
    create(&mut state, mention(1, GENERAL));
    create(&mut state, chat(1, GROUP));

    state.set_focused(true, &mut events);
    state.set_focused(false, &mut events);

    assert!(events.is_empty(), "nothing was shown: {events:?}");
    assert_eq!(resumed(&mut state), [added(GROUP, NEW + 1)]);
    assert!(kept(&state, GENERAL).is_empty());
}

#[test]
fn a_new_session_drops_the_replay() {
    let mut state = notifying(|_| {});
    state.connection_lost();
    create(&mut state, mention(1, GENERAL));
    let mut ready = ready_value();
    overrides(&mut ready)[1]["message_notifications"] = 3.into();

    let new_session = notified(&mut state, "READY", ready);

    assert!(new_session.is_empty(), "{new_session:?}");
    assert!(resumed(&mut state).is_empty());
    assert_eq!(
        create(&mut state, mention(2, GENERAL)),
        [added(GENERAL, NEW + 2)],
        "live again"
    );
}

#[test]
fn a_deleted_or_answered_message_during_the_replay_doesnt_notify() {
    let mut state = notifying(|_| {});
    state.connection_lost();
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(1, VOICE));

    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": (NEW + 1).to_string(), "channel_id": GENERAL.to_string()}),
    );
    let mut reply = chat(2, VOICE);
    reply["author"]["id"] = ME.to_string().into();
    create(&mut state, reply);

    assert!(resumed(&mut state).is_empty());
    assert!(kept(&state, GENERAL).is_empty());
    assert!(kept(&state, VOICE).is_empty());
}

#[test]
fn deleting_the_newest_replayed_message_still_notifies_an_earlier_one() {
    let mut state = notifying(|ready| {
        ready["user_guild_settings"]["entries"][0]["suppress_everyone"] = false.into();
    });
    state.connection_lost();
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(2, GENERAL));
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": (NEW + 2).to_string(), "channel_id": GENERAL.to_string()}),
    );

    create(&mut state, mention(1, VOICE));
    let mut everyone = chat(2, VOICE);
    everyone["mention_everyone"] = true.into();
    create(&mut state, everyone);
    let mut settings = ready_value()["user_guild_settings"]["entries"][0].clone();
    settings["channel_overrides"][1]["message_notifications"] = 3.into();
    settings["suppress_everyone"] = true.into();
    apply(&mut state, "USER_GUILD_SETTINGS_UPDATE", settings);

    assert_eq!(
        resumed(&mut state),
        [added(GENERAL, NEW + 1), added(VOICE, NEW + 1)]
    );
    assert_eq!(kept(&state, GENERAL), [NEW + 1]);
    assert_eq!(kept(&state, VOICE), [NEW + 1]);
}
