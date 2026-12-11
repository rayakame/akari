use super::*;
use crate::model::iso;
use crate::state::windows::{PinsAsk, PinsLoad};
use crate::state::{PinsPage, PinsState, ReplyTarget};

// Pin times, a minute apart: `at(5)` is newer than `at(4)`.
const START: i64 = 1_790_000_000_000;

fn at(minute: i64) -> i64 {
    START + minute * 60_000
}

fn id<M>(value: u64) -> Snowflake<M> {
    Snowflake::new(value)
}

fn pinned(message_id: u64, channel: u64) -> Value {
    let mut message = message(message_id, channel);
    message["pinned"] = true.into();
    message
}

fn pin(message_id: u64, minute: i64) -> Value {
    json!({"pinned_at": iso(at(minute)), "message": pinned(message_id, GENERAL)})
}

// As the REST answer is read, which borrows its lists.
fn wire(page: &Value) -> model::MessagePins {
    serde_json::from_str(&page.to_string()).unwrap()
}

fn changed(channel: u64) -> String {
    format!("PinsChanged({channel})")
}

fn begin(state: &mut State, load: PinsLoad) -> (Option<PinsAsk>, Vec<String>) {
    let mut events = Vec::new();
    let ask = state.begin_pins(id(GENERAL), load, &mut events);
    (ask, events.iter().map(describe).collect())
}

fn finish(state: &mut State, ask: PinsAsk, pins: &[Value], more: bool) -> Vec<String> {
    let page = wire(&json!({"items": pins, "has_more": more}));
    let mut events = Vec::new();
    state.finish_pins(ask, page, &mut events);
    events.iter().map(describe).collect()
}

fn load(state: &mut State, load: PinsLoad, pins: &[Value], more: bool) -> Vec<String> {
    let (ask, mut events) = begin(state, load);
    let ask = ask.expect("nothing asked");
    events.extend(finish(state, ask, pins, more));
    events
}

fn page(state: &State) -> PinsPage {
    state.pins(id(GENERAL))
}

fn listed(state: &State) -> Vec<u64> {
    page(state)
        .items
        .iter()
        .map(|item| item.message.id.get())
        .collect()
}

fn text_of(state: &State, message_id: u64) -> String {
    page(state)
        .items
        .iter()
        .find(|item| item.message.id.get() == message_id)
        .map_or_else(
            || "(not pinned)".to_owned(),
            |item| item.message.content.to_string(),
        )
}

fn last_pin(state: &mut State, minute: i64) -> Vec<String> {
    apply(
        state,
        "CHANNEL_PINS_UPDATE",
        json!({
            "channel_id": GENERAL.to_string(), "guild_id": G1.to_string(),
            "last_pin_timestamp": iso(at(minute)),
        }),
    )
}

fn update(state: &mut State, message_id: u64, fields: Value) -> Vec<String> {
    let mut update = json!({"id": message_id.to_string(), "channel_id": GENERAL.to_string()});
    for (key, value) in fields.as_object().unwrap() {
        update[key] = value.clone();
    }
    apply(state, "MESSAGE_UPDATE", update)
}

fn whole(state: &mut State, message_id: u64, pinned: bool, text: &str) -> Vec<String> {
    let mut update = message(message_id, GENERAL);
    update["pinned"] = pinned.into();
    update["content"] = text.into();
    apply(state, "MESSAGE_UPDATE", update)
}

fn react(state: &mut State, message_id: u64) -> Vec<String> {
    apply(
        state,
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": message_id.to_string(),
            "guild_id": G1.to_string(), "user_id": MIRA.to_string(),
            "emoji": {"id": null, "name": "🔥"}, "type": 0,
        }),
    )
}

fn fires(state: &State, message_id: u64) -> u32 {
    page(state)
        .items
        .iter()
        .find(|item| item.message.id.get() == message_id)
        .and_then(|item| item.message.reactions.clone())
        .and_then(|reactions| reactions.first().map(|reaction| reaction.normal))
        .unwrap_or(0)
}

// Pins 3, 2 and 1, pinned in that order at minutes 3, 2 and 1; Discord has more.
fn three_pins() -> State {
    let mut state = ready_state();
    load(
        &mut state,
        PinsLoad::First,
        &[pin(3, 3), pin(2, 2), pin(1, 1)],
        true,
    );
    state
}

#[test]
fn a_channel_whose_pins_were_never_asked_for_has_none_loaded() {
    let state = ready_state();

    assert_eq!(
        page(&state),
        PinsPage {
            items: Vec::new(),
            has_more: false,
            state: PinsState::NotLoaded,
        }
    );
}

#[test]
fn the_first_page_lists_the_pins_in_discords_order_and_says_whether_more_come() {
    let mut state = ready_state();

    let (ask, began) = begin(&mut state, PinsLoad::First);
    let ask = ask.unwrap();
    assert_eq!(ask.before, None);
    assert_eq!(began, [changed(GENERAL)]);
    assert_eq!(page(&state).state, PinsState::Loading);

    let landed = finish(&mut state, ask, &[pin(3, 3), pin(2, 2)], true);

    assert_eq!(landed, [changed(GENERAL)]);
    let page = page(&state);
    assert_eq!(page.state, PinsState::Loaded);
    assert!(page.has_more);
    assert_eq!(listed(&state), [3, 2]);
    assert_eq!(page.items[0].pinned_at.unix_millis(), at(3));
    assert!(page.items[0].message.pinned);
}

#[test]
fn a_failed_first_load_is_told_apart_from_an_empty_list() {
    let mut empty = ready_state();
    load(&mut empty, PinsLoad::First, &[], false);
    let mut failed = ready_state();
    let (ask, _) = begin(&mut failed, PinsLoad::First);
    let mut events = Vec::new();
    failed.fail_pins(ask.unwrap(), &mut events);

    assert_eq!(page(&empty).state, PinsState::Loaded);
    assert!(page(&empty).items.is_empty() && !page(&empty).has_more);
    assert_eq!(page(&failed).state, PinsState::Failed);
    assert!(page(&failed).items.is_empty());
    assert_eq!(
        events.iter().map(describe).collect::<Vec<_>>(),
        [changed(GENERAL)]
    );
}

#[test]
fn the_next_page_asks_before_the_last_pins_time_and_follows_it() {
    let mut state = three_pins();

    let (ask, _) = begin(&mut state, PinsLoad::More);
    let ask = ask.unwrap();
    assert_eq!(ask.before.map(Timestamp::unix_millis), Some(at(1)));
    finish(&mut state, ask, &[pin(9, 0)], false);

    assert_eq!(listed(&state), [3, 2, 1, 9]);
    assert!(!page(&state).has_more);
    assert_eq!(page(&state).state, PinsState::Loaded);
    assert!(
        begin(&mut state, PinsLoad::More).0.is_none(),
        "the last page"
    );
}

#[test]
fn nothing_is_asked_while_a_page_loads_or_once_the_list_is_current() {
    let mut state = ready_state();
    assert!(begin(&mut state, PinsLoad::More).0.is_none(), "no list yet");
    assert_eq!(page(&state), PinsPage::default());
    let (first, _) = begin(&mut state, PinsLoad::First);
    assert!(first.is_some());

    assert!(begin(&mut state, PinsLoad::First).0.is_none());
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
    finish(&mut state, first.unwrap(), &[pin(3, 3)], true);
    assert!(begin(&mut state, PinsLoad::First).0.is_none(), "current");
    let unknown = state.begin_pins(id(999), PinsLoad::First, &mut Vec::new());
    assert!(unknown.is_none(), "a channel the store doesn't have");
}

#[test]
fn a_first_page_that_failed_is_asked_again_and_a_later_one_by_more() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    state.fail_pins(ask.unwrap(), &mut Vec::new());
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
    let (again, _) = begin(&mut state, PinsLoad::First);
    finish(&mut state, again.unwrap(), &[pin(3, 3)], true);

    let (more, _) = begin(&mut state, PinsLoad::More);
    state.fail_pins(more.unwrap(), &mut Vec::new());

    assert_eq!(page(&state).state, PinsState::Failed);
    assert_eq!(listed(&state), [3], "the loaded ones stay");
    assert!(page(&state).has_more);
    assert!(begin(&mut state, PinsLoad::First).0.is_none());
    assert!(begin(&mut state, PinsLoad::More).0.is_some());
}

#[test]
fn a_page_given_up_before_its_answer_leaves_the_list_as_it_was() {
    let mut state = three_pins();
    let (more, _) = begin(&mut state, PinsLoad::More);
    let mut events = Vec::new();

    state.abandon_pins(more.unwrap(), &mut events);

    assert_eq!(page(&state).state, PinsState::Loaded);
    assert_eq!(listed(&state), [3, 2, 1]);
    assert_eq!(
        events.iter().map(describe).collect::<Vec<_>>(),
        [changed(GENERAL)]
    );
    let mut fresh = ready_state();
    let (first, _) = begin(&mut fresh, PinsLoad::First);
    fresh.abandon_pins(first.unwrap(), &mut Vec::new());
    assert_eq!(page(&fresh).state, PinsState::NotLoaded);
}

#[test]
fn a_pin_the_gateway_never_placed_in_the_list_has_it_asked_again() {
    let mut state = three_pins();
    last_pin(&mut state, 3);
    assert!(begin(&mut state, PinsLoad::First).0.is_none(), "known");

    last_pin(&mut state, 4);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    finish(&mut state, ask.unwrap(), &[pin(4, 4), pin(3, 3)], true);

    assert_eq!(listed(&state), [4, 3, 2, 1]);
    assert!(begin(&mut state, PinsLoad::First).0.is_none());
}

// Discord's newest pin time stays when every pin goes: an empty list has seen it.
#[test]
fn an_empty_list_has_seen_the_channels_last_pin() {
    let mut state = ready_state();
    last_pin(&mut state, 2);

    load(&mut state, PinsLoad::First, &[], false);

    assert!(begin(&mut state, PinsLoad::First).0.is_none());
}

#[test]
fn a_new_session_keeps_the_pins_shown_and_asks_for_them_again() {
    let mut state = three_pins();
    let (late, _) = begin(&mut state, PinsLoad::More);

    let events = apply(&mut state, "READY", ready_value());
    let dropped = finish(&mut state, late.unwrap(), &[pin(9, 0)], false);

    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert_eq!(listed(&state), [3, 2, 1], "shown until the reload");
    assert!(dropped.is_empty(), "asked before the READY: {dropped:?}");
    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

#[test]
fn a_reload_puts_each_page_in_place_of_the_pins_its_times_cover() {
    let mut state = ready_state();
    load(
        &mut state,
        PinsLoad::First,
        &[pin(5, 5), pin(4, 4), pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );
    apply(&mut state, "READY", ready_value());

    load(
        &mut state,
        PinsLoad::First,
        &[pin(6, 6), pin(5, 5), pin(3, 3)],
        true,
    );
    assert_eq!(listed(&state), [6, 5, 3, 2, 1], "4 unpinned meanwhile");
    assert_eq!(page(&state).state, PinsState::Loaded);
    assert!(page(&state).has_more);

    let (more, _) = begin(&mut state, PinsLoad::More);
    let more = more.unwrap();
    assert_eq!(more.before.map(Timestamp::unix_millis), Some(at(3)));
    finish(&mut state, more, &[pin(2, 2)], false);
    assert_eq!(listed(&state), [6, 5, 3, 2], "1 unpinned meanwhile");
    assert!(!page(&state).has_more);
}

#[test]
fn a_page_never_lists_a_pin_twice() {
    let mut state = three_pins();

    load(&mut state, PinsLoad::More, &[pin(1, 1), pin(0, 0)], false);

    assert_eq!(listed(&state), [3, 2, 1, 0]);
}

// Discord said more and sent none: the list can't go on from there.
#[test]
fn an_empty_page_that_says_more_ends_the_list() {
    let mut state = three_pins();

    load(&mut state, PinsLoad::More, &[], true);

    assert!(!page(&state).has_more);
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
}

// Its cursor couldn't move past pins it left out.
#[test]
fn a_page_that_leaves_out_every_pin_ends_the_list() {
    let mut state = three_pins();
    let elsewhere = json!({"pinned_at": iso(at(0)), "message": pinned(9, VOICE)});

    load(&mut state, PinsLoad::More, &[elsewhere], true);

    assert_eq!(listed(&state), [3, 2, 1]);
    assert!(!page(&state).has_more);
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
}

// No pin of this connection is left to go on from.
#[test]
fn more_asks_for_the_first_page_once_every_pin_of_this_connection_went() {
    let mut state = three_pins();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["1", "2", "3"], "channel_id": GENERAL.to_string()}),
    );
    assert!(listed(&state).is_empty() && page(&state).has_more);

    let (more, _) = begin(&mut state, PinsLoad::More);
    let more = more.expect("nothing asked");
    assert_eq!(more.before, None);
    finish(&mut state, more, &[pin(0, 0)], false);

    assert_eq!(listed(&state), [0]);
    assert!(!page(&state).has_more);
}

#[test]
fn a_pin_without_a_time_takes_its_messages() {
    let mut state = ready_state();
    let mut timeless = pin(3, 3);
    timeless["pinned_at"] = Value::Null;

    load(&mut state, PinsLoad::First, &[timeless], false);

    let item = &page(&state).items[0];
    assert_eq!(item.pinned_at, item.message.timestamp);
}

#[test]
fn an_edit_a_reaction_and_an_unpin_reach_a_pinned_message() {
    let mut state = three_pins();

    let edited = update(&mut state, 2, json!({"content": "edited"}));
    let reacted = react(&mut state, 2);
    assert_eq!(text_of(&state, 2), "edited");
    assert_eq!(fires(&state, 2), 1);
    assert_eq!(edited, [changed(GENERAL)]);
    assert_eq!(reacted, [changed(GENERAL)]);

    let unpinned = update(&mut state, 2, json!({"pinned": false}));
    assert_eq!(unpinned, [changed(GENERAL)]);
    assert_eq!(listed(&state), [3, 1]);
    assert!(update(&mut state, 77, json!({"content": "x"})).is_empty());
}

#[test]
fn a_delete_and_a_bulk_delete_take_pins_away() {
    let mut state = three_pins();

    let deleted = apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "3", "channel_id": GENERAL.to_string()}),
    );
    let bulk = apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["1", "77"], "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(listed(&state), [2]);
    assert_eq!(deleted, [changed(GENERAL)]);
    assert_eq!(bulk, [changed(GENERAL)]);
}

#[test]
fn a_new_pin_of_a_message_the_window_shows_goes_to_the_front() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let events = whole(&mut state, 10, true, "hi");

    assert_eq!(listed(&state), [10, 3, 2, 1]);
    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    let front = &page(&state).items[0];
    assert!(front.message.pinned);
    assert!(
        front.pinned_at.unix_millis() >= at(3),
        "never behind the list"
    );
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(
        more.unwrap().before.map(Timestamp::unix_millis),
        Some(at(1)),
        "the pages go on after the last one"
    );
}

// This device's clock may be behind Discord's.
#[test]
fn a_new_pin_is_never_placed_behind_the_newest_one() {
    let mut state = ready_state();
    let future = at(60 * 24 * 365 * 100);
    let ahead = json!({"pinned_at": iso(future), "message": pinned(3, GENERAL)});
    load(&mut state, PinsLoad::First, &[ahead], false);
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    whole(&mut state, 10, true, "hi");

    let page = page(&state);
    assert_eq!(listed(&state), [10, 3]);
    assert!(page.items[0].pinned_at >= page.items[1].pinned_at);
}

#[test]
fn a_deleted_pin_leaves_the_pages_going_on_after_the_last_one() {
    let mut state = three_pins();
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "3", "channel_id": GENERAL.to_string()}),
    );

    let (more, _) = begin(&mut state, PinsLoad::More);

    assert_eq!(
        more.unwrap().before.map(Timestamp::unix_millis),
        Some(at(1))
    );
}

// Pins the store never held lie between the refreshed page and the ones it had: the pages go on
// after the refreshed one, and the old pins stay shown until a page reaches them.
#[test]
fn a_refreshed_first_page_short_of_the_pins_the_list_had_pages_on_after_itself() {
    let mut state = ready_state();
    let old: Vec<Value> = (1..=25i64)
        .rev()
        .map(|n| pin(n.unsigned_abs(), n))
        .collect();
    load(&mut state, PinsLoad::First, &old, false);
    last_pin(&mut state, 51);

    let fresh: Vec<Value> = (27..=51i64)
        .rev()
        .map(|n| pin(n.unsigned_abs() + 100, n))
        .collect();
    load(&mut state, PinsLoad::First, &fresh, true);

    assert_eq!(listed(&state).len(), 50);
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(
        more.unwrap().before.map(Timestamp::unix_millis),
        Some(at(27)),
        "26 is asked for"
    );
}

#[test]
fn a_reload_for_a_newer_pin_keeps_the_pages_after_it() {
    let mut state = three_pins();
    last_pin(&mut state, 4);

    load(&mut state, PinsLoad::First, &[pin(4, 4), pin(3, 3)], true);

    assert_eq!(listed(&state), [4, 3, 2, 1]);
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(
        more.unwrap().before.map(Timestamp::unix_millis),
        Some(at(1))
    );
}

#[test]
fn a_new_session_whose_first_page_failed_asks_it_again_also_by_more() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, PinsLoad::First);
    state.fail_pins(ask.unwrap(), &mut Vec::new());

    assert_eq!(page(&state).state, PinsState::Failed);
    assert_eq!(listed(&state), [3, 2, 1], "an earlier connection's, shown");
    let (more, _) = begin(&mut state, PinsLoad::More);
    let more = more.expect("nothing asked");
    assert_eq!(more.before, None);
    finish(&mut state, more, &[pin(3, 3), pin(2, 2)], false);
    assert_eq!(listed(&state), [3, 2], "1 unpinned meanwhile");
}

#[test]
fn a_page_leaves_out_a_message_of_another_channel_and_lists_its_own_as_pinned() {
    let mut state = ready_state();
    let mut unflagged = pin(3, 3);
    unflagged["message"]
        .as_object_mut()
        .unwrap()
        .remove("pinned");
    let elsewhere = json!({"pinned_at": iso(at(2)), "message": pinned(2, VOICE)});

    load(&mut state, PinsLoad::First, &[unflagged, elsewhere], false);

    assert_eq!(listed(&state), [3]);
    assert!(page(&state).items[0].message.pinned);
}

#[test]
fn a_pinned_message_a_reply_names_answers_it_once_a_page_brings_it() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut reply = message(20, GENERAL);
    reply["type"] = 19.into();
    reply["message_reference"] = json!({"message_id": "3", "channel_id": GENERAL.to_string()});
    apply(&mut state, "MESSAGE_CREATE", reply);
    assert_eq!(
        state.reply_target(id(GENERAL), id(3)),
        ReplyTarget::NotLoaded
    );

    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);

    assert!(matches!(
        state.reply_target(id(GENERAL), id(3)),
        ReplyTarget::Loaded(_)
    ));
}

// A pin of an earlier connection may have missed reactions: the page's counts win.
#[test]
fn a_reload_after_a_new_session_takes_the_pages_counts() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(3, GENERAL));
    react(&mut state, 3);
    apply(&mut state, "READY", ready_value());

    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);

    assert_eq!(fires(&state, 3), 0);
}

// A new session may have missed its unpin.
#[test]
fn a_pin_the_gateway_placed_before_a_new_session_waits_for_a_page() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut state, 10, true, "hi");
    apply(&mut state, "READY", ready_value());

    load(
        &mut state,
        PinsLoad::First,
        &[pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );

    assert_eq!(listed(&state), [3, 2, 1]);
}

// Until a page of this connection lands, a pin not listed may be on a page not loaded yet.
#[test]
fn a_list_of_an_earlier_connection_isnt_complete() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));

    whole(&mut state, 10, true, "an edit of an old pin");

    assert_eq!(listed(&state), [3]);
}

#[test]
fn an_older_pin_time_names_no_pin() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut state, 10, true, "hi");

    last_pin(&mut state, 2);

    assert_ne!(page(&state).items[0].pinned_at.unix_millis(), at(2));
}

#[test]
fn a_pinned_message_of_a_page_not_loaded_yet_stays_out_until_its_page() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));
    let unknown = whole(&mut state, 11, true, "old");

    let edited = whole(&mut state, 10, true, "an edit of an old pin");

    assert_eq!(listed(&state), [3, 2, 1]);
    assert!(!edited.contains(&changed(GENERAL)), "{edited:?}");
    assert!(unknown.is_empty(), "no copy to show: {unknown:?}");
}

// Every pin is listed, so a pinned message that isn't is a new pin.
#[test]
fn a_complete_list_takes_a_pinned_message_it_lacks() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));

    whole(&mut state, 10, true, "pinned");

    assert_eq!(listed(&state), [10, 3]);
}

#[test]
fn the_channels_pin_time_names_a_pin_the_gateway_placed_in_either_order() {
    for pin_update_first in [false, true] {
        let mut state = three_pins();
        state.view_channel(id(GENERAL), &mut Vec::new());
        apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

        let named = if pin_update_first {
            last_pin(&mut state, 9);
            whole(&mut state, 10, true, "hi")
        } else {
            whole(&mut state, 10, true, "hi");
            last_pin(&mut state, 9)
        };

        assert_eq!(
            page(&state).items[0].pinned_at.unix_millis(),
            at(9),
            "the update first: {pin_update_first}"
        );
        assert!(named.contains(&changed(GENERAL)), "{named:?}");
        assert!(
            begin(&mut state, PinsLoad::First).0.is_none(),
            "{pin_update_first}: placed, nothing to ask"
        );
    }
}

#[test]
fn changes_while_a_page_loads_are_put_over_it() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);

    update(&mut state, 3, json!({"content": "edited"}));
    react(&mut state, 3);
    update(&mut state, 2, json!({"pinned": false}));
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "1", "channel_id": GENERAL.to_string()}),
    );
    finish(
        &mut state,
        ask.unwrap(),
        &[pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );

    assert_eq!(listed(&state), [3]);
    assert_eq!(text_of(&state, 3), "edited");
    assert_eq!(fires(&state, 3), 1);
}

#[test]
fn a_page_newer_than_an_edit_while_it_loaded_keeps_its_text() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(
        &mut state,
        3,
        json!({"content": "older", "edited_timestamp": iso(at(1))}),
    );
    let mut newer = pin(3, 3);
    newer["message"]["content"] = "newer".into();
    newer["message"]["edited_timestamp"] = iso(at(2)).into();

    finish(&mut state, ask.unwrap(), &[newer], false);

    assert_eq!(text_of(&state, 3), "newer");
}

#[test]
fn a_page_newer_than_an_edit_while_it_loaded_keeps_its_text_in_the_reply_line_too() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut reply = message(20, GENERAL);
    reply["type"] = 19.into();
    reply["message_reference"] = json!({"message_id": "3", "channel_id": GENERAL.to_string()});
    apply(&mut state, "MESSAGE_CREATE", reply);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(
        &mut state,
        3,
        json!({"content": "older", "edited_timestamp": iso(at(1))}),
    );
    let mut newer = pin(3, 3);
    newer["message"]["content"] = "newer".into();
    newer["message"]["edited_timestamp"] = iso(at(2)).into();

    finish(&mut state, ask.unwrap(), &[newer], false);

    match state.reply_target(id(GENERAL), id(3)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "newer"),
        other => panic!("{other:?}"),
    }
}

// The current copy counted every reaction since; the page may or may not have them.
#[test]
fn a_reload_keeps_the_counts_of_a_pin_it_had_current() {
    let mut state = three_pins();
    last_pin(&mut state, 4);
    react(&mut state, 3);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 3);

    finish(&mut state, ask.unwrap(), &[pin(4, 4), pin(3, 3)], true);

    assert_eq!(fires(&state, 3), 2);
}

#[test]
fn a_pin_the_gateway_placed_while_a_page_loads_stays_when_the_page_lacks_it() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    last_pin(&mut state, 4);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    whole(&mut state, 10, true, "hi");

    finish(&mut state, ask.unwrap(), &[pin(4, 4), pin(3, 3)], true);

    assert_eq!(listed(&state), [10, 4, 3, 2, 1]);
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(
        more.unwrap().before.map(Timestamp::unix_millis),
        Some(at(1)),
        "the pages go on after the last one"
    );
}

// The page was asked before the unpin: the repin the gateway placed after it is the one that stays.
#[test]
fn an_unpin_and_a_repin_while_a_page_loads_leave_the_message_pinned() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    load(&mut state, PinsLoad::First, &[pin(10, 4), pin(3, 3)], false);
    last_pin(&mut state, 5);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    whole(&mut state, 10, false, "hi");
    whole(&mut state, 10, true, "hi");
    let repinned = pinned_at(&state, 10);

    finish(&mut state, ask.unwrap(), &[pin(10, 4), pin(3, 3)], false);

    assert_eq!(listed(&state), [10, 3]);
    assert_ne!(repinned, at(4));
    assert_eq!(
        pinned_at(&state, 10),
        repinned,
        "the repin's time, not the page's"
    );
}

// The page predates them; the replies' lines show the message as it is.
#[test]
fn a_reply_target_edited_or_deleted_while_a_page_loads_keeps_the_change() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    for (reply_id, target) in [(20, "3"), (21, "2")] {
        let mut reply = message(reply_id, GENERAL);
        reply["type"] = 19.into();
        reply["message_reference"] =
            json!({"message_id": target, "channel_id": GENERAL.to_string()});
        apply(&mut state, "MESSAGE_CREATE", reply);
    }
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(&mut state, 3, json!({"content": "edited"}));
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "2", "channel_id": GENERAL.to_string()}),
    );

    finish(&mut state, ask.unwrap(), &[pin(3, 3), pin(2, 2)], false);

    match state.reply_target(id(GENERAL), id(3)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "edited"),
        other => panic!("{other:?}"),
    }
    assert_eq!(state.reply_target(id(GENERAL), id(2)), ReplyTarget::Deleted);
}

#[test]
fn at_most_ten_channels_keep_their_pins() {
    let mut state = ready_state();
    let channels: Vec<u64> = (0..11).map(|n| 300_000_000_000_000_700 + n).collect();
    for channel in &channels {
        apply(
            &mut state,
            "CHANNEL_CREATE",
            json!({"id": channel.to_string(), "type": 0, "guild_id": G1.to_string(),
                   "name": "c", "position": 9, "permission_overwrites": []}),
        );
    }
    for channel in &channels[..10] {
        let ask = state.begin_pins(id(*channel), PinsLoad::First, &mut Vec::new());
        state.finish_pins(
            ask.unwrap(),
            wire(&json!({"items": [], "has_more": false})),
            &mut Vec::new(),
        );
    }
    let mut events = Vec::new();

    state.begin_pins(id(channels[10]), PinsLoad::First, &mut events);

    let events: Vec<String> = events.iter().map(describe).collect();
    assert!(events.contains(&changed(channels[0])), "{events:?}");
    assert_eq!(state.pins(id(channels[0])).state, PinsState::NotLoaded);
    assert_eq!(state.pins(id(channels[1])).state, PinsState::Loaded);
}

#[test]
fn a_deleted_channel_or_a_left_guild_takes_its_pins() {
    let mut deleted = three_pins();
    apply(
        &mut deleted,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string(), "type": 0}),
    );
    let mut left = three_pins();
    apply(&mut left, "GUILD_DELETE", json!({"id": G1.to_string()}));

    assert!(page(&deleted).items.is_empty());
    assert_eq!(page(&deleted).state, PinsState::NotLoaded);
    assert!(page(&left).items.is_empty());
}

#[test]
fn a_pinned_reply_keeps_the_message_it_answers() {
    let mut state = ready_state();
    let mut reply = pin(5, 5);
    reply["message"]["type"] = 19.into();
    reply["message"]["message_reference"] =
        json!({"message_id": "4", "channel_id": GENERAL.to_string()});
    reply["message"]["referenced_message"] = message(4, GENERAL);

    load(&mut state, PinsLoad::First, &[reply], false);

    assert!(matches!(
        state.reply_target(id(GENERAL), id(4)),
        ReplyTarget::Loaded(_)
    ));
}

#[test]
fn a_pinned_message_outside_the_window_has_its_actions_and_reactions() {
    let mut state = three_pins();
    react(&mut state, 2);

    let now = state.now_millis();
    let actions = state.message_actions(id(GENERAL), id(2), now);

    assert!(actions.unpin && !actions.pin, "{actions:?}");
    assert_eq!(state.reactions(id(GENERAL), id(2)).len(), 1);
    assert_eq!(
        state.shown_message(id(GENERAL), id(2)),
        Some((id(GENERAL), id(2)))
    );
}

// As its actions allow, and without letting go of the reply held before.
#[test]
fn a_pinned_message_outside_the_window_takes_a_reply() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let now = state.now_millis();
    assert!(state.hold_reply(id(GENERAL), id(10), now, &mut Vec::new()));
    assert!(state.message_actions(id(GENERAL), id(2), now).reply);

    assert!(state.hold_reply(id(GENERAL), id(2), now, &mut Vec::new()));
    assert_eq!(state.held_reply(id(GENERAL)), Some(id(2)));
}

#[test]
fn a_pinned_message_outside_the_window_takes_a_reply_sent_without_holding_it() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let me = state.current_user().unwrap().user.clone();
    let pending = Message::pending(id(78), id(GENERAL), Arc::new(me), "an answer".into(), 0);
    let reply = crate::state::ReplyTo {
        message: id(2),
        mention: false,
    };
    let now = state.now_millis();

    assert!(state.queue(id(GENERAL), pending, Some(reply), now, &mut Vec::new()));
    assert!(matches!(
        state.reply_target(id(GENERAL), id(2)),
        ReplyTarget::Loaded(_)
    ));
}

#[test]
fn acking_pins_takes_the_dot_only_while_it_shows() {
    let mut state = ready_state();
    assert!(!state.ack_pins(id(GENERAL), &mut Vec::new()), "no pin");
    last_pin(&mut state, 3);
    let now = Timestamp::from_unix_millis(state.now_millis());
    assert!(state.pins_unread(id(GENERAL), now));
    let mut events = Vec::new();

    assert!(state.ack_pins(id(GENERAL), &mut events));

    assert_eq!(
        events.iter().map(describe).collect::<Vec<_>>(),
        [format!("PinsUnreadChanged({GENERAL})")]
    );
    assert!(!state.pins_unread(id(GENERAL), now));
    assert_eq!(
        state
            .entities
            .read_states
            .pins_acked(id(GENERAL))
            .map(Timestamp::unix_millis),
        Some(at(3))
    );
    assert!(!state.ack_pins(id(GENERAL), &mut Vec::new()), "seen");
}

// The list is Discord's newer word than a copy loaded before the pin.
#[test]
fn a_message_the_pins_list_has_is_unpinned_whatever_an_older_copy_says() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(2, GENERAL));
    load(&mut state, PinsLoad::First, &[pin(2, 2)], false);

    let now = state.now_millis();
    let actions = state.message_actions(id(GENERAL), id(2), now);

    assert!(actions.unpin && !actions.pin, "{actions:?}");
}

// Unpinned while Akari was away: a history row keeps its pinned copy until it is loaded again.
#[test]
fn a_complete_current_pins_list_without_a_message_has_it_pinnable_whatever_its_copy_says() {
    for (more, unpinned) in [(false, true), (true, false)] {
        let mut state = ready_state();
        state.view_channel(id(GENERAL), &mut Vec::new());
        apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));
        load(&mut state, PinsLoad::First, &[pin(3, 3)], more);

        let now = state.now_millis();
        let actions = state.message_actions(id(GENERAL), id(10), now);

        assert_eq!(actions.pin, unpinned, "more: {more}, {actions:?}");
        assert_eq!(actions.unpin, !unpinned, "more: {more}, {actions:?}");
    }
}

#[test]
fn a_pins_list_behind_a_pin_it_couldnt_place_leaves_the_pin_to_the_messages_copy() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));
    last_pin(&mut state, 9);

    let now = state.now_millis();
    let actions = state.message_actions(id(GENERAL), id(10), now);

    assert!(actions.unpin && !actions.pin, "{actions:?}");
}

// Its first page reconciles from the start; a later page would leave its head unasked.
#[test]
fn a_pin_placed_before_the_reload_of_a_new_session_doesnt_page_on() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    whole(&mut state, 10, true, "hi");

    assert_eq!(listed(&state), [10, 3, 2, 1]);
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(more.expect("nothing asked").before, None);
}

#[test]
fn a_first_page_that_failed_after_a_new_pin_is_asked_again() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut state, 10, true, "hi");
    last_pin(&mut state, 9);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    state.fail_pins(ask.unwrap(), &mut Vec::new());

    assert_eq!(listed(&state), [10, 3, 2, 1]);
    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

// The popout's Try Again shows under a failed list's rows while Discord has no more.
#[test]
fn a_reload_that_failed_is_asked_again_after_the_gateway_placed_its_pin() {
    let mut asked = Vec::new();
    for placed_while_loading in [false, true] {
        let mut state = ready_state();
        state.view_channel(id(GENERAL), &mut Vec::new());
        load(&mut state, PinsLoad::First, &[pin(3, 3), pin(2, 2)], false);
        apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
        last_pin(&mut state, 4);
        let (reload, _) = begin(&mut state, PinsLoad::First);
        let reload = reload.expect("the reload for the new pin");
        if placed_while_loading {
            whole(&mut state, 10, true, "hi");
            state.fail_pins(reload, &mut Vec::new());
        } else {
            state.fail_pins(reload, &mut Vec::new());
            whole(&mut state, 10, true, "hi");
        }

        let shown = page(&state);
        assert_eq!(
            listed(&state),
            [10, 3, 2],
            "placed while loading: {placed_while_loading}"
        );
        assert_eq!((shown.state, shown.has_more), (PinsState::Failed, false));
        asked.push(begin(&mut state, PinsLoad::First).0.is_some());
    }
    assert_eq!(
        asked,
        [true, true],
        "Try Again: the pin placed after the failure, while loading"
    );
}

// Discord had more: Load more asks, as after a failed later page, and goes on from the list.
#[test]
fn a_reload_of_a_list_with_more_that_failed_leaves_the_next_try_to_more_once_its_pin_is_placed() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load(&mut state, PinsLoad::First, &[pin(3, 3), pin(2, 2)], true);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    last_pin(&mut state, 4);
    let (reload, _) = begin(&mut state, PinsLoad::First);
    state.fail_pins(reload.expect("the reload for the new pin"), &mut Vec::new());
    whole(&mut state, 10, true, "hi");

    assert_eq!(listed(&state), [10, 3, 2]);
    assert_eq!(
        (page(&state).state, page(&state).has_more),
        (PinsState::Failed, true)
    );
    assert!(begin(&mut state, PinsLoad::First).0.is_none());
    let (more, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(
        more.expect("Load more").before.map(Timestamp::unix_millis),
        Some(at(2))
    );
}

#[test]
fn an_older_pin_edited_while_the_first_page_loads_waits_for_the_page() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));
    let (ask, _) = begin(&mut state, PinsLoad::First);

    whole(&mut state, 10, true, "edited");

    assert!(listed(&state).is_empty(), "not before its page");
    finish(&mut state, ask.unwrap(), &[pin(10, 3)], false);
    assert_eq!(listed(&state), [10]);
    assert_eq!(text_of(&state, 10), "edited");
}

#[test]
fn an_empty_list_of_an_earlier_connection_isnt_complete() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[], false);
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));

    whole(&mut state, 10, true, "an edit of an old pin");

    assert!(listed(&state).is_empty());
}

#[test]
fn a_page_answered_once_is_never_answered_again() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    let ask = ask.unwrap();
    finish(&mut state, ask, &[pin(3, 3)], false);
    let mut events = Vec::new();

    state.fail_pins(ask, &mut events);
    state.abandon_pins(ask, &mut events);
    finish(&mut state, ask, &[], false);

    assert!(events.is_empty());
    assert_eq!(page(&state).state, PinsState::Loaded);
    assert_eq!(listed(&state), [3]);
}

// Each pin's CHANNEL_PINS_UPDATE follows its MESSAGE_UPDATE, in the order of the pins.
#[test]
fn the_channels_pin_times_name_the_gateways_pins_oldest_first() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    whole(&mut state, 10, true, "first");
    whole(&mut state, 11, true, "second");

    last_pin(&mut state, 9);
    last_pin(&mut state, 10);

    let times: Vec<i64> = page(&state)
        .items
        .iter()
        .map(|item| item.pinned_at.unix_millis())
        .collect();
    assert_eq!(listed(&state), [11, 10, 3, 2, 1]);
    assert_eq!(times[..2], [at(10), at(9)]);
}

// The window's copy counted every reaction since; a page built after one already has it.
#[test]
fn a_first_page_takes_the_counts_of_the_windows_current_copy() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(3, GENERAL));
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 3);
    let mut counted = pin(3, 3);
    counted["message"]["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"}, "count": 1,
        "count_details": {"normal": 1, "burst": 0}, "me": false, "me_burst": false,
    }]);

    finish(&mut state, ask.unwrap(), &[counted], false);

    assert_eq!(fires(&state, 3), 1);
}

fn counted(message_id: u64, minute: i64) -> Value {
    let mut pin = pin(message_id, minute);
    pin["message"]["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"}, "count": 1,
        "count_details": {"normal": 1, "burst": 0}, "me": false, "me_burst": false,
    }]);
    pin
}

fn unreact(state: &mut State, message_id: u64) -> Vec<String> {
    apply(
        state,
        "MESSAGE_REACTION_REMOVE",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": message_id.to_string(),
            "guild_id": G1.to_string(), "user_id": MIRA.to_string(),
            "emoji": {"id": null, "name": "🧊"}, "type": 0,
        }),
    )
}

fn history(messages: &[Value]) -> Vec<model::Message> {
    messages
        .iter()
        .map(|message| serde_json::from_str(&message.to_string()).unwrap())
        .collect()
}

// Ten other channels' lists asked for after GENERAL's: GENERAL's is let go.
fn ten_more_lists(state: &mut State) {
    for n in 0..10 {
        let channel = 300_000_000_000_000_700 + n;
        apply(
            state,
            "CHANNEL_CREATE",
            json!({"id": channel.to_string(), "type": 0, "guild_id": G1.to_string(),
                   "name": "c", "position": 9, "permission_overwrites": []}),
        );
        let ask = state.begin_pins(id(channel), PinsLoad::First, &mut Vec::new());
        state.finish_pins(
            ask.unwrap(),
            wire(&json!({"items": [], "has_more": false})),
            &mut Vec::new(),
        );
    }
}

fn pinned_at(state: &State, message_id: u64) -> i64 {
    page(state)
        .items
        .iter()
        .find(|item| item.message.id.get() == message_id)
        .map(|item| item.pinned_at.unix_millis())
        .unwrap()
}

#[test]
fn an_answer_to_a_page_asked_before_a_new_session_never_lands_on_the_next() {
    let mut state = three_pins();
    let (old, _) = begin(&mut state, PinsLoad::More);
    let old = old.unwrap();
    apply(&mut state, "READY", ready_value());
    let (new, _) = begin(&mut state, PinsLoad::First);

    let landed = finish(&mut state, old, &[pin(0, 0)], false);
    state.fail_pins(old, &mut Vec::new());
    state.abandon_pins(old, &mut Vec::new());

    assert!(landed.is_empty(), "{landed:?}");
    assert_eq!(page(&state).state, PinsState::Loading);
    assert_eq!(listed(&state), [3, 2, 1]);
    finish(&mut state, new.unwrap(), &[pin(3, 3), pin(2, 2)], false);
    assert_eq!(listed(&state), [3, 2]);
    assert_eq!(page(&state).state, PinsState::Loaded);
}

#[test]
fn an_earlier_connections_pin_deleted_after_a_new_session_leaves_the_reload_as_it_was() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());

    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "3", "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(listed(&state), [2, 1]);
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    assert_eq!(ask.expect("nothing asked").before, None);
}

// The pin counted the reaction live; the page didn't list it.
#[test]
fn a_reaction_while_a_later_page_loads_counts_once_on_a_pin_the_page_lacks() {
    let mut state = three_pins();
    let (more, _) = begin(&mut state, PinsLoad::More);
    react(&mut state, 3);

    finish(&mut state, more.unwrap(), &[pin(0, 0)], false);

    assert_eq!(fires(&state, 3), 1);
}

#[test]
fn a_reaction_missed_by_a_failed_page_isnt_put_over_the_next() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 2);
    state.fail_pins(ask.unwrap(), &mut Vec::new());

    load(&mut state, PinsLoad::First, &[counted(2, 2)], false);

    assert_eq!(fires(&state, 2), 1);
}

#[test]
fn a_reaction_missed_before_a_new_session_isnt_put_over_its_first_page() {
    let mut state = three_pins();
    let (_more, _) = begin(&mut state, PinsLoad::More);
    react(&mut state, 2);
    apply(&mut state, "READY", ready_value());

    load(&mut state, PinsLoad::First, &[counted(2, 2)], false);

    assert_eq!(fires(&state, 2), 1);
}

// The last page's newest pin time is what the list has placed, not the channel's newest.
#[test]
fn a_later_page_hasnt_seen_a_newer_pin_the_gateway_never_brought() {
    let mut state = three_pins();
    last_pin(&mut state, 5);

    load(&mut state, PinsLoad::More, &[pin(0, 0)], false);

    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

#[test]
fn a_later_page_keeps_the_newest_pin_time_the_list_placed() {
    let mut state = three_pins();
    last_pin(&mut state, 3);

    load(&mut state, PinsLoad::More, &[pin(0, 0)], false);

    assert!(begin(&mut state, PinsLoad::First).0.is_none());
}

#[test]
fn a_channels_first_pin_is_asked_for_and_names_a_gateway_pin() {
    let mut missed = ready_state();
    load(&mut missed, PinsLoad::First, &[], false);
    last_pin(&mut missed, 5);
    assert!(
        begin(&mut missed, PinsLoad::First).0.is_some(),
        "never brought"
    );

    let mut placed = ready_state();
    load(&mut placed, PinsLoad::First, &[], false);
    placed.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut placed, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut placed, 10, true, "hi");
    last_pin(&mut placed, 5);
    assert_eq!(pinned_at(&placed, 10), at(5));
}

#[test]
fn a_page_asked_from_the_start_that_failed_is_asked_again() {
    let mut state = three_pins();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["1", "2", "3"], "channel_id": GENERAL.to_string()}),
    );
    let (more, _) = begin(&mut state, PinsLoad::More);
    state.fail_pins(more.unwrap(), &mut Vec::new());

    let (again, _) = begin(&mut state, PinsLoad::First);

    assert_eq!(again.expect("nothing asked").before, None);
}

// A pin carried over a new session is no longer live: only this connection's pins are named.
#[test]
fn a_pin_time_names_this_connections_gateway_pin_not_an_earlier_ones() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    whole(&mut state, 10, true, "first");
    apply(&mut state, "READY", ready_value());
    whole(&mut state, 11, true, "second");

    last_pin(&mut state, 9);

    assert_eq!(pinned_at(&state, 11), at(9));
    assert_ne!(pinned_at(&state, 10), at(9));
}

#[test]
fn an_update_or_a_reaction_that_changes_nothing_says_nothing() {
    let mut state = three_pins();

    let updated = update(&mut state, 3, json!({"pinned": true}));
    let unreacted = unreact(&mut state, 3);

    assert!(!updated.contains(&changed(GENERAL)), "{updated:?}");
    assert!(!unreacted.contains(&changed(GENERAL)), "{unreacted:?}");
}

#[test]
fn a_new_pin_of_a_message_held_below_the_window_goes_to_the_front() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    state.windows.mark_stale(&mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    assert_eq!(state.windows.held(id(GENERAL)).len(), 1);

    whole(&mut state, 10, true, "hi");

    assert_eq!(listed(&state)[0], 10);
}

#[test]
fn a_new_pin_of_the_message_a_threads_starter_row_shows_goes_to_the_front() {
    let mut state = three_pins();
    state.view_channel(id(THREAD), &mut Vec::new());
    let mut starter = message(31, THREAD);
    starter["type"] = 21.into();
    starter["message_reference"] = json!({"message_id": "10", "channel_id": GENERAL.to_string()});
    starter["referenced_message"] = message(10, GENERAL);
    apply(&mut state, "MESSAGE_CREATE", starter);

    whole(&mut state, 10, true, "hi");

    assert_eq!(listed(&state)[0], 10);
}

// Held while the window loads its latest page, the copy counted the reaction too.
#[test]
fn a_first_page_takes_the_counts_of_a_held_copy() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let general = id(GENERAL);
    let mut events = Vec::new();
    let around = state
        .begin_load(general, LoadKind::Around(id(20)), 1, &mut events)
        .unwrap();
    state.finish_load(
        around,
        history(&[message(10, GENERAL), message(20, GENERAL)]),
        false,
        &mut events,
    );
    let _latest = state
        .begin_load(general, LoadKind::Latest, 2, &mut events)
        .unwrap();
    apply(&mut state, "MESSAGE_CREATE", pinned(30, GENERAL));
    assert_eq!(state.windows.held(general).len(), 1);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 30);

    finish(&mut state, ask.unwrap(), &[counted(30, 3)], false);

    assert_eq!(fires(&state, 30), 1);
}

#[test]
fn a_list_let_go_loosens_the_targets_only_its_pinned_replies_named() {
    let mut state = ready_state();
    let mut reply = pin(5, 5);
    reply["message"]["type"] = 19.into();
    reply["message"]["message_reference"] =
        json!({"message_id": "4", "channel_id": GENERAL.to_string()});
    reply["message"]["referenced_message"] = message(4, GENERAL);
    load(&mut state, PinsLoad::First, &[reply], false);

    ten_more_lists(&mut state);

    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert_eq!(
        state.reply_target(id(GENERAL), id(4)),
        ReplyTarget::NotLoaded
    );
}

// The page covers pin times down to its last one: a pin there that it lacks was unpinned.
#[test]
fn a_reload_drops_an_unpinned_pin_at_the_pages_last_time() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());

    load(&mut state, PinsLoad::First, &[pin(3, 3), pin(4, 2)], true);

    assert_eq!(listed(&state), [3, 4, 1]);
}

#[test]
fn a_page_listing_a_pin_twice_lists_it_once() {
    let mut state = ready_state();

    load(&mut state, PinsLoad::First, &[pin(5, 5), pin(5, 5)], false);

    assert_eq!(listed(&state), [5]);
}

fn reply_pin(message_id: u64, target: u64, minute: i64) -> Value {
    let mut reply = pin(message_id, minute);
    reply["message"]["type"] = 19.into();
    reply["message"]["message_reference"] =
        json!({"message_id": target.to_string(), "channel_id": GENERAL.to_string()});
    reply["message"]["referenced_message"] = message(target, GENERAL);
    reply
}

#[test]
fn a_page_of_pinned_replies_keeps_the_channels_bound_on_reply_targets() {
    let mut state = ready_state();
    let general = id(GENERAL);
    state.view_channel(general, &mut Vec::new());
    let replies: Vec<Value> = (0..100_u64)
        .map(|index| {
            let mut reply = message(2000 + index, GENERAL);
            reply["type"] = 19.into();
            reply["message_reference"] = json!({
                "message_id": (1000 + index).to_string(), "channel_id": GENERAL.to_string(),
            });
            reply["referenced_message"] = message(1000 + index, GENERAL);
            reply
        })
        .collect();
    let mut events = Vec::new();
    let latest = state
        .begin_load(general, LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.finish_load(latest, history(&replies), true, &mut events);
    let around = state
        .begin_load(general, LoadKind::Around(id(5000)), 2, &mut events)
        .unwrap();
    state.finish_load(
        around,
        history(&[message(5000, GENERAL)]),
        false,
        &mut events,
    );
    assert_eq!(state.windows.targets_len(general), 100);

    let pins: Vec<Value> = (0..5).map(|n| reply_pin(6000 + n, 7000 + n, 5)).collect();
    load(&mut state, PinsLoad::First, &pins, false);

    assert_eq!(state.windows.targets_len(general), 100);
    assert!(matches!(
        state.reply_target(general, id(7004)),
        ReplyTarget::Loaded(_)
    ));
}

// Without the dot's event, as in a muted channel, the open popout reads this to ask again.
#[test]
fn a_pin_the_gateway_couldnt_place_leaves_the_list_not_loaded_until_asked_again() {
    let mut state = three_pins();

    let events = last_pin(&mut state, 4);

    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert_eq!(listed(&state), [3, 2, 1], "shown until the reload");
    let other = update(&mut state, 10, json!({"content": "hi"}));
    assert!(!other.contains(&changed(GENERAL)), "{other:?}");
    load(&mut state, PinsLoad::First, &[pin(4, 4), pin(3, 3)], true);
    assert_eq!(page(&state).state, PinsState::Loaded);
}

#[test]
fn a_pin_the_gateway_couldnt_place_while_a_page_loads_leaves_the_list_not_loaded() {
    let mut state = three_pins();
    let (ask, _) = begin(&mut state, PinsLoad::More);

    last_pin(&mut state, 4);
    assert_eq!(page(&state).state, PinsState::Loading);
    let landed = finish(&mut state, ask.unwrap(), &[pin(0, 0)], false);

    assert!(landed.contains(&changed(GENERAL)), "{landed:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
}

// A failed list is asked again by its Retry, never by a pin, which would ask on every failure.
#[test]
fn a_pin_the_gateway_couldnt_place_leaves_a_failed_list_failed() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    state.fail_pins(ask.unwrap(), &mut Vec::new());

    last_pin(&mut state, 4);

    assert_eq!(page(&state).state, PinsState::Failed);
    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

fn timeless(message_id: u64) -> Value {
    let mut pin = pin(message_id, 0);
    pin["pinned_at"] = Value::Null;
    pin
}

// The message's own time, older than its pin, would skip the pins between.
#[test]
fn a_page_ending_on_a_pin_without_a_time_pages_on_from_its_last_pin_time() {
    let mut state = ready_state();
    load(
        &mut state,
        PinsLoad::First,
        &[pin(5, 5), pin(4, 4), timeless(1)],
        true,
    );

    let (ask, _) = begin(&mut state, PinsLoad::More);

    assert_eq!(ask.unwrap().before.map(Timestamp::unix_millis), Some(at(4)));
}

#[test]
fn a_page_without_pin_times_ends_the_list() {
    let mut state = ready_state();

    load(
        &mut state,
        PinsLoad::First,
        &[timeless(2), timeless(1)],
        true,
    );

    assert!(!page(&state).has_more);
}

#[test]
fn a_reload_ending_on_a_pin_without_a_time_keeps_the_older_pins_it_didnt_reach() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());

    load(&mut state, PinsLoad::First, &[pin(3, 3), timeless(2)], true);

    assert_eq!(listed(&state), [3, 2, 1]);
}

#[test]
fn a_refreshed_first_page_that_doesnt_reach_a_gateway_pin_keeps_it_in_pin_time_order() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[], false);
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut state, 10, true, "hi");
    last_pin(&mut state, 5);
    last_pin(&mut state, 9);

    load(
        &mut state,
        PinsLoad::First,
        &[pin(9, 9), pin(8, 8), pin(7, 7)],
        true,
    );

    assert_eq!(listed(&state), [9, 8, 7, 10]);
    let (ask, _) = begin(&mut state, PinsLoad::More);
    assert_eq!(ask.unwrap().before.map(Timestamp::unix_millis), Some(at(7)));
}

// A pinned reply Discord sent without the message it answers.
fn pinned_reply(message_id: u64, minute: i64, target: u64) -> Value {
    let mut reply = pin(message_id, minute);
    reply["message"]["type"] = 19.into();
    reply["message"]["message_reference"] =
        json!({"message_id": target.to_string(), "channel_id": GENERAL.to_string()});
    reply
}

#[test]
fn a_pinned_reply_answers_from_the_pins_list_whichever_page_or_place_has_its_message() {
    let mut paged = ready_state();
    load(&mut paged, PinsLoad::First, &[pin(3, 3)], true);
    load(&mut paged, PinsLoad::More, &[pinned_reply(2, 2, 3)], false);
    let mut first = ready_state();
    load(
        &mut first,
        PinsLoad::First,
        &[pin(3, 3), pinned_reply(2, 2, 3)],
        false,
    );

    for (name, state) in [("a later page", paged), ("the same page", first)] {
        assert!(
            matches!(
                state.reply_target(id(GENERAL), id(3)),
                ReplyTarget::Loaded(_)
            ),
            "{name}"
        );
    }
}

#[test]
fn a_pinned_copy_fills_a_reply_target_but_never_replaces_a_loaded_one() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);
    let mut reply = message(20, GENERAL);
    reply["type"] = 19.into();
    reply["message_reference"] = json!({"message_id": "3", "channel_id": GENERAL.to_string()});
    reply["referenced_message"] = message(3, GENERAL);
    reply["referenced_message"]["content"] = "edited".into();
    apply(&mut state, "MESSAGE_CREATE", reply);
    last_pin(&mut state, 5);

    load(&mut state, PinsLoad::First, &[pinned_reply(21, 5, 3)], true);

    match state.reply_target(id(GENERAL), id(3)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "edited"),
        other => panic!("{other:?}"),
    }
}

// Paging stops, but Discord didn't say it has no more: a message's own flag still counts.
#[test]
fn a_page_paging_cant_go_on_from_leaves_the_list_incomplete() {
    for items in [vec![timeless(2)], vec![]] {
        let mut state = ready_state();
        state.view_channel(id(GENERAL), &mut Vec::new());
        apply(&mut state, "MESSAGE_CREATE", pinned(10, GENERAL));

        load(&mut state, PinsLoad::First, &items, true);

        assert!(!page(&state).has_more, "{items:?}");
        let now = state.now_millis();
        let actions = state.message_actions(id(GENERAL), id(10), now);
        assert!(actions.unpin && !actions.pin, "{items:?}: {actions:?}");
    }
}

#[test]
fn a_later_page_that_doesnt_move_the_cursor_back_ends_the_paging() {
    let mut state = three_pins();

    load(&mut state, PinsLoad::More, &[pin(1, 1)], true);

    assert!(!page(&state).has_more);
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
}

#[test]
fn a_later_page_within_the_same_millisecond_as_the_cursor_ends_the_paging() {
    let mut state = ready_state();
    let first = json!({
        "pinned_at": "2026-10-02T09:30:00.250900+00:00",
        "message": pinned(2, GENERAL),
    });
    let second = json!({
        "pinned_at": "2026-10-02T09:30:00.250100+00:00",
        "message": pinned(1, GENERAL),
    });

    load(&mut state, PinsLoad::First, &[first], true);
    load(&mut state, PinsLoad::More, &[second], true);

    assert!(!page(&state).has_more);
    assert!(begin(&mut state, PinsLoad::More).0.is_none());
}

// Unpinned while Akari was away: the list shows it until the reload, the history copy is newer.
#[test]
fn an_earlier_connections_pin_doesnt_outrank_a_copy_loaded_since() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(2, GENERAL));

    let now = state.now_millis();
    let actions = state.message_actions(id(GENERAL), id(2), now);

    assert_eq!(listed(&state), [3, 2, 1]);
    assert!(actions.pin && !actions.unpin, "{actions:?}");
}

// Discord's clock ahead of this device's: the older pin's time names it after the newer one's.
#[test]
fn naming_a_gateway_pin_keeps_the_newer_ones_no_older_than_it() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(3, 3)], false);
    state.view_channel(id(GENERAL), &mut Vec::new());
    for message_id in [10, 11] {
        apply(&mut state, "MESSAGE_CREATE", message(message_id, GENERAL));
        whole(&mut state, message_id, true, "pinned");
    }

    last_pin(&mut state, 1_000_000);

    assert_eq!(listed(&state), [11, 10, 3]);
    assert!(pinned_at(&state, 11) >= pinned_at(&state, 10));
}

// Only the pins list had the message, so the gateway couldn't place the repin itself.
#[test]
fn an_unpin_and_a_repin_while_a_page_loads_keep_the_pin_the_page_lists() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(&mut state, 2, json!({"pinned": false}));
    update(&mut state, 2, json!({"pinned": true}));

    finish(
        &mut state,
        ask.unwrap(),
        &[pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );

    assert_eq!(listed(&state), [3, 2, 1]);
}

#[test]
fn a_passive_update_with_a_newer_pin_time_says_the_list_fell_behind_once() {
    let mut state = three_pins();
    let passive = |minute: i64| {
        json!({
            "guild_id": G1.to_string(),
            "updated_channels": [
                {"id": GENERAL.to_string(), "last_message_id": null, "last_pin_timestamp": iso(at(minute))},
            ],
        })
    };

    let behind = apply(&mut state, "PASSIVE_UPDATE_V2", passive(9));
    let again = apply(&mut state, "PASSIVE_UPDATE_V2", passive(10));

    assert!(behind.contains(&changed(GENERAL)), "{behind:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert!(!again.contains(&changed(GENERAL)), "{again:?}");
}

// A's time came with no copy to place; B's time came before B's update, which B then takes.
#[test]
fn a_pin_time_nothing_took_keeps_the_list_behind_after_a_later_pin_is_named() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));

    last_pin(&mut state, 5);
    last_pin(&mut state, 6);
    whole(&mut state, 11, true, "pinned");

    assert_eq!(listed(&state)[0], 11);
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

// B's update came between A's time and B's own: A's time named B until B's time came.
#[test]
fn a_pin_time_a_later_pin_took_leaves_the_list_behind_once_that_pins_own_time_comes() {
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    last_pin(&mut state, 5);
    whole(&mut state, 11, true, "pinned");

    let own = last_pin(&mut state, 6);

    assert!(own.contains(&changed(GENERAL)), "{own:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
}

// Discord's clock ahead of this device's: the page's newest pin time is after the live pin's.
#[test]
fn a_gateway_pin_a_first_page_lacks_shows_no_earlier_than_the_pages_newest() {
    let mut state = three_pins();
    apply(&mut state, "READY", ready_value());
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let (ask, _) = begin(&mut state, PinsLoad::First);
    whole(&mut state, 10, true, "pinned");

    finish(
        &mut state,
        ask.unwrap(),
        &[pin(9, 1_000_000), pin(3, 3)],
        false,
    );

    assert_eq!(listed(&state), [10, 9, 3]);
    assert!(pinned_at(&state, 10) >= pinned_at(&state, 9));
}

// Edits only move forward: an update that says the message is unedited is older than an edit.
#[test]
fn an_edited_page_keeps_its_text_over_an_unedited_update_while_it_loaded() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(
        &mut state,
        3,
        json!({"content": "older", "edited_timestamp": null}),
    );
    let mut newer = pin(3, 3);
    newer["message"]["content"] = "newer".into();
    newer["message"]["edited_timestamp"] = iso(at(2)).into();

    finish(&mut state, ask.unwrap(), &[newer], false);

    assert_eq!(text_of(&state, 3), "newer");
}

// The page carries the message a pinned reply answers, read before the delete.
#[test]
fn a_reply_target_deleted_while_a_pins_page_loads_stays_deleted() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "5", "channel_id": GENERAL.to_string()}),
    );
    let mut reply = pinned_reply(21, 5, 5);
    reply["message"]["referenced_message"] = message(5, GENERAL);

    finish(&mut state, ask.unwrap(), &[reply], false);

    assert_eq!(state.reply_target(id(GENERAL), id(5)), ReplyTarget::Deleted);
}

// A guild back from an outage comes as a GUILD_CREATE the store merges on its own path.
#[test]
fn a_guild_back_with_a_newer_pin_time_says_the_list_fell_behind() {
    let mut state = three_pins();
    let mut guild = ready_value()["guilds"][0].clone();
    for channel in guild["channels"].as_array_mut().unwrap() {
        if channel["id"].as_str().and_then(|id| id.parse().ok()) == Some(GENERAL) {
            channel["last_pin_timestamp"] = iso(at(9)).into();
        }
    }
    let DispatchEvent::GuildCreate(created) = dispatch("GUILD_CREATE", &guild) else {
        panic!("not a GUILD_CREATE");
    };
    let GatewayGuild::Available(guild) = *created else {
        panic!("unavailable");
    };
    let mut events = Vec::new();

    state.add_guild(
        Entities::from_guild(*guild, state.entities.me()),
        &mut events,
    );

    let events: Vec<String> = events.iter().map(describe).collect();
    assert!(events.contains(&changed(GENERAL)), "{events:?}");
    assert_eq!(page(&state).state, PinsState::NotLoaded);
}

const TRIAGE: u64 = 300_000_000_000_000_021;

// The pins list of a thread the user hasn't joined (no dot, so no dot's event), loaded and
// empty, and the message it started from with the thread as Discord has it after a pin.
fn a_threads_list_and_its_start_after_a_pin() -> (State, Value) {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread.as_object_mut().unwrap().remove("member");
    apply(&mut state, "THREAD_CREATE", thread.clone());
    let ask = state
        .begin_pins(id(TRIAGE), PinsLoad::First, &mut Vec::new())
        .unwrap();
    state.finish_pins(
        ask,
        wire(&json!({"items": [], "has_more": false})),
        &mut Vec::new(),
    );
    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::Loaded);
    thread["last_pin_timestamp"] = iso(at(9)).into();
    let mut started = message(TRIAGE, GENERAL);
    started["thread"] = thread;
    (state, started)
}

fn history_page(state: &mut State, messages: &[Value]) -> Vec<String> {
    let mut events = Vec::new();
    let latest = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    events.clear();
    state.finish_load(latest, history(messages), true, &mut events);
    events.iter().map(describe).collect()
}

// A page's thread object is the thread as Discord has it now, like a dispatch's.
#[test]
fn a_thread_a_history_page_brings_with_a_newer_pin_time_says_the_list_fell_behind() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();

    let events = history_page(&mut state, &[started]);

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert!(events.contains(&changed(TRIAGE)), "{events:?}");
}

#[test]
fn a_thread_a_pins_page_brings_with_a_newer_pin_time_says_the_list_fell_behind() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();
    let mut pin = pin(TRIAGE, 3);
    pin["message"]["thread"] = started["thread"].clone();

    let events = load(&mut state, PinsLoad::First, &[pin], false);

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert!(events.contains(&changed(TRIAGE)), "{events:?}");
}

// Whichever says it, the page or the dispatch: the list never falls behind unheard.
#[test]
fn a_pin_time_a_page_brought_before_its_pins_update_is_heard_of_by_then() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();

    let mut events = history_page(&mut state, &[started]);
    events.extend(apply(
        &mut state,
        "CHANNEL_PINS_UPDATE",
        json!({
            "channel_id": TRIAGE.to_string(), "guild_id": G1.to_string(),
            "last_pin_timestamp": iso(at(9)),
        }),
    ));

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert!(events.contains(&changed(TRIAGE)), "{events:?}");
}

#[test]
fn a_pins_update_no_page_came_before_says_the_threads_list_fell_behind() {
    let (mut state, _) = a_threads_list_and_its_start_after_a_pin();

    let events = apply(
        &mut state,
        "CHANNEL_PINS_UPDATE",
        json!({
            "channel_id": TRIAGE.to_string(), "guild_id": G1.to_string(),
            "last_pin_timestamp": iso(at(9)),
        }),
    );

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert_eq!(events, [changed(TRIAGE)]);
}

// The dispatch's check hears the event its write sent.
#[test]
fn a_thread_create_with_a_newer_pin_time_says_the_list_fell_behind_once() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();

    let events = apply(&mut state, "THREAD_CREATE", started["thread"].clone());

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    let told = events.iter().filter(|event| **event == changed(TRIAGE));
    assert_eq!(told.count(), 1, "{events:?}");
}

#[test]
fn a_thread_its_starter_fetch_brings_with_a_newer_pin_time_says_the_list_fell_behind() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();
    state.view_channel(id(TRIAGE), &mut Vec::new());
    let mut starter = message(31, TRIAGE);
    starter["type"] = 21.into();
    starter["message_reference"] =
        json!({"message_id": TRIAGE.to_string(), "channel_id": GENERAL.to_string()});
    apply(&mut state, "MESSAGE_CREATE", starter);
    let ask = state.starter_to_fetch(id(TRIAGE)).expect("nothing asked");
    let original = history(&[started]).remove(0);
    let mut events = Vec::new();

    state.settle_starter(
        ask,
        crate::state::windows::StarterFetch::Found(Box::new(original)),
        &mut events,
    );

    let events: Vec<String> = events.iter().map(describe).collect();
    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert!(events.contains(&changed(TRIAGE)), "{events:?}");
}

#[test]
fn a_pinned_message_that_started_a_thread_the_store_lacked_views_it() {
    const STARTED: u64 = 400_000_000_000_000_777;
    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread.as_object_mut().unwrap().remove("member");
    thread["id"] = STARTED.to_string().into();
    let mut started = pin(STARTED, 3);
    started["message"]["thread"] = thread;

    load(&mut state, PinsLoad::First, &[started], false);

    let now = state.now_millis();
    assert!(
        state
            .message_actions(id(GENERAL), id(STARTED), now)
            .view_thread
    );
}

// A thread the user joined, inside its window: the channel list shows it.
#[test]
fn a_joined_thread_a_page_brings_is_listed_with_the_page() {
    const STARTED: u64 = 400_000_000_000_000_777;
    let mut state = ready_state();
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread["id"] = STARTED.to_string().into();
    thread["thread_metadata"]["archive_timestamp"] = iso(state.now_millis()).into();
    let mut started = pin(STARTED, 3);
    started["message"]["thread"] = thread;

    let events = load(&mut state, PinsLoad::First, &[started], false);

    assert!(state.listed(id(STARTED)), "{events:?}");
}

// A history row's counts may be older than the page (reactions while Akari was away).
#[test]
fn a_page_keeps_its_counts_where_no_reaction_came_while_it_loaded() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", pinned(3, GENERAL));
    let (ask, _) = begin(&mut state, PinsLoad::First);

    finish(&mut state, ask.unwrap(), &[counted(3, 3)], false);

    assert_eq!(fires(&state, 3), 1);
}

// Rows 10, 20 and 30 from before a new session.
fn rows_from_before_the_session() -> State {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10, 20, 30], true);
    apply(&mut state, "READY", ready_value());
    assert!(state.messages(id(GENERAL)).unwrap().stale);
    state
}

// The refresh read 20 and 30 again: the window is at the present, row 10 as it was.
fn refreshed_below_a_row_from_before_the_session() -> State {
    let mut state = rows_from_before_the_session();
    load_page(&mut state, GENERAL, LoadKind::Refresh, &[20, 30], false);
    let window = state.messages(id(GENERAL)).unwrap();
    assert!(window.latest && !window.stale);
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10, 20, 30]));
    state
}

fn counted_as(message_id: u64, minute: i64, fires: u32) -> Value {
    let mut pin = counted(message_id, minute);
    pin["message"]["reactions"][0]["count"] = fires.into();
    pin["message"]["reactions"][0]["count_details"]["normal"] = fires.into();
    pin
}

// Nothing says whether Discord built the page before or after the reaction.
fn six_or_seven(count: u32) -> bool {
    count == 6 || count == 7
}

#[test]
fn a_first_page_keeps_its_counts_over_a_stale_windows_row() {
    let mut state = rows_from_before_the_session();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 10);

    finish(&mut state, ask.unwrap(), &[counted_as(10, 3, 6)], false);

    let count = fires(&state, 10);
    assert!(six_or_seven(count), "{count}");
}

// A live message held beside the stale window arrived in this session and counted it too.
#[test]
fn a_first_page_takes_the_counts_of_a_copy_held_beside_a_stale_window() {
    let mut state = rows_from_before_the_session();
    apply(&mut state, "MESSAGE_CREATE", pinned(40, GENERAL));
    assert_eq!(state.windows.held(id(GENERAL)).len(), 1);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 40);

    finish(&mut state, ask.unwrap(), &[counted(40, 3)], false);

    assert_eq!(fires(&state, 40), 1);
}

// The row above the refresh's page missed the reactions of the time away.
#[test]
fn a_first_page_keeps_its_counts_over_a_row_no_page_read_again_since_the_new_session() {
    let mut state = refreshed_below_a_row_from_before_the_session();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 10);

    finish(&mut state, ask.unwrap(), &[counted_as(10, 3, 6)], false);

    let count = fires(&state, 10);
    assert!(six_or_seven(count), "{count}");
}

#[test]
fn a_first_page_takes_the_counts_of_a_row_the_refresh_read_again() {
    let mut state = refreshed_below_a_row_from_before_the_session();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 20);

    finish(&mut state, ask.unwrap(), &[counted(20, 3)], false);

    assert_eq!(fires(&state, 20), 1);
}

// The gateway's pin is built from the row: it missed the same reactions.
#[test]
fn a_reload_keeps_its_counts_over_a_gateway_pin_built_from_a_row_no_page_read_again() {
    let mut state = refreshed_below_a_row_from_before_the_session();
    load(&mut state, PinsLoad::First, &[], false);
    whole(&mut state, 10, true, "pinned");
    last_pin(&mut state, 5);
    assert_eq!(listed(&state), [10]);
    last_pin(&mut state, 6);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 10);

    finish(
        &mut state,
        ask.unwrap(),
        &[pin(40, 6), counted_as(10, 5, 6)],
        false,
    );

    assert_eq!(listed(&state), [40, 10]);
    let count = fires(&state, 10);
    assert!(six_or_seven(count), "{count}");
}

// The gateway's pin is built from a copy of this session and counted every reaction since, also
// once the window let go of that copy.
#[test]
fn a_reload_takes_the_counts_of_a_gateway_pin_built_from_a_copy_of_this_session() {
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[], false);
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    whole(&mut state, 10, true, "pinned");
    last_pin(&mut state, 5);
    react(&mut state, 10);
    for other in 1..=10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    assert!(state.messages(id(GENERAL)).is_none());
    last_pin(&mut state, 6);
    let (ask, _) = begin(&mut state, PinsLoad::First);
    react(&mut state, 10);

    finish(
        &mut state,
        ask.unwrap(),
        &[pin(40, 6), counted_as(10, 5, 2)],
        false,
    );

    assert_eq!(listed(&state), [40, 10]);
    assert_eq!(fires(&state, 10), 2);
}

#[test]
fn a_reply_target_a_page_carries_keeps_its_newer_text_over_an_edit_while_it_loaded() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, PinsLoad::First);
    update(
        &mut state,
        5,
        json!({"content": "older", "edited_timestamp": iso(at(1))}),
    );
    let mut reply = pinned_reply(21, 3, 5);
    reply["message"]["referenced_message"] = message(5, GENERAL);
    reply["message"]["referenced_message"]["content"] = "newer".into();
    reply["message"]["referenced_message"]["edited_timestamp"] = iso(at(2)).into();

    finish(&mut state, ask.unwrap(), &[reply], false);

    match state.reply_target(id(GENERAL), id(5)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "newer"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_stale_refresh_that_reconciles_a_deleted_message_removes_it_from_pins() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load_page(
        &mut state,
        GENERAL,
        LoadKind::Latest,
        &[100, 101, 102],
        true,
    );
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);
    assert_eq!(listed(&state), [101]);

    apply(&mut state, "READY", ready_value());
    assert!(state.messages(id(GENERAL)).unwrap().stale);
    assert_eq!(listed(&state), [101]);

    load_page(&mut state, GENERAL, LoadKind::Refresh, &[100, 102], true);

    assert_eq!(message_ids(&state, GENERAL), Some(vec![100, 102]));
    assert!(
        listed(&state).is_empty(),
        "deleted message remained in pins: {:?}",
        listed(&state)
    );
}

#[test]
fn finish_pins_reconciles_in_flight_own_reaction_without_doubling_window_copy() {
    use crate::state::ReactionEmoji;

    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load_page(&mut state, GENERAL, LoadKind::Latest, &[101], true);

    let emoji = ReactionEmoji::unicode("👍");
    let mut events = Vec::new();
    state.want_reaction(
        id(GENERAL),
        id(101),
        &emoji,
        crate::state::apply::reactions::OwnChange::React,
        0,
        &mut events,
    );

    // Pins page loads before the reaction PUT finishes, returning pre-toggle reactions: [].
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);

    let pinned_copy = &page(&state).items[0].message;
    assert_eq!(pinned_copy.reactions().len(), 1);
    assert!(pinned_copy.reactions()[0].me);
    assert_eq!(pinned_copy.reactions()[0].normal, 1);

    // Window copy must not be double-incremented.
    let window_copy = state.message(id(GENERAL), id(101)).unwrap();
    assert_eq!(window_copy.reactions().len(), 1);
    assert!(window_copy.reactions()[0].me);
    assert_eq!(window_copy.reactions()[0].normal, 1);
}

#[test]
fn first_reload_overlapping_a_complete_pins_list_keeps_it_ended() {
    let mut state = ready_state();
    // Load two pages to the end: [30, 20] (has_more=true) then [10] (has_more=false).
    load(&mut state, PinsLoad::First, &[pin(30, 3), pin(20, 2)], true);
    load(&mut state, PinsLoad::More, &[pin(10, 1)], false);
    assert_eq!(listed(&state), [30, 20, 10]);
    assert!(!page(&state).has_more);

    // A new pin arrives; First reload returns [40, 30] with has_more=true (overlapping 30).
    last_pin(&mut state, 4);
    load(&mut state, PinsLoad::First, &[pin(40, 4), pin(30, 3)], true);
    assert_eq!(listed(&state), [40, 30, 20, 10]);
    assert!(
        !page(&state).has_more,
        "complete tail should keep has_more false"
    );

    // A second overlapping First reload still finds the list complete and keeps has_more false.
    last_pin(&mut state, 5);
    load(&mut state, PinsLoad::First, &[pin(50, 5), pin(40, 4)], true);
    assert_eq!(listed(&state), [50, 40, 30, 20, 10]);
    assert!(
        !page(&state).has_more,
        "second overlapping reload should still keep has_more false"
    );

    // If a First reload does NOT overlap the confirmed list, has_more must become true.
    last_pin(&mut state, 7);
    load(&mut state, PinsLoad::First, &[pin(70, 7), pin(60, 6)], true);
    assert!(
        page(&state).has_more,
        "gap before confirmed tail needs paging"
    );
}

#[test]
fn finish_pins_with_owed_echo_does_not_clobber_confirmed_discord_state() {
    use crate::state::ReactionEmoji;
    use crate::state::apply::reactions::{OwnChange, ReactionAsk};

    let mut state = ready_state();
    // Pin 101 is loaded in pins only (not in the live window), so finish_pins takes the `!took` path.
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);

    let emoji = ReactionEmoji::unicode("👍");
    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &emoji,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(ReactionAsk {
            add: true,
            burst: false,
        })
    );
    state.want_reaction(
        id(GENERAL),
        id(101),
        &emoji,
        OwnChange::Remove { burst: false },
        0,
        &mut events,
    );
    assert!(!state.reaction_answered(wish.channel, wish.message, &wish.emoji, true));

    // A stale pins reload fetched before PUT landed returns me: false while PUT's echo is owed.
    last_pin(&mut state, 2);
    load(&mut state, PinsLoad::First, &[pin(101, 2)], false);

    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(ReactionAsk {
            add: false,
            burst: false,
        })
    );
    assert!(state.reaction_answered(wish.channel, wish.message, &wish.emoji, false));
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    let pinned_copy = &page(&state).items[0].message;
    assert_eq!(pinned_copy.reactions().len(), 1);
    assert!(pinned_copy.reactions()[0].me);
    assert_eq!(pinned_copy.reactions()[0].normal, 1);
}

#[test]
fn optimistic_reaction_during_in_flight_pins_load_does_not_clobber_discord_truth() {
    use crate::state::ReactionEmoji;
    use crate::state::apply::reactions::{OwnChange, ReactionAsk};

    let put = ReactionAsk {
        add: true,
        burst: false,
    };
    let delete = ReactionAsk {
        add: false,
        burst: false,
    };
    let emoji = ReactionEmoji::unicode("👍");

    // Case 1: Optimistic React during an in-flight pins reload on an unchecked unwindowed pin.
    // replay() puts Missed::Reacted onto the loaded pin copy, but raw wire me: false must keep
    // own.discord false so a refused PUT rolls back to [].
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);
    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, PinsLoad::First);
    let ask = ask.unwrap();

    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &emoji,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(put)
    );

    finish(&mut state, ask, &[pin(101, 2)], false);
    let pinned_copy = &page(&state).items[0].message;
    assert_eq!(pinned_copy.reactions().len(), 1);
    assert!(pinned_copy.reactions()[0].me);

    assert!(
        state.reaction_answered(wish.channel, wish.message, &wish.emoji, false),
        "refused PUT must not be swallowed after pins Missed::Reacted replay"
    );
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    assert!(page(&state).items[0].message.reactions().is_empty());

    // Case 2: Symmetric optimistic Unreact during in-flight pins reload; refused DELETE rolls back.
    let mut confirmed_pin = pin(101, 1);
    confirmed_pin["message"]["reactions"] = json!([{
        "emoji": {"id": null, "name": "👍"},
        "count": 1,
        "count_details": {"normal": 1, "burst": 0},
        "me": true,
        "me_burst": false,
    }]);
    let mut state = ready_state();
    load(
        &mut state,
        PinsLoad::First,
        std::slice::from_ref(&confirmed_pin),
        false,
    );
    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, PinsLoad::First);
    let ask = ask.unwrap();

    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &emoji,
            OwnChange::Unreact,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(delete)
    );

    finish(&mut state, ask, &[confirmed_pin], false);
    assert!(page(&state).items[0].message.reactions().is_empty());

    assert!(
        state.reaction_answered(wish.channel, wish.message, &wish.emoji, false),
        "refused DELETE must not be swallowed after pins Missed::Reacted replay"
    );
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    let pinned_copy = &page(&state).items[0].message;
    assert_eq!(pinned_copy.reactions().len(), 1);
    assert!(pinned_copy.reactions()[0].me);
    assert_eq!(pinned_copy.reactions()[0].normal, 1);

    // Case 3: asked.echoed == true guard on pins reload preserves own.discord = true across a
    // stale unreacted wire response when owed is empty.
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);
    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &emoji,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(put)
    );
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "101",
            "user_id": ME.to_string(),
            "emoji": {"id": null, "name": "👍"},
            "type": 0,
        }),
    );
    state.want_reaction(
        id(GENERAL),
        id(101),
        &emoji,
        OwnChange::Remove { burst: false },
        0,
        &mut events,
    );

    last_pin(&mut state, 2);
    load(&mut state, PinsLoad::First, &[pin(101, 2)], false);

    assert!(!state.reaction_answered(wish.channel, wish.message, &wish.emoji, true));
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(delete)
    );
    assert!(state.reaction_answered(wish.channel, wish.message, &wish.emoji, false));
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    let pinned_copy = &page(&state).items[0].message;
    assert_eq!(pinned_copy.reactions().len(), 1);
    assert!(pinned_copy.reactions()[0].me);
    assert_eq!(pinned_copy.reactions()[0].normal, 1);
}

#[test]
fn stale_pins_page_after_remove_all_does_not_overwrite_live_own_reaction_state() {
    use crate::state::apply::reactions::{OwnChange, ReactionAsk};

    let mut state = ready_state();
    let emoji = ReactionEmoji::unicode("👍");
    let put = ReactionAsk {
        add: true,
        burst: false,
    };
    let mut confirmed_pin = pin(101, 1);
    confirmed_pin["message"]["reactions"] = json!([{
        "emoji": {"id": null, "name": "👍"},
        "count": 1,
        "count_details": {"normal": 1, "burst": 0},
        "me": true,
        "me_burst": false,
    }]);
    load(&mut state, PinsLoad::First, &[confirmed_pin.clone()], false);

    last_pin(&mut state, 2);
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    // Gateway clears reactions while the pins reload is in flight, then user optimistically re-adds.
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "101",
        }),
    );
    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &emoji,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(wish.channel, wish.message, &wish.emoji),
        Some(put)
    );

    // Stale pins response predates REMOVE_ALL and still lists me: true.
    finish(&mut state, ask, &[confirmed_pin], false);
    assert_eq!(page(&state).items[0].message.reactions().len(), 1);

    // Refused PUT must roll back to empty instead of keeping the stale wire state.
    assert!(
        state.reaction_answered(wish.channel, wish.message, &wish.emoji, false),
        "refused PUT must report refusal after stale pins page"
    );
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    assert!(
        page(&state).items[0].message.reactions().is_empty(),
        "stale pins page must not overwrite OwnReaction.discord when live reactions were kept"
    );
}

#[test]
fn unplaced_pin_arriving_during_first_load_keeps_list_behind_after_stale_page() {
    // Case 1: unplaced pin A and live pin B arrive while a First reload is in flight.
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    last_pin(&mut state, 4);
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    // Unplaced pin A at 5, then live pin B (11) at 6 while ask is still in flight.
    last_pin(&mut state, 5);
    whole(&mut state, 11, true, "pinned");
    last_pin(&mut state, 6);

    finish(
        &mut state,
        ask,
        &[pin(4, 4), pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert!(begin(&mut state, PinsLoad::First).0.is_some());

    // Case 2: B's time (4) arrived before begin_pins, unplaced C (5) arrived during First, and
    // B's late MESSAGE_UPDATE consumed one wait during First (must decrement covered_waiting).
    let mut state = three_pins();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    last_pin(&mut state, 4);
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    last_pin(&mut state, 5);
    whole(&mut state, 11, true, "pinned");

    finish(
        &mut state,
        ask,
        &[pin(4, 4), pin(3, 3), pin(2, 2), pin(1, 1)],
        false,
    );
    assert_eq!(page(&state).state, PinsState::NotLoaded);
    assert!(begin(&mut state, PinsLoad::First).0.is_some());
}

#[test]
fn cold_first_pins_load_seeds_heard_so_live_pin_does_not_steal_old_last_pin() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    // Channel already knows of an old pin at minute 5 before the pins list is ever opened.
    last_pin(&mut state, 5);

    let ask = begin(&mut state, PinsLoad::First).0.unwrap();
    // Live pin 11 arrives during the cold load; its MESSAGE_UPDATE must not steal minute 5.
    whole(&mut state, 11, true, "pinned");
    // Pin 11's own CHANNEL_PINS_UPDATE arrives at minute 6 and names it cleanly.
    last_pin(&mut state, 6);
    finish(&mut state, ask, &[pin(3, 5)], false);

    assert_eq!(listed(&state), [11, 3]);
    assert_eq!(pinned_at(&state, 11), at(6));
    assert_eq!(page(&state).state, PinsState::Loaded);
}

#[test]
fn optimistic_reaction_during_pins_load_does_not_overwrite_fresh_page_reactions() {
    use crate::state::apply::reactions::OwnChange;

    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[pin(101, 1)], false);

    last_pin(&mut state, 2);
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    // Optimistic click and rollback while the pins reload is in flight must not record into
    // `list.missed` and make `take_current_reactions` clobber reactions brought by the page.
    let thumb = ReactionEmoji::unicode("👍");
    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &thumb,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    let _ = state.ask_reaction(wish.channel, wish.message, &wish.emoji);
    assert!(state.reaction_answered(wish.channel, wish.message, &wish.emoji, false));
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);

    let mut fresh = pin(101, 2);
    fresh["message"]["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"},
        "count": 1,
        "count_details": {"normal": 1, "burst": 0},
        "me": false,
        "me_burst": false,
    }]);
    finish(&mut state, ask, &[fresh], false);

    let current = page(&state);
    let reactions = current.items[0].message.reactions();
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].emoji, ReactionEmoji::unicode("🔥"));
    assert_eq!(reactions[0].normal, 1);
    assert!(!reactions[0].me);
}

#[test]
fn stale_pins_reload_after_ready_tracks_replayed_reactions_per_emoji() {
    use crate::state::apply::reactions::{OwnChange, ReactionAsk};

    let thumb = ReactionEmoji::unicode("👍");
    let fire = ReactionEmoji::unicode("🔥");
    let put = ReactionAsk {
        add: true,
        burst: false,
    };

    let mut initial = pin(101, 1);
    initial["message"]["reactions"] = json!([
        {
            "emoji": {"id": null, "name": "👍"},
            "count": 1,
            "count_details": {"normal": 1, "burst": 0},
            "me": true,
            "me_burst": false,
        },
        {
            "emoji": {"id": null, "name": "🔥"},
            "count": 1,
            "count_details": {"normal": 1, "burst": 0},
            "me": false,
            "me_burst": false,
        }
    ]);
    let mut state = ready_state();
    load(&mut state, PinsLoad::First, &[initial], false);

    // READY clears confirmed pins so finish_pins takes the replay path instead of take_current_reactions.
    apply(&mut state, "READY", ready_value());
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    // Gateway removes 👍 while the reload is in flight; user clicks 👍 and 🔥 optimistically.
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_EMOJI",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "101",
            "emoji": {"id": null, "name": "👍"},
        }),
    );
    let mut events = Vec::new();
    let thumb_wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &thumb,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(thumb_wish.channel, thumb_wish.message, &thumb_wish.emoji),
        Some(put)
    );
    let fire_wish = state
        .want_reaction(
            id(GENERAL),
            id(101),
            &fire,
            OwnChange::React,
            0,
            &mut events,
        )
        .unwrap();
    assert_eq!(
        state.ask_reaction(fire_wish.channel, fire_wish.message, &fire_wish.emoji),
        Some(put)
    );

    // Wire page predates REMOVE_EMOJI on 👍 (still me: true), while 🔥 already has me: true from elsewhere.
    let mut wire = pin(101, 2);
    wire["message"]["reactions"] = json!([
        {
            "emoji": {"id": null, "name": "👍"},
            "count": 1,
            "count_details": {"normal": 1, "burst": 0},
            "me": true,
            "me_burst": false,
        },
        {
            "emoji": {"id": null, "name": "🔥"},
            "count": 2,
            "count_details": {"normal": 2, "burst": 0},
            "me": true,
            "me_burst": false,
        }
    ]);
    finish(&mut state, ask, &[wire], false);

    // 👍 must keep discord = false from the replayed REMOVE_EMOJI, so a refused PUT rolls back.
    assert!(state.reaction_answered(
        thumb_wish.channel,
        thumb_wish.message,
        &thumb_wish.emoji,
        false,
    ));
    state.settle_reaction(
        thumb_wish.channel,
        thumb_wish.message,
        &thumb_wish.emoji,
        &mut events,
    );

    // 🔥 had no gateway replay, so it synced discord = true from wire and stays on settle.
    assert!(!state.reaction_answered(
        fire_wish.channel,
        fire_wish.message,
        &fire_wish.emoji,
        false,
    ));
    state.settle_reaction(
        fire_wish.channel,
        fire_wish.message,
        &fire_wish.emoji,
        &mut events,
    );

    let current = page(&state);
    let reactions = current.items[0].message.reactions();
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].emoji, fire);
    assert!(reactions[0].me);
    assert_eq!(reactions[0].normal, 2);
}

#[test]
fn stale_pins_resets_waiting_so_post_ready_live_pin_does_not_steal_old_time() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load(&mut state, PinsLoad::First, &[pin(1, 1)], false);
    // An unplaced pin arrives before reconnect, leaving one pending wait at minute 5.
    last_pin(&mut state, 5);

    let mut ready = ready_value();
    for channel in ready["guilds"][0]["channels"].as_array_mut().unwrap() {
        if channel["id"].as_str().and_then(|value| value.parse().ok()) == Some(GENERAL) {
            channel["last_pin_timestamp"] = iso(at(5)).into();
        }
    }
    apply(&mut state, "READY", ready);

    let ask = begin(&mut state, PinsLoad::First).0.unwrap();
    // A new live pin arrives during the post-READY reload before its own CHANNEL_PINS_UPDATE:
    // it must not steal the pre-READY wait's timestamp (minute 5).
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    whole(&mut state, 11, true, "pinned");
    last_pin(&mut state, 6);

    finish(&mut state, ask, &[pin(5, 5), pin(1, 1)], false);

    assert_eq!(listed(&state), [11, 5, 1]);
    assert_eq!(pinned_at(&state, 11), at(6));
    assert_eq!(page(&state).state, PinsState::Loaded);
}

#[test]
fn stale_message_updates_never_roll_back_or_unpin_edited_pins() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());

    let mut edited_pin = pin(10, 2);
    edited_pin["message"]["content"] = "v2".into();
    edited_pin["message"]["edited_timestamp"] = iso(at(5)).into();
    load(&mut state, PinsLoad::First, &[edited_pin], false);

    // 1. Stale older edit and unedited snapshot must leave pin content and edited_timestamp intact.
    let mut events = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "v1",
            "edited_timestamp": iso(at(3)),
        }),
    );
    events.extend(apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "v0",
            "edited_timestamp": null,
        }),
    ));
    assert!(
        !events.iter().any(|event| event.starts_with("PinsChanged")),
        "stale edits must not emit PinsChanged: {events:?}"
    );
    let current = &page(&state).items[0].message;
    assert_eq!(&*current.content, "v2");
    assert_eq!(
        current.edited_timestamp.map(|ts| ts.unix_millis()),
        Some(at(5))
    );

    // 2. Stale pre-edit unpin must not remove the newer edited pin.
    let unpin_events = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "pinned": false,
            "content": "v1",
            "edited_timestamp": iso(at(3)),
        }),
    );
    assert!(
        !unpin_events
            .iter()
            .any(|event| event.starts_with("PinsChanged")),
        "stale unpin must not emit PinsChanged: {unpin_events:?}"
    );
    assert_eq!(listed(&state), [10]);

    // 3. Stale pre-edit pin on a newer edited unpinned window message must not insert a rolled-back copy.
    let mut newer_window = message(20, GENERAL);
    newer_window["content"] = "window v2".into();
    newer_window["edited_timestamp"] = iso(at(6)).into();
    apply(&mut state, "MESSAGE_CREATE", newer_window);
    let pin_events = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "20",
            "channel_id": GENERAL.to_string(),
            "pinned": true,
            "content": "window v1",
            "edited_timestamp": iso(at(4)),
        }),
    );
    assert!(
        !pin_events
            .iter()
            .any(|event| event.starts_with("PinsChanged")),
        "stale pin must not insert rolled-back copy: {pin_events:?}"
    );
    assert_eq!(listed(&state), [10]);
}

#[test]
fn repinned_unchecked_window_message_does_not_double_apply_missed_reactions() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut initial = message(100, GENERAL);
    initial["pinned"] = true.into();
    apply(&mut state, "MESSAGE_CREATE", initial);
    // READY marks the window unchecked while keeping message 100 in it.
    apply(&mut state, "READY", ready_value());

    let ask = begin(&mut state, PinsLoad::First).0.unwrap();
    // Unpin, repin (inserts Pin { live: true, unchecked: true } from unchecked window), then react.
    whole(&mut state, 100, false, "unpinned");
    whole(&mut state, 100, true, "repinned");
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "user_id": "999",
            "channel_id": GENERAL.to_string(),
            "message_id": "100",
            "emoji": {"id": null, "name": "🎉"},
            "burst": false,
        }),
    );

    finish(&mut state, ask, &[pin(100, 1)], false);

    let current = page(&state);
    let reactions = current.items[0].message.reactions();
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].normal, 1);
}

#[test]
fn pin_reloads_unpins_and_deletions_loosen_unwindowed_and_cross_channel_reply_targets() {
    use crate::state::ReplyTarget;

    let reply_pin = |pin_id: u64, target_channel: u64, target_id: u64, minute: i64| {
        json!({
            "pinned_at": iso(at(minute)),
            "message": {
                "id": pin_id.to_string(),
                "channel_id": GENERAL.to_string(),
                "type": 19,
                "content": format!("reply {pin_id}"),
                "timestamp": iso(at(minute)),
                "pinned": true,
                "author": {"id": "7", "username": "user7", "avatar": null},
                "message_reference": {
                    "channel_id": target_channel.to_string(),
                    "message_id": target_id.to_string(),
                },
                "referenced_message": {
                    "id": target_id.to_string(),
                    "channel_id": target_channel.to_string(),
                    "type": 0,
                    "content": format!("target {target_id}"),
                    "timestamp": iso(at(1)),
                    "author": {"id": "8", "username": "user8", "avatar": null},
                }
            }
        })
    };

    // 1. Unwindowed same-channel and cross-channel targets prune to 0 on pins reload without them.
    let other_ch = GENERAL + 50;
    let mut state = ready_state();
    load(
        &mut state,
        PinsLoad::First,
        &[
            reply_pin(200, GENERAL, 10, 2),
            reply_pin(201, other_ch, 11, 3),
        ],
        false,
    );
    assert!(matches!(
        state.reply_target(id(GENERAL), id(10)),
        ReplyTarget::Loaded(_)
    ));
    assert!(matches!(
        state.reply_target(id(other_ch), id(11)),
        ReplyTarget::Loaded(_)
    ));

    // Reload pins empty (e.g. both unpinned offline): both unwindowed targets must prune to NotLoaded.
    last_pin(&mut state, 4);
    load(&mut state, PinsLoad::First, &[], false);
    assert_eq!(
        state.reply_target(id(GENERAL), id(10)),
        ReplyTarget::NotLoaded
    );
    assert_eq!(
        state.reply_target(id(other_ch), id(11)),
        ReplyTarget::NotLoaded
    );

    // 2. Live unpin and live delete prune their unwindowed cross-channel reply targets.
    last_pin(&mut state, 5);
    load(
        &mut state,
        PinsLoad::First,
        &[
            reply_pin(202, other_ch, 12, 5),
            reply_pin(203, other_ch, 13, 6),
        ],
        false,
    );
    assert!(matches!(
        state.reply_target(id(other_ch), id(12)),
        ReplyTarget::Loaded(_)
    ));
    assert!(matches!(
        state.reply_target(id(other_ch), id(13)),
        ReplyTarget::Loaded(_)
    ));

    whole(&mut state, 202, false, "unpinned");
    assert_eq!(
        state.reply_target(id(other_ch), id(12)),
        ReplyTarget::NotLoaded
    );
    assert!(matches!(
        state.reply_target(id(other_ch), id(13)),
        ReplyTarget::Loaded(_)
    ));

    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "203", "channel_id": GENERAL.to_string()}),
    );
    assert_eq!(
        state.reply_target(id(other_ch), id(13)),
        ReplyTarget::NotLoaded
    );
}

#[test]
fn unarchiving_a_thread_with_a_newer_pin_time_says_the_list_fell_behind() {
    let (mut state, started) = a_threads_list_and_its_start_after_a_pin();

    let events = apply(&mut state, "THREAD_UPDATE", started["thread"].clone());

    assert_eq!(state.pins(id(TRIAGE)).state, PinsState::NotLoaded);
    assert_eq!(
        events.iter().filter(|e| *e == &changed(TRIAGE)).count(),
        1,
        "{events:?}"
    );
}

#[test]
fn overflowing_pins_missed_buffer_caps_memory_fails_cleanly_and_shrinks_on_end() {
    let mut state = ready_state();
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();

    let total = crate::state::windows::PINS_MAX_MISSED + 10;
    let ids: Vec<String> = (0..total).map(|n| (100_000 + n).to_string()).collect();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ids, "channel_id": GENERAL.to_string()}),
    );
    assert_eq!(state.windows.pins_missed_capacity(id(GENERAL)), 0);

    // State::finish_pins rejects the overflowed page cleanly without applying pins or threads.
    let mut page_pin = pin(10, 2);
    page_pin["message"]["thread"] = json!({
        "id": "99999",
        "guild_id": G1.to_string(),
        "parent_id": GENERAL.to_string(),
        "type": 11,
        "name": "overflow-thread",
    });
    finish(&mut state, ask, &[page_pin], false);
    assert_eq!(page(&state).state, PinsState::Failed);
    assert!(listed(&state).is_empty());
    assert!(state.channel(id(99999)).is_none());

    // Subsequent retry succeeds cleanly.
    load(&mut state, PinsLoad::First, &[pin(10, 2)], false);
    assert_eq!(page(&state).state, PinsState::Loaded);
    assert_eq!(listed(&state), [10]);

    // Failing or staling after a burst past MISSED_SHRINK_THRESHOLD shrinks backing capacity.
    last_pin(&mut state, 3);
    let ask = begin(&mut state, PinsLoad::First).0.unwrap();
    let burst: Vec<String> = (0..2_000).map(|n| (200_000 + n).to_string()).collect();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": burst, "channel_id": GENERAL.to_string()}),
    );
    assert!(state.windows.pins_missed_capacity(id(GENERAL)) >= 2_000);
    state.fail_pins(ask, &mut Vec::new());
    assert!(state.windows.pins_missed_capacity(id(GENERAL)) <= 1024);

    let _ask = begin(&mut state, PinsLoad::First).0.unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": burst, "channel_id": GENERAL.to_string()}),
    );
    assert!(state.windows.pins_missed_capacity(id(GENERAL)) >= 2_000);
    apply(&mut state, "READY", ready_value());
    assert!(state.windows.pins_missed_capacity(id(GENERAL)) <= 1024);
}

#[test]
fn unformattable_pinned_at_cursor_stops_pagination_cleanly() {
    let mut state = ready_state();
    let mut bad = pin(10, 2);
    bad["pinned_at"] = "9999-12-31T23:59:59.000-01:00".into();

    load(&mut state, PinsLoad::First, &[bad], true);

    assert_eq!(listed(&state), [10]);
    assert!(!page(&state).has_more);
}

#[test]
fn stale_missed_unpin_during_load_does_not_unpin_newer_edited_pin() {
    let mut state = ready_state();
    let ask = state
        .begin_pins(id(GENERAL), PinsLoad::First, &mut Vec::new())
        .unwrap();

    // While the page is in flight, a stale MESSAGE_UPDATE with an older edited_timestamp
    // and pinned: false arrives.
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "v1",
            "edited_timestamp": iso(at(3)),
            "pinned": false,
        }),
    );

    let mut newer_pin = pin(10, 2);
    newer_pin["message"]["content"] = "v2".into();
    newer_pin["message"]["edited_timestamp"] = iso(at(5)).into();
    finish(&mut state, ask, &[newer_pin], false);

    assert_eq!(listed(&state), vec![10]);
    assert_eq!(&*page(&state).items[0].message.content, "v2");
}

#[test]
fn stale_missed_repin_during_load_does_not_suppress_newer_unpin() {
    let mut state = ready_state();
    let ask = state
        .begin_pins(id(GENERAL), PinsLoad::First, &mut Vec::new())
        .unwrap();

    // While the page is in flight: first a real unpin at t=5 arrives, then a stale
    // older snapshot with pinned: true at t=3 arrives.
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "v2",
            "edited_timestamp": iso(at(5)),
            "pinned": false,
        }),
    );
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "v1",
            "edited_timestamp": iso(at(3)),
            "pinned": true,
        }),
    );

    let mut page_pin = pin(10, 2);
    page_pin["message"]["content"] = "v2".into();
    page_pin["message"]["edited_timestamp"] = iso(at(5)).into();
    finish(&mut state, ask, &[page_pin], false);

    assert!(listed(&state).is_empty());
}

#[test]
fn state_reactions_prefers_confirmed_pin_over_unchecked_window_copy() {
    let mut state = rows_from_before_the_session();
    // Window has an unchecked copy of message 10 from the previous session (fires = 1).
    let (ask, _) = begin(&mut state, PinsLoad::First);
    // Fresh confirmed pins page brings updated counts (fires = 6) for message 10.
    finish(&mut state, ask.unwrap(), &[counted_as(10, 3, 6)], false);

    let reactions = state.reactions(id(GENERAL), id(10));
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].normal, 6);
}
