use super::notify::{NEW, added, chat, cleared, kept, mention, notified, notifying, read_to};
use super::*;

fn open(state: &mut State, channels: &[u64]) -> Vec<String> {
    let channels: Vec<ChannelId> = channels.iter().copied().map(Snowflake::new).collect();
    let mut events = Vec::new();
    state.set_open(&channels, &mut events);
    events.iter().map(describe).collect()
}

fn focus(state: &mut State, focused: bool) -> Vec<String> {
    let mut events = Vec::new();
    state.set_focused(focused, &mut events);
    events.iter().map(describe).collect()
}

fn create(state: &mut State, message: Value) -> Vec<String> {
    notified(state, "MESSAGE_CREATE", message)
}

// A new session whose read states have the channels read up to the messages given.
fn new_session(state: &mut State, read: &[(u64, u64)]) -> Vec<String> {
    let mut ready = ready_value();
    for &(channel, message) in read {
        read_to(&mut ready, channel, message);
    }
    let mut events = notified(state, "READY", ready);
    events.sort();
    events
}

#[test]
fn each_channel_keeps_its_twenty_newest_notifications() {
    let mut state = notifying(|_| {});

    let mut last = Vec::new();
    for n in 1..=21 {
        last = create(&mut state, mention(n, GENERAL));
    }

    assert_eq!(last, [added(GENERAL, NEW + 21)]);
    assert_eq!(
        kept(&state, GENERAL),
        (2..=21).map(|n| NEW + n).collect::<Vec<_>>()
    );
    assert!(
        state
            .notification(Snowflake::new(GENERAL), Snowflake::new(NEW + 1))
            .is_none()
    );
}

#[test]
fn opening_a_channel_clears_its_notifications() {
    let mut state = notifying(|_| {});
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(1, VOICE));

    assert_eq!(open(&mut state, &[GENERAL]), [cleared(GENERAL)]);
    assert!(kept(&state, GENERAL).is_empty());
    assert!(
        state
            .notification(Snowflake::new(GENERAL), Snowflake::new(NEW + 1))
            .is_none()
    );

    focus(&mut state, false);
    create(&mut state, mention(2, GENERAL));
    assert!(
        open(&mut state, &[GENERAL, THREAD]).is_empty(),
        "still open"
    );
    assert!(open(&mut state, &[]).is_empty(), "left");
    assert_eq!(kept(&state, GENERAL), [NEW + 2]);
    assert_eq!(kept(&state, VOICE), [NEW + 1], "another channel");
}

#[test]
fn an_ack_from_any_session_clears_the_channels_notifications() {
    let mut state = notifying(|_| {});
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(2, GENERAL));

    let acked = notified(&mut state, "MESSAGE_ACK", ack(GENERAL, NEW + 2));
    create(&mut state, mention(3, GENERAL));
    let behind = notified(
        &mut state,
        "MESSAGE_ACK",
        ack(GENERAL, 400_000_000_000_000_001),
    );
    create(&mut state, mention(4, GENERAL));
    let mut other_kind = ack(GENERAL, NEW + 4);
    other_kind["ack_type"] = 1.into();
    let other = notified(&mut state, "MESSAGE_ACK", other_kind);

    assert_eq!(acked, [cleared(GENERAL)]);
    assert_eq!(behind, [cleared(GENERAL)], "an ack that moves nothing");
    assert!(other.is_empty(), "another kind of read state: {other:?}");
    assert_eq!(kept(&state, GENERAL), [NEW + 4]);
}

#[test]
fn focus_regained_with_the_channel_open_clears_it() {
    let mut state = notifying(|_| {});
    focus(&mut state, false);
    open(&mut state, &[GENERAL, THREAD]);
    create(&mut state, mention(1, GENERAL));
    create(&mut state, chat(1, THREAD));
    create(&mut state, mention(1, VOICE));

    assert_eq!(focus(&mut state, true), [cleared(GENERAL), cleared(THREAD)]);
    assert_eq!(kept(&state, VOICE), [NEW + 1]);

    // A thread's starter is judged by its channel: it notifies while only the thread is open.
    open(&mut state, &[THREAD]);
    let mut starter = mention(2, THREAD);
    starter["type"] = 21.into();
    create(&mut state, starter);
    assert!(focus(&mut state, true).is_empty(), "focused already");
    assert_eq!(kept(&state, THREAD), [NEW + 2]);
}

#[test]
fn a_new_session_clears_the_channels_read_past_their_notifications_meanwhile() {
    let mut state = notifying(|_| {});
    create(&mut state, mention(1, GENERAL));
    create(&mut state, mention(2, GENERAL));
    create(&mut state, mention(1, DM));

    let events = new_session(&mut state, &[(GENERAL, NEW + 2), (DM, NEW + 5)]);

    assert_eq!(events, [cleared(GENERAL), cleared(DM)]);
    assert!(kept(&state, GENERAL).is_empty(), "read up to its newest");
    assert!(kept(&state, DM).is_empty(), "read past it");
    assert!(
        state
            .notification(Snowflake::new(GENERAL), Snowflake::new(NEW + 2))
            .is_none()
    );
}

#[test]
fn a_new_session_keeps_the_channels_not_read_past_every_notification() {
    let mut state = notifying(|_| {});
    create(&mut state, mention(1, DM));
    create(&mut state, mention(3, DM));
    create(&mut state, chat(1, THREAD));
    create(&mut state, mention(1, VOICE));

    let events = new_session(&mut state, &[(DM, NEW + 2)]);

    assert!(events.is_empty(), "{events:?}");
    // The event clears a whole channel, so one read partly keeps all of its.
    assert_eq!(kept(&state, DM), [NEW + 1, NEW + 3], "read partly");
    assert_eq!(kept(&state, THREAD), [NEW + 1], "not read further");
    assert_eq!(kept(&state, VOICE), [NEW + 1], "no read state");

    let mut nothing_kept = notifying(|_| {});
    let events = new_session(&mut nothing_kept, &[(GENERAL, NEW + 9), (DM, NEW + 9)]);
    assert!(events.is_empty(), "nothing was kept: {events:?}");
}

#[test]
fn clearing_nothing_sends_no_event() {
    let mut state = notifying(|_| {});

    assert!(open(&mut state, &[GENERAL]).is_empty());
    assert!(
        notified(
            &mut state,
            "MESSAGE_ACK",
            ack(GENERAL, 400_000_000_000_000_003)
        )
        .is_empty()
    );
    focus(&mut state, false);
    assert!(focus(&mut state, true).is_empty());
}

#[test]
fn the_store_reads_a_notification_by_its_ids() {
    let store = crate::state::Store::new(crate::state::DEFAULT_LIMITS);
    let mut ready = ready_value();
    super::notify::overrides(&mut ready)[1]["message_notifications"] = 3.into();
    store.apply(dispatch("READY", &ready));

    store.apply(dispatch("MESSAGE_CREATE", &mention(1, GENERAL)));

    let general = Snowflake::new(GENERAL);
    assert_eq!(store.notification_ids(general), [Snowflake::new(NEW + 1)]);
    let record = store
        .notification(general, Snowflake::new(NEW + 1))
        .unwrap();
    assert_eq!(record.message.id.get(), NEW + 1);
    assert!(store.notification(general, Snowflake::new(NEW)).is_none());
}
