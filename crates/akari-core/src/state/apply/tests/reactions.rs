use super::*;
use crate::state::StarterMessage;
use crate::state::apply::{OwnChange, ReactionAsk, Wanted};
use crate::state::reactions::ReactionEmoji;
use crate::state::windows::StarterFetch;

const FORUM: u64 = 300_000_000_000_000_050;
const POST: u64 = 300_000_000_000_000_060;
const UP: &str = "👍";
const FIRE: &str = "🔥";

type Shown = Vec<(String, u32, u32, bool, bool)>;

fn shown(reactions: &[crate::state::Reaction]) -> Shown {
    reactions
        .iter()
        .map(|reaction| {
            (
                reaction.emoji.name.as_deref().unwrap_or("").to_owned(),
                reaction.normal,
                reaction.burst,
                reaction.me,
                reaction.me_burst,
            )
        })
        .collect()
}

fn one(emoji: &str, normal: u32, me: bool) -> Shown {
    vec![(emoji.to_owned(), normal, 0, me, false)]
}

fn reactions(state: &State, channel: u64, id: u64) -> Shown {
    shown(&state.reactions(Snowflake::new(channel), Snowflake::new(id)))
}

fn reaction(channel: u64, id: u64, user: u64, emoji: &str) -> Value {
    json!({
        "channel_id": channel.to_string(), "message_id": id.to_string(),
        "user_id": user.to_string(), "emoji": {"id": null, "name": emoji}, "type": 0,
    })
}

fn add(state: &mut State, channel: u64, id: u64, user: u64, emoji: &str) -> Vec<String> {
    apply(
        state,
        "MESSAGE_REACTION_ADD",
        reaction(channel, id, user, emoji),
    )
}

fn remove(state: &mut State, channel: u64, id: u64, user: u64, emoji: &str) -> Vec<String> {
    apply(
        state,
        "MESSAGE_REACTION_REMOVE",
        reaction(channel, id, user, emoji),
    )
}

fn changed(channel: u64, id: u64) -> String {
    format!("MessageReactionsChanged({channel}, {id})")
}

fn viewing(channel: u64) -> State {
    let mut state = ready_state();
    state.view_channel(Snowflake::new(channel), &mut Vec::new());
    state
}

fn with_reactions(mut message: Value, reactions: Value) -> Value {
    message["reactions"] = reactions;
    message
}

fn wire_reaction(emoji: &str, normal: u32, me: bool) -> Value {
    json!({
        "emoji": {"id": null, "name": emoji}, "count": normal,
        "count_details": {"normal": normal, "burst": 0}, "me": me, "me_burst": false,
    })
}

fn page(messages: &[Value]) -> Vec<model::Message> {
    messages
        .iter()
        .map(|message| serde_json::from_str(&message.to_string()).unwrap())
        .collect()
}

#[test]
fn a_message_arrives_with_its_reactions_in_discords_order() {
    let mut state = viewing(GENERAL);

    apply(
        &mut state,
        "MESSAGE_CREATE",
        with_reactions(
            message(10, GENERAL),
            json!([wire_reaction(FIRE, 2, true), wire_reaction(UP, 1, false)]),
        ),
    );
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));

    assert_eq!(
        reactions(&state, GENERAL, 10),
        [
            (FIRE.to_owned(), 2, 0, true, false),
            (UP.to_owned(), 1, 0, false, false)
        ]
    );
    let plain = state
        .message(Snowflake::new(GENERAL), Snowflake::new(11))
        .unwrap();
    assert_eq!(plain.reactions, None, "no list for a message without any");
    assert_eq!(reactions(&state, GENERAL, 11), []);
    assert_eq!(reactions(&state, GENERAL, 99), [], "not loaded");
}

#[test]
fn reactions_count_live_and_say_so_with_their_own_event() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let first = add(&mut state, GENERAL, 10, MIRA, UP);
    assert_eq!(first, [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));

    add(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
    let echo = add(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(echo, [] as [&str; 0], "mine is set already");
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));

    add(&mut state, GENERAL, 10, MIRA, FIRE);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 2, true), one(FIRE, 1, false)].concat(),
        "a new emoji goes to the end"
    );

    assert_eq!(
        remove(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)]
    );
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), [] as [&str; 0]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 1, false), one(FIRE, 1, false)].concat()
    );

    remove(&mut state, GENERAL, 10, MIRA, UP);
    assert_eq!(reactions(&state, GENERAL, 10), one(FIRE, 1, false));
    let message = state
        .message(Snowflake::new(GENERAL), Snowflake::new(10))
        .unwrap();
    assert_eq!(message.reactions().len(), 1, "the record has them too");
}

#[test]
fn a_burst_reaction_counts_apart() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let burst = |user: u64, kind: Value| {
        let mut data = reaction(GENERAL, 10, user, UP);
        data.as_object_mut().unwrap().remove("type");
        data.as_object_mut().unwrap().extend(
            kind.as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        data
    };

    add(&mut state, GENERAL, 10, MIRA, UP);
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        burst(ME, json!({"type": 1})),
    );
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        burst(MIRA, json!({"burst": true})),
    );
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 1, 2, false, true)]
    );

    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE",
        burst(ME, json!({"type": 1})),
    );
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 1, 1, false, false)]
    );
}

// Only types 0 and 1 have pills; a poll vote (2), a sound (3) or a later type has none.
#[test]
fn a_reaction_of_another_type_changes_no_pill() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let typed = |user: u64, kind: u64| {
        let mut data = reaction(GENERAL, 10, user, FIRE);
        data["type"] = kind.into();
        data
    };

    for kind in [2, 3, 9] {
        let added = apply(&mut state, "MESSAGE_REACTION_ADD", typed(MIRA, kind));
        assert_eq!(added, [] as [&str; 0], "type {kind}");
        apply(&mut state, "MESSAGE_REACTION_ADD", typed(ME, kind));
    }
    assert_eq!(reactions(&state, GENERAL, 10), []);

    add(&mut state, GENERAL, 10, MIRA, FIRE);
    for kind in [2, 3, 9] {
        let removed = apply(&mut state, "MESSAGE_REACTION_REMOVE", typed(MIRA, kind));
        assert_eq!(removed, [] as [&str; 0], "type {kind}");
    }
    assert_eq!(reactions(&state, GENERAL, 10), one(FIRE, 1, false));
}

#[test]
fn removals_of_an_emoji_and_of_all_reach_the_message() {
    let mut state = viewing(GENERAL);
    apply(
        &mut state,
        "MESSAGE_CREATE",
        with_reactions(
            message(10, GENERAL),
            json!([wire_reaction(FIRE, 2, true), wire_reaction(UP, 1, false)]),
        ),
    );
    let target = json!({"channel_id": GENERAL.to_string(), "message_id": "10"});
    let mut emoji = target.clone();
    emoji["emoji"] = json!({"id": null, "name": FIRE});

    let events = apply(&mut state, "MESSAGE_REACTION_REMOVE_EMOJI", emoji.clone());
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    assert_eq!(
        apply(&mut state, "MESSAGE_REACTION_REMOVE_EMOJI", emoji),
        [] as [&str; 0]
    );

    let events = apply(&mut state, "MESSAGE_REACTION_REMOVE_ALL", target.clone());
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), []);
    let message = state
        .message(Snowflake::new(GENERAL), Snowflake::new(10))
        .unwrap();
    assert_eq!(message.reactions, None);
    assert_eq!(
        apply(&mut state, "MESSAGE_REACTION_REMOVE_ALL", target),
        [] as [&str; 0]
    );
}

#[test]
fn a_debounced_batch_adds_each_user_once() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, ME, UP);

    let events = apply(
        &mut state,
        "MESSAGE_REACTION_ADD_MANY",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "10",
            "reactions": [
                {"users": [ME.to_string(), MIRA.to_string(), "100000000000000009"],
                 "emoji": {"id": null, "name": UP}},
                {"users": [MIRA.to_string()], "emoji": {"id": null, "name": FIRE}},
            ],
        }),
    );

    assert_eq!(events, [changed(GENERAL, 10)], "one event for the batch");
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 3, true), one(FIRE, 1, false)].concat()
    );
}

#[test]
fn an_edit_keeps_the_reactions() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, MIRA, UP);

    let events = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10", "channel_id": GENERAL.to_string(), "content": "edited",
            "edited_timestamp": "2026-10-08T12:00:00+00:00", "reactions": [],
        }),
    );

    assert_eq!(events, ["MessageUpdated(10)"]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
}

#[test]
fn a_page_that_brings_the_message_again_replaces_its_reactions() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10, 11], true);
    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 11, MIRA, UP);

    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 2, &mut events)
        .unwrap();
    let fresh = [
        with_reactions(message(10, GENERAL), json!([wire_reaction(FIRE, 4, true)])),
        message(11, GENERAL),
    ];
    state.finish_load(ticket, page(&fresh), true, &mut events);

    let events: Vec<String> = events.iter().map(describe).collect();
    assert!(
        events.contains(&"MessageUpdated(10)".to_owned()),
        "{events:?}"
    );
    assert_eq!(reactions(&state, GENERAL, 10), one(FIRE, 4, true));
    assert_eq!(reactions(&state, GENERAL, 11), []);
}

// Discord's order: a message's create, then its reactions. A page can be ahead of both.
#[test]
fn a_create_after_a_page_that_was_ahead_of_it_counts_others_reactions_once() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let ahead = with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 1, false)]));
    state.finish_load(ticket, page(&[ahead]), true, &mut events);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));

    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, MIRA, UP);

    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
}

// The same with the user's own reaction, made elsewhere: its dispatch finds the flag set.
#[test]
fn a_create_after_a_page_that_was_ahead_of_it_counts_the_users_reaction_once() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let ahead = with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 2, true)]));
    state.finish_load(ticket, page(&[ahead]), true, &mut events);

    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "the user's own stays"
    );
    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 10, ME, UP);

    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
}

fn card(state: &State) -> Shown {
    match state.post_preview(Snowflake::new(POST)) {
        Some(crate::state::PostPreview::Loaded(message)) => shown(message.reactions()),
        other => panic!("expected a first message, got {other:?}"),
    }
}

// A post's card keeps the same of what post-data brought ahead of the create.
#[test]
fn a_create_after_post_data_that_was_ahead_of_it_keeps_the_users_reaction_on_the_card() {
    let mut state = forum_post();
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum, batch) = state.next_post_batch().unwrap();
    let ahead = with_reactions(message(POST, POST), json!([wire_reaction(UP, 2, true)]));
    let answer = serde_json::from_str(
        &json!({"threads": {POST.to_string(): {"first_message": ahead, "owner": null}}})
            .to_string(),
    )
    .unwrap();
    state.finish_post_batch(forum, &batch, Some(answer), &mut Vec::new());
    assert_eq!(card(&state), one(UP, 2, true));

    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    assert_eq!(card(&state), one(UP, 1, true), "the user's own stays");
    add(&mut state, POST, POST, MIRA, UP);
    add(&mut state, POST, POST, ME, UP);

    assert_eq!(card(&state), one(UP, 2, true));
}

// Without a copy of its own the card shows the window's.
#[test]
fn a_create_keeps_the_users_reaction_on_a_card_that_showed_the_windows_copy() {
    let mut state = forum_post();
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(POST), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let ahead = with_reactions(message(POST, POST), json!([wire_reaction(UP, 2, true)]));
    state.finish_load(ticket, page(&[ahead]), true, &mut events);
    assert_eq!(card(&state), one(UP, 2, true));

    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));

    assert_eq!(card(&state), one(UP, 1, true));
    assert_eq!(reactions(&state, POST, POST), one(UP, 1, true));
}

// A search's copy, unlike a create, comes with the message's reactions.
#[test]
fn a_searchs_first_message_brings_its_reactions_to_the_card() {
    let mut state = forum_post();
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    add(&mut state, POST, POST, ME, UP);
    let found = with_reactions(
        message(POST, POST),
        json!([wire_reaction(UP, 3, true), wire_reaction(FIRE, 1, false)]),
    );
    let results: model::ThreadSearchResults = serde_json::from_str(
        &json!({"threads": [], "members": [], "first_messages": [found], "has_more": false})
            .to_string(),
    )
    .unwrap();

    let generation = state.generation();
    state.keep_found_threads(results, generation, &mut Vec::new());

    assert_eq!(
        card(&state),
        [one(UP, 3, true), one(FIRE, 1, false)].concat()
    );
}

#[test]
fn a_reaction_for_a_message_no_one_shows_changes_nothing() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    assert_eq!(add(&mut state, GENERAL, 99, MIRA, UP), [] as [&str; 0]);
    assert_eq!(add(&mut state, VOICE, 10, MIRA, UP), [] as [&str; 0]);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

// The other user of a DM reacts with an emoji at most once: a second add is Discord repeating.
#[test]
fn a_dms_other_user_counts_once() {
    let mut state = viewing(DM);
    apply(&mut state, "MESSAGE_CREATE", dm_message(10, DM));

    add(&mut state, DM, 10, MIRA, UP);
    let repeated = add(&mut state, DM, 10, MIRA, UP);
    add(&mut state, DM, 10, ME, UP);

    assert_eq!(repeated, [] as [&str; 0]);
    assert_eq!(reactions(&state, DM, 10), one(UP, 2, true));

    let mut state = viewing(GROUP);
    apply(&mut state, "MESSAGE_CREATE", dm_message(10, GROUP));
    add(&mut state, GROUP, 10, MIRA, UP);
    add(&mut state, GROUP, 10, 100_000_000_000_000_003, UP);
    assert_eq!(reactions(&state, GROUP, 10), one(UP, 2, false));
}

// The copies of a message that take a reaction, each with the read that shows it.

struct Copy {
    name: &'static str,
    state: State,
    channel: u64,
    id: u64,
    read: fn(&State) -> Shown,
}

const ORIGIN: u64 = 400_000_000_000_000_019;

fn starter_row(with_origin: bool) -> Value {
    let mut starter = message(400_000_000_000_000_021, THREAD);
    starter["type"] = 21.into();
    starter["message_reference"] = json!({
        "message_id": ORIGIN.to_string(), "channel_id": GENERAL.to_string(),
    });
    if with_origin {
        starter["referenced_message"] = message(ORIGIN, GENERAL);
    }
    starter
}

fn starter_reactions(state: &State) -> Shown {
    match state.starter_message(Snowflake::new(THREAD)) {
        Some(StarterMessage::Loaded(message)) => shown(message.reactions()),
        other => panic!("expected a loaded starter, got {other:?}"),
    }
}

fn forum_post() -> State {
    let mut state = ready_state();
    let mut forum = fixture(include_str!(
        "../../../../tests/fixtures/channel_guild_text.json"
    ));
    forum["id"] = FORUM.to_string().into();
    forum["type"] = 15.into();
    apply(&mut state, "CHANNEL_CREATE", forum);
    let mut post = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    post["id"] = POST.to_string().into();
    post["parent_id"] = FORUM.to_string().into();
    apply(&mut state, "THREAD_CREATE", post);
    state.open_forum(Some(Snowflake::new(FORUM)), &mut Vec::new());
    state
}

fn copies() -> Vec<Copy> {
    let mut window = viewing(GENERAL);
    apply(&mut window, "MESSAGE_CREATE", message(10, GENERAL));

    // Held until its stale window is refreshed.
    let mut held = viewing(GENERAL);
    held.windows.mark_stale(&mut Vec::new());
    apply(&mut held, "MESSAGE_CREATE", message(10, GENERAL));
    assert_eq!(held.windows.held(Snowflake::new(GENERAL)).len(), 1);

    let mut latest = ready_state();
    apply(&mut latest, "MESSAGE_CREATE", message(10, THREAD));
    assert!(latest.latest_message(Snowflake::new(THREAD)).is_some());

    let mut preview = forum_post();
    apply(&mut preview, "MESSAGE_CREATE", message(POST, POST));
    assert!(preview.post_preview(Snowflake::new(POST)).is_some());

    let mut fetched = viewing(THREAD);
    apply(&mut fetched, "MESSAGE_CREATE", starter_row(false));
    let thread = Snowflake::new(THREAD);
    let ask = fetched.starter_to_fetch(thread).unwrap();
    let origin = page(&[message(ORIGIN, GENERAL)]).remove(0);
    fetched.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());

    let mut sent_along = viewing(THREAD);
    apply(&mut sent_along, "MESSAGE_CREATE", starter_row(true));

    let mut pins = ready_state();
    pinned_only(&mut pins, GENERAL, &[message(10, GENERAL)]);

    vec![
        Copy {
            name: "window",
            state: window,
            channel: GENERAL,
            id: 10,
            read: |state| reactions(state, GENERAL, 10),
        },
        Copy {
            name: "held",
            state: held,
            channel: GENERAL,
            id: 10,
            read: |state| shown(state.windows.held(Snowflake::new(GENERAL))[0].reactions()),
        },
        Copy {
            name: "thread box latest",
            state: latest,
            channel: THREAD,
            id: 10,
            read: |state| {
                shown(
                    state
                        .latest_message(Snowflake::new(THREAD))
                        .unwrap()
                        .reactions(),
                )
            },
        },
        Copy {
            name: "post preview",
            state: preview,
            channel: POST,
            id: POST,
            read: |state| match state.post_preview(Snowflake::new(POST)) {
                Some(crate::state::PostPreview::Loaded(message)) => shown(message.reactions()),
                other => panic!("expected a preview, got {other:?}"),
            },
        },
        Copy {
            name: "fetched starter",
            state: fetched,
            channel: GENERAL,
            id: ORIGIN,
            read: starter_reactions,
        },
        Copy {
            name: "starter sent along",
            state: sent_along,
            channel: GENERAL,
            id: ORIGIN,
            read: starter_reactions,
        },
        Copy {
            name: "pins list",
            state: pins,
            channel: GENERAL,
            id: 10,
            read: |state| {
                shown(
                    state.pins(Snowflake::new(GENERAL)).items[0]
                        .message
                        .reactions(),
                )
            },
        },
    ]
}

#[test]
fn every_copy_of_a_message_takes_every_reaction_dispatch() {
    for mut copy in copies() {
        let Copy {
            name, channel, id, ..
        } = copy;
        let state = &mut copy.state;
        let read = copy.read;
        let target = json!({"channel_id": channel.to_string(), "message_id": id.to_string()});

        add(state, channel, id, MIRA, UP);
        assert_eq!(read(state), one(UP, 1, false), "{name}: add");

        add(state, channel, id, ME, UP);
        add(state, channel, id, ME, UP);
        assert_eq!(read(state), one(UP, 2, true), "{name}: my add, once");

        remove(state, channel, id, MIRA, UP);
        assert_eq!(read(state), one(UP, 1, true), "{name}: remove");

        remove(state, channel, id, ME, UP);
        remove(state, channel, id, ME, UP);
        assert_eq!(read(state), [], "{name}: my removal, once");

        let mut many = target.clone();
        many["reactions"] = json!([
            {"users": [MIRA.to_string(), ME.to_string()], "emoji": {"id": null, "name": UP}},
            {"users": [MIRA.to_string()], "emoji": {"id": null, "name": FIRE}},
        ]);
        apply(state, "MESSAGE_REACTION_ADD_MANY", many);
        assert_eq!(
            read(state),
            [one(UP, 2, true), one(FIRE, 1, false)].concat(),
            "{name}: add many"
        );

        let mut emoji = target.clone();
        emoji["emoji"] = json!({"id": null, "name": UP});
        apply(state, "MESSAGE_REACTION_REMOVE_EMOJI", emoji);
        assert_eq!(read(state), one(FIRE, 1, false), "{name}: remove emoji");

        apply(state, "MESSAGE_REACTION_REMOVE_ALL", target);
        assert_eq!(read(state), [], "{name}: remove all");
    }
}

// The read by IDs finds every copy that something shows; a held message isn't shown yet.
#[test]
fn reactions_reads_every_copy() {
    for mut copy in copies() {
        let Copy {
            name, channel, id, ..
        } = copy;

        add(&mut copy.state, channel, id, MIRA, UP);

        let expected = if name == "held" {
            vec![]
        } else {
            one(UP, 1, false)
        };
        assert_eq!(reactions(&copy.state, channel, id), expected, "{name}");
        assert_eq!((copy.read)(&copy.state), one(UP, 1, false), "{name}");
    }
}

#[test]
fn every_copy_keeps_its_reactions_over_an_edit() {
    for mut copy in copies() {
        let Copy {
            name, channel, id, ..
        } = copy;
        add(&mut copy.state, channel, id, MIRA, UP);

        apply(
            &mut copy.state,
            "MESSAGE_UPDATE",
            json!({
                "id": id.to_string(), "channel_id": channel.to_string(), "content": "edited",
                "edited_timestamp": "2026-10-08T12:00:00+00:00",
            }),
        );

        assert_eq!((copy.read)(&copy.state), one(UP, 1, false), "{name}");
    }
}

#[test]
fn each_copy_tells_what_shows_it() {
    let events: Vec<(&str, Vec<String>)> = copies()
        .into_iter()
        .map(|mut copy| {
            let events = add(&mut copy.state, copy.channel, copy.id, MIRA, UP);
            (copy.name, events)
        })
        .collect();

    assert_eq!(
        events,
        [
            ("window", vec![changed(GENERAL, 10)]),
            ("held", vec![]),
            ("thread box latest", vec![]),
            ("post preview", vec![format!("PostPreviewChanged({POST})")]),
            ("fetched starter", vec![]),
            ("starter sent along", vec![]),
            ("pins list", vec![format!("PinsChanged({GENERAL})")]),
        ]
    );
}

// The official client draws a thread's starter row without reactions (module 875282): the row
// reads none and is told of none, whatever the original or the row itself has.
#[test]
fn a_starter_row_shows_no_reactions() {
    let row = 400_000_000_000_000_021_u64;
    let mut state = viewing(THREAD);
    let mut sent = starter_row(true);
    sent["reactions"] = json!([wire_reaction(FIRE, 1, false)]);
    sent["referenced_message"]["reactions"] = json!([wire_reaction(UP, 1, true)]);
    apply(&mut state, "MESSAGE_CREATE", sent);
    assert_eq!(starter_reactions(&state), one(UP, 1, true));
    assert_eq!(reactions(&state, THREAD, row), []);

    let copy_only = add(&mut state, GENERAL, ORIGIN, MIRA, UP);
    assert_eq!(copy_only, [] as [&str; 0]);
    assert_eq!(
        starter_reactions(&state),
        one(UP, 2, true),
        "the copy follows"
    );

    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(ORIGIN, GENERAL));
    let in_parent = add(&mut state, GENERAL, ORIGIN, MIRA, FIRE);

    assert_eq!(in_parent, [changed(GENERAL, ORIGIN)]);
    assert_eq!(reactions(&state, GENERAL, ORIGIN), one(FIRE, 1, false));
    assert_eq!(reactions(&state, THREAD, row), []);
    assert!(
        state
            .reactions_of(Snowflake::new(THREAD), &[Snowflake::new(row)])
            .is_empty()
    );
}

#[test]
fn a_starter_row_without_its_message_shows_no_reactions_either() {
    let row = 400_000_000_000_000_021_u64;
    let mut state = viewing(THREAD);
    let mut sent = starter_row(false);
    sent["reactions"] = json!([wire_reaction(FIRE, 1, false)]);
    apply(&mut state, "MESSAGE_CREATE", sent);
    assert_eq!(
        state.starter_message(Snowflake::new(THREAD)),
        Some(StarterMessage::Loading)
    );

    assert_eq!(reactions(&state, THREAD, row), []);
}

// A post's card reads its window's first message when post-data brought none.
#[test]
fn a_card_reading_the_posts_window_is_told() {
    let mut state = forum_post();
    state.open_forum(None, &mut Vec::new());
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    state.open_forum(Some(Snowflake::new(FORUM)), &mut Vec::new());

    let mut events = add(&mut state, POST, POST, MIRA, UP);
    events.sort();

    assert_eq!(
        events,
        [changed(POST, POST), format!("PostPreviewChanged({POST})")]
    );
}

#[test]
fn a_repeated_add_or_another_messages_reaction_tells_no_card() {
    let mut state = forum_post();
    state.open_forum(None, &mut Vec::new());
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    apply(&mut state, "MESSAGE_CREATE", message(POST + 1, POST));
    state.open_forum(Some(Snowflake::new(FORUM)), &mut Vec::new());
    let card = format!("PostPreviewChanged({POST})");
    assert!(add(&mut state, POST, POST, ME, UP).contains(&card));

    let repeated = add(&mut state, POST, POST, ME, UP);
    let another = add(&mut state, POST, POST + 1, MIRA, UP);

    assert_eq!(repeated, [] as [&str; 0]);
    assert_eq!(another, [changed(POST, POST + 1)]);
}

// The debounced batch is counted like single adds: Discord may repeat the other user's.
#[test]
fn a_dm_batch_counts_the_other_user_once() {
    let mut state = viewing(DM);
    apply(&mut state, "MESSAGE_CREATE", dm_message(10, DM));
    add(&mut state, DM, 10, MIRA, UP);

    let events = apply(
        &mut state,
        "MESSAGE_REACTION_ADD_MANY",
        json!({
            "channel_id": DM.to_string(), "message_id": "10",
            "reactions": [
                {"users": [MIRA.to_string()], "emoji": {"id": null, "name": UP}},
            ],
        }),
    );
    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(reactions(&state, DM, 10), one(UP, 1, false));

    apply(
        &mut state,
        "MESSAGE_REACTION_ADD_MANY",
        json!({
            "channel_id": DM.to_string(), "message_id": "10",
            "reactions": [
                {"users": [ME.to_string(), MIRA.to_string()], "emoji": {"id": null, "name": UP}},
                {"users": [MIRA.to_string(), ME.to_string()], "emoji": {"id": null, "name": FIRE}},
            ],
        }),
    );
    assert_eq!(
        reactions(&state, DM, 10),
        [one(UP, 2, true), one(FIRE, 2, true)].concat()
    );
}

const PARTY: u64 = 800_000_000_000_000_001;

fn custom(channel: u64, id: u64, user: u64, emoji: u64, name: Value) -> Value {
    json!({
        "channel_id": channel.to_string(), "message_id": id.to_string(),
        "user_id": user.to_string(), "emoji": {"id": emoji.to_string(), "name": name}, "type": 0,
    })
}

// A custom emoji is its ID: a rename or a missing name is the same reaction, another emoji of
// the same name is not.
#[test]
fn custom_emoji_are_counted_by_their_id() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let read = |state: &State| -> Vec<(Option<u64>, String, u32)> {
        state
            .reactions(Snowflake::new(GENERAL), Snowflake::new(10))
            .iter()
            .map(|reaction| {
                (
                    reaction.emoji.id.map(|id| id.get()),
                    reaction.emoji.name.as_deref().unwrap_or("").to_owned(),
                    reaction.normal,
                )
            })
            .collect()
    };

    for (user, emoji, name) in [
        (MIRA, PARTY, json!("party")),
        (ME, PARTY, json!("renamed")),
        (100_000_000_000_000_003, PARTY, Value::Null),
        (MIRA, PARTY + 1, json!("party")),
    ] {
        let add = custom(GENERAL, 10, user, emoji, name);
        apply(&mut state, "MESSAGE_REACTION_ADD", add);
    }
    assert_eq!(
        read(&state),
        [
            (Some(PARTY), "party".to_owned(), 3),
            (Some(PARTY + 1), "party".to_owned(), 1)
        ]
    );

    let renamed = custom(GENERAL, 10, MIRA, PARTY, json!("renamed"));
    apply(&mut state, "MESSAGE_REACTION_REMOVE", renamed);
    assert_eq!(read(&state)[0], (Some(PARTY), "party".to_owned(), 2));

    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_EMOJI",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "10",
            "emoji": {"id": PARTY.to_string(), "name": null},
        }),
    );
    assert_eq!(read(&state), [(Some(PARTY + 1), "party".to_owned(), 1)]);
}

// A page asked before a reaction came may lack it; the reaction is put over the page.
#[test]
fn a_reaction_during_a_load_is_replayed_over_the_page() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();

    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 10, ME, FIRE);
    remove(&mut state, GENERAL, 11, MIRA, UP);
    let stale = [
        message(10, GENERAL),
        with_reactions(message(11, GENERAL), json!([wire_reaction(UP, 2, false)])),
    ];
    state.finish_load(ticket, page(&stale), true, &mut events);

    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 1, false), one(FIRE, 1, true)].concat()
    );
    assert_eq!(reactions(&state, GENERAL, 11), one(UP, 1, false));
}

#[test]
fn removals_of_an_emoji_and_of_all_during_a_load_are_put_over_the_page() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();

    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_EMOJI",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "10",
            "emoji": {"id": null, "name": FIRE},
        }),
    );
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({"channel_id": GENERAL.to_string(), "message_id": "11"}),
    );
    let stale = [
        with_reactions(
            message(10, GENERAL),
            json!([wire_reaction(FIRE, 2, true), wire_reaction(UP, 1, false)]),
        ),
        with_reactions(message(11, GENERAL), json!([wire_reaction(UP, 2, false)])),
        with_reactions(message(12, GENERAL), json!([wire_reaction(FIRE, 1, false)])),
    ];
    state.finish_load(ticket, page(&stale), true, &mut events);

    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    assert_eq!(reactions(&state, GENERAL, 11), []);
    assert_eq!(reactions(&state, GENERAL, 12), one(FIRE, 1, false));
}

// A stale window's copy missed what came while the session was away, so it can't stand in
// for the page: the reaction goes over what the page brought.
#[test]
fn a_reaction_during_a_stale_reload_is_put_over_the_page() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    state.windows.mark_stale(&mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 2, &mut events)
        .unwrap();

    add(&mut state, GENERAL, 10, MIRA, UP);
    let fresh = with_reactions(message(10, GENERAL), json!([wire_reaction(FIRE, 4, true)]));
    state.finish_load(ticket, page(&[fresh]), true, &mut events);

    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(FIRE, 4, true), one(UP, 1, false)].concat()
    );
}

// A message that came while a load ran waits beside the window and counts its reactions there.
#[test]
fn a_reaction_on_a_held_message_survives_the_page() {
    for page_has_it in [false, true] {
        let mut state = viewing(GENERAL);
        let general = Snowflake::new(GENERAL);
        let mut events = Vec::new();
        let around = state
            .begin_load(
                general,
                LoadKind::Around(Snowflake::new(20)),
                1,
                &mut events,
            )
            .unwrap();
        let middle = page(&[message(10, GENERAL), message(20, GENERAL)]);
        state.finish_load(around, middle, false, &mut events);
        let latest = state
            .begin_load(general, LoadKind::Latest, 2, &mut events)
            .unwrap();
        apply(&mut state, "MESSAGE_CREATE", message(30, GENERAL));
        assert_eq!(state.windows.held(general).len(), 1);

        add(&mut state, GENERAL, 30, MIRA, UP);
        let fresh = if page_has_it {
            with_reactions(message(30, GENERAL), json!([wire_reaction(UP, 1, false)]))
        } else {
            message(30, GENERAL)
        };
        state.finish_load(latest, page(&[fresh]), true, &mut events);

        assert_eq!(message_ids(&state, GENERAL), Some(vec![30]));
        assert_eq!(
            reactions(&state, GENERAL, 30),
            one(UP, 1, false),
            "page has it: {page_has_it}"
        );
    }
}

// A message that arrived in this session counted every reaction since, stale window or not.
#[test]
fn a_held_message_of_this_session_keeps_its_own_count_over_a_stale_refresh() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    state.windows.mark_stale(&mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 2, &mut events)
        .unwrap();
    apply(&mut state, "MESSAGE_CREATE", message(30, GENERAL));
    assert_eq!(state.windows.held(Snowflake::new(GENERAL)).len(), 1);

    add(&mut state, GENERAL, 30, MIRA, UP);
    let fresh = [
        message(10, GENERAL),
        with_reactions(message(30, GENERAL), json!([wire_reaction(UP, 1, false)])),
    ];
    state.finish_load(ticket, page(&fresh), true, &mut events);

    assert_eq!(reactions(&state, GENERAL, 30), one(UP, 1, false));
}

// The window's own copy counted every reaction since it was current: where the page brings a
// message it has, the copy's reactions are exact, whether or not the page had the reaction.
#[test]
fn a_reaction_during_a_reload_is_never_counted_twice() {
    for page_has_it in [false, true] {
        let mut state = viewing(GENERAL);
        load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
        let mut events = Vec::new();
        let ticket = state
            .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 2, &mut events)
            .unwrap();

        add(&mut state, GENERAL, 10, MIRA, UP);
        let fresh = if page_has_it {
            with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 1, false)]))
        } else {
            message(10, GENERAL)
        };
        state.finish_load(ticket, page(&[fresh]), true, &mut events);

        assert_eq!(
            reactions(&state, GENERAL, 10),
            one(UP, 1, false),
            "page has it: {page_has_it}"
        );
    }
}

// Rows 10 and 20 from before a new session, and the Newer page that brought the window back to
// the present without reading them again.
fn back_at_the_present_after_a_new_session() -> State {
    let mut state = viewing(GENERAL);
    let general = Snowflake::new(GENERAL);
    let mut events = Vec::new();
    let around = state
        .begin_load(
            general,
            LoadKind::Around(Snowflake::new(20)),
            1,
            &mut events,
        )
        .unwrap();
    let middle = page(&[message(10, GENERAL), message(20, GENERAL)]);
    state.finish_load(around, middle, false, &mut events);
    apply(&mut state, "READY", ready_value());
    assert!(state.messages(general).unwrap().stale);
    let newer = state
        .begin_load(general, LoadKind::Newer, 2, &mut events)
        .unwrap();
    state.finish_load(newer, page(&[message(30, GENERAL)]), true, &mut events);
    let window = state.messages(general).unwrap();
    assert!(window.latest && !window.stale);
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10, 20, 30]));
    state
}

// Nothing says whether Discord built the page before or after the reaction.
fn six_or_seven(counted: &Shown) -> bool {
    *counted == one(UP, 6, false) || *counted == one(UP, 7, false)
}

// A Newer page that reaches the present ends a window's staleness without reading its older
// rows again: what they count is from before the session and can't stand in for a page's.
#[test]
fn a_row_no_page_read_again_since_the_new_session_never_replaces_the_pages_reactions() {
    let mut state = back_at_the_present_after_a_new_session();
    let mut events = Vec::new();
    let latest = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 3, &mut events)
        .unwrap();

    add(&mut state, GENERAL, 20, MIRA, UP);
    let fresh = [
        message(10, GENERAL),
        with_reactions(message(20, GENERAL), json!([wire_reaction(UP, 6, false)])),
        message(30, GENERAL),
    ];
    state.finish_load(latest, page(&fresh), true, &mut events);

    let counted = reactions(&state, GENERAL, 20);
    assert!(six_or_seven(&counted), "{counted:?}");
}

// Once a page read such a row again, its count is exact like any row's of this session.
#[test]
fn a_row_a_page_read_again_since_the_new_session_is_current() {
    let mut state = back_at_the_present_after_a_new_session();
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10, 20, 30], true);
    let mut events = Vec::new();
    let latest = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 4, &mut events)
        .unwrap();

    add(&mut state, GENERAL, 20, MIRA, UP);
    let fresh = [
        message(10, GENERAL),
        with_reactions(message(20, GENERAL), json!([wire_reaction(UP, 1, false)])),
        message(30, GENERAL),
    ];
    state.finish_load(latest, page(&fresh), true, &mut events);

    assert_eq!(reactions(&state, GENERAL, 20), one(UP, 1, false));
}

// A refresh reads the newest messages alone: the rows of its page are current again, one above
// it is still from before the session.
#[test]
fn a_refresh_makes_only_the_rows_of_its_page_current() {
    let mut state = viewing(GENERAL);
    let general = Snowflake::new(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10, 20, 30], true);
    apply(&mut state, "READY", ready_value());
    load_page(&mut state, GENERAL, LoadKind::Refresh, &[20, 30], false);
    let window = state.messages(general).unwrap();
    assert!(window.latest && !window.stale);
    assert_eq!(message_ids(&state, GENERAL), Some(vec![10, 20, 30]));
    let mut events = Vec::new();
    let latest = state
        .begin_load(general, LoadKind::Latest, 2, &mut events)
        .unwrap();

    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 20, MIRA, UP);
    let fresh = [
        with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 6, false)])),
        with_reactions(message(20, GENERAL), json!([wire_reaction(UP, 1, false)])),
        message(30, GENERAL),
    ];
    state.finish_load(latest, page(&fresh), true, &mut events);

    let above = reactions(&state, GENERAL, 10);
    assert!(six_or_seven(&above), "{above:?}");
    assert_eq!(reactions(&state, GENERAL, 20), one(UP, 1, false));
}

// The disk's copy of a channel is from an earlier session, like a stale window's rows.
#[test]
fn a_reaction_during_the_first_page_over_cached_rows_is_put_over_the_page() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let row = page(&[message(10, GENERAL)]).remove(0);
    let row = Message::from_wire(row.into(), &mut |user| {
        Arc::new(crate::state::User::from_wire(user))
    });
    let cached = crate::state::CachedMessages {
        messages: vec![Arc::new(row)],
        ..Default::default()
    };
    state.fill_from_cache(ticket, cached, &mut events);

    add(&mut state, GENERAL, 10, MIRA, UP);
    let fresh = with_reactions(message(10, GENERAL), json!([wire_reaction(FIRE, 4, true)]));
    state.finish_load(ticket, page(&[fresh]), true, &mut events);

    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(FIRE, 4, true), one(UP, 1, false)].concat()
    );
}

// A reaction that came before a load began is in its page; only the loads already running
// when it came may lack it.
#[test]
fn a_reaction_is_replayed_only_over_the_loads_that_ran_when_it_came() {
    for add_it in [true, false] {
        let mut state = viewing(GENERAL);
        let general = Snowflake::new(GENERAL);
        let mut events = Vec::new();
        let around = state
            .begin_load(
                general,
                LoadKind::Around(Snowflake::new(20)),
                1,
                &mut events,
            )
            .unwrap();
        let middle = page(&[message(10, GENERAL), message(20, GENERAL)]);
        state.finish_load(around, middle, false, &mut events);
        let older = state
            .begin_load(general, LoadKind::Older, 2, &mut events)
            .unwrap();

        if add_it {
            add(&mut state, GENERAL, 30, MIRA, UP);
        } else {
            remove(&mut state, GENERAL, 30, MIRA, UP);
        }
        let newer = state
            .begin_load(general, LoadKind::Newer, 3, &mut events)
            .unwrap();
        state.finish_load(older, page(&[message(5, GENERAL)]), true, &mut events);
        let fresh = with_reactions(message(30, GENERAL), json!([wire_reaction(UP, 1, false)]));
        state.finish_load(newer, page(&[fresh]), true, &mut events);

        assert_eq!(message_ids(&state, GENERAL), Some(vec![5, 10, 20, 30]));
        assert_eq!(
            reactions(&state, GENERAL, 30),
            one(UP, 1, false),
            "added: {add_it}"
        );
    }
}

#[test]
fn many_messages_reactions_are_read_at_once_and_only_those_with_some() {
    let mut state = viewing(GENERAL);
    for id in [10, 11, 12] {
        apply(&mut state, "MESSAGE_CREATE", message(id, GENERAL));
    }
    add(&mut state, GENERAL, 12, MIRA, FIRE);
    add(&mut state, GENERAL, 10, MIRA, UP);
    let ids = [12, 99, 11, 10].map(Snowflake::new);

    let read: Vec<(u64, Shown)> = state
        .reactions_of(Snowflake::new(GENERAL), &ids)
        .iter()
        .map(|(id, reactions)| (id.get(), shown(reactions)))
        .collect();

    assert_eq!(read, [(12, one(FIRE, 1, false)), (10, one(UP, 1, false))]);
}

// Messages are held by the hundred; a reaction list costs one pointer pair on those without any.
#[test]
fn a_message_stays_small() {
    assert!(size_of::<Message>() <= 216, "{}", size_of::<Message>());
    assert!(size_of::<crate::state::Reaction>() <= 56);
    assert_eq!(
        size_of::<Option<Arc<[crate::state::Reaction]>>>(),
        size_of::<Arc<[crate::state::Reaction]>>()
    );
}

const STARTER_ROW: u64 = 400_000_000_000_000_021;

fn emoji(name: &str) -> ReactionEmoji {
    ReactionEmoji::unicode(name)
}

// The user's click, with the events it sent.
fn want(
    state: &mut State,
    channel: u64,
    row: u64,
    name: &str,
    wanted: bool,
) -> (Option<Wanted>, Vec<String>) {
    let mut events = Vec::new();
    let now = state.now_millis();
    let change = if wanted {
        OwnChange::React
    } else {
        OwnChange::Unreact
    };
    let wanted = state.want_reaction(
        Snowflake::new(channel),
        Snowflake::new(row),
        &emoji(name),
        change,
        now,
        &mut events,
    );
    (wanted, events.iter().map(describe).collect())
}

const PUT: ReactionAsk = ReactionAsk {
    add: true,
    burst: false,
};
const DELETE: ReactionAsk = ReactionAsk {
    add: false,
    burst: false,
};

// The request on its way now, if Discord doesn't have the user's wish.
fn ask(state: &mut State, wanted: &Wanted) -> Option<ReactionAsk> {
    state.ask_reaction(wanted.channel, wanted.message, &wanted.emoji)
}

// Whether Discord refused the wish as it stands.
fn answered(state: &mut State, wanted: &Wanted, done: bool) -> bool {
    state.reaction_answered(wanted.channel, wanted.message, &wanted.emoji, done)
}

fn settle(state: &mut State, wanted: &Wanted) -> Vec<String> {
    let mut events = Vec::new();
    state.settle_reaction(wanted.channel, wanted.message, &wanted.emoji, &mut events);
    events.iter().map(describe).collect()
}

// Discord refuses the request for the click.
fn refuse(state: &mut State, wanted: &Wanted) -> Vec<String> {
    assert!(ask(state, wanted).is_some(), "nothing to ask");
    assert!(answered(state, wanted, false), "the wish stands");
    settle(state, wanted)
}

fn grant(state: &mut State, wanted: &Wanted) -> Vec<String> {
    assert!(ask(state, wanted).is_some(), "nothing to ask");
    assert!(!answered(state, wanted, true));
    assert_eq!(ask(state, wanted), None, "asked twice");
    settle(state, wanted)
}

#[test]
fn the_users_click_shows_at_once_and_its_echo_changes_nothing() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, MIRA, UP);

    let (wanted, events) = want(&mut state, GENERAL, 10, UP, true);

    let wanted = wanted.unwrap();
    assert!(wanted.changed);
    assert_eq!((wanted.channel.get(), wanted.message.get()), (GENERAL, 10));
    assert_eq!(ask(&mut state, &wanted), Some(PUT));
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), [] as [&str; 0]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));

    let (again, events) = want(&mut state, GENERAL, 10, UP, true);
    assert!(!again.unwrap().changed, "already the user's");
    assert_eq!(events, [] as [&str; 0]);

    let (taken, events) = want(&mut state, GENERAL, 10, UP, false);
    assert!(taken.unwrap().changed);
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), [] as [&str; 0]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));

    let (again, events) = want(&mut state, GENERAL, 10, UP, false);
    assert!(!again.unwrap().changed, "not the user's");
    assert_eq!(events, [] as [&str; 0]);
}

// What the user can click on is a row or a card; the copies behind take the click with it, a
// viewed thread's starter copy too, whose row offers none.
#[test]
fn every_copy_of_a_message_takes_the_users_click() {
    for mut copy in copies() {
        let Copy {
            name, channel, id, ..
        } = copy;
        let state = &mut copy.state;
        let read = copy.read;

        let (wanted, _) = want(state, channel, id, UP, true);

        if matches!(name, "held" | "thread box latest") {
            assert_eq!(wanted, None, "{name}: nothing shows it");
            continue;
        }
        let wanted = wanted.unwrap_or_else(|| panic!("{name}: refused"));
        assert_eq!(
            (wanted.channel.get(), wanted.message.get()),
            (channel, id),
            "{name}: the message clicked"
        );
        assert_eq!(read(state), one(UP, 1, true), "{name}: reacted");

        refuse(state, &wanted);
        assert_eq!(read(state), [], "{name}: refused, taken back");
    }
}

#[test]
fn a_click_on_the_row_reaches_the_starter_the_box_and_the_card() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(ORIGIN, GENERAL));
    state.view_channel(Snowflake::new(THREAD), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", starter_row(true));
    apply(&mut state, "MESSAGE_CREATE", message(30, THREAD));

    let (_, events) = want(&mut state, GENERAL, ORIGIN, UP, true);
    assert_eq!(starter_reactions(&state), one(UP, 1, true));
    assert_eq!(
        events,
        [changed(GENERAL, ORIGIN)],
        "the starter row shows none"
    );

    // The official client's starter row has no reactions to click (module 875282).
    let (refused, events) = want(&mut state, THREAD, STARTER_ROW, FIRE, true);
    assert_eq!(refused, None, "the starter row offers nothing");
    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(
        reactions(&state, GENERAL, ORIGIN),
        one(UP, 1, true),
        "the parent's row"
    );
    assert_eq!(starter_reactions(&state), one(UP, 1, true));

    want(&mut state, THREAD, 30, UP, true);
    let latest = state.latest_message(Snowflake::new(THREAD)).unwrap();
    assert_eq!(shown(latest.reactions()), one(UP, 1, true), "the box");

    let mut forum = forum_post();
    apply(&mut forum, "MESSAGE_CREATE", message(POST, POST));
    forum.view_channel(Snowflake::new(POST), &mut Vec::new());
    apply(&mut forum, "MESSAGE_CREATE", message(POST + 1, POST));
    let (_, events) = want(&mut forum, POST, POST, UP, true);
    assert!(
        events
            .iter()
            .any(|event| event.starts_with("PostPreviewChanged")),
        "{events:?}"
    );
    match forum.post_preview(Snowflake::new(POST)) {
        Some(crate::state::PostPreview::Loaded(message)) => {
            assert_eq!(shown(message.reactions()), one(UP, 1, true), "the card");
        }
        other => panic!("expected a preview, got {other:?}"),
    }
}

#[test]
fn a_refused_click_goes_back_to_what_discord_had() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 10, ME, FIRE);

    let (added, _) = want(&mut state, GENERAL, 10, UP, true);
    let events = refuse(&mut state, &added.unwrap());
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 1, false), one(FIRE, 1, true)].concat()
    );

    let (taken, _) = want(&mut state, GENERAL, 10, FIRE, false);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    let events = refuse(&mut state, &taken.unwrap());
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 1, false), one(FIRE, 1, true)].concat(),
        "back at the end of the row"
    );
    assert!(state.reacting.is_empty(), "nothing kept once it is over");
}

#[test]
fn a_settled_click_without_a_refusal_changes_nothing() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let (added, _) = want(&mut state, GENERAL, 10, UP, true);
    let events = grant(&mut state, &added.unwrap());

    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING, "its echo");
    assert!(state.reacting.is_empty(), "nothing kept once its echo came");
}

// What the gateway said while the request ran is newer than what Discord had before it.
#[test]
fn a_refusal_never_undoes_what_the_gateway_said_meanwhile() {
    let target = json!({"channel_id": GENERAL.to_string(), "message_id": "10"});
    let mut emoji_removal = target.clone();
    emoji_removal["emoji"] = json!({"id": null, "name": UP});
    let cases: [(&str, &str, Value); 3] = [
        ("remove all", "MESSAGE_REACTION_REMOVE_ALL", target),
        (
            "remove emoji",
            "MESSAGE_REACTION_REMOVE_EMOJI",
            emoji_removal,
        ),
        (
            "removed on another device",
            "MESSAGE_REACTION_REMOVE",
            reaction(GENERAL, 10, ME, UP),
        ),
    ];
    for (name, dispatch, data) in cases {
        let mut state = viewing(GENERAL);
        apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
        add(&mut state, GENERAL, 10, ME, UP);

        let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
        let taken = taken.unwrap();
        assert_eq!(ask(&mut state, &taken), Some(DELETE));
        apply(&mut state, dispatch, data);
        answered(&mut state, &taken, false);
        let events = settle(&mut state, &taken);

        assert_eq!(events, [] as [&str; 0], "{name}");
        assert_eq!(reactions(&state, GENERAL, 10), [], "{name}: not put back");
    }

    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let (added, _) = want(&mut state, GENERAL, 10, UP, true);
    let added = added.unwrap();
    ask(&mut state, &added);
    add(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &added, false);
    assert_eq!(settle(&mut state, &added), [] as [&str; 0]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "added on another device: kept"
    );

    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    add(&mut state, GENERAL, 11, ME, UP);
    let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
    let taken = taken.unwrap();
    ask(&mut state, &taken);
    for events in [
        add(&mut state, GENERAL, 10, MIRA, FIRE),
        remove(&mut state, GENERAL, 10, MIRA, FIRE),
        add(&mut state, GENERAL, 10, ME, FIRE),
        remove(&mut state, GENERAL, 10, ME, FIRE),
    ] {
        assert_eq!(events, [changed(GENERAL, 10)], "shown as it comes");
    }
    assert_eq!(
        remove(&mut state, GENERAL, 11, ME, UP),
        [changed(GENERAL, 11)],
        "shown as it comes"
    );
    answered(&mut state, &taken, false);
    settle(&mut state, &taken);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "others' reactions, other emoji and other messages say nothing of it"
    );

    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    let (added, _) = want(&mut state, GENERAL, 10, UP, true);
    let added = added.unwrap();
    ask(&mut state, &added);
    for events in [
        add(&mut state, GENERAL, 10, MIRA, FIRE),
        remove(&mut state, GENERAL, 10, MIRA, FIRE),
        add(&mut state, GENERAL, 10, ME, FIRE),
        remove(&mut state, GENERAL, 10, ME, FIRE),
    ] {
        assert_eq!(events, [changed(GENERAL, 10)], "shown as it comes");
    }
    assert_eq!(
        add(&mut state, GENERAL, 11, ME, UP),
        [changed(GENERAL, 11)],
        "shown as it comes"
    );
    answered(&mut state, &added, false);
    settle(&mut state, &added);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [],
        "the refused reaction taken out: nothing else said it is the user's"
    );
}

// Each case: the user's request is refused while the gateway tells of someone else's
// reaction or another emoji, which goes to the store as it comes.
#[test]
fn the_gateway_on_others_or_other_emoji_never_counts_as_the_users_own() {
    let mut state = on_ten();
    let added = click(&mut state, true);
    ask(&mut state, &added);
    assert_eq!(
        add(&mut state, GENERAL, 10, MIRA, UP),
        [changed(GENERAL, 10)]
    );
    refuse(&mut state, &added);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, false),
        "Mira's add"
    );

    let mut state = on_ten();
    add(&mut state, GENERAL, 10, MIRA, UP);
    add(&mut state, GENERAL, 10, ME, UP);
    let taken = click(&mut state, false);
    ask(&mut state, &taken);
    assert_eq!(
        remove(&mut state, GENERAL, 10, MIRA, UP),
        [changed(GENERAL, 10)]
    );
    refuse(&mut state, &taken);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "Mira's removal"
    );

    let mut state = on_ten();
    add(&mut state, GENERAL, 10, MIRA, FIRE);
    add(&mut state, GENERAL, 10, ME, UP);
    let taken = click(&mut state, false);
    ask(&mut state, &taken);
    let fire = json!({
        "channel_id": GENERAL.to_string(), "message_id": "10",
        "emoji": {"id": null, "name": FIRE},
    });
    assert_eq!(
        apply(&mut state, "MESSAGE_REACTION_REMOVE_EMOJI", fire),
        [changed(GENERAL, 10)]
    );
    refuse(&mut state, &taken);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "another emoji swept"
    );

    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    let taken = click(&mut state, false);
    ask(&mut state, &taken);
    let events = apply(
        &mut state,
        "MESSAGE_REACTION_ADD_MANY",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "10",
            "reactions": [
                {"users": [MIRA.to_string()], "emoji": {"id": null, "name": FIRE}},
                {"users": [ME.to_string()], "emoji": {"id": null, "name": UP}},
            ],
        }),
    );
    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(FIRE, 1, false),
        "the user's own, second in the batch, waits"
    );
    refuse(&mut state, &taken);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(FIRE, 1, false), one(UP, 1, true)].concat()
    );
}

#[test]
fn each_message_and_emoji_has_its_own_wish() {
    let mut state = on_ten();
    apply(&mut state, "MESSAGE_CREATE", message(11, GENERAL));
    add(&mut state, GENERAL, 10, ME, FIRE);
    add(&mut state, GENERAL, 11, ME, UP);
    let up = click(&mut state, true);
    let (fire, _) = want(&mut state, GENERAL, 10, FIRE, false);
    let (elsewhere, _) = want(&mut state, GENERAL, 11, UP, false);
    let (fire, elsewhere) = (fire.unwrap(), elsewhere.unwrap());

    assert_eq!(ask(&mut state, &up), Some(PUT));
    assert_eq!(ask(&mut state, &fire), Some(DELETE));
    assert_eq!(ask(&mut state, &elsewhere), Some(DELETE));
    assert!(answered(&mut state, &up, false), "the thumb refused");
    assert_eq!(settle(&mut state, &up), [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [],
        "the fire still taken back"
    );
    assert_eq!(
        reactions(&state, GENERAL, 11),
        [],
        "and the other message's"
    );
    for wish in [&fire, &elsewhere] {
        assert!(!answered(&mut state, wish, true));
        assert_eq!(ask(&mut state, wish), None);
        assert_eq!(settle(&mut state, wish), NOTHING);
    }
    assert_eq!(reactions(&state, GENERAL, 10), []);
    assert_eq!(reactions(&state, GENERAL, 11), []);
    assert_eq!(remove(&mut state, GENERAL, 10, ME, FIRE), NOTHING);
    assert_eq!(remove(&mut state, GENERAL, 11, ME, UP), NOTHING);
    assert!(
        state.reacting.is_empty(),
        "nothing kept once all are over and echoed"
    );
}

// Kept apart: Discord has the plain one still, and the super reaction too.
#[test]
fn a_refused_removal_puts_the_plain_reaction_beside_a_super_reaction_made_meanwhile() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, ME, UP);

    let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
    let taken = taken.unwrap();
    ask(&mut state, &taken);
    let heard = apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    assert_eq!(heard, [] as [&str; 0], "the store shows the wish");
    answered(&mut state, &taken, false);
    let events = settle(&mut state, &taken);

    assert_eq!(events, [changed(GENERAL, 10)], "one event for both");
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 1, 1, true, true)]
    );
}

#[test]
fn a_refusal_for_a_deleted_message_changes_nothing() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, ME, UP);

    let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "10", "channel_id": GENERAL.to_string()}),
    );
    let events = refuse(&mut state, &taken.unwrap());

    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

fn burst_reaction(user: u64) -> Value {
    let mut data = reaction(GENERAL, 10, user, UP);
    data["type"] = 1.into();
    data
}

#[test]
fn a_super_reaction_of_the_users_is_taken_back_as_one_and_never_added() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(MIRA));

    let (again, events) = want(&mut state, GENERAL, 10, UP, true);
    assert!(!again.unwrap().changed, "mine as a super reaction");
    assert_eq!(events, [] as [&str; 0]);

    let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
    let taken = taken.unwrap();
    assert!(taken.changed);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 0, 1, false, false)]
    );
    let burst = ReactionAsk {
        add: false,
        burst: true,
    };
    assert_eq!(ask(&mut state, &taken), Some(burst));
    answered(&mut state, &taken, false);

    settle(&mut state, &taken);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 0, 2, false, true)],
        "a refused removal puts the super reaction back"
    );

    let (taken, _) = want(&mut state, GENERAL, 10, UP, false);
    grant(&mut state, &taken.unwrap());
    let (added, _) = want(&mut state, GENERAL, 10, UP, true);
    assert_eq!(ask(&mut state, &added.unwrap()), Some(PUT));
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 1, 1, true, false)],
        "a click adds a plain one"
    );
}

#[test]
fn a_custom_emoji_is_sent_under_the_name_the_message_has() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        custom(GENERAL, 10, MIRA, 7, json!("wave")),
    );
    let nameless = ReactionEmoji::custom(Snowflake::new(7), None, false);
    let now = state.now_millis();

    let wanted = state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &nameless,
            OwnChange::React,
            now,
            &mut Vec::new(),
        )
        .unwrap();

    assert_eq!(wanted.emoji.name.as_deref(), Some("wave"));
    let empty = ReactionEmoji::unicode("");
    assert_eq!(
        state.want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &empty,
            OwnChange::React,
            now,
            &mut Vec::new(),
        ),
        None,
        "no emoji at all"
    );
}

#[test]
fn a_click_on_a_message_the_store_doesnt_have_is_refused() {
    let mut state = viewing(GENERAL);

    assert_eq!(want(&mut state, GENERAL, 99, UP, true).0, None);
    assert_eq!(want(&mut state, GENERAL, 99, UP, false).0, None);
}

fn on_ten() -> State {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    state
}

fn click(state: &mut State, wanted: bool) -> Wanted {
    want(state, GENERAL, 10, UP, wanted).0.unwrap()
}

const NOTHING: [&str; 0] = [];

#[test]
fn the_users_own_dispatches_wait_while_a_request_runs() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, MIRA, UP);

    let added = click(&mut state, true);
    assert_eq!(ask(&mut state, &added), Some(PUT));
    click(&mut state, false);
    answered(&mut state, &added, true);
    assert_eq!(ask(&mut state, &added), Some(DELETE));

    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    answered(&mut state, &added, true);
    assert_eq!(ask(&mut state, &added), None);
    assert_eq!(settle(&mut state, &added), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);

    let taken = {
        add(&mut state, GENERAL, 10, ME, UP);
        click(&mut state, false)
    };
    assert_eq!(ask(&mut state, &taken), Some(DELETE));
    click(&mut state, true);
    answered(&mut state, &taken, true);
    assert_eq!(ask(&mut state, &taken), Some(PUT));
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
    answered(&mut state, &taken, true);
    assert_eq!(ask(&mut state, &taken), None);
    assert_eq!(settle(&mut state, &taken), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
}

#[test]
fn a_settled_reaction_takes_dispatches_like_any_other() {
    let mut state = on_ten();
    let added = click(&mut state, true);
    grant(&mut state, &added);

    assert_eq!(ask(&mut state, &added), None, "no request without a click");
    assert_eq!(
        remove(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)]
    );
    assert_eq!(reactions(&state, GENERAL, 10), []);
    assert_eq!(settle(&mut state, &added), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

// What another device did while the request ran shows when the requests are over.
#[test]
fn settling_shows_what_the_gateway_said_of_the_users_reaction() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, MIRA, UP);
    let added = click(&mut state, true);
    ask(&mut state, &added);
    add(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 2, true));
    assert!(!answered(&mut state, &added, true), "not refused");

    assert_eq!(ask(&mut state, &added), None, "the click is done");
    assert_eq!(settle(&mut state, &added), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, false));
}

// Each answer stands in for its echo until the echo comes: an echo that is late by a whole
// request is not taken for the next request's.
#[test]
fn echoes_later_than_the_next_answer_say_nothing_new() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    click(&mut state, false);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    click(&mut state, true);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    add(&mut state, GENERAL, 10, ME, UP);
    remove(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), None, "Discord has it by its answer");
    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
}

// The gateway's order is Discord's: a dispatch that is not the echo owed is newer knowledge,
// and so is what follows it.
#[test]
fn a_dispatch_out_of_the_answers_order_is_believed() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    answered(&mut state, &wish, true);

    remove(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(ask(&mut state, &wish), Some(PUT), "removed elsewhere");
    add(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, false);

    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn an_answer_after_its_echo_says_nothing_of_what_came_between() {
    let removals: [(&str, Value); 3] = [
        (
            "MESSAGE_REACTION_REMOVE_ALL",
            json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
        ),
        (
            "MESSAGE_REACTION_REMOVE_EMOJI",
            json!({
                "channel_id": GENERAL.to_string(), "message_id": "10",
                "emoji": {"id": null, "name": UP},
            }),
        ),
        ("MESSAGE_REACTION_REMOVE", reaction(GENERAL, 10, ME, UP)),
    ];
    for (name, data) in removals {
        let mut state = on_ten();
        let wish = click(&mut state, true);
        ask(&mut state, &wish);
        click(&mut state, false);
        add(&mut state, GENERAL, 10, ME, UP);
        apply(&mut state, name, data);
        answered(&mut state, &wish, true);

        assert_eq!(ask(&mut state, &wish), None, "{name}: nothing to take back");
        assert_eq!(settle(&mut state, &wish), NOTHING, "{name}");
        assert_eq!(reactions(&state, GENERAL, 10), [], "{name}");
    }
}

// The removal's answer may be older than a reaction made elsewhere after a moderator's sweep.
#[test]
fn a_removal_swept_by_a_moderator_is_told_already() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    let wish = click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
    );
    add(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), None, "the click is done");
    assert_eq!(settle(&mut state, &wish), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

// Discord took the reaction (its echo came) and someone took it off before the answer: as in the
// official client, the click is done and what Discord has shows.
#[test]
fn a_reaction_taken_off_after_its_echo_is_not_asked_again() {
    let removals: [(&str, Value); 3] = [
        ("MESSAGE_REACTION_REMOVE", reaction(GENERAL, 10, ME, UP)),
        (
            "MESSAGE_REACTION_REMOVE_EMOJI",
            json!({
                "channel_id": GENERAL.to_string(), "message_id": "10",
                "emoji": {"id": null, "name": UP},
            }),
        ),
        (
            "MESSAGE_REACTION_REMOVE_ALL",
            json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
        ),
    ];
    for (name, data) in removals {
        let mut state = on_ten();
        let wish = click(&mut state, true);
        assert_eq!(ask(&mut state, &wish), Some(PUT));
        add(&mut state, GENERAL, 10, ME, UP);
        apply(&mut state, name, data);
        assert!(!answered(&mut state, &wish, true), "{name}: not refused");

        assert_eq!(ask(&mut state, &wish), None, "{name}: the click is done");
        settle(&mut state, &wish);
        assert_eq!(reactions(&state, GENERAL, 10), [], "{name}");
    }
}

// The other way round: the removal's echo came, then the user reacted again on another device.
#[test]
fn a_removal_undone_elsewhere_after_its_echo_is_not_asked_again() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    let wish = click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    remove(&mut state, GENERAL, 10, ME, UP);
    add(&mut state, GENERAL, 10, ME, UP);
    assert!(!answered(&mut state, &wish, true), "not refused");

    assert_eq!(ask(&mut state, &wish), None, "the click is done");
    assert_eq!(settle(&mut state, &wish), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

// Clicks after the ask are a wish of their own, asked for whatever the gateway said before.
#[test]
fn a_reaction_clicked_again_after_its_ask_is_asked_for_after_a_removal() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    add(&mut state, GENERAL, 10, ME, UP);
    click(&mut state, false);
    click(&mut state, true);
    remove(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), Some(PUT), "the clicks since");
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn a_sweep_while_a_reaction_is_asked_is_older_than_its_answer() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    let events = apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
    );
    assert_eq!(events, [changed(GENERAL, 10)], "the others' go at once");
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

// The store may show the wish already (a sweep took the optimistic reaction): the wish counts.
#[test]
fn a_click_that_changes_nothing_shown_still_changes_the_wish() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
    );
    let (taken, events) = want(&mut state, GENERAL, 10, UP, false);
    assert!(!taken.unwrap().changed);
    assert_eq!(events, NOTHING);
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

#[test]
fn a_click_without_a_request_running_that_changes_nothing_opens_nothing() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);

    let again = click(&mut state, true);

    assert!(!again.changed);
    assert_eq!(ask(&mut state, &again), None);
    assert_eq!(
        remove(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "dispatches aren't held back"
    );
}

#[test]
fn the_two_kinds_of_the_users_reaction_are_heard_apart() {
    let burst_removal =
        |state: &mut State| apply(state, "MESSAGE_REACTION_REMOVE", burst_reaction(ME));
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));

    let taken = click(&mut state, false);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [(UP.to_owned(), 0, 1, false, true)]
    );
    assert_eq!(ask(&mut state, &taken), Some(DELETE));
    assert_eq!(burst_removal(&mut state), NOTHING);
    answered(&mut state, &taken, false);
    assert_eq!(settle(&mut state, &taken), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    let taken = click(&mut state, false);
    ask(&mut state, &taken);
    assert_eq!(burst_removal(&mut state), NOTHING);
    answered(&mut state, &taken, true);
    assert_eq!(
        ask(&mut state, &taken),
        None,
        "a super reaction's removal is no echo"
    );
    assert_eq!(settle(&mut state, &taken), [changed(GENERAL, 10)]);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

#[test]
fn a_refused_removal_puts_back_the_kind_it_took() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    let both = [(UP.to_owned(), 1, 1, true, true)];

    let taken = click(&mut state, false);
    refuse(&mut state, &taken);
    assert_eq!(reactions(&state, GENERAL, 10), both);

    let plain = click(&mut state, false);
    let burst = click(&mut state, false);
    assert_eq!(reactions(&state, GENERAL, 10), []);
    assert_eq!(plain, burst, "one emoji, one request at a time");
    let asked = ask(&mut state, &burst).unwrap();
    assert!(
        !asked.add && !asked.burst,
        "both wanted gone, the plain one first"
    );
    answered(&mut state, &burst, false);
    settle(&mut state, &burst);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        both,
        "at its place, both back"
    );
}

// The click showed a plain reaction; Discord kept the super reaction.
#[test]
fn a_reaction_made_again_is_the_one_discord_kept() {
    let mut state = on_ten();
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    add(&mut state, GENERAL, 10, MIRA, FIRE);

    let wish = click(&mut state, false);
    ask(&mut state, &wish);
    click(&mut state, true);
    add(&mut state, GENERAL, 10, MIRA, "🎉");
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(FIRE, 1, false), one(UP, 1, true), one("🎉", 1, false)].concat(),
        "the click's, a new one"
    );
    answered(&mut state, &wish, false);

    assert_eq!(ask(&mut state, &wish), None, "the user's already");
    assert_eq!(settle(&mut state, &wish), [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [
            one(FIRE, 1, false)[0].clone(),
            (UP.to_owned(), 0, 1, false, true),
            one("🎉", 1, false)[0].clone()
        ],
        "at its place"
    );
}

#[test]
fn a_batch_with_the_users_own_reaction_keeps_the_others() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    let taken = click(&mut state, false);
    ask(&mut state, &taken);

    let events = apply(
        &mut state,
        "MESSAGE_REACTION_ADD_MANY",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "10",
            "reactions": [
                {"users": [ME.to_string(), MIRA.to_string()], "emoji": {"id": null, "name": UP}},
                {"users": [ME.to_string()], "emoji": {"id": null, "name": FIRE}},
            ],
        }),
    );

    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [one(UP, 1, false), one(FIRE, 1, true)].concat()
    );
    answered(&mut state, &taken, true);
    assert_eq!(
        ask(&mut state, &taken),
        None,
        "no echo before it: removed after"
    );
    assert_eq!(settle(&mut state, &taken), NOTHING);
}

#[test]
fn the_echo_names_a_custom_emoji_the_click_had_no_name_for() {
    let mut state = on_ten();
    let nameless = ReactionEmoji::custom(Snowflake::new(7), None, false);
    let now = state.now_millis();
    let wish = state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &nameless,
            OwnChange::React,
            now,
            &mut Vec::new(),
        )
        .unwrap();
    assert_eq!(wish.emoji.name, None);
    ask(&mut state, &wish);

    let events = apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        custom(GENERAL, 10, ME, 7, json!("wave")),
    );

    assert_eq!(events, [changed(GENERAL, 10)]);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [("wave".to_owned(), 1, 0, true, false)]
    );
    answered(&mut state, &wish, true);
    settle(&mut state, &wish);
    let named = ReactionEmoji::custom(Snowflake::new(7), Some("wave"), false);
    let again = state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &nameless,
            OwnChange::Unreact,
            now,
            &mut Vec::new(),
        )
        .unwrap();
    assert_eq!(again.emoji, named);
}

#[test]
fn a_reaction_put_back_has_the_name_its_echo_brought() {
    let mut state = on_ten();
    let nameless = ReactionEmoji::custom(Snowflake::new(7), None, false);
    let now = state.now_millis();
    let click = |state: &mut State, want| {
        state
            .want_reaction(
                Snowflake::new(GENERAL),
                Snowflake::new(10),
                &nameless,
                want,
                now,
                &mut Vec::new(),
            )
            .unwrap()
    };
    let wish = click(&mut state, OwnChange::React);
    ask(&mut state, &wish);
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        custom(GENERAL, 10, ME, 7, json!("wave")),
    );
    click(&mut state, OwnChange::Unreact);
    assert_eq!(reactions(&state, GENERAL, 10), []);
    answered(&mut state, &wish, true);
    ask(&mut state, &wish);

    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);

    assert_eq!(
        reactions(&state, GENERAL, 10),
        [("wave".to_owned(), 1, 0, true, false)]
    );
}

#[test]
fn a_click_names_an_emoji_the_message_has_without_a_name() {
    let mut state = on_ten();
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        custom(GENERAL, 10, MIRA, 7, Value::Null),
    );
    let named = ReactionEmoji::custom(Snowflake::new(7), Some("wave"), false);
    let now = state.now_millis();

    let wish = state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &named,
            OwnChange::React,
            now,
            &mut Vec::new(),
        )
        .unwrap();

    assert_eq!(wish.emoji, named);
    assert_eq!(
        reactions(&state, GENERAL, 10),
        [("wave".to_owned(), 2, 0, true, false)]
    );
}

// Discord is never asked the same thing again after refusing it, whatever the clicks between.
#[test]
fn a_refusal_ends_the_requests_unless_the_wish_is_another() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    click(&mut state, false);
    click(&mut state, true);
    assert!(answered(&mut state, &wish, false), "the same wish again");

    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    click(&mut state, false);
    assert!(!answered(&mut state, &wish, false), "taken back meanwhile");
    assert_eq!(ask(&mut state, &wish), None);

    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    let wish = click(&mut state, false);
    ask(&mut state, &wish);
    click(&mut state, true);
    assert!(!answered(&mut state, &wish, false));
    click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(DELETE), "a new wish is asked");
    assert!(answered(&mut state, &wish, false));

    let mut state = on_ten();
    let wish = click(&mut state, true);
    assert!(!answered(&mut state, &wish, false), "nothing was asked");
    ask(&mut state, &wish);
    assert!(!answered(&mut state, &wish, true));
    settle(&mut state, &wish);
    assert!(!answered(&mut state, &wish, false), "no request runs");
}

const BURST_DELETE: ReactionAsk = ReactionAsk {
    add: false,
    burst: true,
};

#[test]
fn every_kind_taken_back_is_asked_to_go() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));

    let wish = click(&mut state, false);
    click(&mut state, false);

    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

// The plain one's removal ends the first click at its echo; the second click's is still asked.
#[test]
fn the_echo_of_one_kinds_removal_leaves_the_other_kind_wanted_gone() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    let wish = click(&mut state, false);
    click(&mut state, false);

    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    remove(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

// The super reaction the first click took back is still wanted gone once the plain one a click
// between showed is taken back too.
#[test]
fn a_kind_taken_back_stays_wanted_gone_after_a_click_between() {
    let mut state = on_ten();
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));

    let wish = click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    click(&mut state, true);
    assert!(!answered(&mut state, &wish, false), "a reaction it is");
    assert_eq!(ask(&mut state, &wish), None);

    click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    assert!(answered(&mut state, &wish, false), "refused as it stands");
}

#[test]
fn late_echoes_after_the_requests_say_nothing_and_are_then_forgotten() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    click(&mut state, false);
    answered(&mut state, &wish, true);
    ask(&mut state, &wish);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    assert_eq!(settle(&mut state, &wish), NOTHING);

    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert!(state.reacting.is_empty());
    assert_eq!(
        add(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "made again elsewhere"
    );
}

#[test]
fn a_create_that_comes_again_keeps_the_users_reaction_whose_echo_is_owed() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    grant(&mut state, &wish);

    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, ME, UP);

    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn a_create_that_comes_again_keeps_the_wish_while_its_request_runs() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

// A post's card shows its first message, which a create replaces too.
#[test]
fn a_first_messages_create_that_comes_again_keeps_the_users_reaction_on_the_card() {
    let mut state = forum_post();
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    let wish = want(&mut state, POST, POST, UP, true).0.unwrap();
    grant(&mut state, &wish);
    assert_eq!(card(&state), one(UP, 1, true));

    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    add(&mut state, POST, POST, ME, UP);

    assert_eq!(card(&state), one(UP, 1, true));
}

// Reacted, and taken back if `toggled`: every request answered before any echo.
fn settled(state: &mut State, toggled: bool) {
    let wish = click(state, true);
    ask(state, &wish);
    if toggled {
        click(state, false);
        answered(state, &wish, true);
        ask(state, &wish);
    }
    answered(state, &wish, true);
    assert_eq!(ask(state, &wish), None);
    settle(state, &wish);
}

// A sweep's dispatch comes before the echoes still owed: Discord did those requests after it.
#[test]
fn a_sweep_before_late_echoes_leaves_the_reaction_as_they_end() {
    let sweep = |state: &mut State| {
        apply(
            state,
            "MESSAGE_REACTION_REMOVE_ALL",
            json!({"channel_id": GENERAL.to_string(), "message_id": "10"}),
        )
    };
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, MIRA, UP);
    settled(&mut state, true);
    assert_eq!(sweep(&mut state), [changed(GENERAL, 10)]);
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING, "taken back");
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    let mut state = on_ten();
    settled(&mut state, false);
    assert_eq!(sweep(&mut state), [changed(GENERAL, 10)]);
    assert_eq!(
        add(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "made after the sweep"
    );
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn only_the_latest_settled_reactions_wait_for_their_echoes() {
    use crate::state::apply::reactions::SETTLED_KEPT;
    let mut state = on_ten();
    let names: Vec<String> = (0..=SETTLED_KEPT).map(|n| format!("e{n}")).collect();
    for name in &names {
        let wish = want(&mut state, GENERAL, 10, name, true).0.unwrap();
        ask(&mut state, &wish);
        want(&mut state, GENERAL, 10, name, false);
        answered(&mut state, &wish, true);
        ask(&mut state, &wish);
        answered(&mut state, &wish, true);
        settle(&mut state, &wish);
    }

    assert_eq!(state.reacting.len(), SETTLED_KEPT);
    assert_eq!(
        add(&mut state, GENERAL, 10, ME, &names[0]),
        [changed(GENERAL, 10)],
        "the oldest's echo shows"
    );
    assert_eq!(add(&mut state, GENERAL, 10, ME, &names[1]), NOTHING);
}

// The request on its way when the connection broke is echoed in the new session, and the old
// one's echoes never come.
#[test]
fn a_new_session_never_waits_for_the_last_ones_echoes() {
    let mut state = on_ten();
    let wish = click(&mut state, true);
    ask(&mut state, &wish);
    click(&mut state, false);
    answered(&mut state, &wish, true);
    ask(&mut state, &wish);
    click(&mut state, true);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    apply(&mut state, "READY", ready_value());

    add(&mut state, GENERAL, 10, ME, UP);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    settle(&mut state, &wish);
    assert_eq!(
        remove(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "taken back elsewhere"
    );

    let mut state = on_ten();
    settled(&mut state, true);
    apply(&mut state, "READY", ready_value());
    assert!(state.reacting.is_empty());
}

// A page newer than the requests says what Discord has when the user clicks again.
#[test]
fn a_click_after_the_requests_starts_from_what_the_store_shows() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let wish = click(&mut state, true);
    grant(&mut state, &wish);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.finish_load(ticket, page(&[message(10, GENERAL)]), true, &mut events);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    let again = click(&mut state, true);

    assert_eq!(ask(&mut state, &again), Some(PUT));
}

fn take_kind(state: &mut State, burst: bool) -> Wanted {
    let now = state.now_millis();
    state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &emoji(UP),
            OwnChange::Remove { burst },
            now,
            &mut Vec::new(),
        )
        .unwrap()
}

// The super reaction still shows the reaction as the user's, so reacting changes nothing.
#[test]
fn reacting_on_what_shows_as_the_users_leaves_a_kind_taken_back_wanted_gone() {
    let mut state = on_ten();
    add(&mut state, GENERAL, 10, ME, UP);
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));

    let wish = click(&mut state, false);
    assert!(!click(&mut state, true).changed);

    assert_eq!(ask(&mut state, &wish), Some(DELETE));
}

// The window's ✕ on the super reaction again, after a click made the reaction once more.
#[test]
fn taking_the_super_reaction_back_again_leaves_the_reaction_made_since() {
    let mut state = on_ten();
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    let wish = take_kind(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    click(&mut state, true);

    assert!(!take_kind(&mut state, true).changed);
    answered(&mut state, &wish, true);

    assert_eq!(ask(&mut state, &wish), Some(PUT), "the reaction made since");
}

// The super reaction's removal is never echoed (Discord had none); the plain echoes after it
// are still told apart.
#[test]
fn an_echo_is_told_apart_from_the_other_kinds_owed_before_it() {
    let mut state = on_ten();
    apply(&mut state, "MESSAGE_REACTION_ADD", burst_reaction(ME));
    let wish = click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(BURST_DELETE));
    click(&mut state, true);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    click(&mut state, false);
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    answered(&mut state, &wish, true);
    assert_eq!(ask(&mut state, &wish), None);
    settle(&mut state, &wish);

    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

// The reaction's echo never comes (Discord had it already) but the removal's does: what follows
// is newer.
#[test]
fn a_change_after_an_echo_that_never_came_shows() {
    let mut state = on_ten();
    settled(&mut state, true);

    assert_eq!(remove(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(
        add(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "made again elsewhere"
    );
}

#[test]
fn a_click_that_changes_nothing_after_the_requests_holds_nothing_back() {
    let mut state = on_ten();
    settled(&mut state, false);

    assert!(!click(&mut state, true).changed);

    assert_eq!(
        remove(&mut state, GENERAL, 10, ME, UP),
        [changed(GENERAL, 10)],
        "taken back elsewhere"
    );
}

#[test]
fn refresh_during_in_flight_reaction_reconciles_discord_truth_and_keeps_wish() {
    // Scenario 1: Refresh brings Discord's confirmed reaction; old PUT failing must not roll it back.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    apply(&mut state, "READY", ready_value());

    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 1, &mut events)
        .unwrap();
    let confirmed = with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 1, true)]));
    assert_eq!(
        state.finish_load(ticket, page(&[confirmed]), true, &mut events),
        PageOutcome::Applied
    );

    let refused = answered(&mut state, &wish, false);
    settle(&mut state, &wish);
    assert!(
        !refused,
        "Discord already confirmed the reaction on refresh"
    );
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    // Scenario 2: Refresh returns me: false while PUT is still running; store must keep showing the wish.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    apply(&mut state, "READY", ready_value());

    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 1, &mut events)
        .unwrap();
    assert_eq!(
        state.finish_load(ticket, page(&[message(10, GENERAL)]), true, &mut events),
        PageOutcome::Applied
    );
    assert_eq!(
        reactions(&state, GENERAL, 10),
        one(UP, 1, true),
        "optimistic wish stays visible while PUT is still in flight"
    );
}

#[test]
fn refresh_with_owed_echo_does_not_clobber_confirmed_discord_state() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);

    // Click React -> PUT in flight -> click Unreact -> PUT succeeds before its echo arrives.
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    click(&mut state, false);
    assert!(!answered(&mut state, &wish, true));

    // A stale refresh fetched before PUT landed arrives with me: false while PUT's echo is owed.
    let mut events = Vec::new();
    state.windows.mark_stale(&mut events);
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 1, &mut events)
        .unwrap();
    assert_eq!(
        state.finish_load(ticket, page(&[message(10, GENERAL)]), true, &mut events),
        PageOutcome::Applied
    );

    // Discord still has the reaction, so DELETE must still be asked; if DELETE fails, store
    // settles back to me: true and the late PUT echo is consumed cleanly.
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn finish_post_batch_reconciles_active_own_reactions() {
    let post_data = |msg: Value| {
        serde_json::from_str(
            &json!({"threads": {POST.to_string(): {"first_message": msg, "owner": null}}})
                .to_string(),
        )
        .unwrap()
    };
    let ready_with_forum = || {
        let mut ready = ready_value();
        let mut forum = fixture(include_str!(
            "../../../../tests/fixtures/channel_guild_text.json"
        ));
        forum["id"] = FORUM.to_string().into();
        forum["type"] = 15.into();
        ready["guilds"][0]["channels"]
            .as_array_mut()
            .unwrap()
            .push(forum);
        let mut post = fixture(include_str!(
            "../../../../tests/fixtures/thread_create.json"
        ));
        post["id"] = POST.to_string().into();
        post["parent_id"] = FORUM.to_string().into();
        ready["guilds"][0]["threads"]
            .as_array_mut()
            .unwrap()
            .push(post);
        ready
    };

    // Scenario A: Click before reconnect -> READY re-asks post preview -> unreacted wire response
    // must keep the optimistic wish visible on the card.
    let mut state = forum_post();
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    apply(&mut state, "READY", ready_with_forum());
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    assert_eq!(
        card(&state),
        one(UP, 1, true),
        "optimistic card reaction stays across post-data refresh"
    );

    // Scenario B: Same setup, wire post-data returns confirmed me: true -> PUT failure must keep it.
    let mut state = forum_post();
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    apply(&mut state, "READY", ready_with_forum());
    let (forum, batch) = state.next_post_batch().unwrap();
    let confirmed = with_reactions(message(POST, POST), json!([wire_reaction(UP, 1, true)]));
    state.finish_post_batch(forum, &batch, Some(post_data(confirmed)), &mut Vec::new());
    assert!(!answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(
        card(&state),
        one(UP, 1, true),
        "confirmed card reaction survives old PUT failure"
    );

    // Scenario C: Click while post-data is in flight (reacted is Some) -> unreacted wire response ->
    // PUT failure must roll back to empty (own.discord not polluted by reacted).
    let mut state = forum_post();
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    apply(&mut state, "READY", ready_with_forum());
    let (forum, batch) = state.next_post_batch().unwrap();
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    assert_eq!(card(&state), one(UP, 1, true));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(
        card(&state),
        [],
        "refused click reverts when wire post-data did not confirm it"
    );
}

#[test]
fn optimistic_reaction_during_in_flight_page_load_does_not_clobber_discord_truth() {
    // Optimistic React while a Latest page load is in flight: Missed::Reacted replays onto the
    // page copy, but raw wire me: false must keep own.discord false so a refused PUT rolls back.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    assert_eq!(
        state.finish_load(ticket, page(&[message(10, GENERAL)]), true, &mut events),
        PageOutcome::Applied
    );
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    assert!(
        answered(&mut state, &wish, false),
        "refused PUT must not be swallowed after Missed::Reacted replay"
    );
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    // Symmetric case: optimistic Unreact during in-flight load whose DELETE fails must roll back.
    let mut state = viewing(GENERAL);
    let confirmed = with_reactions(message(10, GENERAL), json!([wire_reaction(UP, 1, true)]));
    let mut events = Vec::new();
    let initial = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.finish_load(
        initial,
        page(std::slice::from_ref(&confirmed)),
        true,
        &mut events,
    );
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 2, &mut events)
        .unwrap();
    let wish = click(&mut state, false);
    assert_eq!(ask(&mut state, &wish), Some(DELETE));

    assert_eq!(
        state.finish_load(ticket, page(&[confirmed]), true, &mut events),
        PageOutcome::Applied
    );
    assert_eq!(reactions(&state, GENERAL, 10), []);

    assert!(
        answered(&mut state, &wish, false),
        "refused DELETE must not be swallowed after Missed::Reacted replay"
    );
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn reconcile_guards_preserve_discord_truth_for_echoed_and_owed_reactions() {
    // 1. Page-load refresh while asked.echoed == true (and owed is empty): stale wire me: false
    // must not overwrite own.discord, so a follow-up Unreact still asks DELETE and rolls back to
    // me: true if DELETE fails.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let wish = click(&mut state, true);
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    click(&mut state, false);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    let mut events = Vec::new();
    state.windows.mark_stale(&mut events);
    let ticket = state
        .begin_load(Snowflake::new(GENERAL), LoadKind::Refresh, 1, &mut events)
        .unwrap();
    assert_eq!(
        state.finish_load(ticket, page(&[message(10, GENERAL)]), true, &mut events),
        PageOutcome::Applied
    );

    assert!(!answered(&mut state, &wish, true));
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    let post_data = |msg: Value| {
        serde_json::from_str(
            &json!({"threads": {POST.to_string(): {"first_message": msg, "owner": null}}})
                .to_string(),
        )
        .unwrap()
    };

    // 2a. Post-preview batch with reacted == None while !own.owed.is_empty(): stale wire me: false
    // must preserve own.discord = true.
    let mut state = forum_post();
    state.open_forum(None, &mut Vec::new());
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert!(!answered(&mut state, &wish, true));
    let _ = want(&mut state, POST, POST, UP, false);
    state.windows.drop_channel(Snowflake::new(POST));
    assert!(state.post_preview(Snowflake::new(POST)).is_none());

    state.open_forum(Some(Snowflake::new(FORUM)), &mut Vec::new());
    assert!(state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    ));
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(card(&state), one(UP, 1, true));

    // 2b. Same-session post-preview batch with reacted == None while asked.echoed == true (and
    // owed is empty): stale wire me: false must preserve own.discord = true.
    let mut state = forum_post();
    state.open_forum(None, &mut Vec::new());
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert_eq!(add(&mut state, POST, POST, ME, UP), NOTHING);
    let _ = want(&mut state, POST, POST, UP, false);
    state.windows.drop_channel(Snowflake::new(POST));
    assert!(state.post_preview(Snowflake::new(POST)).is_none());

    state.open_forum(Some(Snowflake::new(FORUM)), &mut Vec::new());
    assert!(state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    ));
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    assert!(!answered(&mut state, &wish, true));
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(card(&state), one(UP, 1, true));
}

#[test]
fn stale_in_flight_load_after_gateway_reaction_and_toggle_does_not_swallow_refusal() {
    let page_of = |items: &[Value]| -> Vec<crate::model::Message> {
        items
            .iter()
            .map(|value| serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap())
            .collect()
    };

    // 1. In-flight Latest load snapshots me: false; gateway ADD + optimistic Unreact arrive before
    // the page lands; refusing DELETE must not be swallowed.
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let ticket = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    add(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    let (wish, _) = want(&mut state, GENERAL, 10, UP, false);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(DELETE));
    assert_eq!(reactions(&state, GENERAL, 10), []);

    state.finish_load(
        ticket,
        page_of(&[message(10, GENERAL)]),
        true,
        &mut Vec::new(),
    );

    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    // 2. Symmetric case: initial me: true -> in-flight load captures me: true -> gateway REMOVE ->
    // optimistic React -> stale page lands -> refusing PUT must roll back to [].
    let mut state = viewing(GENERAL);
    let mut with_up = message(10, GENERAL);
    with_up["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": true,
        "me_burst": false,
        "burst_colors": [],
    }]);
    let initial = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_load(initial, page_of(&[with_up.clone()]), true, &mut Vec::new());
    let ticket = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    remove(&mut state, GENERAL, 10, ME, UP);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    let (wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    state.finish_load(ticket, page_of(&[with_up]), true, &mut Vec::new());

    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), []);

    // 3. Post-READY stale Refresh: another user's reaction (mine: false) must not prevent a
    // pre-READY PUT from syncing wire truth, while an own gateway ADD + Unreact during the refresh
    // must keep its live discord truth.
    let mut state = viewing(GENERAL);
    let initial = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_load(
        initial,
        page_of(&[message(10, GENERAL)]),
        true,
        &mut Vec::new(),
    );
    let (pre_ready, _) = want(&mut state, GENERAL, 10, UP, true);
    let pre_ready = pre_ready.unwrap();
    assert_eq!(ask(&mut state, &pre_ready), Some(PUT));

    apply(&mut state, "READY", ready_value());
    let refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    // Another user reacts with FIRE while the refresh is in flight.
    add(&mut state, GENERAL, 10, MIRA, FIRE);
    // Own device adds HEART, then user optimistically unreacts HEART.
    let heart = "\u{2764}\u{fe0f}";
    add(&mut state, GENERAL, 10, ME, heart);
    let (during_refresh, _) = want(&mut state, GENERAL, 10, heart, false);
    let during_refresh = during_refresh.unwrap();
    assert_eq!(ask(&mut state, &during_refresh), Some(DELETE));

    // Stale refresh page has UP (me: true, already landed pre-READY) and neither FIRE nor HEART.
    let mut refreshed = message(10, GENERAL);
    refreshed["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": true,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state.finish_load(refresh, page_of(&[refreshed]), true, &mut Vec::new());

    // Pre-READY UP synced to me: true from wire (next() is None, so answered(_, false) returns false).
    assert!(!answered(&mut state, &pre_ready, false));
    settle(&mut state, &pre_ready);
    // HEART kept its live discord = true, so DELETE refusal is reported and rolls back to HEART.
    assert!(answered(&mut state, &during_refresh, false));
    settle(&mut state, &during_refresh);
    let shown_now = reactions(&state, GENERAL, 10);
    assert!(
        shown_now
            .iter()
            .any(|(emoji, count, _, me, _)| emoji == heart && *count == 1 && *me),
        "{shown_now:?}"
    );
}

#[test]
fn optimistic_reactions_and_other_emojis_do_not_pollute_missed_or_block_preview_sync() {
    let page_of = |items: &[Value]| -> Vec<crate::model::Message> {
        items
            .iter()
            .map(|value| serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap())
            .collect()
    };

    // 1. Optimistic click during an in-flight stale Refresh must not pollute window.missed or
    // block sync_discord from adopting wire me: true when the HTTP request later fails.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    state.windows.mark_stale(&mut Vec::new());
    let refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    let (wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    let mut with_up = message(10, GENERAL);
    with_up["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": true,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state.finish_load(refresh, page_of(&[with_up]), true, &mut Vec::new());

    // Wire had me: true -> sync_discord adopted true -> refusal of PUT is harmless and settles to UP.
    assert!(!answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));

    // 2. Forum post preview: another user's FIRE reaction arriving while the preview batch is in
    // flight must not block sync_discord for an active UP reaction on the same post.
    let post_data = |msg: Value| {
        serde_json::from_str(
            &json!({"threads": {POST.to_string(): {"first_message": msg, "owner": null}}})
                .to_string(),
        )
        .unwrap()
    };
    let ready_with_forum = || {
        let mut ready = ready_value();
        let mut forum = fixture(include_str!(
            "../../../../tests/fixtures/channel_guild_text.json"
        ));
        forum["id"] = FORUM.to_string().into();
        forum["type"] = 15.into();
        ready["guilds"][0]["channels"]
            .as_array_mut()
            .unwrap()
            .push(forum);
        let mut post = fixture(include_str!(
            "../../../../tests/fixtures/thread_create.json"
        ));
        post["id"] = POST.to_string().into();
        post["parent_id"] = FORUM.to_string().into();
        ready["guilds"][0]["threads"]
            .as_array_mut()
            .unwrap()
            .push(post);
        ready
    };
    let mut state = forum_post();
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum, batch) = state.next_post_batch().unwrap();
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(message(POST, POST))),
        &mut Vec::new(),
    );
    apply(&mut state, "READY", ready_with_forum());
    let (forum, batch) = state.next_post_batch().unwrap();
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    // Another user reacts with FIRE while the preview batch is in flight.
    add(&mut state, POST, POST, MIRA, FIRE);

    let mut post_with_up = message(POST, POST);
    post_with_up["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": true,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state.finish_post_batch(
        forum,
        &batch,
        Some(post_data(post_with_up)),
        &mut Vec::new(),
    );

    assert!(!answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    let shown_card = card(&state);
    assert!(
        shown_card
            .iter()
            .any(|(emoji, count, _, me, _)| emoji == UP && *count == 1 && *me),
        "{shown_card:?}"
    );
}

#[test]
fn cross_session_ready_allows_post_ready_refresh_to_sync_echoed_asked_reaction() {
    // Session 1: PUT echoed (own.discord = true), user clicks unreact (want = remove), HTTP answer
    // still in flight when session disconnects and READY arrives. While offline, another device
    // removed UP so the post-READY refresh returns me: false. Post-READY refresh must sync
    // own.discord = false so no redundant DELETE is needed once PUT answers.
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let (wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert_eq!(add(&mut state, GENERAL, 10, ME, UP), NOTHING);
    let _ = want(&mut state, GENERAL, 10, UP, false);

    apply(&mut state, "READY", ready_value());
    let refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_load(
        refresh,
        page(&[message(10, GENERAL)]),
        true,
        &mut Vec::new(),
    );

    assert!(!answered(&mut state, &wish, true));
    assert_eq!(ask(&mut state, &wish), None);
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

#[test]
fn search_first_message_reconciles_active_own_reactions() {
    let mut state = forum_post();
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));
    assert_eq!(card(&state), one(UP, 1, true));

    // A forum search brings the post's first message without UP yet (me: false): optimistic wish
    // must stay visible on the card while PUT is in flight.
    let mut thread = fixture(include_str!(
        "../../../../tests/fixtures/thread_create.json"
    ));
    thread["id"] = POST.to_string().into();
    thread["parent_id"] = FORUM.to_string().into();
    let results: crate::model::ThreadSearchResults = serde_json::from_str(
        &json!({
            "threads": [thread],
            "members": [],
            "first_messages": [message(POST, POST)],
            "has_more": false,
        })
        .to_string(),
    )
    .unwrap();
    let generation = state.generation();
    state.keep_found_threads(results, generation, &mut Vec::new());

    assert_eq!(card(&state), one(UP, 1, true));
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(card(&state), []);
}

#[test]
fn dropped_redundant_refresh_does_not_reconcile_active_own_reactions() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[10], true);
    let (wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    apply(&mut state, "READY", ready_value());
    let first_refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    let redundant_refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            3,
            &mut Vec::new(),
        )
        .unwrap();

    // First refresh lands with me: true and clears staleness, syncing own.discord = true.
    let mut with_up = message(10, GENERAL);
    with_up["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": true,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state.finish_load(first_refresh, page(&[with_up]), true, &mut Vec::new());

    // Second (redundant) refresh arrives with stale me: false after window is no longer stale:
    // it must be dropped without reverting own.discord back to false.
    state.finish_load(
        redundant_refresh,
        page(&[message(10, GENERAL)]),
        true,
        &mut Vec::new(),
    );

    assert!(!answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(UP, 1, true));
}

#[test]
fn remove_emoji_and_remove_all_during_stale_refresh_protect_live_discord_truth() {
    let reaction_json = |name: &str, me: bool| {
        json!({
            "emoji": {"id": null, "name": name},
            "count": 1,
            "count_details": {"burst": 0, "normal": 1},
            "me": me,
            "me_burst": false,
            "burst_colors": [],
        })
    };

    // 1. RemoveEmoji(UP) during a stale Refresh prevents stale wire UP (me: true) from
    // overwriting live UP (discord = false), while still allowing FIRE to sync from wire.
    let mut state = viewing(GENERAL);
    let mut initial = message(10, GENERAL);
    initial["reactions"] = json!([reaction_json(UP, true)]);
    let load = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_load(load, page(&[initial.clone()]), true, &mut Vec::new());

    apply(&mut state, "READY", ready_value());
    let refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();

    // Moderator sweeps UP while refresh is in flight; user then clicks UP and FIRE.
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_EMOJI",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "10",
            "emoji": {"id": null, "name": UP},
        }),
    );
    let (up_wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let up_wish = up_wish.unwrap();
    assert_eq!(ask(&mut state, &up_wish), Some(PUT));
    let (fire_wish, _) = want(&mut state, GENERAL, 10, FIRE, true);
    let fire_wish = fire_wish.unwrap();
    assert_eq!(ask(&mut state, &fire_wish), Some(PUT));

    // Stale refresh page predates RemoveEmoji(UP) and also carries FIRE (me: true).
    let mut stale_page = message(10, GENERAL);
    stale_page["reactions"] = json!([reaction_json(UP, true), reaction_json(FIRE, true)]);
    state.finish_load(refresh, page(&[stale_page]), true, &mut Vec::new());

    // UP was swept live so PUT refusal rolls back UP; FIRE was unaffected and synced me: true.
    assert!(answered(&mut state, &up_wish, false));
    settle(&mut state, &up_wish);
    assert!(!answered(&mut state, &fire_wish, false));
    settle(&mut state, &fire_wish);
    assert_eq!(reactions(&state, GENERAL, 10), one(FIRE, 1, true));

    // 2. RemoveAll during a stale Refresh prevents stale wire UP (me: true) from overwriting
    // live UP (discord = false).
    let mut state = viewing(GENERAL);
    let load = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Latest,
            1,
            &mut Vec::new(),
        )
        .unwrap();
    state.finish_load(load, page(&[initial.clone()]), true, &mut Vec::new());

    apply(&mut state, "READY", ready_value());
    let refresh = state
        .begin_load(
            Snowflake::new(GENERAL),
            LoadKind::Refresh,
            2,
            &mut Vec::new(),
        )
        .unwrap();
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "10",
        }),
    );
    let (up_wish, _) = want(&mut state, GENERAL, 10, UP, true);
    let up_wish = up_wish.unwrap();
    assert_eq!(ask(&mut state, &up_wish), Some(PUT));

    state.finish_load(refresh, page(&[initial]), true, &mut Vec::new());

    assert!(answered(&mut state, &up_wish, false));
    settle(&mut state, &up_wish);
    assert_eq!(reactions(&state, GENERAL, 10), []);
}

#[test]
fn fill_from_cache_projects_active_optimistic_reactions_without_syncing_discord() {
    let mut state = forum_post();
    let wire_starter: crate::model::Message =
        serde_json::from_str(&message(POST, POST).to_string()).unwrap();
    apply(&mut state, "MESSAGE_CREATE", message(POST, POST));
    let cached_msg = Arc::new(crate::state::Message::from_wire(
        crate::state::edits::Admitted::from(wire_starter),
        &mut |u| Arc::new(crate::state::User::from_wire(u)),
    ));

    // User clicks UP on the forum card while POST's window is empty and loading from disk cache.
    let ticket = state
        .begin_load(Snowflake::new(POST), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    let (wish, _) = want(&mut state, POST, POST, UP, true);
    let wish = wish.unwrap();
    assert_eq!(ask(&mut state, &wish), Some(PUT));

    let cached = crate::state::CachedMessages {
        messages: vec![cached_msg],
        targets: Default::default(),
    };
    state.fill_from_cache(ticket, cached, &mut Vec::new());

    // The window copy loaded from disk must carry the active optimistic wish.
    let window_msg = state
        .windows
        .message(Snowflake::new(POST), Snowflake::new(POST))
        .expect("cached starter in window");
    assert_eq!(shown(window_msg.reactions()), one(UP, 1, true));

    // Refusing the wish must still roll back cleanly (discord state was not mutated by cache).
    assert!(answered(&mut state, &wish, false));
    settle(&mut state, &wish);
    assert_eq!(reactions(&state, POST, POST), []);
}

#[test]
fn reactions_prefer_fresh_or_deleted_forum_preview_over_unchecked_window_copy() {
    let mut state = forum_post();
    state.view_channel(Snowflake::new(POST), &mut Vec::new());
    let ticket = state
        .begin_load(Snowflake::new(POST), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    let mut starter_with_up = message(POST, POST);
    starter_with_up["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": false,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state.finish_load(
        ticket,
        page(&[starter_with_up, message(POST + 1, POST)]),
        true,
        &mut Vec::new(),
    );
    assert_eq!(reactions(&state, POST, POST), one(UP, 1, false));

    // Reconnect + partial refresh of only newer replies leaves POST unchecked while !is_stale.
    state.windows.mark_stale(&mut Vec::new());
    let refresh = state
        .begin_load(Snowflake::new(POST), LoadKind::Refresh, 2, &mut Vec::new())
        .unwrap();
    state.finish_load(
        refresh,
        page(&[message(POST + 1, POST)]),
        false,
        &mut Vec::new(),
    );
    assert!(!state.windows.is_stale(Snowflake::new(POST)));

    // 1. A fresh post-data preview with FIRE wins over the unchecked window copy's UP.
    state.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum_id, batch) = state.next_post_batch().expect("fresh preview requested");
    let mut fresh_starter = message(POST, POST);
    fresh_starter["reactions"] = json!([{
        "emoji": {"id": null, "name": FIRE},
        "count": 2,
        "count_details": {"burst": 0, "normal": 2},
        "me": false,
        "me_burst": false,
        "burst_colors": [],
    }]);
    let answer: crate::model::PostData = serde_json::from_str(
        &json!({"threads": {POST.to_string(): {"first_message": fresh_starter, "owner": null}}})
            .to_string(),
    )
    .unwrap();
    state.finish_post_batch(forum_id, &batch, Some(answer), &mut Vec::new());
    assert_eq!(reactions(&state, POST, POST), one(FIRE, 2, false));

    // 2. If the starter is deleted in previews, reactions returns empty rather than unchecked UP.
    let mut state2 = forum_post();
    state2.view_channel(Snowflake::new(POST), &mut Vec::new());
    let ticket2 = state2
        .begin_load(Snowflake::new(POST), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    let mut starter2 = message(POST, POST);
    starter2["reactions"] = json!([{
        "emoji": {"id": null, "name": UP},
        "count": 1,
        "count_details": {"burst": 0, "normal": 1},
        "me": false,
        "me_burst": false,
        "burst_colors": [],
    }]);
    state2.finish_load(
        ticket2,
        page(&[starter2, message(POST + 1, POST)]),
        true,
        &mut Vec::new(),
    );
    state2.windows.mark_stale(&mut Vec::new());
    let refresh2 = state2
        .begin_load(Snowflake::new(POST), LoadKind::Refresh, 2, &mut Vec::new())
        .unwrap();
    state2.finish_load(
        refresh2,
        page(&[message(POST + 1, POST)]),
        false,
        &mut Vec::new(),
    );
    state2.want_post_previews(
        Snowflake::new(FORUM),
        &[Snowflake::new(POST)],
        &mut Vec::new(),
    );
    let (forum_id2, batch2) = state2.next_post_batch().expect("fresh preview requested");
    let deleted_answer: crate::model::PostData = serde_json::from_str(
        &json!({"threads": {POST.to_string(): {"first_message": null, "owner": null}}}).to_string(),
    )
    .unwrap();
    state2.finish_post_batch(forum_id2, &batch2, Some(deleted_answer), &mut Vec::new());
    assert_eq!(reactions(&state2, POST, POST), []);
}

fn used(state: &State) -> Vec<(String, u32)> {
    state
        .entities
        .settings
        .reaction_uses
        .uses()
        .iter()
        .map(|used| {
            (
                used.emoji.name.as_deref().unwrap_or_default().to_owned(),
                used.count,
            )
        })
        .collect()
}

// Adding the user's reaction is a use of its emoji (the quick reactions and the picker's
// Frequently Used); taking it back, a click on what is the user's already, or a refused click,
// isn't.
#[test]
fn adding_a_reaction_counts_its_emoji_as_used() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    want(&mut state, GENERAL, 10, FIRE, true);
    assert_eq!(used(&state), [(FIRE.to_owned(), 1)]);
    want(&mut state, GENERAL, 10, FIRE, true);
    assert_eq!(used(&state), [(FIRE.to_owned(), 1)], "already the user's");
    want(&mut state, GENERAL, 10, FIRE, false);
    assert_eq!(used(&state), [(FIRE.to_owned(), 1)], "taken back");
    want(&mut state, GENERAL, 10, FIRE, true);
    assert_eq!(used(&state), [(FIRE.to_owned(), 2)]);

    want(&mut state, GENERAL, 99, UP, true);
    assert_eq!(
        used(&state),
        [(FIRE.to_owned(), 2)],
        "a message the store doesn't have"
    );
}

// Its late echoes count nothing; once the PUT's is held back, reacting again is a use.
#[test]
fn a_reaction_made_again_while_its_echoes_are_late_counts_once_more() {
    let mut state = on_ten();
    settled(&mut state, true);
    assert_eq!(used(&state), [(UP.to_owned(), 1)]);

    assert_eq!(
        add(&mut state, GENERAL, 10, ME, UP),
        NOTHING,
        "the PUT's echo"
    );
    assert_eq!(used(&state), [(UP.to_owned(), 1)]);
    assert!(click(&mut state, true).changed);
    assert_eq!(used(&state), [(UP.to_owned(), 2)], "made again");
}

// Someone reacted ™ in the official client, which names it without U+FE0F; the user's pick of ™
// joins that reaction.
#[test]
fn a_picked_trade_mark_joins_the_official_clients_reaction() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    add(&mut state, GENERAL, 10, MIRA, "™");
    let picked =
        crate::state::picker::PickerEmoji::Unicode(crate::emoji::UnicodeEmoji::get("™").unwrap())
            .reaction();

    let now = state.now_millis();
    state.want_reaction(
        Snowflake::new(GENERAL),
        Snowflake::new(10),
        &picked,
        OwnChange::React,
        now,
        &mut Vec::new(),
    );

    assert_eq!(reactions(&state, GENERAL, 10), one("™", 2, true));
}

#[test]
fn custom_default_reaction_preserves_animated() {
    let mut state = viewing(GENERAL);
    let dance = 900_000_000_000_000_001u64;
    apply(
        &mut state,
        "GUILD_EMOJIS_UPDATE",
        json!({
            "guild_id": G1.to_string(),
            "emojis": [{
                "id": dance.to_string(),
                "name": "dance",
                "animated": true,
                "available": true,
            }],
        }),
    );
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let asked = ReactionEmoji::custom(Snowflake::new(dance), None, false);
    let now = state.now_millis();
    let wanted = state
        .want_reaction(
            Snowflake::new(GENERAL),
            Snowflake::new(10),
            &asked,
            OwnChange::React,
            now,
            &mut Vec::new(),
        )
        .unwrap();

    assert_eq!(wanted.emoji.name.as_deref(), Some("dance"));
    assert!(
        wanted.emoji.animated,
        "wanted custom default reaction should preserve animated from guild emoji"
    );
    let stored = state.reactions(Snowflake::new(GENERAL), Snowflake::new(10));
    assert!(
        stored[0].emoji.animated,
        "optimistic stored reaction should preserve animated from guild emoji"
    );
}
