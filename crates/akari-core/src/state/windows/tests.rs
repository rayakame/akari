use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;
use crate::gateway::MessageUpdate;
use crate::model::{Snowflake, Timestamp};
use crate::state::types::Delivery;

const CH: u64 = 1;
const LIMITS: WindowLimits = WindowLimits {
    channels: 2,
    messages: 3,
};

fn channel(id: u64) -> ChannelId {
    Snowflake::new(id)
}

fn author(id: u64) -> Value {
    json!({"id": id.to_string(), "username": format!("user{id}"), "avatar": null})
}

fn wire_by(id: u64, author: Value) -> model::Message {
    let message = json!({
        "id": id.to_string(),
        "channel_id": CH.to_string(),
        "type": 0,
        "content": format!("message {id}"),
        "timestamp": "2026-10-08T12:00:00+00:00",
        "author": author,
    });
    serde_json::from_str(&message.to_string()).unwrap()
}

fn wire(id: u64) -> model::Message {
    wire_by(id, author(7))
}

fn stored(id: u64) -> Arc<Message> {
    Arc::new(Message::from_wire(wire(id).into(), &mut |user| {
        Arc::new(User::from_wire(user))
    }))
}

fn edited(id: u64) -> Arc<Message> {
    let mut message = (*stored(id)).clone();
    message.content = format!("edited {id}").into();
    Arc::new(message)
}

fn update(id: u64, content: &str) -> MessageUpdate {
    serde_json::from_str(
        &json!({"id": id.to_string(), "channel_id": CH.to_string(), "content": content})
            .to_string(),
    )
    .unwrap()
}

fn no_users() -> HashMap<UserId, Arc<User>> {
    HashMap::new()
}

fn describe(events: &[StoreEvent]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            StoreEvent::MessageInserted(message) => format!("Inserted({})", message.id.get()),
            StoreEvent::MessageUpdated(message) => format!("Updated({})", message.id.get()),
            StoreEvent::MessageDeleted { message_id, .. } => {
                format!("Deleted({})", message_id.get())
            }
            StoreEvent::MessagesLoaded { first, last, .. } => {
                format!("Loaded({}..{})", first.get(), last.get())
            }
            StoreEvent::MessagesTrimmed { first, last, .. } => {
                format!("Trimmed({}..{})", first.get(), last.get())
            }
            StoreEvent::MessagesStale { channel_id } => format!("Stale({})", channel_id.get()),
            StoreEvent::MessagesRefreshed { channel_id } => {
                format!("Refreshed({})", channel_id.get())
            }
            StoreEvent::MessagesCleared { channel_id } => format!("Cleared({})", channel_id.get()),
            StoreEvent::MessageReplaced {
                pending_id,
                message,
                ..
            } => format!("Replaced({} -> {})", pending_id.get(), message.id.get()),
            other => format!("{other:?}"),
        })
        .collect()
}

struct Harness {
    windows: Windows,
    users: HashMap<UserId, Arc<User>>,
    placings: u64,
}

impl Harness {
    fn new(limits: WindowLimits) -> Self {
        Self {
            windows: Windows::new(limits),
            users: no_users(),
            placings: 0,
        }
    }

    // The store hands these out in the order the host asks.
    fn next_placing(&mut self) -> u64 {
        self.placings += 1;
        self.placings
    }

    fn supersede(&mut self) {
        let placing = self.next_placing();
        self.windows.supersede_around(channel(CH), placing);
    }

    fn viewing(limits: WindowLimits) -> Self {
        let mut harness = Self::new(limits);
        harness.view(CH);
        harness
    }

    fn view(&mut self, id: u64) -> Vec<String> {
        let mut events = Vec::new();
        self.windows.view(channel(id), &mut events);
        describe(&events)
    }

    fn live(&mut self, message: model::Message) -> Vec<String> {
        let mut events = Vec::new();
        self.windows.live(message.into(), &self.users, &mut events);
        describe(&events)
    }

    fn batch(&mut self, ids: &[Arc<Message>], end: End, reached_end: bool) -> Vec<String> {
        let mut events = Vec::new();
        self.windows
            .insert_batch(channel(CH), ids.to_vec(), end, reached_end, &mut events);
        describe(&events)
    }

    fn update(&mut self, update: MessageUpdate) -> Vec<String> {
        let mut events = Vec::new();
        self.windows.update(&update, &self.users, &mut events);
        describe(&events)
    }

    fn delete(&mut self, id: u64) -> Vec<String> {
        let mut events = Vec::new();
        self.windows
            .delete(channel(CH), Snowflake::new(id), &mut events);
        describe(&events)
    }

    fn window(&self) -> MessageWindow {
        self.windows.snapshot(channel(CH)).unwrap()
    }

    fn ids(&self) -> Vec<u64> {
        self.window()
            .messages
            .iter()
            .map(|message| message.id.get())
            .collect()
    }
}

#[test]
fn messages_for_unviewed_channels_are_not_stored() {
    let mut harness = Harness::new(LIMITS);

    assert!(harness.live(wire(10)).is_empty());
    assert!(harness.windows.snapshot(channel(CH)).is_none());
}

#[test]
fn viewing_opens_an_empty_live_window() {
    let mut harness = Harness::new(LIMITS);

    assert!(harness.view(CH).is_empty());

    let window = harness.window();
    assert!(window.messages.is_empty());
    assert!(window.latest && !window.oldest && !window.stale);
}

#[test]
fn live_messages_are_appended_in_id_order() {
    let mut harness = Harness::viewing(LIMITS);

    let events: Vec<_> = [10, 12, 11]
        .into_iter()
        .flat_map(|id| harness.live(wire(id)))
        .collect();

    assert_eq!(events, ["Inserted(10)", "Inserted(12)", "Inserted(11)"]);
    assert_eq!(harness.ids(), [10, 11, 12]);
}

#[test]
fn a_repeated_message_create_replaces_the_message() {
    let mut harness = Harness::viewing(LIMITS);
    let mut again = wire(10);
    again.content = "again".to_owned();

    let first = harness.live(wire(10));
    let changed = harness.live(again.clone());
    let identical = harness.live(again);

    assert_eq!(first, ["Inserted(10)"]);
    assert_eq!(changed, ["Updated(10)"]);
    assert!(identical.is_empty(), "{identical:?}");
    assert_eq!(harness.ids(), [10]);
    assert_eq!(&*harness.window().messages[0].content, "again");
}

#[test]
fn a_live_append_past_the_limit_trims_the_oldest() {
    let mut harness = Harness::viewing(LIMITS);
    for id in 10..13 {
        harness.live(wire(id));
    }

    let events = harness.live(wire(13));

    assert_eq!(events, ["Inserted(13)", "Trimmed(11..13)"]);
    assert_eq!(harness.ids(), [11, 12, 13]);
    let window = harness.window();
    assert!(window.latest && !window.oldest);
}

#[test]
fn an_older_batch_past_the_limit_trims_the_newest_and_detaches() {
    let mut harness = Harness::viewing(LIMITS);
    for id in 10..13 {
        harness.live(wire(id));
    }

    let events = harness.batch(&[stored(7), stored(8)], End::Older, false);
    let late = harness.live(wire(13));

    assert_eq!(events, ["Loaded(7..8)", "Trimmed(7..10)"]);
    assert_eq!(harness.ids(), [7, 8, 10]);
    assert!(!harness.window().latest);
    assert!(late.is_empty(), "{late:?}");
    assert_eq!(harness.ids(), [7, 8, 10]);
}

#[test]
fn a_newer_batch_past_the_limit_trims_the_oldest() {
    let mut harness = Harness::viewing(LIMITS);
    for id in 10..13 {
        harness.live(wire(id));
    }
    harness.batch(&[stored(7), stored(8)], End::Older, false);

    let events = harness.batch(&[stored(11), stored(12)], End::Newer, true);
    let live = harness.live(wire(13));

    assert_eq!(events, ["Loaded(11..12)", "Trimmed(10..12)"]);
    let window = harness.window();
    assert!(window.latest && !window.oldest);
    assert_eq!(live, ["Inserted(13)", "Trimmed(11..13)"]);
    assert_eq!(harness.ids(), [11, 12, 13]);
}

#[test]
fn a_batch_that_reaches_the_start_sets_oldest() {
    let mut harness = Harness::viewing(LIMITS);

    harness.batch(&[stored(1), stored(2)], End::Older, true);

    let window = harness.window();
    assert!(window.oldest && window.latest);
}

#[test]
fn a_batch_overlapping_the_window_updates_changed_messages_only() {
    let mut harness = Harness::viewing(WindowLimits {
        channels: 2,
        messages: 5,
    });
    harness.live(wire(10));
    harness.live(wire(11));

    let events = harness.batch(
        &[stored(8), stored(9), edited(10), stored(11)],
        End::Older,
        false,
    );

    assert_eq!(events, ["Updated(10)", "Loaded(8..9)"]);
    assert_eq!(harness.ids(), [8, 9, 10, 11]);
    assert_eq!(&*harness.window().messages[2].content, "edited 10");
}

#[test]
fn a_batch_into_an_empty_window_becomes_the_window() {
    let mut harness = Harness::viewing(LIMITS);

    let events = harness.batch(&[stored(5), stored(6), stored(7)], End::Older, false);

    assert_eq!(events, ["Loaded(5..7)"]);
    assert_eq!(harness.ids(), [5, 6, 7]);
    assert!(harness.window().latest);
}

#[test]
fn viewing_past_the_channel_limit_clears_the_least_recently_viewed() {
    let mut harness = Harness::new(LIMITS);
    harness.view(1);
    harness.view(2);

    let events = harness.view(3);

    assert_eq!(events, ["Cleared(1)"]);
    assert!(harness.windows.snapshot(channel(1)).is_none());
    assert!(harness.windows.snapshot(channel(2)).is_some());
}

#[test]
fn viewing_again_moves_a_channel_to_the_front() {
    let mut harness = Harness::new(LIMITS);
    harness.view(1);
    harness.view(2);
    harness.view(1);

    let events = harness.view(3);

    assert_eq!(events, ["Cleared(2)"]);
}

#[test]
fn message_update_patches_only_stored_messages() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));

    let stored = harness.update(update(10, "fixed"));
    let unknown = harness.update(update(99, "fixed"));
    let mut elsewhere = update(10, "fixed");
    elsewhere.channel_id = channel(2);
    let unviewed = harness.update(elsewhere);

    assert_eq!(stored, ["Updated(10)"]);
    assert_eq!(&*harness.window().messages[0].content, "fixed");
    assert!(unknown.is_empty() && unviewed.is_empty());
}

#[test]
fn an_update_that_changes_nothing_emits_nothing() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));

    assert!(harness.update(update(10, "message 10")).is_empty());
}

#[test]
fn message_delete_removes_stored_messages() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));
    harness.live(wire(11));

    let deleted = harness.delete(10);
    let unknown = harness.delete(99);

    assert_eq!(deleted, ["Deleted(10)"]);
    assert!(unknown.is_empty());
    assert_eq!(harness.ids(), [11]);
}

#[test]
fn a_stale_window_holds_live_messages_back() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));
    let mut events = Vec::new();
    harness.windows.mark_stale(&mut events);

    let held: Vec<_> = (11..15).flat_map(|id| harness.live(wire(id))).collect();
    let held_update = harness.update(update(13, "edited while stale"));
    let held_delete = harness.delete(12);
    let visible_update = harness.update(update(10, "edited"));

    assert_eq!(describe(&events), ["Stale(1)"]);
    assert!(held.is_empty() && held_update.is_empty() && held_delete.is_empty());
    assert_eq!(harness.ids(), [10]);
    assert!(harness.window().stale);
    let still_held = harness.windows.held(channel(CH));
    assert_eq!(
        still_held
            .iter()
            .map(|message| message.id.get())
            .collect::<Vec<_>>(),
        [13, 14]
    );
    assert_eq!(&*still_held[0].content, "edited while stale");
    assert_eq!(visible_update, ["Updated(10)"]);
}

#[test]
fn a_dropped_channel_loses_its_window_silently() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));

    harness.windows.drop_channel(channel(CH));

    assert!(harness.windows.snapshot(channel(CH)).is_none());
    assert!(harness.view(2).is_empty());
    assert!(harness.view(3).is_empty());
}

#[test]
fn equal_authors_share_one_allocation() {
    let mut harness = Harness::viewing(WindowLimits {
        channels: 2,
        messages: 10,
    });
    let recipient = Arc::new(User::from_wire(serde_json::from_value(author(8)).unwrap()));
    harness.users.insert(recipient.id, recipient.clone());
    let mut new_avatar = author(7);
    new_avatar["avatar"] = "0123456789abcdef0123456789abcdef".into();

    harness.live(wire(10));
    harness.live(wire(11));
    harness.live(wire_by(12, new_avatar));
    harness.live(wire_by(13, author(8)));

    let messages = harness.window().messages;
    assert!(Arc::ptr_eq(&messages[0].author, &messages[1].author));
    assert!(!Arc::ptr_eq(&messages[1].author, &messages[2].author));
    assert!(Arc::ptr_eq(&messages[3].author, &recipient));
}

#[test]
fn a_stale_window_updates_a_visible_message_instead_of_holding_it() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));
    harness.windows.mark_stale(&mut Vec::new());
    let mut again = wire(10);
    again.content = "again".to_owned();

    let events = harness.live(again);

    assert_eq!(events, ["Updated(10)"]);
    assert_eq!(&*harness.window().messages[0].content, "again");
    assert!(harness.windows.held(channel(CH)).is_empty());
}

const LOADS: WindowLimits = WindowLimits {
    channels: 2,
    messages: 5,
};

impl Harness {
    fn begin(&mut self, kind: LoadKind) -> Option<LoadTicket> {
        let placing = self.next_placing();
        self.begin_placed(kind, placing)
    }

    fn begin_placed(&mut self, kind: LoadKind, placing: u64) -> Option<LoadTicket> {
        let mut events = Vec::new();
        let ticket = self
            .windows
            .begin_load(channel(CH), kind, placing, None, &mut events);
        assert!(describe(&events).is_empty(), "{:?}", describe(&events));
        ticket
    }

    fn finish(&mut self, ticket: LoadTicket, ids: &[u64], limit: usize) -> Vec<String> {
        self.finish_with_outcome(ticket, ids, limit).1
    }

    fn finish_with_outcome(
        &mut self,
        ticket: LoadTicket,
        ids: &[u64],
        limit: usize,
    ) -> (PageOutcome, Vec<String>) {
        let mut events = Vec::new();
        let page = ids.iter().map(|id| wire(*id).into()).collect();
        let outcome = self
            .windows
            .finish_load(ticket, page, &self.users, ids.len() < limit, &mut events)
            .outcome;
        (outcome, describe(&events))
    }

    fn loading(&self) -> usize {
        self.windows.windows[&channel(CH)].reading.len()
    }

    fn edited_finish(
        &mut self,
        ticket: LoadTicket,
        page: Vec<model::Message>,
        limit: usize,
    ) -> Vec<String> {
        let mut events = Vec::new();
        let reached_end = page.len() < limit;
        let page = page.into_iter().map(Into::into).collect();
        self.windows
            .finish_load(ticket, page, &self.users, reached_end, &mut events);
        describe(&events)
    }

    fn detached(limits: WindowLimits, ids: &[u64]) -> Self {
        let mut harness = Self::viewing(limits);
        let around = ids[ids.len() / 2];
        let ticket = harness
            .begin(LoadKind::Around(Snowflake::new(around)))
            .unwrap();
        harness.finish(ticket, ids, 100);
        assert!(!harness.window().latest);
        harness
    }
}

fn edited_wire(id: u64) -> model::Message {
    let mut message = wire(id);
    message.content = format!("edited {id}");
    message
}

#[test]
fn older_and_newer_continue_from_the_ends() {
    let mut live = Harness::viewing(LOADS);
    live.live(wire(10));
    live.live(wire(11));
    let older = live.begin(LoadKind::Older).unwrap();
    let mut detached = Harness::detached(LOADS, &[19, 20, 21]);
    let newer = detached.begin(LoadKind::Newer).unwrap();

    assert_eq!(older.cursor, Cursor::Before(Snowflake::new(10)));
    assert_eq!(live.finish(older, &[7, 8, 9], 3), ["Loaded(7..9)"]);
    assert_eq!(live.ids(), [7, 8, 9, 10, 11]);
    assert_eq!(newer.cursor, Cursor::After(Snowflake::new(21)));
    assert_eq!(detached.finish(newer, &[22, 23], 3), ["Loaded(22..23)"]);
    assert!(detached.window().latest);
}

#[test]
fn older_on_an_empty_window_loads_the_latest() {
    let mut harness = Harness::viewing(LOADS);

    let ticket = harness.begin(LoadKind::Older).unwrap();

    assert_eq!(ticket.kind, LoadKind::Latest);
    assert_eq!(ticket.cursor, Cursor::Latest);
}

#[test]
fn latest_on_a_live_window_merges() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));

    let ticket = harness.begin(LoadKind::Latest).unwrap();
    let events = harness.finish(ticket, &[9, 10, 11], 3);

    assert_eq!(events, ["Loaded(9..9)"]);
    assert_eq!(harness.ids(), [9, 10, 11]);
    assert!(harness.window().latest);
}

#[test]
fn latest_on_a_detached_window_jumps_to_the_present() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);

    let ticket = harness.begin(LoadKind::Latest).unwrap();
    let held = harness.live(wire(30));
    let events = harness.finish(ticket, &[28, 29], 5);

    assert!(held.is_empty(), "{held:?}");
    assert_eq!(events, ["Cleared(1)", "Loaded(28..30)"]);
    assert_eq!(harness.ids(), [28, 29, 30]);
    let window = harness.window();
    assert!(window.latest && window.oldest && !window.stale);
}

#[test]
fn refresh_reconciles_a_stale_window() {
    let mut harness = Harness::viewing(LOADS);
    for id in 10..13 {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());
    harness.live(wire(14));

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    let events = harness.edited_finish(ticket, vec![edited_wire(11), wire(13)], 2);

    assert_eq!(
        events,
        [
            "Deleted(12)",
            "Updated(11)",
            "Loaded(13..13)",
            "Loaded(14..14)",
            "Refreshed(1)"
        ]
    );
    assert_eq!(harness.ids(), [10, 11, 13, 14]);
    let window = harness.window();
    assert!(!window.stale && window.latest);
    assert!(harness.windows.held(channel(CH)).is_empty());
}

#[test]
fn reconcile_touches_only_the_pages_range() {
    let mut harness = Harness::viewing(LOADS);
    for id in 5..10 {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    let events = harness.finish(ticket, &[8, 10], 2);

    assert_eq!(events, ["Deleted(9)", "Loaded(10..10)", "Refreshed(1)"]);
    assert_eq!(harness.ids(), [5, 6, 7, 8, 10]);
}

#[test]
fn refresh_at_channel_end_deletes_missing_older_rows() {
    let mut harness = Harness::viewing(LOADS);
    for id in [10, 20, 30] {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    let events = harness.finish(ticket, &[30], 5);

    assert_eq!(events, ["Deleted(10)", "Deleted(20)", "Refreshed(1)"]);
    assert_eq!(harness.ids(), [30]);
    let window = harness.window();
    assert!(window.oldest && window.latest && !window.stale);
}

#[test]
fn refresh_deletes_newest_messages_removed_while_offline() {
    let mut harness = Harness::viewing(LOADS);
    for id in 10..13 {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    let events = harness.finish(ticket, &[10, 11], 5);

    assert_eq!(events, ["Deleted(12)", "Refreshed(1)"]);
    assert_eq!(harness.ids(), [10, 11]);
}

#[test]
fn refresh_without_overlap_keeps_the_position() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    harness.windows.mark_stale(&mut Vec::new());
    harness.live(wire(20));

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    let events = harness.finish(ticket, &[30, 31, 32], 3);

    assert_eq!(events, ["Stale(1)"]);
    assert_eq!(harness.ids(), [10, 11]);
    let window = harness.window();
    assert!(window.stale && !window.latest);
    assert!(harness.windows.held(channel(CH)).is_empty());
    assert!(harness.live(wire(33)).is_empty());
    assert!(harness.windows.held(channel(CH)).is_empty());
}

#[test]
fn held_messages_join_after_a_catch_up() {
    let mut harness = Harness::detached(
        WindowLimits {
            channels: 2,
            messages: 10,
        },
        &[19, 20, 21],
    );

    let ticket = harness.begin(LoadKind::Newer).unwrap();
    let held = harness.live(wire(30));
    let events = harness.finish(ticket, &[22, 23], 5);

    assert!(held.is_empty(), "{held:?}");
    assert_eq!(events, ["Loaded(22..23)", "Loaded(30..30)"]);
    assert_eq!(harness.ids(), [19, 20, 21, 22, 23, 30]);
    assert!(harness.window().latest);
    assert_eq!(harness.live(wire(31)), ["Inserted(31)"]);
}

#[test]
fn a_catch_up_that_doesnt_reach_the_present_drops_held_messages() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);

    let ticket = harness.begin(LoadKind::Newer).unwrap();
    harness.live(wire(30));
    harness.finish(ticket, &[22, 23], 2);

    assert!(!harness.window().latest);
    assert!(harness.windows.held(channel(CH)).is_empty());
    assert!(harness.live(wire(31)).is_empty());
}

#[test]
fn a_load_for_a_replaced_window_is_dropped() {
    let mut evicted = Harness::viewing(LOADS);
    evicted.live(wire(10));
    let stale_ticket = evicted.begin(LoadKind::Older).unwrap();
    evicted.view(2);
    evicted.view(3);
    evicted.view(CH);

    let mut jumped = Harness::viewing(LOADS);
    jumped.live(wire(10));
    let old_ticket = jumped.begin(LoadKind::Older).unwrap();
    let around = jumped.begin(LoadKind::Around(Snowflake::new(50))).unwrap();
    jumped.finish(around, &[49, 50, 51], 3);

    let mut deleted = Harness::viewing(LOADS);
    deleted.live(wire(10));
    let gone_ticket = deleted.begin(LoadKind::Older).unwrap();
    deleted.windows.drop_channel(channel(CH));

    assert!(evicted.finish(stale_ticket, &[7, 8, 9], 3).is_empty());
    assert!(evicted.ids().is_empty());
    assert!(jumped.finish(old_ticket, &[7, 8, 9], 3).is_empty());
    assert_eq!(jumped.ids(), [49, 50, 51]);
    assert!(deleted.finish(gone_ticket, &[7, 8, 9], 3).is_empty());
    assert!(deleted.windows.snapshot(channel(CH)).is_none());
}

#[test]
fn around_replaces_the_window() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));

    let ticket = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();
    let events = harness.finish(ticket, &[4, 5, 6], 3);

    assert_eq!(ticket.cursor, Cursor::Around(Snowflake::new(5)));
    assert_eq!(events, ["Cleared(1)", "Loaded(4..6)"]);
    assert_eq!(harness.ids(), [4, 5, 6]);
    assert!(!harness.window().latest);
}

#[test]
fn an_around_page_a_newer_latest_load_overtook_changes_nothing() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();
    let latest = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(latest, &[10, 11], 3);

    let (outcome, events) = harness.finish_with_outcome(around, &[4, 5, 6], 3);

    assert_eq!(outcome, PageOutcome::Overtaken);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [10, 11]);
    assert!(harness.window().latest);
    assert_eq!(harness.loading(), 0);
    assert_eq!(harness.live(wire(12)), ["Inserted(12)"]);
}

#[test]
fn an_around_page_superseded_while_it_loaded_changes_nothing() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();

    harness.supersede();
    let (outcome, events) = harness.finish_with_outcome(around, &[4, 5, 6], 3);

    assert_eq!(outcome, PageOutcome::Overtaken);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [10]);
    assert!(harness.window().latest);
    assert_eq!(harness.loading(), 0);
}

// Loads that continue the window don't place it.
#[test]
fn the_newest_around_page_applies() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();
    let older = harness.begin(LoadKind::Older).unwrap();

    let (outcome, events) = harness.finish_with_outcome(around, &[4, 5, 6], 3);

    assert_eq!(outcome, PageOutcome::Applied);
    assert_eq!(events, ["Cleared(1)", "Loaded(4..6)"]);
    assert_eq!(harness.ids(), [4, 5, 6]);
    assert_eq!(
        harness.finish_with_outcome(older, &[7, 8, 9], 3).0,
        PageOutcome::Outdated
    );
}

#[test]
fn of_two_around_loads_the_older_page_is_dropped() {
    let mut first_lands = Harness::viewing(LOADS);
    first_lands.live(wire(10));
    let older = first_lands
        .begin(LoadKind::Around(Snowflake::new(5)))
        .unwrap();
    let newer = first_lands
        .begin(LoadKind::Around(Snowflake::new(7)))
        .unwrap();
    assert_eq!(
        first_lands.finish_with_outcome(older, &[4, 5, 6], 3),
        (PageOutcome::Overtaken, Vec::new())
    );
    assert_eq!(first_lands.ids(), [10]);
    assert_eq!(
        first_lands.finish_with_outcome(newer, &[6, 7, 8], 3).0,
        PageOutcome::Applied
    );
    assert_eq!(first_lands.ids(), [6, 7, 8]);

    let mut newer_lands = Harness::viewing(LOADS);
    newer_lands.live(wire(10));
    let older = newer_lands
        .begin(LoadKind::Around(Snowflake::new(5)))
        .unwrap();
    let newer = newer_lands
        .begin(LoadKind::Around(Snowflake::new(7)))
        .unwrap();
    assert_eq!(
        newer_lands.finish_with_outcome(newer, &[6, 7, 8], 3).0,
        PageOutcome::Applied
    );
    assert_eq!(
        newer_lands.finish_with_outcome(older, &[4, 5, 6], 3),
        (PageOutcome::Outdated, Vec::new())
    );
    assert_eq!(newer_lands.ids(), [6, 7, 8]);
}

// The jump to the present, then a click on the unread bar: the channel's requests run in order,
// so the latest page lands first.
#[test]
fn a_latest_page_a_newer_around_load_overtook_leaves_the_window_to_it() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let latest = harness.begin(LoadKind::Latest).unwrap();
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();

    let (outcome, events) = harness.finish_with_outcome(latest, &[30, 31, 32], 3);

    assert_eq!(outcome, PageOutcome::Overtaken);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [19, 20, 21]);
    assert_eq!(harness.loading(), 1);
    assert_eq!(
        harness.finish_with_outcome(around, &[4, 5, 6], 3).0,
        PageOutcome::Applied
    );
    assert_eq!(harness.ids(), [4, 5, 6]);
}

// A send from older messages supersedes the jump, so the latest page still takes the window.
#[test]
fn a_latest_page_still_applies_once_a_supersede_followed_the_around_load() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let latest = harness.begin(LoadKind::Latest).unwrap();
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();
    harness.supersede();

    assert_eq!(
        harness.finish_with_outcome(latest, &[30, 31, 32], 3).0,
        PageOutcome::Applied
    );
    assert_eq!(harness.ids(), [30, 31, 32]);
    assert!(harness.window().latest);
    assert_ne!(
        harness.finish_with_outcome(around, &[4, 5, 6], 3).0,
        PageOutcome::Applied
    );
    assert_eq!(harness.ids(), [30, 31, 32]);
}

// Should the around load then fail, live messages aren't held back for a refresh that never comes.
#[test]
fn an_overtaken_latest_page_leaves_a_stale_window_detached() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.windows.mark_stale(&mut Vec::new());
    let latest = harness.begin(LoadKind::Latest).unwrap();
    let around = harness.begin(LoadKind::Around(Snowflake::new(5))).unwrap();

    let (outcome, events) = harness.finish_with_outcome(latest, &[30, 31, 32], 3);
    harness.windows.abort_load(around, &mut Vec::new());

    assert_eq!(outcome, PageOutcome::Overtaken);
    assert_eq!(events, ["Stale(1)"]);
    assert!(!harness.window().latest);
    harness.live(wire(40));
    assert!(harness.windows.held(channel(CH)).is_empty());
}

// A click on the bar, then Escape before the load for the click began on Akari's runtime.
#[test]
fn an_around_load_superseded_before_it_began_is_dropped() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    let clicked = harness.next_placing();
    harness.supersede();

    let around = harness
        .begin_placed(LoadKind::Around(Snowflake::new(5)), clicked)
        .unwrap();
    let (outcome, events) = harness.finish_with_outcome(around, &[4, 5, 6], 3);

    assert_eq!(outcome, PageOutcome::Overtaken);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [10]);
}

// The order holds across a replaced window: a supersede before the replace still counts.
#[test]
fn a_supersede_outlasts_the_window_it_was_made_for() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let clicked = harness.next_placing();
    harness.supersede();
    let latest = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(latest, &[30, 31, 32], 3);

    let around = harness
        .begin_placed(LoadKind::Around(Snowflake::new(5)), clicked)
        .unwrap();

    assert_eq!(
        harness.finish_with_outcome(around, &[4, 5, 6], 3).0,
        PageOutcome::Overtaken
    );
    assert_eq!(harness.ids(), [30, 31, 32]);
}

#[test]
fn aborting_a_load_stops_holding() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);

    let ticket = harness.begin(LoadKind::Newer).unwrap();
    harness.windows.abort_load(ticket, &mut Vec::new());
    harness.live(wire(30));

    assert!(harness.windows.held(channel(CH)).is_empty());
}

#[test]
fn loads_with_nothing_to_do_are_skipped() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));

    assert!(harness.begin(LoadKind::Newer).is_none());
    assert!(harness.begin(LoadKind::Refresh).is_none());
    let mut unviewed = Harness::new(LOADS);
    assert!(unviewed.begin(LoadKind::Older).is_none());
}

fn pending(id: u64, content: &str) -> Arc<Message> {
    let mut message = (*stored(id)).clone();
    message.content = content.into();
    message.delivery = Delivery::Pending;
    Arc::new(message)
}

fn echo(id: u64, nonce: u64) -> model::Message {
    let mut message = wire(id);
    message.nonce = Some(model::Nonce::Text(nonce.to_string()));
    message
}

impl Harness {
    fn queue(&mut self, message: Arc<Message>) -> Vec<String> {
        let mut events = Vec::new();
        self.windows.queue(channel(CH), message, None, &mut events);
        describe(&events)
    }

    fn confirm(&mut self, pending_id: u64, message: model::Message) -> Vec<String> {
        let mut events = Vec::new();
        self.windows.confirm(
            channel(CH),
            Snowflake::new(pending_id),
            message.into(),
            &self.users,
            &mut events,
        );
        describe(&events)
    }

    fn outbox(&self) -> Vec<(u64, Delivery)> {
        self.window()
            .pending
            .iter()
            .map(|message| (message.id.get(), message.delivery))
            .collect()
    }
}

#[test]
fn queued_messages_wait_in_the_outbox() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));

    let events = harness.queue(pending(500, "hi"));

    assert_eq!(events, ["Inserted(500)"]);
    assert_eq!(harness.ids(), [10]);
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn an_echo_replaces_its_pending_message() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));

    let events = harness.live(echo(20, 500));
    let response = harness.confirm(500, echo(20, 500));

    assert_eq!(events, ["Replaced(500 -> 20)"]);
    assert!(response.is_empty(), "{response:?}");
    assert_eq!(harness.ids(), [20]);
    assert!(harness.outbox().is_empty());
}

// A copy the window already shows, from a page or a create without its nonce, is only replaced.
#[test]
fn an_echo_of_a_shown_message_replaces_its_pending_one_without_an_update() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.live(wire(20));
    let mut echoed = echo(20, 500);
    echoed.content = "hi".to_owned();

    let events = harness.live(echoed);

    assert_eq!(events, ["Replaced(500 -> 20)"]);
    assert_eq!(harness.ids(), [20]);
    assert_eq!(harness.content(20), "hi");
    assert!(harness.outbox().is_empty());
}

// The POST's answer can come after the gateway's echo, with a copy older than what came since.
#[test]
fn a_late_response_keeps_the_reactions_the_message_got_since_its_echo() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.live(echo(20, 500));
    let thumbs = ReactionChange::Add {
        emoji: crate::state::ReactionEmoji {
            id: None,
            name: Some("👍".into()),
            animated: false,
        },
        burst: false,
        mine: false,
        only_once: false,
    };
    let reacted =
        harness
            .windows
            .react(channel(CH), Snowflake::new(20), &[thumbs], &mut Vec::new());
    assert!(reacted);

    let response = harness.confirm(500, echo(20, 500));

    assert!(response.is_empty(), "{response:?}");
    let counts: Vec<u32> = harness.window().messages[0]
        .reactions()
        .iter()
        .map(|reaction| reaction.normal)
        .collect();
    assert_eq!(counts, [1]);
}

// The user's click puts their reaction on the message before any dispatch.
fn my_thumbs() -> ReactionChange {
    ReactionChange::Add {
        emoji: crate::state::ReactionEmoji {
            id: None,
            name: Some("👍".into()),
            animated: false,
        },
        burst: false,
        mine: true,
        only_once: false,
    }
}

fn normal_counts(message: &Message) -> Vec<(u32, bool)> {
    message
        .reactions()
        .iter()
        .map(|reaction| (reaction.normal, reaction.me))
        .collect()
}

#[test]
fn a_late_echo_keeps_the_reactions_the_message_got_since_its_response() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.confirm(500, echo(20, 500));
    let reacted = harness.windows.react(
        channel(CH),
        Snowflake::new(20),
        &[my_thumbs()],
        &mut Vec::new(),
    );
    assert!(reacted);

    let late_echo = harness.live(echo(20, 500));

    assert!(late_echo.is_empty(), "{late_echo:?}");
    assert_eq!(normal_counts(&harness.window().messages[0]), [(1, true)]);
}

// Beside a stale window the response is held back, and the echo finds that copy.
#[test]
fn a_late_echo_keeps_the_reactions_a_held_message_got_since_its_response() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.windows.mark_stale(&mut Vec::new());
    harness.confirm(500, echo(20, 500));
    harness.windows.react(
        channel(CH),
        Snowflake::new(20),
        &[my_thumbs()],
        &mut Vec::new(),
    );

    harness.live(echo(20, 500));

    let held = harness.windows.held(channel(CH));
    assert_eq!(held.len(), 1);
    assert_eq!(normal_counts(&held[0]), [(1, true)]);
}

#[test]
fn a_late_response_never_brings_back_a_message_deleted_since_its_echo() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.live(echo(20, 500));
    harness.delete(20);

    let response = harness.confirm(500, echo(20, 500));

    assert!(response.is_empty(), "{response:?}");
    assert!(harness.ids().is_empty());
}

#[test]
fn a_response_replaces_its_pending_message_and_the_echo_changes_nothing() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));

    let response = harness.confirm(500, echo(20, 500));
    let late_echo = harness.live(echo(20, 500));

    assert_eq!(response, ["Replaced(500 -> 20)"]);
    assert!(late_echo.is_empty(), "{late_echo:?}");
    assert_eq!(harness.ids(), [20]);
}

// A send from a window away from the present jumps there while it is delivered.
fn sending_detached() -> (Harness, LoadTicket) {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    harness.queue(pending(500, "hi"));
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    (harness, ticket)
}

#[test]
fn a_sent_message_stays_whichever_of_its_answer_and_the_jumps_page_comes_first() {
    let (mut page_first, ticket) = sending_detached();
    page_first.finish(ticket, &[28, 31], 3);
    let answer = page_first.confirm(500, echo(30, 500));

    let (mut answer_first, ticket) = sending_detached();
    let held = answer_first.confirm(500, echo(30, 500));
    let page = answer_first.finish(ticket, &[28, 31], 3);

    assert_eq!(answer, ["Replaced(500 -> 30)"]);
    assert_eq!(page_first.ids(), [28, 30, 31]);
    assert_eq!(held, ["Replaced(500 -> 30)"]);
    assert_eq!(page, ["Cleared(1)", "Loaded(28..31)"]);
    assert_eq!(answer_first.ids(), [28, 30, 31]);
    assert!(answer_first.window().latest);
    assert!(answer_first.outbox().is_empty());
}

// Messages 31 to 39 are missing: the next older page would ask before 30 and skip them.
#[test]
fn a_sent_message_older_than_a_full_page_that_lacks_it_is_left_to_older_pages() {
    let (mut harness, ticket) = sending_detached();
    harness.confirm(500, echo(30, 500));

    harness.finish(ticket, &[40, 41, 42], 3);

    assert_eq!(harness.ids(), [40, 41, 42]);
    assert!(!harness.window().oldest);
    assert!(harness.outbox().is_empty());
}

#[test]
fn a_sent_message_older_than_the_whole_channels_page_joins_it() {
    let (mut harness, ticket) = sending_detached();
    harness.confirm(500, echo(30, 500));

    harness.finish(ticket, &[40, 41], 3);

    assert_eq!(harness.ids(), [30, 40, 41]);
}

#[test]
fn a_sent_message_the_jumps_page_has_is_there_once() {
    let (mut harness, ticket) = sending_detached();
    harness.confirm(500, echo(30, 500));

    let events = harness.finish(ticket, &[28, 30, 31], 5);

    assert_eq!(events, ["Cleared(1)", "Loaded(28..31)"]);
    assert_eq!(harness.ids(), [28, 30, 31]);
}

#[test]
fn a_sent_message_deleted_before_the_jumps_page_stays_deleted() {
    let (mut harness, ticket) = sending_detached();
    harness.confirm(500, echo(30, 500));
    harness.delete(30);

    harness.finish(ticket, &[28, 31], 3);

    assert_eq!(harness.ids(), [28, 31]);
}

#[test]
fn a_sent_message_from_before_a_reconnect_is_left_to_the_page() {
    let (mut harness, ticket) = sending_detached();
    harness.confirm(500, echo(30, 500));
    harness.windows.mark_stale(&mut Vec::new());

    harness.finish(ticket, &[28, 31], 3);

    assert_eq!(harness.ids(), [28, 31]);
}

#[test]
fn a_sent_message_stays_when_a_refresh_that_lacks_it_has_a_newer_one() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    harness.windows.mark_stale(&mut Vec::new());
    harness.queue(pending(500, "hi"));
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    harness.confirm(500, echo(12, 500));

    let events = harness.finish(ticket, &[11, 13], 2);

    assert_eq!(events, ["Loaded(13..13)", "Loaded(12..12)", "Refreshed(1)"]);
    assert_eq!(harness.ids(), [10, 11, 12, 13]);
    assert!(harness.windows.held(channel(CH)).is_empty());
}

#[test]
fn a_refresh_with_a_sent_message_keeps_the_pages_newer_copy_of_it() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    harness.windows.mark_stale(&mut Vec::new());
    harness.queue(pending(500, "hi"));
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    harness.confirm(500, echo(12, 500));

    let page = vec![wire(11).into(), edited_wire(12).into(), wire(13).into()];
    harness
        .windows
        .finish_load(ticket, page, &no_users(), false, &mut Vec::new());

    assert_eq!(harness.ids(), [10, 11, 12, 13]);
    assert_eq!(&*harness.window().messages[2].content, "edited 12");
}

// The first page shows the sent message while the second load still holds live ones.
#[test]
fn a_sent_message_deleted_between_two_refreshing_pages_stays_deleted() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    harness.windows.mark_stale(&mut Vec::new());
    harness.queue(pending(500, "hi"));
    let first = harness.begin(LoadKind::Latest).unwrap();
    let second = harness.begin(LoadKind::Latest).unwrap();
    harness.confirm(500, echo(12, 500));
    harness.finish(first, &[11, 12, 13], 3);
    assert_eq!(harness.ids(), [10, 11, 12, 13]);

    harness.delete(12);
    harness.finish(second, &[11, 13], 2);

    assert_eq!(harness.ids(), [10, 11, 13]);
}

// A retry Discord answered with the message its lost first try made, from before the window.
#[test]
fn a_sent_message_older_than_the_refreshed_window_is_left_to_older_pages() {
    let mut harness = Harness::viewing(LOADS);
    for id in [20, 21, 22] {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());
    harness.queue(pending(500, "hi"));
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    harness.confirm(500, echo(12, 500));

    harness.finish(ticket, &[21, 22, 23], 3);

    assert_eq!(harness.ids(), [20, 21, 22, 23]);
    assert!(harness.outbox().is_empty());
}

#[test]
fn another_users_held_message_older_than_the_pages_newest_is_left_to_the_page() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.live(wire(30));

    harness.finish(ticket, &[28, 31], 3);

    assert_eq!(harness.ids(), [28, 31]);
}

#[test]
fn a_failed_message_can_be_retried_or_discarded() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness.queue(pending(501, "again"));
    let mut events = Vec::new();

    harness
        .windows
        .fail(channel(CH), Snowflake::new(500), &mut events);
    harness
        .windows
        .fail(channel(CH), Snowflake::new(501), &mut events);
    let retried = harness
        .windows
        .retry(channel(CH), Snowflake::new(500), &mut events);
    let discarded = harness
        .windows
        .discard(channel(CH), Snowflake::new(501), &mut events);

    assert_eq!(
        describe(&events),
        [
            "Updated(500)",
            "Updated(501)",
            "Updated(500)",
            "Deleted(501)"
        ]
    );
    assert_eq!(
        retried.map(|outgoing| outgoing.message.delivery),
        Some(Delivery::Pending)
    );
    assert!(discarded);
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
    let mut none = Vec::new();
    assert!(
        harness
            .windows
            .retry(channel(CH), Snowflake::new(500), &mut none)
            .is_none()
    );
    assert!(
        !harness
            .windows
            .discard(channel(CH), Snowflake::new(500), &mut none)
    );
}

#[test]
fn an_echo_for_a_failed_message_still_replaces_it() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    harness
        .windows
        .fail(channel(CH), Snowflake::new(500), &mut Vec::new());

    let events = harness.live(echo(20, 500));

    assert_eq!(events, ["Replaced(500 -> 20)"]);
    assert!(harness.outbox().is_empty());
}

#[test]
fn trimming_never_drops_pending_messages() {
    let mut harness = Harness::viewing(LIMITS);
    for id in 10..13 {
        harness.live(wire(id));
    }
    harness.queue(pending(500, "hi"));

    harness.batch(&[stored(7), stored(8)], End::Older, false);
    harness.live(wire(13));

    assert!(!harness.window().latest);
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn a_detached_window_drops_the_confirmed_message_but_reports_the_replacement() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    harness.queue(pending(500, "hi"));

    let events = harness.live(echo(40, 500));

    assert_eq!(events, ["Replaced(500 -> 40)"]);
    assert_eq!(harness.ids(), [19, 20, 21]);
    assert!(harness.outbox().is_empty());
}

#[test]
fn reconcile_keeps_the_outbox() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.queue(pending(500, "hi"));
    harness.windows.mark_stale(&mut Vec::new());

    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    harness.finish(ticket, &[11], 5);

    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn a_jump_keeps_the_outbox() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    harness.queue(pending(500, "hi"));

    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(ticket, &[30, 31], 5);

    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn a_window_with_pending_messages_isnt_evicted() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));

    harness.view(2);
    let events = harness.view(3);

    assert_eq!(events, ["Cleared(2)"]);
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn an_older_page_whose_end_was_trimmed_meanwhile_is_dropped() {
    let mut harness = Harness::viewing(LOADS);
    for id in 10..15 {
        harness.live(wire(id));
    }
    let ticket = harness.begin(LoadKind::Older).unwrap();
    harness.live(wire(15));

    let events = harness.finish(ticket, &[7, 8, 9], 3);

    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [11, 12, 13, 14, 15]);
}

#[test]
fn a_newer_page_whose_end_was_trimmed_meanwhile_is_dropped() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let newer = harness.begin(LoadKind::Newer).unwrap();
    let older = harness.begin(LoadKind::Older).unwrap();
    harness.finish(older, &[16, 17, 18], 3);

    let events = harness.finish(newer, &[22, 23], 3);
    harness.live(wire(30));

    assert!(events.is_empty(), "{events:?}");
    assert_eq!(harness.ids(), [16, 17, 18, 19, 20]);
    assert!(!harness.window().latest);
    assert!(harness.windows.held(channel(CH)).is_empty());
}

#[test]
fn a_refresh_that_finishes_after_the_window_was_refreshed_changes_nothing() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.live(wire(11));
    harness.windows.mark_stale(&mut Vec::new());
    let refresh = harness.begin(LoadKind::Refresh).unwrap();
    let latest = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(latest, &[10, 11, 12], 3);

    let events = harness.finish(refresh, &[10, 11, 12], 3);

    assert!(events.is_empty(), "{events:?}");
    let window = harness.window();
    assert!(window.latest && !window.stale);
    assert_eq!(harness.live(wire(13)), ["Inserted(13)"]);
}

#[test]
fn a_newer_load_that_reaches_the_present_ends_staleness() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Newer).unwrap();

    harness.finish(ticket, &[22], 3);

    let window = harness.window();
    assert!(window.latest && !window.stale);
    assert_eq!(harness.live(wire(30)), ["Inserted(30)"]);
}

#[test]
fn a_stale_window_at_the_present_waits_for_its_refresh_instead_of_newer() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.windows.mark_stale(&mut Vec::new());

    assert!(harness.begin(LoadKind::Newer).is_none());
}

#[test]
fn a_failed_refresh_detaches_the_window() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    harness.live(wire(11));

    harness.windows.abort_load(ticket, &mut Vec::new());

    let window = harness.window();
    assert!(window.stale && !window.latest);
    assert!(harness.windows.held(channel(CH)).is_empty());
    assert!(harness.windows.stale_channels().is_empty());
}

#[test]
fn refreshing_an_empty_stale_window_fills_it() {
    let mut harness = Harness::viewing(LOADS);
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Refresh).unwrap();

    let events = harness.finish(ticket, &[10, 11], 3);

    assert_eq!(events, ["Loaded(10..11)", "Refreshed(1)"]);
    let window = harness.window();
    assert!(window.latest && !window.stale && window.oldest);
}

#[test]
fn an_empty_refresh_page_keeps_the_window_live() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Refresh).unwrap();

    let events = harness.finish(ticket, &[], 3);

    assert_eq!(events, ["Refreshed(1)"]);
    assert_eq!(harness.ids(), [10]);
    let window = harness.window();
    assert!(window.latest && !window.stale);
    assert_eq!(harness.live(wire(12)), ["Inserted(12)"]);
}

#[test]
fn a_failed_load_leaves_held_messages_to_the_one_still_running() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let newer = harness.begin(LoadKind::Newer).unwrap();
    let latest = harness.begin(LoadKind::Latest).unwrap();

    harness.windows.abort_load(newer, &mut Vec::new());
    harness.live(wire(40));
    harness.finish(latest, &[30, 31], 3);

    assert_eq!(harness.ids(), [30, 31, 40]);
    assert!(harness.window().latest);
}

impl Harness {
    fn content(&self, id: u64) -> String {
        self.windows
            .message(channel(CH), Snowflake::new(id))
            .unwrap()
            .content
            .to_string()
    }
}

fn edited_at(id: u64, content: &str, unix_millis: i64) -> MessageUpdate {
    let mut update = update(id, content);
    update.edited_timestamp = Some(Some(Timestamp::from_unix_millis(unix_millis)));
    update
}

#[test]
fn a_delete_during_a_load_stays_deleted() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.delete(12);

    let events = harness.finish(ticket, &[10, 11, 12], 3);

    assert_eq!(events, ["Loaded(10..11)"]);
    assert_eq!(harness.ids(), [10, 11]);
}

#[test]
fn a_delete_during_a_refresh_isnt_brought_back() {
    let mut harness = Harness::viewing(LOADS);
    for id in [10, 11, 12] {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    assert_eq!(harness.delete(12), ["Deleted(12)"]);

    let events = harness.finish(ticket, &[10, 11, 12], 3);

    // Nothing changed but the window's state.
    assert_eq!(events, ["Refreshed(1)"]);
    assert_eq!(harness.ids(), [10, 11]);
}

#[test]
fn an_edit_during_a_load_is_applied_to_the_page() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.update(update(11, "edited while loading"));

    harness.finish(ticket, &[10, 11, 12], 3);

    assert_eq!(harness.content(11), "edited while loading");
}

#[test]
fn an_edit_older_than_the_page_doesnt_revert_it() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.update(edited_at(11, "first edit", 1_700_000_000_000));
    let mut newer = wire(11);
    newer.content = "second edit".to_owned();
    newer.edited_timestamp = Some(Timestamp::from_unix_millis(1_700_000_060_000));

    harness.edited_finish(ticket, vec![wire(10), newer], 3);

    assert_eq!(harness.content(11), "second edit");
}

#[test]
fn edits_during_one_load_arent_replayed_onto_the_next() {
    let mut harness = Harness::viewing(LOADS);
    let first = harness.begin(LoadKind::Latest).unwrap();
    harness.delete(12);
    harness.finish(first, &[10, 11], 3);

    let older = harness.begin(LoadKind::Older).unwrap();
    harness.finish(older, &[7, 8, 9], 3);
    let ticket = harness.begin(LoadKind::Around(Snowflake::new(12))).unwrap();
    harness.finish(ticket, &[11, 12, 13], 3);

    assert_eq!(harness.ids(), [11, 12, 13]);
}

#[test]
fn another_users_message_with_our_nonce_doesnt_replace_ours() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "hi"));
    let mut theirs = wire_by(20, author(8));
    theirs.nonce = Some(model::Nonce::Text("500".to_owned()));

    let events = harness.live(theirs);

    assert_eq!(events, ["Inserted(20)"]);
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn a_dropped_channel_keeps_its_unsent_messages() {
    let mut harness = Harness::viewing(LIMITS);
    harness.live(wire(10));
    harness.queue(pending(500, "failed"));
    harness
        .windows
        .fail(channel(CH), Snowflake::new(500), &mut Vec::new());
    harness.queue(pending(501, "in flight"));

    harness.windows.drop_channel(channel(CH));
    let confirmed = harness.confirm(501, echo(21, 501));

    let window = harness.window();
    assert!(window.messages.is_empty() && !window.latest);
    assert_eq!(confirmed, ["Replaced(501 -> 21)"]);
    assert_eq!(harness.outbox(), [(500, Delivery::Failed)]);
    assert!(
        harness
            .windows
            .retry(channel(CH), Snowflake::new(500), &mut Vec::new())
            .is_some()
    );
}

#[test]
fn the_viewed_channel_keeps_its_window_when_every_other_holds_unsent_messages() {
    let mut harness = Harness::viewing(LIMITS);
    harness.queue(pending(500, "unsent"));
    harness.view(2);
    let mut events = Vec::new();
    harness
        .windows
        .queue(channel(2), pending(501, "unsent"), None, &mut events);

    let viewed = harness.view(3);
    let queued = harness
        .windows
        .queue(channel(3), pending(502, "hi"), None, &mut events);

    assert!(viewed.is_empty(), "{viewed:?}");
    assert!(queued);
    assert_eq!(
        harness.windows.snapshot(channel(3)).unwrap().pending.len(),
        1
    );
    assert_eq!(harness.outbox(), [(500, Delivery::Pending)]);
}

#[test]
fn only_fresh_windows_at_the_present_are_written() {
    let mut fresh = Harness::viewing(LOADS);
    let ticket = fresh.begin(LoadKind::Latest).unwrap();
    fresh.finish(ticket, &[10, 11, 12, 13, 14], 5);
    fresh.queue(pending(500, "unsent"));

    let taken = fresh.windows.cache_windows(3);

    assert_eq!(taken.len(), 1);
    let (channel_id, cached) = &taken[0];
    assert_eq!(*channel_id, channel(CH));
    let ids: Vec<u64> = cached
        .messages
        .iter()
        .map(|message| message.id.get())
        .collect();
    assert_eq!(ids, [12, 13, 14]);
    assert!(cached.viewed_at > 0);

    let mut stale = Harness::viewing(LOADS);
    stale.live(wire(10));
    stale.windows.mark_stale(&mut Vec::new());
    assert!(stale.windows.cache_windows(3).is_empty());

    let detached = Harness::detached(LOADS, &[19, 20, 21]);
    assert!(detached.windows.cache_windows(3).is_empty());
}

#[test]
fn viewing_again_moves_the_viewed_time() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(ticket, &[1, 2], 5);
    let first = harness.windows.cache_windows(3)[0].1.viewed_at;
    std::thread::sleep(std::time::Duration::from_millis(5));

    harness.view(CH);

    assert!(harness.windows.cache_windows(3)[0].1.viewed_at > first);
}

impl Harness {
    fn fill(&mut self, ticket: LoadTicket, ids: &[u64]) -> Vec<String> {
        let mut events = Vec::new();
        let cached = CachedMessages {
            messages: ids.iter().map(|id| stored(*id)).collect(),
            targets: HashMap::new(),
        };
        self.windows.fill_from_cache(ticket, cached, &mut events);
        describe(&events)
    }
}

#[test]
fn cached_messages_fill_an_empty_loading_window_as_stale() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();

    let filled = harness.fill(ticket, &[1, 2, 3]);

    assert_eq!(filled, ["Loaded(1..3)", "Stale(1)"]);
    let window = harness.window();
    assert!(window.stale && window.latest);
    let held = harness.live(wire(9));
    assert!(held.is_empty(), "{held:?}");

    let landed = harness.finish(ticket, &[2, 3, 4], 3);

    assert_eq!(
        landed,
        [
            "Loaded(4..4)",
            "Loaded(9..9)",
            "Trimmed(2..9)",
            "Refreshed(1)"
        ]
    );
    assert_eq!(harness.ids(), [2, 3, 4, 9]);
    let window = harness.window();
    assert!(!window.stale && window.latest);
}

#[test]
fn cached_messages_after_the_page_change_nothing() {
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(ticket, &[2, 3, 4], 3);

    assert!(harness.fill(ticket, &[1, 2, 3]).is_empty());

    assert_eq!(harness.ids(), [2, 3, 4]);
    assert!(!harness.window().stale);
}

#[test]
fn cached_messages_never_replace_loaded_ones() {
    let mut harness = Harness::viewing(LOADS);
    harness.live(wire(10));
    let ticket = harness.begin(LoadKind::Latest).unwrap();

    assert!(harness.fill(ticket, &[1, 2, 3]).is_empty());

    assert_eq!(harness.ids(), [10]);
}

const DISK: WindowLimits = WindowLimits {
    channels: 2,
    messages: 20,
};

#[test]
fn cached_rows_older_than_the_fresh_page_are_dropped() {
    let mut harness = Harness::viewing(DISK);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.fill(ticket, &[1, 2, 3, 4, 5]);

    let events = harness.finish(ticket, &[3, 4, 5, 6, 7], 5);

    assert_eq!(harness.ids(), [3, 4, 5, 6, 7]);
    assert!(events.contains(&"Trimmed(3..7)".to_owned()), "{events:?}");
    let window = harness.window();
    assert!(window.latest && !window.stale && !window.oldest);
}

#[test]
fn older_load_before_refresh_keeps_from_disk_until_reconcile() {
    let mut harness = Harness::viewing(DISK);
    let latest = harness.begin(LoadKind::Latest).unwrap();
    harness.fill(latest, &[2, 3, 4, 5]);

    let older = harness.begin(LoadKind::Older).unwrap();
    harness.finish(older, &[1], 5);

    let events = harness.finish(latest, &[3, 4, 5, 6, 7], 5);

    assert_eq!(harness.ids(), [3, 4, 5, 6, 7]);
    assert!(events.contains(&"Trimmed(3..7)".to_owned()), "{events:?}");
    let window = harness.window();
    assert!(window.latest && !window.stale && !window.oldest);
}

#[test]
fn detached_refresh_on_disk_window_does_not_mark_filled_or_clear_from_disk() {
    let mut harness = Harness::viewing(DISK);
    let latest = harness.begin(LoadKind::Latest).unwrap();
    harness.fill(latest, &[1, 2, 3]);
    let refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.windows.abort_load(latest, &mut Vec::new());

    let events = harness.finish(refresh, &[10, 11, 12], 3);

    assert!(events.contains(&"Stale(1)".to_owned()), "{events:?}");
    let window = harness.window();
    assert!(!window.latest && window.stale);
    assert!(!harness.windows.windows[&channel(CH)].filled);
    assert!(harness.windows.windows[&channel(CH)].from_disk);
    // Subsequent Refresh that still reaches the cached rows drops unchecked pre-range rows.
    let retry = harness.begin(LoadKind::Refresh).unwrap();
    harness.finish(retry, &[2, 3, 4], 3);
    assert_eq!(harness.ids(), [2, 3, 4]);
    assert!(harness.window().latest && !harness.window().stale);
    assert!(harness.windows.windows[&channel(CH)].filled);
    assert!(!harness.windows.windows[&channel(CH)].from_disk);
}

#[test]
fn a_refresh_after_a_new_session_keeps_the_older_rows() {
    let mut harness = Harness::viewing(DISK);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(ticket, &[1, 2, 3, 4, 5], 5);
    harness.windows.mark_stale(&mut Vec::new());

    let refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.finish(refresh, &[3, 4, 5, 6, 7], 5);

    assert_eq!(harness.ids(), [1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn windows_still_loading_or_never_filled_are_not_written() {
    let mut harness = Harness::viewing(LOADS);
    assert!(harness.windows.cache_windows(5).is_empty());

    let ticket = harness.begin(LoadKind::Latest).unwrap();
    harness.live(wire(10));
    assert!(harness.windows.cache_windows(5).is_empty());

    harness.finish(ticket, &[8, 9], 5);
    let taken = harness.windows.cache_windows(5);
    let ids: Vec<u64> = taken[0]
        .1
        .messages
        .iter()
        .map(|message| message.id.get())
        .collect();
    assert_eq!(ids, [8, 9, 10]);

    let _older = harness.begin(LoadKind::Older).unwrap();
    assert!(harness.windows.cache_windows(5).is_empty());
}

// More live messages than the limit arrive during the load, so the oldest held ones are dropped;
// a delete then leaves fewer held messages than the limit, which the trim alone doesn't cover.
#[test]
fn held_messages_past_the_limit_replace_the_rows_after_a_catch_up() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let ticket = harness.begin(LoadKind::Newer).unwrap();
    for id in 30..37 {
        harness.live(wire(id));
    }
    harness.delete(33);

    let events = harness.finish(ticket, &[22, 23], 3);

    assert_eq!(
        events,
        ["Loaded(22..23)", "Loaded(32..36)", "Trimmed(32..36)"]
    );
    assert_eq!(harness.ids(), [32, 34, 35, 36]);
    let window = harness.window();
    assert!(window.latest && !window.oldest);
}

#[test]
fn held_messages_past_the_limit_replace_the_rows_after_a_refresh() {
    let mut harness = Harness::viewing(LOADS);
    for id in 10..13 {
        harness.live(wire(id));
    }
    harness.windows.mark_stale(&mut Vec::new());
    let ticket = harness.begin(LoadKind::Refresh).unwrap();
    for id in 13..20 {
        harness.live(wire(id));
    }
    harness.delete(17);

    let events = harness.finish(ticket, &[11, 12], 2);

    assert_eq!(
        events,
        ["Loaded(15..19)", "Trimmed(15..19)", "Refreshed(1)"]
    );
    assert_eq!(harness.ids(), [15, 16, 18, 19]);
    let window = harness.window();
    assert!(window.latest && !window.oldest && !window.stale);
}

#[test]
fn held_messages_past_the_limit_replace_the_page_after_a_jump_to_the_present() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    for id in 30..37 {
        harness.live(wire(id));
    }
    harness.delete(33);

    let events = harness.finish(ticket, &[28, 29], 3);

    assert_eq!(events, ["Cleared(1)", "Loaded(32..36)"]);
    assert_eq!(harness.ids(), [32, 34, 35, 36]);
    let window = harness.window();
    assert!(window.latest && !window.oldest);
}

#[test]
fn held_messages_past_the_limit_that_were_all_deleted_clear_the_rows() {
    let mut harness = Harness::detached(LOADS, &[19, 20, 21]);
    let ticket = harness.begin(LoadKind::Newer).unwrap();
    for id in 30..37 {
        harness.live(wire(id));
    }
    for id in 32..37 {
        harness.delete(id);
    }

    let events = harness.finish(ticket, &[22, 23], 3);

    assert_eq!(events, ["Loaded(22..23)", "Cleared(1)"]);
    assert!(harness.ids().is_empty());
    let window = harness.window();
    assert!(window.latest && !window.oldest);
}

#[test]
fn held_messages_dropped_within_the_page_keep_the_rows() {
    let mut harness = Harness::detached(LOADS, &[20, 21]);
    let ticket = harness.begin(LoadKind::Newer).unwrap();
    for id in 22..28 {
        harness.live(wire(id));
    }
    harness.delete(25);

    harness.finish(ticket, &[22, 23, 24, 26, 27], 10);

    assert_eq!(harness.ids(), [22, 23, 24, 26, 27]);
    assert!(harness.window().latest);
}

#[test]
fn pre_stale_loads_are_outdated_and_leave_window_stale_for_post_ready_refresh() {
    // Latest started before mark_stale must not clear stale or block post-READY Refresh.
    let mut harness = Harness::new(LOADS);
    harness.view(CH);
    let initial = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(initial, &[1, 2, 3], 10);
    let pre_latest = harness.begin(LoadKind::Latest).unwrap();
    harness.windows.mark_stale(&mut Vec::new());
    let post_refresh = harness.begin(LoadKind::Refresh).unwrap();

    let (outcome, events) = harness.finish_with_outcome(pre_latest, &[1, 2, 3], 10);
    assert_eq!(outcome, PageOutcome::Outdated);
    assert!(
        events.is_empty(),
        "pre-READY Latest must not emit Refreshed"
    );
    assert!(harness.window().stale);

    let (outcome, _) = harness.finish_with_outcome(post_refresh, &[1, 2, 3, 4], 10);
    assert_eq!(outcome, PageOutcome::Applied);
    assert!(!harness.window().stale);
    assert_eq!(harness.ids(), [1, 2, 3, 4]);

    // Pre-READY Refresh from an earlier session is Outdated after a second mark_stale.
    let mut harness = Harness::new(LOADS);
    harness.view(CH);
    let initial = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(initial, &[1, 2, 3], 10);
    harness.windows.mark_stale(&mut Vec::new());
    let pre_refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.windows.mark_stale(&mut Vec::new());
    let post_refresh = harness.begin(LoadKind::Refresh).unwrap();

    let (outcome, events) = harness.finish_with_outcome(pre_refresh, &[1, 2, 3], 10);
    assert_eq!(outcome, PageOutcome::Outdated);
    assert!(
        events.is_empty(),
        "pre-READY Refresh must not emit Refreshed"
    );
    assert!(harness.window().stale);

    let (outcome, _) = harness.finish_with_outcome(post_refresh, &[1, 2, 3, 4], 10);
    assert_eq!(outcome, PageOutcome::Applied);
    assert!(!harness.window().stale);
    assert_eq!(harness.ids(), [1, 2, 3, 4]);

    // Detached-window loads (Latest jump, Older, Around, partial Newer) are not refreshed by READY and still apply.
    let mut harness = Harness::detached(LOADS, &[10, 11, 12]);
    let pre_older = harness.begin(LoadKind::Older).unwrap();
    let pre_around = harness.begin(LoadKind::Around(Snowflake::new(11))).unwrap();
    harness.windows.mark_stale(&mut Vec::new());

    assert_eq!(
        harness.finish_with_outcome(pre_older, &[8, 9], 10).0,
        PageOutcome::Applied
    );
    assert_eq!(harness.ids(), [8, 9, 10, 11, 12]);
    assert!(harness.window().stale);
    assert_eq!(
        harness.finish_with_outcome(pre_around, &[10, 11, 12], 10).0,
        PageOutcome::Applied
    );
    assert_eq!(harness.ids(), [10, 11, 12]);

    // Pre-READY Newer that reaches the present must not clear staleness; a partial page still applies.
    let mut harness = Harness::detached(LOADS, &[10, 11, 12]);
    let pre_newer_end = harness.begin(LoadKind::Newer).unwrap();
    let pre_newer_partial = harness.begin(LoadKind::Newer).unwrap();
    harness.windows.mark_stale(&mut Vec::new());
    let (outcome, events) = harness.finish_with_outcome(pre_newer_end, &[13, 14], 10);
    assert_eq!(outcome, PageOutcome::Outdated);
    assert!(events.is_empty(), "{events:?}");
    assert!(harness.window().stale);
    assert!(!harness.window().latest);
    let (outcome, _) = harness.finish_with_outcome(pre_newer_partial, &[13, 14], 2);
    assert_eq!(outcome, PageOutcome::Applied);
    assert!(harness.window().stale);
    assert!(!harness.window().latest);
    assert_eq!(harness.ids(), [10, 11, 12, 13, 14]);
}

#[test]
fn replacing_a_window_preserves_viewed_at_and_stale_epoch() {
    let mut harness = Harness::detached(LOADS, &[10, 11, 12]);
    harness.windows.mark_stale(&mut Vec::new());
    let jump = harness.begin(LoadKind::Latest).unwrap();
    let viewed_at = harness.windows.windows[&channel(CH)].viewed_at;
    let stale_epoch = harness.windows.windows[&channel(CH)].stale_epoch;
    assert!(viewed_at > 0);
    assert!(stale_epoch > 0);

    harness.finish(jump, &[20, 21, 22], 10);

    let window = &harness.windows.windows[&channel(CH)];
    assert_eq!(window.viewed_at, viewed_at);
    assert_eq!(window.stale_epoch, stale_epoch);
    assert_eq!(harness.windows.cache_windows(5)[0].1.viewed_at, viewed_at);
}

#[test]
fn aborting_pre_stale_holding_load_does_not_detach_stale_window() {
    let mut harness = Harness::new(LOADS);
    harness.view(CH);
    let initial = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(initial, &[1, 2, 3], 10);

    harness.windows.mark_stale(&mut Vec::new());
    let pre_refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.windows.mark_stale(&mut Vec::new());
    harness.live(wire(5));

    let mut events = Vec::new();
    harness.windows.abort_load(pre_refresh, &mut events);

    assert!(harness.window().stale);
    assert!(
        harness.window().latest,
        "pre-READY abort must not detach window before post-READY refresh begins"
    );
    assert_eq!(harness.windows.stale_channels(), vec![channel(CH)]);
    let post_refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.finish(post_refresh, &[1, 2, 3, 4], 10);
    assert_eq!(harness.ids(), [1, 2, 3, 4, 5]);
}

#[test]
fn cached_messages_never_overwrite_a_freshly_loaded_empty_window() {
    // Post-READY empty refresh finishes before an earlier Latest load's disk read returns.
    let mut harness = Harness::viewing(LOADS);
    let pre = harness.begin(LoadKind::Latest).unwrap();
    harness.windows.mark_stale(&mut Vec::new());
    let refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.finish(refresh, &[], 50);

    let events = harness.fill(pre, &[1, 2]);

    assert!(events.is_empty(), "{events:?}");
    assert!(harness.ids().is_empty());
    assert!(!harness.window().stale);

    // Same with two concurrent Latest loads where the second finishes empty first.
    let mut harness = Harness::viewing(LOADS);
    let first = harness.begin(LoadKind::Latest).unwrap();
    let second = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(second, &[], 50);

    let events = harness.fill(first, &[1, 2]);

    assert!(events.is_empty(), "{events:?}");
    assert!(harness.ids().is_empty());
    assert!(!harness.window().stale);
}

#[test]
fn stale_updates_never_revert_an_edited_message_in_window_held_or_page_replay() {
    let later = "2026-10-08T12:05:00+00:00";
    let earlier = "2026-10-08T12:01:00+00:00";
    let edited_wire = |id: u64, content: &str, edited_at: &str| -> model::Message {
        serde_json::from_str(
            &json!({
                "id": id.to_string(),
                "channel_id": CH.to_string(),
                "type": 0,
                "content": content,
                "timestamp": "2026-10-08T12:00:00+00:00",
                "edited_timestamp": edited_at,
                "author": author(7),
            })
            .to_string(),
        )
        .unwrap()
    };
    let update_with = |id: u64, content: &str, edited_at: Value| -> MessageUpdate {
        serde_json::from_str(
            &json!({
                "id": id.to_string(),
                "channel_id": CH.to_string(),
                "content": content,
                "edited_timestamp": edited_at,
            })
            .to_string(),
        )
        .unwrap()
    };

    // 1. Page replay must ignore stale unedited (edited_timestamp: null) and older edits.
    let mut harness = Harness::viewing(LOADS);
    let ticket = harness.begin(LoadKind::Latest).unwrap();
    let mut events = Vec::new();
    harness.windows.update(
        &update_with(1, "stale null", Value::Null),
        &no_users(),
        &mut events,
    );
    harness.windows.update(
        &update_with(1, "stale older", earlier.into()),
        &no_users(),
        &mut events,
    );
    harness.windows.finish_load(
        ticket,
        vec![edited_wire(1, "fresh", later).into()],
        &no_users(),
        true,
        &mut events,
    );
    let msg = harness
        .windows
        .message(channel(CH), Snowflake::new(1))
        .unwrap();
    assert_eq!(&*msg.content, "fresh");
    assert!(msg.edited_timestamp.is_some());

    // 2. Live update on visible window row must ignore stale null and older edited_timestamp.
    events.clear();
    assert!(!harness.windows.update(
        &update_with(1, "stale null", Value::Null),
        &no_users(),
        &mut events
    ));
    assert!(!harness.windows.update(
        &update_with(1, "stale older", earlier.into()),
        &no_users(),
        &mut events
    ));
    assert!(events.is_empty(), "{events:?}");
    let msg = harness
        .windows
        .message(channel(CH), Snowflake::new(1))
        .unwrap();
    assert_eq!(&*msg.content, "fresh");
    assert!(msg.edited_timestamp.is_some());

    // 3. Live update on held row must also ignore stale null and older edited_timestamp.
    harness.windows.mark_stale(&mut Vec::new());
    let refresh = harness.begin(LoadKind::Refresh).unwrap();
    harness.live(edited_wire(2, "held fresh", later));
    harness.windows.update(
        &update_with(2, "held null", Value::Null),
        &no_users(),
        &mut events,
    );
    harness.windows.update(
        &update_with(2, "held older", earlier.into()),
        &no_users(),
        &mut events,
    );
    harness.windows.finish_load(
        refresh,
        vec![edited_wire(1, "fresh", later).into()],
        &no_users(),
        true,
        &mut events,
    );
    let held = harness
        .windows
        .message(channel(CH), Snowflake::new(2))
        .unwrap();
    assert_eq!(&*held.content, "held fresh");
    assert!(held.edited_timestamp.is_some());
}

#[test]
fn deleting_a_message_in_both_window_and_held_does_not_resurrect_it() {
    let mut harness = Harness::viewing(LOADS);
    let initial = harness.begin(LoadKind::Latest).unwrap();
    harness.finish(initial, &[1, 2], 10);
    harness.windows.mark_stale(&mut Vec::new());

    let held_ids = |h: &Harness| -> Vec<u64> {
        h.windows
            .held(channel(CH))
            .into_iter()
            .map(|m| m.id.get())
            .collect()
    };

    // Two concurrent holding loads: a live message lands in `held`, then the first load
    // brings it into `messages` while the second load keeps `holding > 0`.
    let first = harness.begin(LoadKind::Refresh).unwrap();
    let second = harness.begin(LoadKind::Refresh).unwrap();
    harness.live(wire(3));
    assert_eq!(held_ids(&harness), [3]);

    harness.finish(first, &[1, 2, 3], 10);
    assert_eq!(harness.ids(), [1, 2, 3]);
    assert_eq!(held_ids(&harness), [3]);

    harness.delete(3);
    assert_eq!(harness.ids(), [1, 2]);
    assert!(held_ids(&harness).is_empty());

    // Ending the second holding load must not resurrect the deleted message from `held`.
    harness.windows.abort_load(second, &mut Vec::new());
    assert_eq!(harness.ids(), [1, 2]);
}

#[test]
fn dropping_a_channel_with_pending_outbox_preserves_viewed_at_stale_epoch_and_placing() {
    let mut harness = Harness::viewing(LOADS);
    harness.windows.mark_stale(&mut Vec::new());
    harness.windows.supersede_around(channel(CH), 42);
    let me: model::User = serde_json::from_str(&author(7).to_string()).unwrap();
    let pending = Arc::new(Message::pending(
        Snowflake::new(900),
        channel(CH),
        Arc::new(User::from_wire(me)),
        "unsent".to_owned(),
        0,
    ));
    harness.queue(pending);

    let before = &harness.windows.windows[&channel(CH)];
    let expected_viewed_at = before.viewed_at;
    let expected_stale_epoch = before.stale_epoch;
    let expected_placing = before.placing;
    assert!(expected_viewed_at > 0);
    assert!(expected_stale_epoch > 0);
    assert_eq!(expected_placing, 42);

    harness.windows.drop_channel(channel(CH));
    let after = &harness.windows.windows[&channel(CH)];
    assert_eq!(after.viewed_at, expected_viewed_at);
    assert_eq!(after.stale_epoch, expected_stale_epoch);
    assert_eq!(after.placing, expected_placing);

    // A non-Latest load promoted to Latest without re-viewing keeps a valid cache viewed_at.
    let ticket = harness.begin(LoadKind::Older).unwrap();
    harness.finish(ticket, &[1], 10);
    let cached = harness.windows.cache_windows(10);
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].1.viewed_at, expected_viewed_at);
}

#[test]
fn a_reply_without_the_ping_stays_one_when_its_channel_goes() {
    let mut harness = Harness::viewing(LOADS);
    let target = stored(1);
    let answered = |mention| {
        Some(Answered {
            target: target.id,
            preview: Arc::new(ReplyPreview::of(&target)),
            edited_timestamp: target.edited_timestamp,
            mention,
        })
    };
    let mut events = Vec::new();
    harness.windows.queue(
        channel(CH),
        pending(500, "quiet"),
        answered(false),
        &mut events,
    );
    harness.windows.queue(
        channel(CH),
        pending(501, "loud"),
        answered(true),
        &mut events,
    );

    harness.windows.drop_channel(channel(CH));

    let mention = |id| {
        harness
            .windows
            .pending(channel(CH), Snowflake::new(id))
            .map(|outgoing| outgoing.mention)
    };
    assert_eq!(mention(500), Some(false));
    assert_eq!(mention(501), Some(true));
}

#[test]
fn evicting_oldest_held_messages_prunes_evicted_ids_from_sent() {
    let mut harness = Harness::viewing(WindowLimits {
        channels: 4,
        messages: 4,
    });
    let mut events = Vec::new();
    harness.windows.mark_stale_windows(true, &mut events);
    harness.queue(pending(500, "ours"));

    harness
        .windows
        .live(echo(10, 500).into(), &HashMap::new(), &mut events);
    let window = &harness.windows.windows[&channel(CH)];
    assert!(Window::position(&window.held, Snowflake::new(10)).is_ok());
    assert_eq!(window.sent, vec![Snowflake::new(10)]);

    for id in 11..=14 {
        harness
            .windows
            .live(wire(id).into(), &HashMap::new(), &mut events);
    }

    let window = &harness.windows.windows[&channel(CH)];
    assert_eq!(window.held.len(), 4);
    assert!(Window::position(&window.held, Snowflake::new(10)).is_err());
    assert!(
        window.sent.is_empty(),
        "evicted held message ID must be removed from window.sent"
    );
}
