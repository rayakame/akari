use super::*;
use crate::RequestError;
use crate::state::apply::{DeleteStart, EditAsk, WantedEdit};
use crate::state::edits::{EditError, EditOutcome, FAILED_KEPT};
use crate::state::windows::{StarterFetch, kept_changes_looked_at};
use crate::state::{MessageEdit, PostPreview, StarterMessage};

const FORUM: u64 = 300_000_000_000_000_050;
const POST: u64 = 300_000_000_000_000_060;
const ORIGIN: u64 = 400_000_000_000_000_019;
const STARTER_ROW: u64 = 400_000_000_000_000_021;
const EARLIER: &str = "2026-11-15T12:00:00+00:00";
const LATER: &str = "2026-11-15T12:05:00+00:00";

fn id<M>(value: u64) -> Snowflake<M> {
    Snowflake::new(value)
}

fn mine(id: u64, channel: u64) -> Value {
    let mut message = message(id, channel);
    message["author"]["id"] = ME.to_string().into();
    message["author"]["username"] = "akari_tester".into();
    message
}

fn viewing(channel: u64) -> State {
    let mut state = ready_state();
    state.view_channel(id(channel), &mut Vec::new());
    state
}

fn general() -> State {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    state
}

fn save(
    state: &mut State,
    channel: u64,
    row: u64,
    text: &str,
) -> (Option<WantedEdit>, Vec<String>) {
    let mut events = Vec::new();
    let now = state.now_millis();
    let wanted = state.want_edit(id(channel), id(row), text, now, &mut events);
    (wanted, events.iter().map(describe).collect())
}

fn ask(state: &mut State, channel: u64, message: u64) -> Option<EditAsk> {
    state.ask_edit(id(channel), id(message), &mut Vec::new())
}

fn asked(state: &mut State, channel: u64, message: u64) -> String {
    ask(state, channel, message)
        .expect("nothing to ask")
        .content
        .to_string()
}

fn answer(
    state: &mut State,
    channel: u64,
    message: u64,
    outcome: Result<Option<model::Message>, EditError>,
) -> (EditOutcome, Vec<String>) {
    let mut events = Vec::new();
    let answered = state.edit_answered(id(channel), id(message), outcome, &mut events);
    (answered, events.iter().map(describe).collect())
}

fn edited(id: u64, channel: u64, text: &str, at: &str) -> model::Message {
    let mut message = mine(id, channel);
    message["content"] = text.into();
    message["edited_timestamp"] = at.into();
    wire(&message)
}

fn wire<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_str(&value.to_string()).unwrap()
}

fn done(outcome: &EditOutcome) -> bool {
    matches!(outcome, EditOutcome::Done(_))
}

fn edit_of(state: &State, channel: u64, message: u64) -> String {
    match state.message_edit(id(channel), id(message)) {
        None => "none".to_owned(),
        Some(MessageEdit::Pending) => "pending".to_owned(),
        Some(MessageEdit::Failed { content, error }) => format!("failed {content:?}: {error}"),
    }
}

fn text(state: &State, channel: u64, message: u64) -> String {
    state
        .message(id(channel), id(message))
        .map(|message| message.content.to_string())
        .unwrap_or_else(|| "(gone)".to_owned())
}

fn update(state: &mut State, channel: u64, message: u64, text: &str, at: &str) -> Vec<String> {
    apply(
        state,
        "MESSAGE_UPDATE",
        json!({
            "id": message.to_string(), "channel_id": channel.to_string(), "content": text,
            "edited_timestamp": at,
        }),
    )
}

fn updated(message: u64) -> String {
    format!("MessageUpdated({message})")
}

fn starter_row(origin: Option<Value>) -> Value {
    let mut starter = message(STARTER_ROW, THREAD);
    starter["type"] = 21.into();
    starter["message_reference"] = json!({
        "message_id": ORIGIN.to_string(), "channel_id": GENERAL.to_string(),
    });
    if let Some(origin) = origin {
        starter["referenced_message"] = origin;
    }
    starter
}

fn starter_text(state: &State) -> String {
    match state.starter_message(id(THREAD)) {
        Some(StarterMessage::Loaded(message)) => message.content.to_string(),
        Some(StarterMessage::Unavailable) => "(unavailable)".to_owned(),
        other => panic!("expected a starter, got {other:?}"),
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
    state.open_forum(Some(id(FORUM)), &mut Vec::new());
    state
}

fn reply_to_ten(id: u64) -> Value {
    let mut reply = message(id, GENERAL);
    reply["type"] = 19.into();
    reply["message_reference"] = json!({
        "message_id": "10", "channel_id": GENERAL.to_string(),
    });
    reply
}

struct Copy {
    name: &'static str,
    state: State,
    row: (u64, u64),
    message: (u64, u64),
    read: fn(&State) -> String,
}

fn copies() -> Vec<Copy> {
    let window = general();

    let mut latest = viewing(THREAD);
    apply(&mut latest, "MESSAGE_CREATE", mine(10, THREAD));
    assert!(latest.latest_message(id(THREAD)).is_some());

    let mut preview = forum_post();
    preview.view_channel(id(POST), &mut Vec::new());
    apply(&mut preview, "MESSAGE_CREATE", mine(POST, POST));
    assert!(matches!(
        preview.post_preview(id(POST)),
        Some(PostPreview::Loaded(_))
    ));
    assert!(preview.message(id(POST), id(POST)).is_some());

    let mut fetched = viewing(THREAD);
    apply(&mut fetched, "MESSAGE_CREATE", starter_row(None));
    let ask = fetched.starter_to_fetch(id(THREAD)).unwrap();
    let origin = wire(&mine(ORIGIN, GENERAL));
    fetched.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());

    let mut sent_along = viewing(THREAD);
    apply(
        &mut sent_along,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );

    // Held in the parent's stale window; the thread's starter row shows it.
    let mut held = viewing(THREAD);
    apply(
        &mut held,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    held.view_channel(id(GENERAL), &mut Vec::new());
    held.windows.mark_stale(&mut Vec::new());
    apply(&mut held, "MESSAGE_CREATE", mine(ORIGIN, GENERAL));
    assert_eq!(held.windows.held(id(GENERAL)).len(), 1);
    let mut pins = ready_state();
    pinned_only(&mut pins, GENERAL, &[mine(10, GENERAL)]);

    let mut target = general();
    apply(&mut target, "MESSAGE_CREATE", reply_to_ten(11));
    assert!(matches!(
        target.reply_target(id(GENERAL), id(10)),
        ReplyTarget::Loaded(_)
    ));

    vec![
        Copy {
            name: "window",
            state: window,
            row: (GENERAL, 10),
            message: (GENERAL, 10),
            read: |state| text(state, GENERAL, 10),
        },
        Copy {
            name: "thread box latest",
            state: latest,
            row: (THREAD, 10),
            message: (THREAD, 10),
            read: |state| {
                state
                    .latest_message(id(THREAD))
                    .unwrap()
                    .content
                    .to_string()
            },
        },
        Copy {
            name: "post preview",
            state: preview,
            row: (POST, POST),
            message: (POST, POST),
            read: |state| match state.post_preview(id(POST)) {
                Some(PostPreview::Loaded(message)) => message.content.to_string(),
                other => panic!("expected a preview, got {other:?}"),
            },
        },
        Copy {
            name: "fetched starter",
            state: fetched,
            row: (GENERAL, ORIGIN),
            message: (GENERAL, ORIGIN),
            read: starter_text,
        },
        Copy {
            name: "starter sent along",
            state: sent_along,
            row: (GENERAL, ORIGIN),
            message: (GENERAL, ORIGIN),
            read: starter_text,
        },
        Copy {
            name: "held",
            state: held,
            row: (GENERAL, ORIGIN),
            message: (GENERAL, ORIGIN),
            read: |state| state.windows.held(id(GENERAL))[0].content.to_string(),
        },
        Copy {
            name: "reply target",
            state: target,
            row: (GENERAL, 10),
            message: (GENERAL, 10),
            read: |state| match state.reply_target(id(GENERAL), id(10)) {
                ReplyTarget::Loaded(preview) => preview.content.to_string(),
                other => panic!("expected a loaded target, got {other:?}"),
            },
        },
        Copy {
            name: "pins list",
            state: pins,
            row: (GENERAL, 10),
            message: (GENERAL, 10),
            read: |state| state.pins(id(GENERAL)).items[0].message.content.to_string(),
        },
    ]
}

#[test]
fn every_copy_shows_a_save_at_once_its_refusal_and_then_discords_answer() {
    for mut copy in copies() {
        let (name, read) = (copy.name, copy.read);
        let ((row_channel, row), (channel, message)) = (copy.row, copy.message);
        let state = &mut copy.state;

        let (wanted, _) = save(state, row_channel, row, "saved");
        let wanted = wanted.unwrap_or_else(|| panic!("{name}: not editable"));
        assert_eq!(
            (wanted.channel.get(), wanted.message.get(), wanted.changed),
            (channel, message, true),
            "{name}"
        );
        assert_eq!(read(state), "saved", "{name}: at once");
        assert_eq!(edit_of(state, channel, message), "pending", "{name}");

        assert_eq!(asked(state, channel, message), "saved", "{name}");
        let (refused, _) = answer(state, channel, message, Err(EditError::Forbidden));
        assert!(matches!(refused, EditOutcome::Refused(..)), "{name}");
        assert_eq!(read(state), "hi", "{name}: Discord's text back");
        assert_eq!(
            edit_of(state, channel, message),
            "failed \"saved\": editing this message isn't allowed",
            "{name}"
        );

        save(state, row_channel, row, "again");
        assert_eq!(asked(state, channel, message), "again", "{name}");
        let answered = edited(message, channel, "again", EARLIER);
        let (outcome, _) = answer(state, channel, message, Ok(Some(answered)));
        assert!(done(&outcome), "{name}");
        assert_eq!(read(state), "again", "{name}: the answer");
        assert_eq!(edit_of(state, channel, message), "none", "{name}");
    }
}

#[test]
fn each_copy_tells_what_shows_it_of_a_save() {
    let events: Vec<(&str, Vec<String>)> = copies()
        .into_iter()
        .map(|mut copy| {
            let mut events = save(&mut copy.state, copy.row.0, copy.row.1, "saved").1;
            events.sort();
            (copy.name, events)
        })
        .collect();

    assert_eq!(
        events,
        [
            ("window", vec![updated(10)]),
            (
                "thread box latest",
                vec![updated(10), format!("ThreadActivity({GENERAL}, {THREAD})")]
            ),
            (
                "post preview",
                vec![updated(POST), format!("PostPreviewChanged({POST})")]
            ),
            ("fetched starter", vec![updated(STARTER_ROW)]),
            ("starter sent along", vec![updated(STARTER_ROW)]),
            ("held", vec![updated(STARTER_ROW)]),
            (
                "reply target",
                vec![updated(10), format!("ReplyTargetChanged({GENERAL}, 10)")]
            ),
            ("pins list", vec![format!("PinsChanged({GENERAL})")]),
        ]
    );
}

// The row offers no edit; the parent's window has the newest copy, which the row reads, and is
// told of a save from the parent's row.
#[test]
fn a_starter_row_saves_nothing_and_a_save_from_the_parents_row_reaches_it() {
    let mut state = viewing(THREAD);
    apply(
        &mut state,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", mine(ORIGIN, GENERAL));

    let (refused, events) = save(&mut state, THREAD, STARTER_ROW, "from the row");
    assert!(refused.is_none());
    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(edit_of(&state, GENERAL, ORIGIN), "none");
    assert_eq!(starter_text(&state), "hi");

    let (wanted, events) = save(&mut state, GENERAL, ORIGIN, "saved");

    assert_eq!(wanted.unwrap().channel.get(), GENERAL);
    assert_eq!(events, [updated(ORIGIN), updated(STARTER_ROW)]);
    assert_eq!(text(&state, GENERAL, ORIGIN), "saved");
    assert_eq!(starter_text(&state), "saved");
}

// The row reads the parent's window, so it is told of a change there that its own copy
// already had.
#[test]
fn a_starter_row_is_told_when_only_the_parents_copy_changes() {
    let mut state = viewing(THREAD);
    let mut origin = mine(ORIGIN, GENERAL);
    origin["content"] = "elsewhere".into();
    origin["edited_timestamp"] = EARLIER.into();
    apply(&mut state, "MESSAGE_CREATE", starter_row(Some(origin)));
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", mine(ORIGIN, GENERAL));
    assert_eq!(starter_text(&state), "hi");

    let events = update(&mut state, GENERAL, ORIGIN, "elsewhere", EARLIER);

    assert_eq!(events, [updated(ORIGIN), updated(STARTER_ROW)]);
    assert_eq!(starter_text(&state), "elsewhere");
}

// As a page: a starter fetched again while a save of its message waits shows the saved text.
#[test]
fn a_starter_fetched_while_a_save_waits_shows_the_saved_text() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    save(state, GENERAL, ORIGIN, "saved");
    asked(state, GENERAL, ORIGIN);
    // The thread's list let go, and opened again: its starter is fetched anew.
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    state.view_channel(id(THREAD), &mut Vec::new());
    apply(state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();

    let origin = wire(&mine(ORIGIN, GENERAL));
    state.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());

    assert_eq!(starter_text(state), "saved");
}

// The fetch may have read the message before the delete; its late answer shows nothing.
#[test]
fn a_starter_whose_message_is_deleted_while_it_is_fetched_is_unavailable() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();

    let events = apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(events, [updated(STARTER_ROW)]);
    assert_eq!(starter_text(&state), "(unavailable)");
    let origin = wire(&mine(ORIGIN, GENERAL));
    state.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());
    assert_eq!(starter_text(&state), "(unavailable)");
}

// The fetch may have read the message before the edit; its late answer shows the edit.
#[test]
fn a_starter_edited_while_it_is_fetched_shows_the_edit() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();

    update(&mut state, GENERAL, ORIGIN, "elsewhere", EARLIER);

    let origin = wire(&mine(ORIGIN, GENERAL));
    state.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());
    assert_eq!(starter_text(&state), "elsewhere");
}

// The thread's page was read before the delete and lands after it.
#[test]
fn a_thread_page_read_before_its_starters_delete_shows_the_starter_unavailable() {
    for known in [false, true] {
        let mut state = viewing(THREAD);
        if known {
            apply(
                &mut state,
                "MESSAGE_CREATE",
                starter_row(Some(mine(ORIGIN, GENERAL))),
            );
            assert_eq!(starter_text(&state), "hi");
        }
        let mut events = Vec::new();
        let ticket = state
            .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
            .unwrap();
        apply(
            &mut state,
            "MESSAGE_DELETE",
            json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
        );

        let page = starter_row(Some(mine(ORIGIN, GENERAL)));
        state.finish_load(ticket, vec![wire(&page)], true, &mut events);

        assert_eq!(starter_text(&state), "(unavailable)", "known {known}");
    }
}

// The thread's page was read before the edit and lands after it.
#[test]
fn a_thread_page_read_before_its_starters_edit_shows_the_edit() {
    for known in [false, true] {
        let mut state = viewing(THREAD);
        if known {
            apply(
                &mut state,
                "MESSAGE_CREATE",
                starter_row(Some(mine(ORIGIN, GENERAL))),
            );
            assert_eq!(starter_text(&state), "hi");
        }
        let mut events = Vec::new();
        let ticket = state
            .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
            .unwrap();
        update(&mut state, GENERAL, ORIGIN, "elsewhere", EARLIER);

        let page = starter_row(Some(mine(ORIGIN, GENERAL)));
        state.finish_load(ticket, vec![wire(&page)], true, &mut events);

        assert_eq!(starter_text(&state), "elsewhere", "known {known}");
    }
}

// A reply in the thread to the message it started from: its line shows the parent's message.
#[test]
fn a_page_read_before_an_edit_of_a_reply_target_in_another_channel_shows_the_edit() {
    let mut state = viewing(THREAD);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    update(&mut state, GENERAL, ORIGIN, "elsewhere", EARLIER);

    let mut reply = message(STARTER_ROW + 1, THREAD);
    reply["type"] = 19.into();
    reply["message_reference"] =
        json!({"message_id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()});
    reply["referenced_message"] = mine(ORIGIN, GENERAL);
    state.finish_load(ticket, vec![wire(&reply)], true, &mut events);

    match state.reply_target(id(GENERAL), id(ORIGIN)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "elsewhere"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// The page or the fetch read a newer edit than the one the gateway told of while it ran.
#[test]
fn a_starter_read_with_an_edit_newer_than_an_update_heard_meanwhile_keeps_its_edit() {
    for fetched in [false, true] {
        let mut state = viewing(THREAD);
        let mut events = Vec::new();
        let mut newest = mine(ORIGIN, GENERAL);
        newest["content"] = "newest".into();
        newest["edited_timestamp"] = LATER.into();
        if fetched {
            apply(&mut state, "MESSAGE_CREATE", starter_row(None));
            let ask = state.starter_to_fetch(id(THREAD)).unwrap();
            update(&mut state, GENERAL, ORIGIN, "older", EARLIER);
            let found = StarterFetch::Found(Box::new(wire(&newest)));
            state.settle_starter(ask, found, &mut events);
        } else {
            let ticket = state
                .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
                .unwrap();
            update(&mut state, GENERAL, ORIGIN, "older", EARLIER);
            let page = starter_row(Some(newest));
            state.finish_load(ticket, vec![wire(&page)], true, &mut events);
        }

        assert_eq!(starter_text(&state), "newest", "fetched {fetched}");
    }
}

// The thread's page read the starter before the save, and lands after Discord's answer.
#[test]
fn a_thread_page_read_before_a_settled_save_of_its_starter_keeps_the_saved_text() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "saved");
    asked(state, GENERAL, ORIGIN);
    let saved = edited(ORIGIN, GENERAL, "saved", LATER);
    assert!(done(&answer(state, GENERAL, ORIGIN, Ok(Some(saved))).0));
    assert_eq!(starter_text(state), "saved");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "saved");
}

// Discord took the first save and refused the second: the page read before both is older than
// the first's answer.
#[test]
fn a_thread_page_read_before_an_answered_save_keeps_its_text_after_a_later_saves_refusal() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "first");
    assert_eq!(asked(state, GENERAL, ORIGIN), "first");
    save(state, GENERAL, ORIGIN, "second");
    let taken = edited(ORIGIN, GENERAL, "first", LATER);
    assert!(matches!(
        answer(state, GENERAL, ORIGIN, Ok(Some(taken))).0,
        EditOutcome::Again
    ));
    assert_eq!(asked(state, GENERAL, ORIGIN), "second");
    let (refused, _) = answer(state, GENERAL, ORIGIN, Err(EditError::Forbidden));
    assert!(matches!(refused, EditOutcome::Refused(..)));
    assert_eq!(starter_text(state), "first");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "first");
}

#[test]
fn a_thread_page_read_before_an_answered_save_keeps_its_text_after_the_refusal_is_dismissed() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "first");
    asked(state, GENERAL, ORIGIN);
    save(state, GENERAL, ORIGIN, "second");
    let taken = edited(ORIGIN, GENERAL, "first", LATER);
    answer(state, GENERAL, ORIGIN, Ok(Some(taken)));
    asked(state, GENERAL, ORIGIN);
    answer(state, GENERAL, ORIGIN, Err(EditError::Forbidden));
    state.dismiss_edit(id(GENERAL), id(ORIGIN), &mut events);
    assert_eq!(edit_of(state, GENERAL, ORIGIN), "none");
    assert_eq!(starter_text(state), "first");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "first");
}

// The second save went back to the text Discord took: nothing more to ask.
#[test]
fn a_thread_page_read_before_an_answered_save_keeps_its_text_when_the_next_save_settles_on_it() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "first");
    asked(state, GENERAL, ORIGIN);
    save(state, GENERAL, ORIGIN, "second");
    let taken = edited(ORIGIN, GENERAL, "first", LATER);
    assert!(matches!(
        answer(state, GENERAL, ORIGIN, Ok(Some(taken))).0,
        EditOutcome::Again
    ));
    save(state, GENERAL, ORIGIN, "first");
    assert_eq!(ask(state, GENERAL, ORIGIN), None, "Discord has it");
    assert_eq!(edit_of(state, GENERAL, ORIGIN), "none");
    assert_eq!(starter_text(state), "first");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "first");
}

// The refused text was given up for the one Discord took: the edit ends without a request.
#[test]
fn a_thread_page_read_before_an_answered_save_keeps_its_text_when_the_refused_one_is_saved_back() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "first");
    asked(state, GENERAL, ORIGIN);
    save(state, GENERAL, ORIGIN, "second");
    let taken = edited(ORIGIN, GENERAL, "first", LATER);
    answer(state, GENERAL, ORIGIN, Ok(Some(taken)));
    asked(state, GENERAL, ORIGIN);
    answer(state, GENERAL, ORIGIN, Err(EditError::Forbidden));
    let (wanted, _) = save(state, GENERAL, ORIGIN, "first");
    assert!(!wanted.unwrap().changed, "Discord has it");
    assert_eq!(edit_of(state, GENERAL, ORIGIN), "none");
    assert_eq!(starter_text(state), "first");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "first");
}

// As many later refusals as are kept push this one out.
#[test]
fn a_thread_page_read_before_an_answered_save_keeps_its_text_when_its_refusal_is_let_go() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");
    let state = &mut copy.state;
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(state, GENERAL, ORIGIN, "first");
    asked(state, GENERAL, ORIGIN);
    save(state, GENERAL, ORIGIN, "second");
    let taken = edited(ORIGIN, GENERAL, "first", LATER);
    answer(state, GENERAL, ORIGIN, Ok(Some(taken)));
    asked(state, GENERAL, ORIGIN);
    answer(state, GENERAL, ORIGIN, Err(EditError::Forbidden));
    state.view_channel(id(GENERAL), &mut Vec::new());
    for other in 0..u64::try_from(FAILED_KEPT).unwrap() {
        apply(state, "MESSAGE_CREATE", mine(500 + other, GENERAL));
        save(state, GENERAL, 500 + other, "saved");
        asked(state, GENERAL, 500 + other);
        answer(state, GENERAL, 500 + other, Err(EditError::Forbidden));
    }
    assert_eq!(edit_of(state, GENERAL, ORIGIN), "none", "the oldest went");
    assert_eq!(starter_text(state), "first");

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(state), "first");
}

// However many deletes come before it lands, the page's starter is one of them.
#[test]
fn a_thread_page_read_before_its_starters_delete_lands_after_many_deletes_unavailable() {
    let mut state = viewing(THREAD);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
    );
    let others: Vec<String> = (0..100).map(|n| (500 + n).to_string()).collect();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": others, "channel_id": GENERAL.to_string()}),
    );

    let page = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(ticket, vec![wire(&page)], true, &mut events);

    assert_eq!(starter_text(&state), "(unavailable)");
}

// A page that failed reads nothing any more: no delete after it is kept for it.
#[test]
fn deletes_are_let_go_after_a_page_that_failed() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let failed = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.abort_load(failed, &mut events);

    for n in 0..20_u64 {
        apply(
            &mut state,
            "MESSAGE_DELETE",
            json!({"id": (500 + n).to_string(), "channel_id": GENERAL.to_string()}),
        );
    }

    assert_eq!(state.windows.deleted_len(), 0);
}

// Each delete comes while some page loads, but no page runs long: none needs the old deletes.
#[test]
fn deletes_are_let_go_once_no_running_page_began_before_them() {
    let mut state = viewing(GENERAL);
    state.view_channel(id(THREAD), &mut Vec::new());
    let mut events = Vec::new();
    let mut running = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    for n in 0..20_u64 {
        apply(
            &mut state,
            "MESSAGE_DELETE",
            json!({"id": (500 + n).to_string(), "channel_id": GENERAL.to_string()}),
        );
        let channel = if n % 2 == 0 { THREAD } else { GENERAL };
        let next = state
            .begin_load(id(channel), LoadKind::Latest, 2 + n, &mut events)
            .unwrap();
        state.finish_load(running, Vec::new(), true, &mut events);
        running = next;
    }

    assert!(
        state.windows.deleted_len() <= 1,
        "{}",
        state.windows.deleted_len()
    );
}

// Of any channel, for a page or a starter's fetch: none while no read runs, none once the reads
// that began before them end, in either order, a page that lands or fails.
#[test]
fn updates_are_kept_only_while_a_read_that_began_before_them_runs() {
    let end_page = |state: &mut State, page: LoadTicket, fails: bool| {
        let mut events = Vec::new();
        if fails {
            state.abort_load(page, &mut events);
        } else {
            let rows = vec![wire(&starter_row(None))];
            state.finish_load(page, rows, true, &mut events);
        }
    };
    for page_first in [false, true] {
        for fails in [false, true] {
            let mut state = viewing(THREAD);
            apply(&mut state, "MESSAGE_CREATE", starter_row(None));
            update(&mut state, GENERAL, 10, "before", EARLIER);
            assert_eq!(state.windows.kept_len(), 0, "no read runs");

            let page = state
                .begin_load(id(THREAD), LoadKind::Latest, 1, &mut Vec::new())
                .unwrap();
            let ask = state.starter_to_fetch(id(THREAD)).unwrap();
            update(&mut state, GENERAL, 10, "during", EARLIER);
            update(&mut state, THREAD, 11, "during", EARLIER);
            assert_eq!(state.windows.kept_len(), 2);

            if page_first {
                end_page(&mut state, page, fails);
                assert_eq!(state.windows.kept_len(), 2, "the fetch began before them");
                state.settle_starter(ask, StarterFetch::Gone, &mut Vec::new());
            } else {
                state.settle_starter(ask, StarterFetch::Gone, &mut Vec::new());
                assert_eq!(state.windows.kept_len(), 2, "the page began before them");
                end_page(&mut state, page, fails);
            }

            let ended = format!("page first {page_first}, fails {fails}");
            assert_eq!(state.windows.kept_len(), 0, "{ended}");
        }
    }
}

// Every delete is kept for the running page, and each one looks at few of them however many came.
#[test]
fn a_delete_while_a_page_loads_looks_at_few_of_the_kept_ones_however_many_there_are() {
    let looked_at = |count: usize| {
        let mut state = viewing(GENERAL);
        let _running = state
            .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut Vec::new())
            .unwrap();
        let ids: Vec<String> = (0..count).map(|n| (1_000 + n).to_string()).collect();
        let before = kept_changes_looked_at();
        apply(
            &mut state,
            "MESSAGE_DELETE_BULK",
            json!({"ids": ids, "channel_id": GENERAL.to_string()}),
        );
        assert_eq!(state.windows.deleted_len(), count);
        kept_changes_looked_at() - before
    };

    let (few, many) = (looked_at(1_000), looked_at(16_000));

    assert!(few > 0, "a delete's looks at the kept ones are counted");
    // Sixteen times the deletes: a search looks at a few more for each, a walk at 16 times as many.
    assert!(many < 2 * 16 * few, "{few} for 1,000, {many} for 16,000");
}

// Every update is kept for the running page, and the updates and the page that lands after them
// look at each kept one a few times however many came.
#[test]
fn updates_while_a_page_loads_look_at_few_of_the_kept_ones_however_many_there_are() {
    let looked_at = |count: u64| {
        let mut state = viewing(GENERAL);
        let mut events = Vec::new();
        let ticket = state
            .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
            .unwrap();
        let before = kept_changes_looked_at();
        for n in 0..count {
            let text = format!("edit {n}");
            update(&mut state, GENERAL, 1_000 + n % 50, &text, EARLIER);
        }
        let replies = (0..50).map(|n| {
            let mut reply = message(2_000 + n, GENERAL);
            reply["type"] = 19.into();
            reply["message_reference"] =
                json!({"message_id": (1_000 + n).to_string(), "channel_id": GENERAL.to_string()});
            reply["referenced_message"] = message(1_000 + n, GENERAL);
            wire(&reply)
        });
        state.finish_load(ticket, replies.collect(), true, &mut events);
        kept_changes_looked_at() - before
    };

    let (few, many) = (looked_at(1_000), looked_at(16_000));

    assert!(few > 0, "the looks at the kept ones are counted");
    // Sixteen times the updates: a search looks at a few more for each, a walk at 16 times as many.
    assert!(many < 2 * 16 * few, "{few} for 1,000, {many} for 16,000");
}

// The starter row went while its fetch ran, so the delete found no row that shows it.
#[test]
fn a_starter_fetched_before_its_delete_without_its_row_comes_back_unavailable() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": STARTER_ROW.to_string(), "channel_id": THREAD.to_string()}),
    );
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
    );

    let origin = wire(&mine(ORIGIN, GENERAL));
    state.settle_starter(ask, StarterFetch::Found(Box::new(origin)), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));

    assert_eq!(starter_text(&state), "(unavailable)");
}

// The thread was let go and opened again while the first fetch ran; its message went between.
#[test]
fn a_starter_fetch_from_before_the_thread_was_let_go_settles_nothing_of_a_later_one() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let first = state.starter_to_fetch(id(THREAD)).unwrap();
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
    );
    state.view_channel(id(THREAD), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let second = state.starter_to_fetch(id(THREAD)).unwrap();

    let origin = wire(&mine(ORIGIN, GENERAL));
    state.settle_starter(
        first,
        StarterFetch::Found(Box::new(origin)),
        &mut Vec::new(),
    );
    state.settle_starter(second, StarterFetch::Gone, &mut Vec::new());

    assert_eq!(starter_text(&state), "(unavailable)");
}

// The starter answers a message deleted while the fetch ran, which no reply had named yet.
#[test]
fn a_fetched_starters_reply_target_deleted_while_it_was_fetched_is_deleted() {
    const TARGET: u64 = 400_000_000_000_000_018;
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": TARGET.to_string(), "channel_id": GENERAL.to_string()}),
    );

    let mut origin = mine(ORIGIN, GENERAL);
    origin["type"] = 19.into();
    origin["message_reference"] =
        json!({"message_id": TARGET.to_string(), "channel_id": GENERAL.to_string()});
    origin["referenced_message"] = message(TARGET, GENERAL);
    state.settle_starter(
        ask,
        StarterFetch::Found(Box::new(wire(&origin))),
        &mut Vec::new(),
    );

    assert_eq!(starter_text(&state), "hi");
    assert_eq!(
        state.reply_target(id(GENERAL), id(TARGET)),
        ReplyTarget::Deleted
    );
}

// The starter answers a message edited while the fetch ran.
#[test]
fn a_fetched_starters_reply_target_edited_while_it_was_fetched_shows_the_edit() {
    const TARGET: u64 = 400_000_000_000_000_018;
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let ask = state.starter_to_fetch(id(THREAD)).unwrap();
    update(&mut state, GENERAL, TARGET, "elsewhere", EARLIER);

    let mut origin = mine(ORIGIN, GENERAL);
    origin["type"] = 19.into();
    origin["message_reference"] =
        json!({"message_id": TARGET.to_string(), "channel_id": GENERAL.to_string()});
    origin["referenced_message"] = message(TARGET, GENERAL);
    state.settle_starter(
        ask,
        StarterFetch::Found(Box::new(wire(&origin))),
        &mut Vec::new(),
    );

    match state.reply_target(id(GENERAL), id(TARGET)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "elsewhere"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

#[test]
fn an_edit_from_the_gateway_reaches_a_fetched_starter_and_tells_its_row() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");

    let events = update(&mut copy.state, GENERAL, ORIGIN, "elsewhere", EARLIER);

    assert_eq!(events, [updated(STARTER_ROW)]);
    assert_eq!(starter_text(&copy.state), "elsewhere");
}

#[test]
fn an_update_that_changes_nothing_tells_no_starter_row() {
    let mut copy = copies().remove(3);
    assert_eq!(copy.name, "fetched starter");

    let events = apply(
        &mut copy.state,
        "MESSAGE_UPDATE",
        json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string(), "content": "hi"}),
    );

    assert_eq!(events, [] as [&str; 0]);
}

#[test]
fn an_unchanged_save_asks_nothing_and_shows_nothing() {
    let mut state = general();

    let (wanted, events) = save(&mut state, GENERAL, 10, "hi");

    assert!(!wanted.unwrap().changed);
    assert_eq!(events, [] as [&str; 0]);
    assert!(ask(&mut state, GENERAL, 10).is_none());
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
}

#[test]
fn a_blank_save_is_refused_unless_an_attachment_or_a_sticker_stays() {
    let mut state = general();
    let mut with_file = mine(11, GENERAL);
    with_file["attachments"] = json!([{
        "id": "700000000000000001", "filename": "a.png", "size": 3,
        "url": "https://cdn.discordapp.com/a.png", "proxy_url": "https://media.discordapp.net/a.png",
    }]);
    apply(&mut state, "MESSAGE_CREATE", with_file);
    let mut with_sticker = mine(12, GENERAL);
    with_sticker["sticker_items"] =
        json!([{"id": "800000000000000001", "name": "wave", "format_type": 1}]);
    apply(&mut state, "MESSAGE_CREATE", with_sticker);

    assert!(save(&mut state, GENERAL, 10, " \n ").0.is_none());
    assert_eq!(text(&state, GENERAL, 10), "hi");
    for kept in [11, 12] {
        let (wanted, _) = save(&mut state, GENERAL, kept, "");
        assert!(wanted.unwrap().changed, "{kept}");
        assert_eq!(asked(&mut state, GENERAL, kept), "", "{kept}");
    }
}

// No text, attachment or sticker, and Edit is offered: saved as it is, it changes nothing.
#[test]
fn an_unchanged_save_of_a_message_without_text_asks_nothing() {
    let mut state = viewing(GENERAL);
    let mut bare = mine(10, GENERAL);
    bare["content"] = "".into();
    apply(&mut state, "MESSAGE_CREATE", bare);
    assert!(actions(&state, GENERAL, 10).0, "Edit is offered");

    let (wanted, events) = save(&mut state, GENERAL, 10, "");

    assert!(!wanted.expect("nothing to refuse").changed);
    assert_eq!(events, [] as [&str; 0]);
    assert!(ask(&mut state, GENERAL, 10).is_none());
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert!(
        save(&mut state, GENERAL, 10, " ").0.is_none(),
        "other blank text"
    );
}

#[test]
fn a_save_where_editing_isnt_offered_changes_nothing() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));

    let (wanted, events) = save(&mut state, GENERAL, 10, "mine now");

    assert!(wanted.is_none());
    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(text(&state, GENERAL, 10), "hi");
}

#[test]
fn the_latest_save_is_asked_once_the_one_on_its_way_is_answered() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    assert_eq!(asked(&mut state, GENERAL, 10), "first");

    let (wanted, _) = save(&mut state, GENERAL, 10, "second");
    assert!(wanted.unwrap().changed);
    assert_eq!(text(&state, GENERAL, 10), "second");
    let first = edited(10, GENERAL, "first", EARLIER);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(Some(first)));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(text(&state, GENERAL, 10), "second", "the newer save stays");
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    assert_eq!(asked(&mut state, GENERAL, 10), "second");
    let second = edited(10, GENERAL, "second", LATER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(second))).0));
    assert_eq!(text(&state, GENERAL, 10), "second");
}

// Saved back to Discord's text while another save is on its way: that one is undone.
#[test]
fn a_save_back_to_the_old_text_while_a_save_runs_is_asked_too() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    assert_eq!(asked(&mut state, GENERAL, 10), "first");

    save(&mut state, GENERAL, 10, "hi");
    let first = edited(10, GENERAL, "first", EARLIER);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(Some(first)));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// Saved back to Discord's text before its request went: nothing is asked, and the edit ends.
#[test]
fn a_save_back_to_the_old_text_before_the_request_ends_the_edit_without_one() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    save(&mut state, GENERAL, 10, "hi");

    let mut events = Vec::new();
    let asked = state.ask_edit(id(GENERAL), id(10), &mut events);

    assert!(asked.is_none());
    assert_eq!(
        events.iter().map(describe).collect::<Vec<_>>(),
        [updated(10)]
    );
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert_eq!(text(&state, GENERAL, 10), "hi");
    assert!(matches!(
        answer(&mut state, GENERAL, 10, Ok(None)).0,
        EditOutcome::Gone
    ));
}

#[test]
fn a_refused_save_that_a_newer_one_replaced_asks_for_the_newer_one() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");

    let blocked = EditError::MessageBlocked {
        reason: "No".to_owned(),
    };
    let (outcome, events) = answer(&mut state, GENERAL, 10, Err(blocked));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(events, [] as [&str; 0]);
    assert_eq!(text(&state, GENERAL, 10), "second");
    assert_eq!(asked(&mut state, GENERAL, 10), "second");
}

// D162 "whichever comes first": the gateway's word ends the pending look before the answer.
#[test]
fn the_gateway_showing_the_saved_text_ends_the_pending_look_before_the_answer() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);

    let events = update(&mut state, GENERAL, 10, "saved", EARLIER);

    assert_eq!(events, [updated(10)], "the edit time");
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    let message = state.message(id(GENERAL), id(10)).unwrap();
    assert!(message.edited_timestamp.is_some());
    let (outcome, events) = answer(&mut state, GENERAL, 10, Ok(None));
    assert!(done(&outcome));
    assert_eq!(events, [] as [&str; 0], "nothing more to show");
}

// A lost answer: the gateway already said Discord has it.
#[test]
fn a_failure_after_the_gateway_showed_the_text_counts_as_done() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "saved", EARLIER);

    let lost = EditError::Request(RequestError::UnexpectedResponse);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(lost));

    assert!(done(&outcome));
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert_eq!(text(&state, GENERAL, 10), "saved");
}

// The echo usually beats the PATCH's answer: a later save looks pending again.
#[test]
fn a_save_after_the_echo_of_the_one_on_its_way_is_pending_again() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "first", EARLIER);
    assert_eq!(edit_of(&state, GENERAL, 10), "none");

    save(&mut state, GENERAL, 10, "second");

    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    update(&mut state, GENERAL, 10, "first", EARLIER);
    assert_eq!(
        text(&state, GENERAL, 10),
        "second",
        "a repeated echo doesn't show"
    );
}

// The gateway is in Discord's order: an edit from elsewhere after the earlier answer wins.
#[test]
fn an_unreadable_answer_after_an_edit_from_elsewhere_never_brings_back_an_earlier_answer() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let first = edited(10, GENERAL, "first", EARLIER);
    answer(&mut state, GENERAL, 10, Ok(Some(first)));
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);

    answer(&mut state, GENERAL, 10, Ok(None));

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

#[test]
fn an_earlier_saves_echo_never_shows_while_a_later_one_waits() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");

    update(&mut state, GENERAL, 10, "first", EARLIER);

    assert_eq!(text(&state, GENERAL, 10), "second");
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    assert!(matches!(
        answer(&mut state, GENERAL, 10, Ok(None)).0,
        EditOutcome::Again
    ));
    assert_eq!(asked(&mut state, GENERAL, 10), "second");
    update(&mut state, GENERAL, 10, "second", LATER);
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(None)).0));
    assert_eq!(text(&state, GENERAL, 10), "second");
}

// Another device's edit after the user's: the newer by Discord's edit time shows at the end.
#[test]
fn a_newer_edit_from_elsewhere_shows_once_the_requests_end() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "saved", EARLIER);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);

    let answered = edited(10, GENERAL, "saved", EARLIER);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(Some(answered)));

    assert!(done(&outcome));
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

#[test]
fn an_edit_from_elsewhere_while_a_save_waits_shows_if_the_answer_is_older() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);

    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    assert_eq!(text(&state, GENERAL, 10), "saved", "still the save, dimmed");
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    let answered = edited(10, GENERAL, "saved", EARLIER);
    answer(&mut state, GENERAL, 10, Ok(Some(answered)));

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
}

// The answer comes before the gateway: its edit time and mentions show with it.
#[test]
fn the_answer_shows_its_edit_time_and_mentions_before_the_gateway() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "for <@100000000000000002>");
    asked(&mut state, GENERAL, 10);
    let mut answered = edited(10, GENERAL, "for <@100000000000000002>", EARLIER);
    answered.mentions = vec![wire(&json!({
        "id": MIRA.to_string(), "username": "mira", "discriminator": "0", "avatar": null,
    }))];
    answered.mention_everyone = true;
    answered.mention_roles = vec![id(77)];

    let (outcome, events) = answer(&mut state, GENERAL, 10, Ok(Some(answered)));

    assert!(done(&outcome));
    assert_eq!(events, [updated(10)]);
    let message = state.message(id(GENERAL), id(10)).unwrap();
    assert!(message.edited_timestamp.is_some());
    let mentioned: Vec<u64> = message.mentions.iter().map(|user| user.id.get()).collect();
    assert_eq!(mentioned, [MIRA]);
    assert!(message.mentions_user(id(MIRA)));
    assert!(message.mention_everyone);
    assert_eq!(&*message.mention_roles, [id(77)]);
}

// Ruling 3: a link preview the gateway added stays when the answer comes after it.
#[test]
fn the_answer_leaves_the_embeds_the_gateway_added_since() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "see https://example.com");
    asked(&mut state, GENERAL, 10);
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10", "channel_id": GENERAL.to_string(),
            "embeds": [{"type": "link", "url": "https://example.com", "title": "Example"}],
        }),
    );

    let answered = edited(10, GENERAL, "see https://example.com", EARLIER);
    answer(&mut state, GENERAL, 10, Ok(Some(answered)));

    let message = state.message(id(GENERAL), id(10)).unwrap();
    assert_eq!(message.embeds.len(), 1);
    assert_eq!(&*message.content, "see https://example.com");
}

// The gateway is in Discord's order: what it said since the request is newer than a guess.
#[test]
fn an_answer_that_isnt_a_message_after_an_edit_from_elsewhere_leaves_that_edit() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);

    answer(&mut state, GENERAL, 10, Ok(None));

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// The first save's echo hasn't come: its answer is all that says the message was edited.
#[test]
fn a_refusal_after_an_answered_save_shows_that_answers_edit_with_its_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let mut first = mine(10, GENERAL);
    first["content"] = "first <@2>".into();
    first["edited_timestamp"] = EARLIER.into();
    first["mentions"] = json!([{"id": "2", "username": "ray", "discriminator": "0"}]);
    answer(&mut state, GENERAL, 10, Ok(Some(wire(&first))));
    asked(&mut state, GENERAL, 10);

    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    let shown = state.message(id(GENERAL), id(10)).unwrap();
    assert_eq!(&*shown.content, "first <@2>");
    assert!(shown.edited_timestamp.is_some(), "edited");
    let mentioned: Vec<u64> = shown.mentions.iter().map(|user| user.id.get()).collect();
    assert_eq!(mentioned, [2]);
}

// Another device's edit brought the text the user saved next; Discord never took the first save.
#[test]
fn a_save_of_discords_text_after_a_refusal_asks_nothing() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", EARLIER);
    save(&mut state, GENERAL, 10, "elsewhere");

    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert!(matches!(outcome, EditOutcome::Again));
    assert!(ask(&mut state, GENERAL, 10).is_none());
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// The first save may have reached Discord before its answer was lost: the save back is asked.
#[test]
fn a_save_back_after_a_lost_request_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "hi");

    let lost = EditError::Request(RequestError::Closed);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(lost));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// The lost first save may have reached Discord; the next one's refusal doesn't say it didn't.
#[test]
fn a_save_back_after_a_lost_request_and_the_next_saves_refusal_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let lost = EditError::Request(RequestError::Closed);
    assert!(matches!(
        answer(&mut state, GENERAL, 10, Err(lost)).0,
        EditOutcome::Again
    ));
    assert_eq!(asked(&mut state, GENERAL, 10), "second");
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert_eq!(text(&state, GENERAL, 10), "hi");

    let (wanted, _) = save(&mut state, GENERAL, 10, "hi");

    assert!(wanted.unwrap().changed);
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// The refused save's request was lost, so it may have reached Discord: a save back is asked.
#[test]
fn a_save_back_to_discords_text_after_a_lost_refused_request_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    assert_eq!(text(&state, GENERAL, 10), "hi");

    let (wanted, _) = save(&mut state, GENERAL, 10, "hi");

    assert!(wanted.unwrap().changed);
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// Dismissing the refusal doesn't tell whether the lost request reached Discord.
#[test]
fn a_save_of_discords_text_after_a_lost_requests_refusal_was_dismissed_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    state.dismiss_edit(id(GENERAL), id(10), &mut Vec::new());
    assert_eq!(edit_of(&state, GENERAL, 10), "none");

    let (wanted, _) = save(&mut state, GENERAL, 10, "hi");

    assert!(wanted.unwrap().changed);
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// Discord answered the save that was asked for the doubt's sake: its text is known again.
#[test]
fn a_lost_requests_doubt_ends_with_the_save_it_had_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    state.dismiss_edit(id(GENERAL), id(10), &mut Vec::new());
    save(&mut state, GENERAL, 10, "hi");
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
    let answered = edited(10, GENERAL, "hi", LATER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(answered))).0));

    let (wanted, events) = save(&mut state, GENERAL, 10, "hi");

    assert!(!wanted.unwrap().changed);
    assert_eq!(events, [] as [&str; 0]);
    assert!(ask(&mut state, GENERAL, 10).is_none());
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
}

// A refusal let go for the limit leaves its lost request's doubt behind, as a dismissed one does.
#[test]
fn a_save_of_discords_text_after_a_lost_requests_refusal_went_for_the_limit_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    let last = 10 + u64::try_from(FAILED_KEPT).unwrap();
    for message in 11..=last {
        apply(&mut state, "MESSAGE_CREATE", mine(message, GENERAL));
        save(&mut state, GENERAL, message, "saved");
        asked(&mut state, GENERAL, message);
        answer(&mut state, GENERAL, message, Err(EditError::Forbidden));
    }
    assert_eq!(edit_of(&state, GENERAL, 10), "none", "the oldest went");

    let (wanted, _) = save(&mut state, GENERAL, 10, "hi");

    assert!(wanted.unwrap().changed);
    assert_eq!(asked(&mut state, GENERAL, 10), "hi");
}

// A request that failed on its way may have reached Discord.
#[test]
fn a_save_of_discords_text_after_a_lost_request_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", EARLIER);
    save(&mut state, GENERAL, 10, "elsewhere");

    let lost = EditError::Request(RequestError::Closed);
    answer(&mut state, GENERAL, 10, Err(lost));

    assert_eq!(asked(&mut state, GENERAL, 10), "elsewhere");
}

// Discord took the save, before or after the edit from elsewhere the gateway told of since.
#[test]
fn a_save_of_discords_text_after_an_answer_that_isnt_a_message_is_asked() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", EARLIER);
    save(&mut state, GENERAL, 10, "elsewhere");

    answer(&mut state, GENERAL, 10, Ok(None));

    assert_eq!(asked(&mut state, GENERAL, 10), "elsewhere");
}

// Another device's edit came first at Discord, but its update after this save's answer.
#[test]
fn an_update_older_than_a_settled_saves_answer_leaves_the_saved_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    let mine = edited(10, GENERAL, "mine", LATER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(mine))).0));

    update(&mut state, GENERAL, 10, "elsewhere", EARLIER);
    assert_eq!(text(&state, GENERAL, 10), "mine");

    update(&mut state, GENERAL, 10, "mine", LATER);
    update(
        &mut state,
        GENERAL,
        10,
        "newer",
        "2026-11-15T12:10:00+00:00",
    );
    assert_eq!(text(&state, GENERAL, 10), "newer");
}

// Another device's edit came while the save still showed; the user saves the same text again.
#[test]
fn a_save_again_after_another_devices_edit_under_the_shown_save_is_asked_again() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    assert_eq!(text(&state, GENERAL, 10), "mine");

    save(&mut state, GENERAL, 10, "mine");
    let first = edited(10, GENERAL, "mine", EARLIER);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(Some(first)));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "mine");
}

// The first request is refused, but the user saved the same text again after another device's
// edit came: that later save is its own wish and is asked for.
#[test]
fn a_save_of_the_same_text_after_another_devices_edit_is_asked_when_the_first_is_refused() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    save(&mut state, GENERAL, 10, "mine");

    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "mine");
}

// The save's echo came, then another device's edit; the user saves the same text over that one.
#[test]
fn a_save_again_over_another_devices_edit_while_the_first_runs_is_asked_again() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "mine", EARLIER);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");

    let (wanted, _) = save(&mut state, GENERAL, 10, "mine");

    assert!(wanted.unwrap().changed);
    assert_eq!(text(&state, GENERAL, 10), "mine");
    let first = edited(10, GENERAL, "mine", EARLIER);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(Some(first)));
    assert!(matches!(outcome, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "mine");
}

// An echo the HTTP answer overtook is older than it: it never brings back an older text.
#[test]
fn a_late_echo_older_than_an_answer_never_undoes_it() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let first = edited(10, GENERAL, "first", LATER);
    answer(&mut state, GENERAL, 10, Ok(Some(first)));

    update(&mut state, GENERAL, 10, "older", EARLIER);
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert_eq!(text(&state, GENERAL, 10), "first");
}

// The same echo, once the later save's refusal was dismissed: the answer is still the newer word.
#[test]
fn a_late_echo_older_than_an_answer_never_undoes_it_after_the_refusal_was_dismissed() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let first = edited(10, GENERAL, "first", LATER);
    answer(&mut state, GENERAL, 10, Ok(Some(first)));
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    state.dismiss_edit(id(GENERAL), id(10), &mut Vec::new());

    update(&mut state, GENERAL, 10, "older", EARLIER);

    assert_eq!(text(&state, GENERAL, 10), "first");
}

// The first save's echo arrives after a later save's answer, while the third save is on its way.
#[test]
fn an_echo_older_than_an_answer_leaves_a_save_back_to_its_text_pending() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let first = edited(10, GENERAL, "first", EARLIER);
    answer(&mut state, GENERAL, 10, Ok(Some(first)));
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "first");
    let second = edited(10, GENERAL, "second", LATER);
    answer(&mut state, GENERAL, 10, Ok(Some(second)));
    assert_eq!(asked(&mut state, GENERAL, 10), "first");

    update(&mut state, GENERAL, 10, "first", EARLIER);

    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    update(&mut state, GENERAL, 10, "second", LATER);
    assert_eq!(
        text(&state, GENERAL, 10),
        "first",
        "the save on its way still shows"
    );
}

#[test]
fn an_unreadable_answer_after_an_answer_shows_the_latest_save_also_after_an_older_echo() {
    for echo in [false, true] {
        let mut state = general();
        save(&mut state, GENERAL, 10, "first");
        asked(&mut state, GENERAL, 10);
        save(&mut state, GENERAL, 10, "second");
        let first = edited(10, GENERAL, "first", LATER);
        answer(&mut state, GENERAL, 10, Ok(Some(first)));
        asked(&mut state, GENERAL, 10);

        if echo {
            update(&mut state, GENERAL, 10, "older", EARLIER);
        }
        let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(None));

        assert!(done(&outcome), "echo {echo}");
        assert_eq!(text(&state, GENERAL, 10), "second", "echo {echo}");
    }
}

#[test]
fn an_answer_that_isnt_a_message_leaves_the_saved_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);

    let (outcome, events) = answer(&mut state, GENERAL, 10, Ok(None));

    assert!(done(&outcome));
    assert_eq!(text(&state, GENERAL, 10), "saved");
    assert_eq!(events, [updated(10)], "no longer pending");
}

// Discord's 10008 may be the first word of a delete the gateway's dispatch didn't bring.
#[test]
fn an_edit_refused_as_deleted_takes_the_message_away() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);

    let (outcome, events) = answer(&mut state, GENERAL, 10, Err(EditError::Deleted));

    assert!(matches!(
        outcome,
        EditOutcome::Refused(EditError::Deleted, ..)
    ));
    assert_eq!(events, ["MessageDeleted(10)"]);
    assert_eq!(text(&state, GENERAL, 10), "(gone)");
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
}

// The echo showed the save, or a newer save has Discord's text: 10008 still says it's gone.
#[test]
fn an_edit_refused_as_deleted_takes_the_message_away_whatever_came_before() {
    let mut seen = general();
    save(&mut seen, GENERAL, 10, "saved");
    asked(&mut seen, GENERAL, 10);
    update(&mut seen, GENERAL, 10, "saved", EARLIER);
    let mut back = general();
    save(&mut back, GENERAL, 10, "saved");
    asked(&mut back, GENERAL, 10);
    save(&mut back, GENERAL, 10, "hi");

    for (name, mut state) in [("seen", seen), ("saved back", back)] {
        let (outcome, _) = answer(&mut state, GENERAL, 10, Err(EditError::Deleted));

        assert!(
            matches!(outcome, EditOutcome::Refused(EditError::Deleted, ..)),
            "{name}"
        );
        assert_eq!(text(&state, GENERAL, 10), "(gone)", "{name}");
    }
}

#[test]
fn a_refused_edit_keeps_the_saved_text_until_saved_again_or_dismissed() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let (_, events) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert_eq!(events, [updated(10)]);

    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    assert_eq!(
        text(&state, GENERAL, 10),
        "elsewhere",
        "Discord's text shows"
    );
    assert_eq!(
        edit_of(&state, GENERAL, 10),
        "failed \"saved\": editing this message isn't allowed"
    );

    let mut events = Vec::new();
    state.dismiss_edit(id(GENERAL), id(10), &mut events);
    assert_eq!(
        events.iter().map(describe).collect::<Vec<_>>(),
        [updated(10)]
    );
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    let mut again = Vec::new();
    state.dismiss_edit(id(GENERAL), id(10), &mut again);
    assert!(again.is_empty());
}

#[test]
fn dismissing_an_edit_on_its_way_changes_nothing() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);

    let mut events = Vec::new();
    state.dismiss_edit(id(GENERAL), id(10), &mut events);

    assert!(events.is_empty());
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    assert_eq!(text(&state, GENERAL, 10), "saved");
}

#[test]
fn saving_a_refused_edit_again_asks_again() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    let (wanted, events) = save(&mut state, GENERAL, 10, "saved");

    assert!(wanted.unwrap().changed);
    assert_eq!(events, [updated(10)]);
    assert_eq!(text(&state, GENERAL, 10), "saved");
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    assert_eq!(asked(&mut state, GENERAL, 10), "saved");
}

// Discord has the other device's text since the refusal, not the text from before the edit.
#[test]
fn a_save_back_to_the_old_text_after_a_refusal_and_an_edit_from_elsewhere_is_asked() {
    for elsewhere_first in [true, false] {
        let mut state = general();
        save(&mut state, GENERAL, 10, "saved");
        asked(&mut state, GENERAL, 10);
        if elsewhere_first {
            update(&mut state, GENERAL, 10, "elsewhere", LATER);
        }
        answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
        if !elsewhere_first {
            update(&mut state, GENERAL, 10, "elsewhere", LATER);
        }
        assert_eq!(text(&state, GENERAL, 10), "elsewhere");

        let (wanted, _) = save(&mut state, GENERAL, 10, "hi");

        assert!(wanted.unwrap().changed, "elsewhere first {elsewhere_first}");
        assert_eq!(text(&state, GENERAL, 10), "hi");
        assert_eq!(asked(&mut state, GENERAL, 10), "hi");
    }
}

#[test]
fn a_refused_edit_saved_as_discords_text_is_forgotten_without_a_request() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    let (wanted, events) = save(&mut state, GENERAL, 10, "hi");

    assert!(!wanted.unwrap().changed);
    assert_eq!(events, [updated(10)]);
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert!(ask(&mut state, GENERAL, 10).is_none());
}

#[test]
fn refused_edits_are_kept_up_to_a_limit_and_across_a_new_session() {
    let mut state = viewing(GENERAL);
    // Ruling 5's 16, one more.
    let count = 17;
    for message in 10..10 + count {
        apply(&mut state, "MESSAGE_CREATE", mine(message, GENERAL));
        save(&mut state, GENERAL, message, "saved");
        asked(&mut state, GENERAL, message);
        answer(&mut state, GENERAL, message, Err(EditError::Forbidden));
    }

    assert_eq!(edit_of(&state, GENERAL, 10), "none", "the oldest went");
    assert!(edit_of(&state, GENERAL, 11).starts_with("failed"));
    state.apply(dispatch("READY", &ready_value()), &mut Vec::new());
    assert!(edit_of(&state, GENERAL, 10 + count - 1).starts_with("failed"));
}

// The refusal that just came is the user's latest word; the oldest other one goes, and its row is
// told.
#[test]
fn a_refusal_past_the_limit_keeps_itself_and_tells_the_row_whose_refusal_goes() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let last = 10 + u64::try_from(FAILED_KEPT).unwrap();
    for message in 11..=last {
        apply(&mut state, "MESSAGE_CREATE", mine(message, GENERAL));
        save(&mut state, GENERAL, message, "saved");
        asked(&mut state, GENERAL, message);
        answer(&mut state, GENERAL, message, Err(EditError::Forbidden));
    }

    let (outcome, mut events) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert!(matches!(outcome, EditOutcome::Refused(..)));
    assert!(edit_of(&state, GENERAL, 10).starts_with("failed"));
    assert_eq!(
        edit_of(&state, GENERAL, 11),
        "none",
        "the oldest other went"
    );
    assert!(edit_of(&state, GENERAL, last).starts_with("failed"));
    events.sort();
    assert_eq!(events, [updated(10), updated(11)]);

    // 10 began first but was refused last: the next refusal takes 12, the oldest refusal.
    let next = last + 1;
    apply(&mut state, "MESSAGE_CREATE", mine(next, GENERAL));
    save(&mut state, GENERAL, next, "saved");
    asked(&mut state, GENERAL, next);
    answer(&mut state, GENERAL, next, Err(EditError::Forbidden));
    assert!(edit_of(&state, GENERAL, 10).starts_with("failed"));
    assert_eq!(edit_of(&state, GENERAL, 12), "none");
}

#[test]
fn an_edit_of_a_reply_whose_target_it_doesnt_ping_keeps_the_ping_off() {
    let mut state = viewing(GENERAL);
    apply(&mut state, "MESSAGE_CREATE", message(10, GENERAL));
    let reply = |id: u64, mentions: Value| {
        let mut reply = reply_to_ten(id);
        reply["author"]["id"] = ME.to_string().into();
        reply["mentions"] = mentions;
        reply
    };
    let mira = json!([{"id": MIRA.to_string(), "username": "mira", "discriminator": "0"}]);
    apply(&mut state, "MESSAGE_CREATE", reply(11, json!([])));
    apply(&mut state, "MESSAGE_CREATE", reply(12, mira));
    let mut plain = mine(13, GENERAL);
    plain["mentions"] = json!([]);
    apply(&mut state, "MESSAGE_CREATE", plain);
    let mut command = reply(14, json!([]));
    command["type"] = 23.into();
    apply(&mut state, "MESSAGE_CREATE", command);

    let quiet: Vec<bool> = [11, 12, 13, 14]
        .into_iter()
        .map(|message| {
            save(&mut state, GENERAL, message, "edited");
            ask(&mut state, GENERAL, message).unwrap().quiet_reply
        })
        .collect();

    assert_eq!(quiet, [true, false, false, false], "replies only");
}

#[test]
fn a_reply_whose_target_isnt_loaded_is_edited_as_the_official_client_does() {
    let mut state = viewing(GENERAL);
    let mut reply = reply_to_ten(11);
    reply["author"]["id"] = ME.to_string().into();
    reply["mentions"] = json!([]);
    apply(&mut state, "MESSAGE_CREATE", reply);

    save(&mut state, GENERAL, 11, "edited");

    assert!(!ask(&mut state, GENERAL, 11).unwrap().quiet_reply);
}

#[test]
fn a_reply_only_the_pins_list_has_is_edited_without_the_ping_it_was_sent_without() {
    let mut state = viewing(GENERAL);
    let mut reply = reply_to_ten(11);
    reply["author"]["id"] = ME.to_string().into();
    reply["mentions"] = json!([]);
    reply["referenced_message"] = message(10, GENERAL);
    pinned_only(&mut state, GENERAL, &[reply]);
    assert!(matches!(
        state.reply_target(id(GENERAL), id(10)),
        ReplyTarget::Loaded(_)
    ));

    save(&mut state, GENERAL, 11, "edited");

    assert!(ask(&mut state, GENERAL, 11).unwrap().quiet_reply);
}

#[test]
fn a_status_change_of_a_message_only_the_pins_list_has_tells_the_list() {
    let mut state = viewing(GENERAL);
    pinned_only(&mut state, GENERAL, &[mine(10, GENERAL)]);
    let pins = format!("PinsChanged({GENERAL})");

    let (_, started) = begin_delete(&mut state, GENERAL, 10);
    let refused = delete_answered(&mut state, GENERAL, 10, false);
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    let mut dismissed = Vec::new();
    state.dismiss_edit(id(GENERAL), id(10), &mut dismissed);

    assert_eq!(started, std::slice::from_ref(&pins));
    assert_eq!(refused, std::slice::from_ref(&pins));
    assert_eq!(dismissed.iter().map(describe).collect::<Vec<_>>(), [pins]);
}

fn begin_delete(state: &mut State, channel: u64, row: u64) -> (Option<DeleteStart>, Vec<String>) {
    let mut events = Vec::new();
    let now = state.now_millis();
    let start = state.begin_delete(id(channel), id(row), now, &mut events);
    (start, events.iter().map(describe).collect())
}

fn delete_answered(state: &mut State, channel: u64, message: u64, deleted: bool) -> Vec<String> {
    let mut events = Vec::new();
    state.delete_answered(id(channel), id(message), deleted, &mut events);
    events.iter().map(describe).collect()
}

fn actions(state: &State, channel: u64, message: u64) -> (bool, bool) {
    let actions = state.message_actions(id(channel), id(message), state.now_millis());
    (actions.edit, actions.delete)
}

#[test]
fn a_delete_dims_the_row_and_neither_edit_nor_delete_is_offered_meanwhile() {
    let mut state = general();
    assert_eq!(actions(&state, GENERAL, 10), (true, true));

    let (start, events) = begin_delete(&mut state, GENERAL, 10);

    assert_eq!(
        start,
        Some(DeleteStart::Request {
            channel: id(GENERAL),
            message: id(10)
        })
    );
    assert_eq!(events, [updated(10)]);
    assert!(state.deleting(id(GENERAL), id(10)));
    assert_eq!(actions(&state, GENERAL, 10), (false, false));
    assert!(begin_delete(&mut state, GENERAL, 10).0.is_none());
    assert!(save(&mut state, GENERAL, 10, "edited").0.is_none());
}

// The row offers no delete; a delete of the message it shows dims it.
#[test]
fn a_starter_row_deletes_nothing_and_its_messages_delete_dims_it() {
    let mut state = viewing(THREAD);
    apply(
        &mut state,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    assert_eq!(actions(&state, THREAD, STARTER_ROW), (false, false));

    let (refused, events) = begin_delete(&mut state, THREAD, STARTER_ROW);
    assert!(refused.is_none());
    assert_eq!(events, [] as [&str; 0]);
    assert!(!state.deleting(id(GENERAL), id(ORIGIN)));

    let (start, events) = begin_delete(&mut state, GENERAL, ORIGIN);

    assert_eq!(
        start,
        Some(DeleteStart::Request {
            channel: id(GENERAL),
            message: id(ORIGIN)
        })
    );
    assert_eq!(events, [updated(STARTER_ROW)]);
    assert!(state.deleting(id(GENERAL), id(ORIGIN)));
}

#[test]
fn a_refused_delete_undims_the_row() {
    let mut state = general();
    begin_delete(&mut state, GENERAL, 10);

    let events = delete_answered(&mut state, GENERAL, 10, false);

    assert_eq!(events, [updated(10)]);
    assert!(!state.deleting(id(GENERAL), id(10)));
    assert_eq!(actions(&state, GENERAL, 10), (true, true));
    assert_eq!(text(&state, GENERAL, 10), "hi");
}

#[test]
fn a_delete_where_it_isnt_offered_changes_nothing() {
    let mut state = viewing(GENERAL);
    let mut renamed = mine(10, GENERAL);
    renamed["type"] = 4.into();
    apply(&mut state, "MESSAGE_CREATE", renamed);

    let (start, events) = begin_delete(&mut state, GENERAL, 10);

    assert!(start.is_none(), "a channel name change can't be deleted");
    assert_eq!(events, [] as [&str; 0]);
    assert!(!state.deleting(id(GENERAL), id(10)));
}

#[test]
fn a_failed_send_is_deleted_without_a_request() {
    let mut state = viewing(GENERAL);
    let me = state.entities.current_user.clone().unwrap();
    let pending = Message::pending(
        id(77),
        id(GENERAL),
        Arc::new(me.user.clone()),
        "x".into(),
        0,
    );
    let now = state.now_millis();
    assert!(state.queue(id(GENERAL), pending, None, now, &mut Vec::new()));
    state.fail(id(GENERAL), id(77), &mut Vec::new());

    let (start, events) = begin_delete(&mut state, GENERAL, 77);

    assert_eq!(start, Some(DeleteStart::Discarded));
    assert_eq!(events, ["MessageDeleted(77)"]);
    assert!(state.messages(id(GENERAL)).unwrap().pending.is_empty());
}

#[test]
fn a_confirmed_delete_takes_the_message_from_every_copy_at_once() {
    for mut copy in copies() {
        let name = copy.name;
        let ((row_channel, row), (channel, message)) = (copy.row, copy.message);
        let state = &mut copy.state;
        save(state, row_channel, row, "saved");

        assert!(begin_delete(state, row_channel, row).0.is_some(), "{name}");
        let events = delete_answered(state, channel, message, true);

        assert!(!events.is_empty(), "{name}: told");
        assert!(
            state.message_edit(id(channel), id(message)).is_none(),
            "{name}"
        );
        assert!(!state.deleting(id(channel), id(message)), "{name}");
        match name {
            "window" => assert_eq!(text(state, GENERAL, 10), "(gone)"),
            "thread box latest" => assert!(state.latest_message(id(THREAD)).is_none()),
            "post preview" => assert!(matches!(
                state.post_preview(id(POST)),
                Some(PostPreview::Deleted)
            )),
            "fetched starter" | "starter sent along" => {
                assert_eq!(starter_text(state), "(unavailable)", "{name}");
            }
            "held" => assert!(state.windows.held(id(GENERAL)).is_empty()),
            "reply target" => assert_eq!(
                state.reply_target(id(GENERAL), id(10)),
                ReplyTarget::Deleted
            ),
            "pins list" => assert!(state.pins(id(GENERAL)).items.is_empty()),
            _ => unreachable!(),
        }
    }
}

// The gateway's MESSAGE_DELETE comes with the answer: the thread's count goes down once.
#[test]
fn a_confirmed_delete_leaves_the_threads_count_to_the_gateway() {
    let mut state = viewing(THREAD);
    for message in [10, 11] {
        apply(&mut state, "MESSAGE_CREATE", mine(message, THREAD));
    }
    let count = |state: &State| {
        state
            .channel(id(THREAD))
            .and_then(|thread| thread.thread.as_deref().and_then(|info| info.message_count))
    };
    let before = count(&state);
    begin_delete(&mut state, THREAD, 11);

    delete_answered(&mut state, THREAD, 11, true);
    assert_eq!(count(&state), before);
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "11", "channel_id": THREAD.to_string()}),
    );

    assert_eq!(count(&state), before.map(|count| count - 1));
    assert_eq!(text(&state, THREAD, 11), "(gone)");
}

#[test]
fn the_gateways_delete_first_leaves_the_answer_nothing_to_do() {
    let mut state = general();
    begin_delete(&mut state, GENERAL, 10);

    let events = apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "10", "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(events, ["MessageDeleted(10)"]);
    assert!(!state.deleting(id(GENERAL), id(10)));
    assert_eq!(
        delete_answered(&mut state, GENERAL, 10, true),
        [] as [&str; 0]
    );
    assert_eq!(
        delete_answered(&mut state, GENERAL, 10, false),
        [] as [&str; 0]
    );
}

#[test]
fn a_delete_from_the_gateway_forgets_the_messages_edit_single_or_bulk() {
    for bulk in [false, true] {
        let mut state = viewing(GENERAL);
        for message in [10, 11] {
            apply(&mut state, "MESSAGE_CREATE", mine(message, GENERAL));
        }
        save(&mut state, GENERAL, 10, "pending");
        save(&mut state, GENERAL, 11, "failed");
        asked(&mut state, GENERAL, 11);
        answer(&mut state, GENERAL, 11, Err(EditError::Forbidden));

        if bulk {
            apply(
                &mut state,
                "MESSAGE_DELETE_BULK",
                json!({"ids": ["10", "11"], "channel_id": GENERAL.to_string()}),
            );
        } else {
            for message in ["10", "11"] {
                apply(
                    &mut state,
                    "MESSAGE_DELETE",
                    json!({"id": message, "channel_id": GENERAL.to_string()}),
                );
            }
        }

        for message in [10, 11] {
            assert_eq!(edit_of(&state, GENERAL, message), "none", "bulk {bulk}");
        }
        assert!(matches!(
            answer(&mut state, GENERAL, 10, Ok(None)).0,
            EditOutcome::Gone
        ));
        assert!(ask(&mut state, GENERAL, 10).is_none());
    }
}

#[test]
fn a_deleted_message_a_thread_started_from_shows_as_unavailable_single_or_bulk() {
    for bulk in [false, true] {
        let mut state = viewing(THREAD);
        apply(
            &mut state,
            "MESSAGE_CREATE",
            starter_row(Some(mine(ORIGIN, GENERAL))),
        );
        assert_eq!(starter_text(&state), "hi");

        let delete = if bulk {
            (
                "MESSAGE_DELETE_BULK",
                json!({"ids": [ORIGIN.to_string()], "channel_id": GENERAL.to_string()}),
            )
        } else {
            (
                "MESSAGE_DELETE",
                json!({"id": ORIGIN.to_string(), "channel_id": GENERAL.to_string()}),
            )
        };
        let events = apply(&mut state, delete.0, delete.1);

        assert_eq!(events, [updated(STARTER_ROW)], "bulk {bulk}");
        assert_eq!(starter_text(&state), "(unavailable)", "bulk {bulk}");
    }
}

// The composer's pending reply ends on its target's deletion, which Discord's client misses
// for bulk deletes; the target held without a window reads as deleted too.
#[test]
fn a_held_replys_target_reads_deleted_after_a_bulk_delete_without_a_window() {
    let mut state = general();
    let now = state.now_millis();
    assert!(state.hold_reply(id(GENERAL), id(10), now, &mut Vec::new()));
    for other in 1..=10 {
        state.view_channel(id(300_000_000_000_001_000 + other), &mut Vec::new());
    }
    assert!(state.messages(id(GENERAL)).is_none(), "the window went");

    let events = apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["10"], "channel_id": GENERAL.to_string()}),
    );

    assert_eq!(events, [format!("ReplyTargetChanged({GENERAL}, 10)")]);
    assert_eq!(
        state.reply_target(id(GENERAL), id(10)),
        ReplyTarget::Deleted
    );
    assert_eq!(state.held_reply(id(GENERAL)), Some(id(10)));
    let pending = Message::pending(
        id(78),
        id(GENERAL),
        Arc::new(state.entities.current_user.clone().unwrap().user.clone()),
        "late".into(),
        0,
    );
    let reply = ReplyTo {
        message: id(10),
        mention: true,
    };
    assert!(!state.queue(id(GENERAL), pending, Some(reply), now, &mut Vec::new()));
}

// As the official client's: a starter row is a system message, whoever wrote the one it shows.
#[test]
fn up_arrow_never_picks_a_threads_starter_row() {
    let mut own_row = viewing(THREAD);
    let mut starter = starter_row(Some(mine(ORIGIN, GENERAL)));
    starter["author"]["id"] = ME.to_string().into();
    apply(&mut own_row, "MESSAGE_CREATE", starter);
    let states = copies()
        .into_iter()
        .filter(|copy| matches!(copy.name, "fetched starter" | "starter sent along"))
        .map(|copy| (copy.name, copy.state))
        .chain([("the row the user's", own_row)]);

    for (name, state) in states {
        let shown = state.starter_message(id(THREAD));
        assert!(
            matches!(&shown, Some(StarterMessage::Loaded(message)) if message.author.id == id(ME)),
            "{name}: the row shows the user's message, got {shown:?}"
        );
        let now = state.now_millis();
        assert_eq!(
            state.newest_editable_message(id(THREAD), now),
            None,
            "{name}"
        );
    }
}

#[test]
fn up_arrow_picks_the_newest_loaded_message_the_user_may_edit() {
    let mut state = viewing(GENERAL);
    assert_eq!(state.newest_editable_message(id(GENERAL), 0), None);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    let mut sticker_alone = mine(11, GENERAL);
    sticker_alone["content"] = "".into();
    sticker_alone["sticker_items"] =
        json!([{"id": "800000000000000001", "name": "wave", "format_type": 1}]);
    apply(&mut state, "MESSAGE_CREATE", sticker_alone);
    let mut pin_line = mine(12, GENERAL);
    pin_line["type"] = 6.into();
    apply(&mut state, "MESSAGE_CREATE", pin_line);
    apply(&mut state, "MESSAGE_CREATE", message(13, GENERAL));

    let now = state.now_millis();
    assert_eq!(
        state.newest_editable_message(id(GENERAL), now),
        Some(id(10))
    );
    apply(&mut state, "MESSAGE_CREATE", mine(14, GENERAL));
    assert_eq!(
        state.newest_editable_message(id(GENERAL), now),
        Some(id(14))
    );
    begin_delete(&mut state, GENERAL, 14);
    assert_eq!(
        state.newest_editable_message(id(GENERAL), now),
        Some(id(10))
    );
    assert_eq!(state.newest_editable_message(id(THREAD), now), None);
}

#[test]
fn a_message_with_a_pending_edit_is_cached_with_discords_text() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[], true);
    for message in [10, 11] {
        apply(&mut state, "MESSAGE_CREATE", mine(message, GENERAL));
    }
    apply(&mut state, "MESSAGE_CREATE", reply_to_ten(12));
    save(&mut state, GENERAL, 10, "unconfirmed");
    save(&mut state, GENERAL, 11, "refused");
    asked(&mut state, GENERAL, 11);
    answer(&mut state, GENERAL, 11, Err(EditError::Forbidden));

    let (_, windows) = state.cache_parts(50);

    let cached: Vec<String> = windows[0]
        .1
        .messages
        .iter()
        .map(|message| message.content.to_string())
        .collect();
    assert_eq!(cached, ["hi", "hi", "hi"]);
    match windows[0].1.targets.get(&(id(GENERAL), id(10))) {
        Some(ReplyTarget::Loaded(preview)) => assert_eq!(&*preview.content, "hi", "the reply line"),
        other => panic!("expected the reply's target, got {other:?}"),
    }
    assert_eq!(
        text(&state, GENERAL, 10),
        "unconfirmed",
        "the window keeps it"
    );
}

// The file has Discord's text; while the save waits the channel's rows from it show the saved one.
#[test]
fn a_window_from_the_disk_while_a_save_waits_shows_the_saved_text_in_its_rows_and_reply_lines() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[], true);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", reply_to_ten(11));
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let (_, mut windows) = state.cache_parts(50);
    let cached = windows.remove(0).1;
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    assert!(state.messages(id(GENERAL)).is_none(), "the window went");

    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let cached = crate::state::CachedMessages {
        messages: cached.messages,
        targets: cached.targets,
    };
    state.fill_from_cache(ticket, cached, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "saved");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// The file was written before the save went; the save settled since.
#[test]
fn a_window_from_the_disk_older_than_a_settled_save_shows_the_saved_edit() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[], true);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", reply_to_ten(11));
    let (_, mut windows) = state.cache_parts(50);
    let cached = windows.remove(0).1;
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let saved = edited(10, GENERAL, "saved", LATER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(saved))).0));
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }

    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let cached = crate::state::CachedMessages {
        messages: cached.messages,
        targets: cached.targets,
    };
    state.fill_from_cache(ticket, cached, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "saved");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// Another device's edit after the save settled came only with a page (a new session).
#[test]
fn a_window_from_the_disk_newer_than_a_settled_save_keeps_the_newer_text_in_its_reply_lines() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[], true);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", reply_to_ten(11));
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let saved = edited(10, GENERAL, "saved", LATER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(saved))).0));
    let mut elsewhere = mine(10, GENERAL);
    elsewhere["content"] = "elsewhere".into();
    elsewhere["edited_timestamp"] = "2026-11-15T12:10:00+00:00".into();
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = elsewhere.clone();
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let page = vec![wire(&elsewhere), wire(&reply)];
    state.finish_load(ticket, page, true, &mut events);
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
    let (_, mut windows) = state.cache_parts(50);
    let cached = windows.remove(0).1;
    match cached.targets.get(&(id(GENERAL), id(10))) {
        Some(ReplyTarget::Loaded(preview)) => assert_eq!(&*preview.content, "elsewhere"),
        other => panic!("expected the file's reply line, got {other:?}"),
    }
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    assert!(state.messages(id(GENERAL)).is_none(), "the window went");

    state.view_channel(id(GENERAL), &mut Vec::new());
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let cached = crate::state::CachedMessages {
        messages: cached.messages,
        targets: cached.targets,
    };
    state.fill_from_cache(ticket, cached, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "elsewhere"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// The file was written before both saves; Discord took the first and refused the second.
#[test]
fn a_window_from_the_disk_older_than_an_answered_save_shows_it_after_a_later_saves_refusal() {
    let mut state = viewing(GENERAL);
    load_page(&mut state, GENERAL, LoadKind::Latest, &[], true);
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    apply(&mut state, "MESSAGE_CREATE", reply_to_ten(11));
    let (_, mut windows) = state.cache_parts(50);
    let cached = windows.remove(0).1;
    save(&mut state, GENERAL, 10, "first");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "second");
    let taken = edited(10, GENERAL, "first", LATER);
    answer(&mut state, GENERAL, 10, Ok(Some(taken)));
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    for other in 0..10 {
        state.view_channel(id(900 + other), &mut Vec::new());
    }
    assert!(state.messages(id(GENERAL)).is_none(), "the window went");

    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let cached = crate::state::CachedMessages {
        messages: cached.messages,
        targets: cached.targets,
    };
    state.fill_from_cache(ticket, cached, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "first");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "first"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// D162: every copy shows the saved text until Discord answers, also one a page brings meanwhile.
#[test]
fn a_page_loaded_while_a_save_waits_shows_the_saved_text_in_its_rows_and_reply_lines() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = mine(10, GENERAL);

    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.finish_load(
        ticket,
        vec![wire(&mine(10, GENERAL)), wire(&reply)],
        true,
        &mut events,
    );

    assert_eq!(text(&state, GENERAL, 10), "saved");
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
    let answered = edited(10, GENERAL, "saved", EARLIER);
    answer(&mut state, GENERAL, 10, Ok(Some(answered)));
    assert_eq!(text(&state, GENERAL, 10), "saved");
}

// The page's text is Discord's: a refusal puts it back, not what the rows showed before.
#[test]
fn a_refusal_after_a_page_with_a_newer_edit_shows_the_pages_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let elsewhere = edited(10, GENERAL, "elsewhere", LATER);
    state.finish_load(ticket, vec![elsewhere], true, &mut events);
    assert_eq!(text(&state, GENERAL, 10), "mine");

    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// The gateway told of one edit from elsewhere and the page has a newer one: the newest word shows.
#[test]
fn a_refusal_after_the_gateways_edit_and_a_page_with_a_newer_one_shows_the_pages_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", EARLIER);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let newest = edited(10, GENERAL, "newest", LATER);
    state.finish_load(ticket, vec![newest], true, &mut events);
    assert_eq!(text(&state, GENERAL, 10), "mine");

    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert_eq!(text(&state, GENERAL, 10), "newest");
}

// The page's edit is newer than an update that comes after it: the update says nothing new.
#[test]
fn an_update_older_than_a_pages_edit_leaves_discords_text_as_the_page_had_it() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let elsewhere = edited(10, GENERAL, "elsewhere", LATER);
    state.finish_load(ticket, vec![elsewhere], true, &mut events);

    update(&mut state, GENERAL, 10, "older", EARLIER);
    assert_eq!(text(&state, GENERAL, 10), "mine");
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// The page had the save already; the echo changes no copy, but the row is pending no longer.
#[test]
fn an_echo_that_ends_pending_without_changing_the_message_tells_its_row() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let saved = edited(10, GENERAL, "saved", LATER);
    state.finish_load(ticket, vec![saved], true, &mut events);
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");

    let events = update(&mut state, GENERAL, 10, "saved", LATER);

    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert_eq!(events, [updated(10)]);
    assert_eq!(
        update(&mut state, GENERAL, 10, "saved", LATER),
        [] as [&str; 0]
    );
}

// A lost answer: a page read since the request already had the saved text.
#[test]
fn a_failure_after_a_page_showed_the_saved_text_counts_as_done() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let saved = edited(10, GENERAL, "saved", LATER);
    state.finish_load(ticket, vec![saved], true, &mut events);

    let lost = EditError::Request(RequestError::UnexpectedResponse);
    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(lost));

    assert!(done(&outcome));
    assert_eq!(edit_of(&state, GENERAL, 10), "none");
    assert_eq!(text(&state, GENERAL, 10), "saved");
}

// A page read after the request went says what Discord had then, as the gateway would.
#[test]
fn an_answer_without_a_message_after_a_page_with_a_newer_edit_shows_the_pages_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let elsewhere = edited(10, GENERAL, "elsewhere", LATER);
    state.finish_load(ticket, vec![elsewhere], true, &mut events);

    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(None));

    assert!(done(&outcome));
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// The save settled on another device's edit while a page loaded that has a newer one still.
#[test]
fn a_page_newer_than_the_edit_a_save_settled_on_keeps_its_own() {
    let mut state = general();
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    update(&mut state, GENERAL, 10, "elsewhere", LATER);
    let mine = edited(10, GENERAL, "mine", EARLIER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(mine))).0));
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");

    let newest = edited(10, GENERAL, "newest", "2026-11-15T12:10:00+00:00");
    state.finish_load(ticket, vec![newest], true, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "newest");
}

// The message had no edit when it was saved: the text a refusal puts back is as of that.
#[test]
fn a_page_with_an_edit_keeps_it_over_the_text_a_refusal_puts_back_on_an_unedited_message() {
    let mut state = general();
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(&mut state, GENERAL, 10, "mine");
    asked(&mut state, GENERAL, 10);
    let (refused, _) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert!(matches!(refused, EditOutcome::Refused(..)));
    assert_eq!(text(&state, GENERAL, 10), "hi");

    let elsewhere = edited(10, GENERAL, "elsewhere", LATER);
    state.finish_load(ticket, vec![elsewhere], true, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

#[test]
fn a_page_with_an_edit_keeps_it_over_a_save_taken_back_on_an_unedited_message() {
    let mut state = general();
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    save(&mut state, GENERAL, 10, "mine");
    save(&mut state, GENERAL, 10, "hi");
    assert_eq!(ask(&mut state, GENERAL, 10), None, "Discord has it");
    assert_eq!(edit_of(&state, GENERAL, 10), "none");

    let elsewhere = edited(10, GENERAL, "elsewhere", LATER);
    state.finish_load(ticket, vec![elsewhere], true, &mut events);

    assert_eq!(text(&state, GENERAL, 10), "elsewhere");
}

// An Around page fills no box; the sync's newest message comes while a save of it waits.
#[test]
fn a_thread_sync_while_a_save_waits_shows_the_saved_text_in_the_box() {
    let mut state = viewing(THREAD);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Around(id(10)), 1, &mut events)
        .unwrap();
    state.finish_load(ticket, vec![wire(&mine(10, THREAD))], true, &mut events);
    assert!(state.latest_message(id(THREAD)).is_none());
    save(&mut state, THREAD, 10, "saved");
    asked(&mut state, THREAD, 10);

    apply(
        &mut state,
        "THREAD_LIST_SYNC",
        json!({
            "guild_id": G1.to_string(), "threads": [], "members": [],
            "most_recent_messages": [mine(10, THREAD)],
        }),
    );

    let latest = state.latest_message(id(THREAD)).expect("the box's message");
    assert_eq!(&*latest.content, "saved");
}

// A thread search, or a page of older threads, brings the same newest message as a sync.
#[test]
fn a_thread_search_while_a_save_waits_shows_the_saved_text_in_the_box() {
    let mut state = viewing(THREAD);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Around(id(10)), 1, &mut events)
        .unwrap();
    state.finish_load(ticket, vec![wire(&mine(10, THREAD))], true, &mut events);
    assert!(state.latest_message(id(THREAD)).is_none());
    save(&mut state, THREAD, 10, "saved");
    asked(&mut state, THREAD, 10);
    let found = wire(&json!({
        "threads": [], "members": [], "most_recent_messages": [mine(10, THREAD)],
        "has_more": false,
    }));

    let generation = state.generation();
    state.keep_found_threads(found, generation, &mut events);

    let latest = state.latest_message(id(THREAD)).expect("the box's message");
    assert_eq!(&*latest.content, "saved");
    assert_eq!(text(&state, THREAD, 10), "saved");
}

// The save settled while the page loaded; the page has a newer edit, in the row and the reply line.
#[test]
fn a_page_newer_than_a_settled_save_keeps_its_edit_in_the_reply_line_too() {
    for with_row in [true, false] {
        let mut state = general();
        let mut events = Vec::new();
        let ticket = state
            .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
            .unwrap();
        save(&mut state, GENERAL, 10, "mine");
        asked(&mut state, GENERAL, 10);
        let saved = edited(10, GENERAL, "mine", EARLIER);
        assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(saved))).0));

        let mut newest = mine(10, GENERAL);
        newest["content"] = "newest".into();
        newest["edited_timestamp"] = LATER.into();
        let mut reply = reply_to_ten(11);
        reply["referenced_message"] = newest.clone();
        let page = if with_row {
            vec![wire(&newest), wire(&reply)]
        } else {
            vec![wire(&reply)]
        };
        state.finish_load(ticket, page, true, &mut events);

        match state.reply_target(id(GENERAL), id(10)) {
            ReplyTarget::Loaded(preview) => {
                assert_eq!(&*preview.content, "newest", "row {with_row}")
            }
            other => panic!("expected a loaded target, got {other:?}"),
        }
    }
}

// The echo brought the mention, the answer wasn't a message: a page read before the edit gets
// the mention with the text.
#[test]
fn a_page_older_than_a_save_the_gateway_confirmed_gets_its_mentions_too() {
    let mut state = viewing(GENERAL);
    let mut plain = mine(10, GENERAL);
    plain["mentions"] = json!([]);
    apply(&mut state, "MESSAGE_CREATE", plain);
    save(&mut state, GENERAL, 10, "hi <@2>");
    asked(&mut state, GENERAL, 10);
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10", "channel_id": GENERAL.to_string(), "content": "hi <@2>",
            "edited_timestamp": EARLIER,
            "mentions": [{"id": "2", "username": "ray", "discriminator": "0"}],
        }),
    );
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(None)).0));

    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let mut before = mine(10, GENERAL);
    before["mentions"] = json!([]);
    state.finish_load(ticket, vec![wire(&before)], true, &mut events);

    let shown = state.message(id(GENERAL), id(10)).unwrap();
    assert_eq!(&*shown.content, "hi <@2>");
    assert_eq!(shown.mentions.len(), 1);
}

// Without the target in the page, the reply line has only the copy inside the reply.
#[test]
fn a_page_of_only_a_reply_loaded_while_a_save_of_its_target_waits_shows_the_saved_text() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = mine(10, GENERAL);

    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    state.finish_load(ticket, vec![wire(&reply)], true, &mut events);

    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

// The echo came first and the edit's answer before the send's: that answer is older than both.
#[test]
fn a_sends_late_answer_leaves_an_edit_of_the_message_made_since() {
    let mut state = viewing(GENERAL);
    let pending = Message::pending(
        id(78),
        id(GENERAL),
        Arc::new(state.entities.current_user.clone().unwrap().user.clone()),
        "hi".into(),
        0,
    );
    let now = state.now_millis();
    assert!(state.queue(id(GENERAL), pending, None, now, &mut Vec::new()));
    let mut sent = mine(10, GENERAL);
    sent["nonce"] = "78".into();
    apply(&mut state, "MESSAGE_CREATE", sent.clone());
    save(&mut state, GENERAL, 10, "edited");
    asked(&mut state, GENERAL, 10);
    let answered = edited(10, GENERAL, "edited", EARLIER);
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(Some(answered))).0));

    let mut events = Vec::new();
    state.confirm(id(GENERAL), id(78), wire(&sent), &mut events);

    assert_eq!(text(&state, GENERAL, 10), "edited");
    assert!(events.is_empty());
}

// Discord adds a link's preview by an update after the echo; the send's answer is older than it.
#[test]
fn a_sends_late_answer_leaves_the_preview_the_gateway_added_since() {
    let mut state = viewing(GENERAL);
    let pending = Message::pending(
        id(78),
        id(GENERAL),
        Arc::new(state.entities.current_user.clone().unwrap().user.clone()),
        "hi".into(),
        0,
    );
    let now = state.now_millis();
    assert!(state.queue(id(GENERAL), pending, None, now, &mut Vec::new()));
    let mut sent = mine(10, GENERAL);
    sent["nonce"] = "78".into();
    apply(&mut state, "MESSAGE_CREATE", sent.clone());
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10", "channel_id": GENERAL.to_string(),
            "embeds": [{"type": "link", "url": "https://example.com", "title": "Example"}],
        }),
    );
    assert_eq!(state.message(id(GENERAL), id(10)).unwrap().embeds.len(), 1);

    let mut events = Vec::new();
    state.confirm(id(GENERAL), id(78), wire(&sent), &mut events);

    assert_eq!(state.message(id(GENERAL), id(10)).unwrap().embeds.len(), 1);
    assert!(events.is_empty());
}

#[test]
fn a_reply_heard_while_a_save_of_its_target_waits_shows_the_saved_text_in_its_reply_line() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = mine(10, GENERAL);

    apply(&mut state, "MESSAGE_CREATE", reply);

    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

#[test]
fn a_sent_reply_confirmed_while_a_save_of_its_target_waits_shows_the_saved_text_in_its_reply_line()
{
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let pending = Message::pending(
        id(78),
        id(GENERAL),
        Arc::new(state.entities.current_user.clone().unwrap().user.clone()),
        "an answer".into(),
        0,
    );
    let reply = ReplyTo {
        message: id(10),
        mention: true,
    };
    let now = state.now_millis();
    assert!(state.queue(id(GENERAL), pending, Some(reply), now, &mut Vec::new()));
    let mut sent = mine(11, GENERAL);
    sent["type"] = 19.into();
    sent["nonce"] = "78".into();
    sent["message_reference"] = json!({"message_id": "10", "channel_id": GENERAL.to_string()});
    sent["referenced_message"] = mine(10, GENERAL);

    state.confirm(id(GENERAL), id(78), wire(&sent), &mut Vec::new());

    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}

#[test]
fn stale_refresh_reconciling_a_deleted_message_forgets_its_refused_edit() {
    let mut state = viewing(GENERAL);
    let initial = vec![
        wire(&mine(100, GENERAL)),
        wire(&mine(101, GENERAL)),
        wire(&mine(102, GENERAL)),
    ];
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    state.finish_load(ticket, initial, true, &mut Vec::new());

    save(&mut state, GENERAL, 101, "changed");
    asked(&mut state, GENERAL, 101);
    answer(&mut state, GENERAL, 101, Err(EditError::Forbidden));
    assert!(matches!(
        state.message_edit(id(GENERAL), id(101)),
        Some(MessageEdit::Failed { .. })
    ));

    state.windows.mark_stale(&mut Vec::new());
    let mut events = Vec::new();
    let refresh = state
        .begin_load(id(GENERAL), LoadKind::Refresh, 2, &mut events)
        .unwrap();
    state.finish_load(
        refresh,
        vec![wire(&mine(100, GENERAL)), wire(&mine(102, GENERAL))],
        true,
        &mut events,
    );

    assert!(state.message(id(GENERAL), id(101)).is_none());
    assert!(
        state.message_edit(id(GENERAL), id(101)).is_none(),
        "expected refused edit to be forgotten when stale refresh reconciles message away, got {:?}",
        state.message_edit(id(GENERAL), id(101))
    );
}

#[test]
fn late_unedited_update_does_not_roll_back_confirmed_edit() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "edited");
    asked(&mut state, GENERAL, 10);
    let (outcome, _) = answer(
        &mut state,
        GENERAL,
        10,
        Ok(Some(edited(10, GENERAL, "edited", LATER))),
    );
    assert!(done(&outcome));
    let expected_edited = state.message(id(GENERAL), id(10)).unwrap().edited_timestamp;
    assert!(expected_edited.is_some());

    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "hi",
            "edited_timestamp": null,
            "embeds": [{"title": "Example"}],
        }),
    );

    assert_eq!(text(&state, GENERAL, 10), "edited");
    let message = state.message(id(GENERAL), id(10)).unwrap();
    assert_eq!(message.edited_timestamp, expected_edited);
    assert_eq!(message.embeds.len(), 1);
}

#[test]
fn refusal_after_already_shown_save_announces_message_updated() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "A");
    asked(&mut state, GENERAL, 10);
    save(&mut state, GENERAL, 10, "B");
    update(&mut state, GENERAL, 10, "B", LATER);
    assert_eq!(edit_of(&state, GENERAL, 10), "none");

    let (again, _) = answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    assert!(matches!(again, EditOutcome::Again));
    assert_eq!(asked(&mut state, GENERAL, 10), "B");

    let (refused, events) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert!(matches!(
        refused,
        EditOutcome::Refused(EditError::Forbidden, ..)
    ));
    assert!(matches!(
        state.message_edit(id(GENERAL), id(10)),
        Some(MessageEdit::Failed { .. })
    ));
    assert!(
        events.contains(&updated(10)),
        "expected MessageUpdated(10), got {events:?}"
    );
}

#[test]
fn deleting_a_channel_forgets_its_edits() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert!(matches!(
        state.message_edit(id(GENERAL), id(10)),
        Some(MessageEdit::Failed { .. })
    ));

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string()}),
    );

    assert!(
        state.message_edit(id(GENERAL), id(10)).is_none(),
        "expected deleted channel's edit to be forgotten, got {:?}",
        state.message_edit(id(GENERAL), id(10))
    );
}

#[test]
fn deleting_a_guild_forgets_its_edits_but_an_outage_keeps_them() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G1.to_string(), "unavailable": true}),
    );
    assert!(matches!(
        state.message_edit(id(GENERAL), id(10)),
        Some(MessageEdit::Failed { .. })
    ));

    apply(&mut state, "GUILD_DELETE", json!({"id": G1.to_string()}));
    assert!(
        state.message_edit(id(GENERAL), id(10)).is_none(),
        "expected deleted guild's edit to be forgotten, got {:?}",
        state.message_edit(id(GENERAL), id(10))
    );
}

#[test]
fn channel_removal_paths_forget_edits_deletes_and_unsure_entries() {
    // 1. CHANNEL_DELETE clears deleting and unsure entries (verified behaviorally: re-creating the
    // channel and saving unchanged text returns Unchanged rather than Start).
    let mut state = general();
    apply(&mut state, "MESSAGE_CREATE", mine(11, GENERAL));
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(
        &mut state,
        GENERAL,
        10,
        Err(EditError::Request(RequestError::Closed)),
    );
    state.dismiss_edit(id(GENERAL), id(10), &mut Vec::new());
    assert!(begin_delete(&mut state, GENERAL, 11).0.is_some());
    assert!(state.deleting(id(GENERAL), id(11)));

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string()}),
    );
    assert!(!state.deleting(id(GENERAL), id(11)));
    let mut recreated = ready_value()["guilds"][0]["channels"][1].clone();
    recreated["guild_id"] = G1.to_string().into();
    apply(&mut state, "CHANNEL_CREATE", recreated);
    state.view_channel(id(GENERAL), &mut Vec::new());
    apply(&mut state, "MESSAGE_CREATE", mine(10, GENERAL));
    let original = state
        .message(id(GENERAL), id(10))
        .unwrap()
        .content
        .to_string();
    assert!(save(&mut state, GENERAL, 10, &original).0.is_some());
    assert!(ask(&mut state, GENERAL, 10).is_none());

    // 2. READY omitting a channel forgets its edits and deletes.
    let mut state = general();
    apply(&mut state, "MESSAGE_CREATE", mine(11, GENERAL));
    save(&mut state, GENERAL, 10, "updated");
    assert!(begin_delete(&mut state, GENERAL, 11).0.is_some());
    let mut ready = ready_value();
    let gone = GENERAL.to_string();
    ready["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .retain(|ch| ch["id"] != gone.as_str());
    apply(&mut state, "READY", ready);
    assert!(state.message_edit(id(GENERAL), id(10)).is_none());
    assert!(!state.deleting(id(GENERAL), id(11)));

    // 3. Parent CHANNEL_DELETE cascades to child threads.
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", mine(10, THREAD));
    apply(&mut state, "MESSAGE_CREATE", mine(11, THREAD));
    save(&mut state, THREAD, 10, "updated");
    assert!(begin_delete(&mut state, THREAD, 11).0.is_some());
    assert!(state.message_edit(id(THREAD), id(10)).is_some());
    assert!(state.deleting(id(THREAD), id(11)));

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string()}),
    );
    assert!(state.message_edit(id(THREAD), id(10)).is_none());
    assert!(!state.deleting(id(THREAD), id(11)));

    // 4. GUILD_CREATE omitting a channel forgets its edits and deletes.
    let mut state = general();
    apply(&mut state, "MESSAGE_CREATE", mine(11, GENERAL));
    save(&mut state, GENERAL, 10, "updated");
    assert!(begin_delete(&mut state, GENERAL, 11).0.is_some());
    let mut guild = ready_value()["guilds"][0].clone();
    guild["channels"]
        .as_array_mut()
        .unwrap()
        .retain(|ch| ch["id"] != gone.as_str());
    apply(&mut state, "GUILD_CREATE", guild);
    assert!(state.message_edit(id(GENERAL), id(10)).is_none());
    assert!(!state.deleting(id(GENERAL), id(11)));
}

#[test]
fn guild_outage_via_ready_preserves_edit_state_and_forgets_channels_lost_on_recovery() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    let mut outage_ready = ready_value();
    outage_ready["guilds"][0] = json!({"id": G1.to_string(), "unavailable": true});
    apply(&mut state, "READY", outage_ready);
    assert!(matches!(
        state.message_edit(id(GENERAL), id(10)),
        Some(MessageEdit::Failed { .. })
    ));

    // A subsequent READY where the guild recovers without GENERAL forgets GENERAL's edits.
    let mut recovered = ready_value();
    let gone = GENERAL.to_string();
    recovered["guilds"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .retain(|ch| ch["id"] != gone.as_str());
    apply(&mut state, "READY", recovered);
    assert!(
        state.message_edit(id(GENERAL), id(10)).is_none(),
        "expected edit for channel removed during READY outage to be forgotten"
    );
}

#[test]
fn guild_outage_recovery_via_guild_create_forgets_channels_omitted_after_outage() {
    // Surviving channel keeps its edit across outage -> GUILD_CREATE.
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G1.to_string(), "unavailable": true}),
    );
    apply(
        &mut state,
        "GUILD_CREATE",
        ready_value()["guilds"][0].clone(),
    );
    assert!(matches!(
        state.message_edit(id(GENERAL), id(10)),
        Some(MessageEdit::Failed { .. })
    ));

    // Channel omitted from GUILD_CREATE on outage recovery has its edit forgotten.
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));

    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G1.to_string(), "unavailable": true}),
    );
    let mut recovered = ready_value()["guilds"][0].clone();
    let gone = GENERAL.to_string();
    recovered["channels"]
        .as_array_mut()
        .unwrap()
        .retain(|ch| ch["id"] != gone.as_str());
    apply(&mut state, "GUILD_CREATE", recovered);
    assert!(
        state.message_edit(id(GENERAL), id(10)).is_none(),
        "expected edit for channel omitted on GUILD_CREATE recovery to be forgotten"
    );
}

#[test]
fn edit_changes_returns_none_for_a_thread_starter_row() {
    // Loaded starter row: returns None instead of matching the referenced parent message's text.
    let mut loaded = viewing(THREAD);
    apply(
        &mut loaded,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    assert_eq!(loaded.edit_changes(id(THREAD), id(STARTER_ROW), "hi"), None);

    // Unloaded starter row: returns None instead of matching the empty starter placeholder.
    let mut unloaded = viewing(THREAD);
    let mut bare = starter_row(None);
    bare["content"] = "".into();
    apply(&mut unloaded, "MESSAGE_CREATE", bare);
    assert_eq!(unloaded.edit_changes(id(THREAD), id(STARTER_ROW), ""), None);
}

#[test]
fn forgetting_a_message_or_channel_prunes_confirmed_edits_and_restores_is_empty() {
    // Deleting the message prunes its confirmed edit entry.
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    let confirmed = edited(10, GENERAL, "updated", EARLIER);
    assert!(done(
        &answer(&mut state, GENERAL, 10, Ok(Some(confirmed))).0
    ));
    assert!(!state.edits.is_empty());

    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "10", "channel_id": GENERAL.to_string()}),
    );
    assert!(
        state.edits.is_empty(),
        "deleting the message should prune its confirmed edit"
    );

    // Deleting the channel prunes its confirmed edit entries.
    let mut state = general();
    save(&mut state, GENERAL, 10, "updated");
    asked(&mut state, GENERAL, 10);
    let confirmed = edited(10, GENERAL, "updated", EARLIER);
    assert!(done(
        &answer(&mut state, GENERAL, 10, Ok(Some(confirmed))).0
    ));
    assert!(!state.edits.is_empty());

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "guild_id": G1.to_string()}),
    );
    assert!(
        state.edits.is_empty(),
        "deleting the channel should prune its confirmed edits"
    );
}

#[test]
fn retiring_an_edit_after_ok_none_with_unseen_gateway_update_preserves_unsure() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "mine");
    assert_eq!(asked(&mut state, GENERAL, 10), "mine");
    update(&mut state, GENERAL, 10, "elsewhere", LATER);

    // Ok(None) after another device's update: Discord may hold "mine" or "elsewhere".
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(None));
    assert!(done(&outcome));
    assert_eq!(text(&state, GENERAL, 10), "elsewhere");

    // Re-saving "elsewhere" must still send PATCH because the prior save retired unsure.
    let (wanted, _) = save(&mut state, GENERAL, 10, "elsewhere");
    assert!(wanted.is_some());
    assert_eq!(asked(&mut state, GENERAL, 10), "elsewhere");
}

#[test]
fn a_partial_message_update_without_edited_timestamp_preserves_own_edited() {
    let mut state = viewing(GENERAL);
    let mut initial = mine(10, GENERAL);
    initial["content"] = "v1".into();
    initial["edited_timestamp"] = LATER.into();
    apply(&mut state, "MESSAGE_CREATE", initial);

    save(&mut state, GENERAL, 10, "v2");
    assert_eq!(asked(&mut state, GENERAL, 10), "v2");

    // Partial MESSAGE_UPDATE with content but omitting edited_timestamp.
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "partial",
        }),
    );

    let known = state.edits.confirmed_of(id(GENERAL), id(10)).unwrap();
    let expected_ts = known.edited_timestamp.flatten();
    assert!(
        expected_ts.is_some(),
        "own.answer must preserve own.edited timestamp, got {:?}",
        known.edited_timestamp
    );

    // Retire via Ok(None) (already heard "partial"); confirmed entry keeps timestamp,
    // upgrades an unedited copy in admit(), and rejects an older MESSAGE_UPDATE.
    let (outcome, _) = answer(&mut state, GENERAL, 10, Ok(None));
    assert!(done(&outcome));
    let retired = state.edits.confirmed_of(id(GENERAL), id(10)).unwrap();
    assert_eq!(retired.edited_timestamp, Some(expected_ts));

    let stale_copy: crate::model::Message =
        serde_json::from_str(&mine(10, GENERAL).to_string()).unwrap();
    let admitted = state.edits.admit(stale_copy);
    assert_eq!(admitted.content, "partial");
    assert_eq!(admitted.edited_timestamp, expected_ts);

    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "10",
            "channel_id": GENERAL.to_string(),
            "content": "older",
            "edited_timestamp": EARLIER,
        }),
    );
    assert_eq!(text(&state, GENERAL, 10), "partial");
}

#[test]
fn stale_update_under_live_edit_and_ok_none_never_resurface_obsolete_confirmed() {
    let t1 = EARLIER;
    let t2 = "2026-11-15T12:02:00+00:00";
    let t3 = LATER;

    let mut state = general();
    // Edit 1 settles v1 @ t1 into self.confirmed.
    save(&mut state, GENERAL, 10, "v1");
    assert_eq!(asked(&mut state, GENERAL, 10), "v1");
    assert!(done(
        &answer(
            &mut state,
            GENERAL,
            10,
            Ok(Some(edited(10, GENERAL, "v1", t1)))
        )
        .0
    ));
    assert_eq!(
        state
            .edits
            .confirmed_of(id(GENERAL), id(10))
            .and_then(|u| u.content.as_deref()),
        Some("v1")
    );

    // Edit 2 answers v2 @ t3 while v3 is queued, keeping OwnEdit live at t3.
    save(&mut state, GENERAL, 10, "v2");
    assert_eq!(asked(&mut state, GENERAL, 10), "v2");
    save(&mut state, GENERAL, 10, "v3");
    assert!(matches!(
        answer(
            &mut state,
            GENERAL,
            10,
            Ok(Some(edited(10, GENERAL, "v2", t3)))
        )
        .0,
        EditOutcome::Again
    ));

    // A stale MESSAGE_UPDATE at t2 (t1 < t2 < t3) is rejected by OwnEdit and must not
    // overwrite self.confirmed with "stale".
    update(&mut state, GENERAL, 10, "stale", t2);
    assert_eq!(text(&state, GENERAL, 10), "v3");

    // Finishing v3 with Ok(None) (!asked.heard) clears own.answer and must also prune
    // any obsolete confirmed entry so neither "stale" nor "v1" resurfaces.
    assert_eq!(asked(&mut state, GENERAL, 10), "v3");
    assert!(done(&answer(&mut state, GENERAL, 10, Ok(None)).0));
    assert!(
        state.edits.confirmed_of(id(GENERAL), id(10)).is_none(),
        "obsolete confirmed entry resurfaced: {:?}",
        state.edits.confirmed_of(id(GENERAL), id(10))
    );
    let copy: crate::model::Message = serde_json::from_str(&mine(10, GENERAL).to_string()).unwrap();
    let admitted = state.edits.admit(copy);
    assert_eq!(admitted.content, "hi");
}

#[test]
fn refused_edit_dismiss_preserves_prior_confirmed_edit() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "v1");
    assert_eq!(asked(&mut state, GENERAL, 10), "v1");
    assert!(done(
        &answer(
            &mut state,
            GENERAL,
            10,
            Ok(Some(edited(10, GENERAL, "v1", EARLIER)))
        )
        .0
    ));

    save(&mut state, GENERAL, 10, "v2");
    assert_eq!(asked(&mut state, GENERAL, 10), "v2");
    let (outcome, _) = answer(&mut state, GENERAL, 10, Err(EditError::Forbidden));
    assert!(matches!(
        outcome,
        EditOutcome::Refused(EditError::Forbidden, _, _)
    ));
    let mut events = Vec::new();
    state.dismiss_edit(id(GENERAL), id(10), &mut events);

    assert_eq!(
        state
            .edits
            .confirmed_of(id(GENERAL), id(10))
            .and_then(|u| u.content.as_deref()),
        Some("v1")
    );
}

#[test]
fn replayed_reply_target_edited_timestamp_blocks_older_embedded_reference() {
    let mut state = viewing(GENERAL);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();

    // Update target 10 to LATER while the page is in flight.
    update(&mut state, GENERAL, 10, "newer", LATER);

    // Finish load with a reply carrying an unedited snapshot of target 10.
    let mut reply_msg = mine(20, GENERAL);
    reply_msg["type"] = 19.into();
    reply_msg["message_reference"] = json!({"message_id": "10", "channel_id": GENERAL.to_string()});
    reply_msg["referenced_message"] = mine(10, GENERAL);
    state.finish_load(ticket, vec![wire(&reply_msg)], true, &mut events);

    let ReplyTarget::Loaded(preview) = state.reply_target(id(GENERAL), id(10)) else {
        panic!("expected loaded reply target");
    };
    assert_eq!(&*preview.content, "newer");

    // A subsequent reply carrying an older (EARLIER) embedded copy must not overwrite "newer".
    let mut older_ref = mine(10, GENERAL);
    older_ref["content"] = "older".into();
    older_ref["edited_timestamp"] = EARLIER.into();
    let mut older_reply = mine(21, GENERAL);
    older_reply["type"] = 19.into();
    older_reply["message_reference"] =
        json!({"message_id": "10", "channel_id": GENERAL.to_string()});
    older_reply["referenced_message"] = older_ref;
    apply(&mut state, "MESSAGE_CREATE", older_reply);

    let ReplyTarget::Loaded(after) = state.reply_target(id(GENERAL), id(10)) else {
        panic!("expected loaded reply target");
    };
    assert_eq!(&*after.content, "newer");
}

#[test]
fn missed_stale_or_null_update_after_newer_update_never_regresses_reply_target_or_starter() {
    let mut state = viewing(THREAD);
    let mut events = Vec::new();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut events)
        .unwrap();

    // While the load is in flight, target 10 and starter ORIGIN receive a newer edit (LATER)
    // followed by a stale older edit (EARLIER) and a stale unedited (null) update.
    for target_id in [10_u64, ORIGIN] {
        update(&mut state, GENERAL, target_id, "newer", LATER);
        update(&mut state, GENERAL, target_id, "stale older", EARLIER);
        apply(
            &mut state,
            "MESSAGE_UPDATE",
            json!({
                "id": target_id.to_string(),
                "channel_id": GENERAL.to_string(),
                "content": "stale null",
                "edited_timestamp": Value::Null,
            }),
        );
    }

    let mut reply_msg = mine(20, THREAD);
    reply_msg["type"] = 19.into();
    reply_msg["message_reference"] = json!({"message_id": "10", "channel_id": GENERAL.to_string()});
    reply_msg["referenced_message"] = mine(10, GENERAL);
    let starter = starter_row(Some(mine(ORIGIN, GENERAL)));
    state.finish_load(
        ticket,
        vec![wire(&starter), wire(&reply_msg)],
        true,
        &mut events,
    );

    let ReplyTarget::Loaded(preview) = state.reply_target(id(GENERAL), id(10)) else {
        panic!("expected loaded reply target");
    };
    assert_eq!(&*preview.content, "newer");
    assert_eq!(starter_text(&state), "newer");
}

#[test]
fn starter_row_is_announced_when_parent_window_already_has_newer_edit() {
    let mut state = viewing(THREAD);
    apply(
        &mut state,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut newer_origin = mine(ORIGIN, GENERAL);
    newer_origin["content"] = "later".into();
    newer_origin["edited_timestamp"] = LATER.into();
    apply(&mut state, "MESSAGE_CREATE", newer_origin);

    let events = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": ORIGIN.to_string(),
            "channel_id": GENERAL.to_string(),
            "content": "earlier",
            "edited_timestamp": EARLIER,
        }),
    );

    assert!(
        events.contains(&updated(STARTER_ROW)),
        "expected starter row announcement, got {events:?}"
    );
    state.windows.drop_channel(id(GENERAL));
    assert_eq!(starter_text(&state), "earlier");
}

#[test]
fn dropping_or_evicting_a_loading_channel_releases_missed_changes() {
    let mut state = viewing(GENERAL);
    let _running = state
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ["10", "11"], "channel_id": GENERAL.to_string()}),
    );
    assert_eq!(state.windows.kept_len(), 2);

    state.windows.drop_channel(id(GENERAL));
    assert_eq!(state.windows.kept_len(), 0);

    let mut small = State::new();
    small.windows = crate::state::windows::Windows::new(WindowLimits {
        channels: 1,
        messages: 50,
    });
    small.view_channel(id(GENERAL), &mut Vec::new());
    let _ticket = small
        .begin_load(id(GENERAL), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();
    apply(
        &mut small,
        "MESSAGE_DELETE",
        json!({"id": "10", "channel_id": GENERAL.to_string()}),
    );
    assert_eq!(small.windows.kept_len(), 1);
    small.view_channel(id(THREAD), &mut Vec::new());
    assert_eq!(small.windows.kept_len(), 0);
}

#[test]
fn starter_row_in_page_does_not_drain_missed_events_for_the_rest_of_the_page() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let _ask = state.starter_to_fetch(id(THREAD)).unwrap();
    let ticket = state
        .begin_load(id(THREAD), LoadKind::Latest, 1, &mut Vec::new())
        .unwrap();

    // While the thread page loads, message 200 is edited and message 201 is deleted,
    // and reply target 150 is edited.
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "200",
            "channel_id": THREAD.to_string(),
            "content": "edited in flight",
            "edited_timestamp": "2026-04-12T12:05:00.000Z"
        }),
    );
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "201", "channel_id": THREAD.to_string()}),
    );
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "150",
            "channel_id": THREAD.to_string(),
            "content": "target edited in flight",
            "edited_timestamp": "2026-04-12T12:05:00.000Z"
        }),
    );

    let reply_row = json!({
        "id": "202",
        "channel_id": THREAD.to_string(),
        "type": 19,
        "content": "answering",
        "timestamp": "2026-04-12T12:01:00.000Z",
        "author": {"id": ME.to_string(), "username": "me"},
        "message_reference": {"channel_id": THREAD.to_string(), "message_id": "150"},
        "referenced_message": {
            "id": "150",
            "channel_id": THREAD.to_string(),
            "type": 0,
            "content": "target before",
            "timestamp": "2026-04-12T12:00:00.000Z",
            "author": {"id": ME.to_string(), "username": "me"}
        }
    });
    let page = vec![
        wire(&starter_row(Some(mine(ORIGIN, GENERAL)))),
        wire(&mine(200, THREAD)),
        wire(&mine(201, THREAD)),
        wire(&reply_row),
    ];
    let outcome = state.finish_load(ticket, page, true, &mut Vec::new());
    assert_eq!(outcome, PageOutcome::Applied);

    let edited = state.message(id(THREAD), id(200)).unwrap();
    assert_eq!(&*edited.content, "edited in flight");
    assert!(state.message(id(THREAD), id(201)).is_none());
    match state.reply_target(id(THREAD), id(150)) {
        crate::state::ReplyTarget::Loaded(preview) => {
            assert_eq!(&*preview.content, "target edited in flight");
        }
        other => panic!("expected loaded reply preview, got {other:?}"),
    }
    assert_eq!(state.windows.kept_len(), 0);
}

#[test]
fn live_starter_row_releases_missed_changes_its_fetch_held() {
    let mut state = viewing(THREAD);
    apply(&mut state, "MESSAGE_CREATE", starter_row(None));
    let _ask = state.starter_to_fetch(id(THREAD)).unwrap();
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "555", "channel_id": THREAD.to_string()}),
    );
    assert_eq!(state.windows.kept_len(), 1);

    apply(
        &mut state,
        "MESSAGE_CREATE",
        starter_row(Some(mine(ORIGIN, GENERAL))),
    );
    assert_eq!(state.windows.kept_len(), 0);
}

#[test]
fn a_pins_page_loaded_while_a_save_waits_shows_the_saved_text_in_its_pins_and_reply_lines() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = mine(10, GENERAL);

    pinned_only(&mut state, GENERAL, &[reply, mine(10, GENERAL)]);

    let pinned = state.pins(id(GENERAL));
    let ten = pinned
        .items
        .iter()
        .find(|item| item.message.id == id(10))
        .unwrap();
    assert_eq!(&*ten.message.content, "saved");
    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
    assert_eq!(edit_of(&state, GENERAL, 10), "pending");
}

#[test]
fn a_pins_page_loaded_while_a_save_waits_shows_the_saved_text_in_a_reply_line_alone() {
    let mut state = general();
    save(&mut state, GENERAL, 10, "saved");
    asked(&mut state, GENERAL, 10);
    let mut reply = reply_to_ten(11);
    reply["referenced_message"] = mine(10, GENERAL);

    pinned_only(&mut state, GENERAL, &[reply]);

    match state.reply_target(id(GENERAL), id(10)) {
        ReplyTarget::Loaded(preview) => assert_eq!(&*preview.content, "saved"),
        other => panic!("expected a loaded target, got {other:?}"),
    }
}
