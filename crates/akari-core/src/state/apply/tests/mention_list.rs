use super::*;
use crate::state::windows::{MentionsAsk, MentionsLoad};
use crate::state::{MentionsFilter, MentionsPage, MentionsState};

const ROLE: u64 = 500_000_000_000_000_002;
const BLOCKED: u64 = 100_000_000_000_000_004;
const IGNORED: u64 = 100_000_000_000_000_003;

fn id<M>(value: u64) -> Snowflake<M> {
    Snowflake::new(value)
}

fn listed(state: &State) -> Vec<u64> {
    state
        .mentions()
        .items
        .iter()
        .map(|row| row.id.get())
        .collect()
}

fn changed() -> String {
    "MentionsChanged".to_owned()
}

fn told(events: &[String]) -> bool {
    events.contains(&changed())
}

fn create(state: &mut State, message: Value) -> Vec<String> {
    apply(state, "MESSAGE_CREATE", message)
}

// Mira's message in the channel, mentioning nobody unless `edit` says so.
fn mira(id: u64, channel: u64, edit: impl FnOnce(&mut Value)) -> Value {
    let mut message = plain(id, channel);
    edit(&mut message);
    message
}

fn everyone(message: &mut Value) {
    message["mention_everyone"] = true.into();
}

fn role(message: &mut Value) {
    message["mention_roles"] = json!([ROLE.to_string()]);
}

fn by(author: u64) -> impl FnOnce(&mut Value) {
    move |message| message["author"]["id"] = author.to_string().into()
}

fn begin(state: &mut State, load: MentionsLoad) -> (Option<MentionsAsk>, Vec<String>) {
    let mut events = Vec::new();
    let ask = state.begin_mentions(load, &mut events);
    (ask, events.iter().map(describe).collect())
}

fn finish(state: &mut State, ask: MentionsAsk, page: &[Value], received: usize) -> Vec<String> {
    let mut events = Vec::new();
    state.finish_mentions(ask, message_page(page), received, &mut events);
    events.iter().map(describe).collect()
}

fn load(state: &mut State, load: MentionsLoad, page: &[Value]) -> Vec<String> {
    let (ask, mut events) = begin(state, load);
    events.extend(finish(state, ask.expect("nothing asked"), page, page.len()));
    events
}

// The inbox asked for its mentions: the list takes live ones from then on.
fn inbox_where(edit: impl FnOnce(&mut Value)) -> State {
    let mut state = ready_where(edit);
    load(&mut state, MentionsLoad::First, &[]);
    state
}

fn inbox() -> State {
    inbox_where(|_| {})
}

// Mentions of the user in #general, the newest first, from `newest` down.
fn page_of(newest: u64, count: u64) -> Vec<Value> {
    (0..count).map(|n| message(newest - n, GENERAL)).collect()
}

fn filter(state: &mut State, filter: MentionsFilter) -> Vec<String> {
    let mut events = Vec::new();
    state.set_mentions_filter(filter, &mut events);
    events.iter().map(describe).collect()
}

fn open(state: &mut State, open: bool) -> Vec<String> {
    let mut events = Vec::new();
    state.set_inbox_open(open, &mut events);
    events.iter().map(describe).collect()
}

#[test]
fn a_live_mention_joins_the_top_under_the_filters() {
    let mut state = inbox_where(|ready| {
        ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
    });

    let direct = create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, mira(400_000_000_000_000_102, GENERAL, everyone));
    create(&mut state, mira(400_000_000_000_000_103, THREAD, role));
    let plain = create(&mut state, plain(400_000_000_000_000_104, GENERAL));
    let again = create(&mut state, message(400_000_000_000_000_101, GENERAL));

    assert!(told(&direct), "{direct:?}");
    assert!(!told(&plain) && !told(&again), "{plain:?} {again:?}");
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_103,
            400_000_000_000_000_102,
            400_000_000_000_000_101
        ],
        "a muted server's, and @everyone whatever the server suppresses"
    );
    assert_eq!(
        state.mentions(),
        MentionsPage {
            items: state.mentions().items,
            has_more: false,
            state: MentionsState::Loaded,
            filter: MentionsFilter::default(),
        }
    );

    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    filter(
        &mut state,
        MentionsFilter::new(false, false, Some(Snowflake::new(G1))),
    );
    load(&mut state, MentionsLoad::First, &[]);
    create(&mut state, mira(400_000_000_000_000_201, GENERAL, everyone));
    create(&mut state, mira(400_000_000_000_000_202, THREAD, role));
    create(
        &mut state,
        message(400_000_000_000_000_203, 300_000_000_000_000_031),
    );
    create(&mut state, dm_message(400_000_000_000_000_204, GROUP));
    create(&mut state, message(400_000_000_000_000_205, GENERAL));
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_205],
        "neither @everyone nor a role, nor another server's or a group's"
    );
}

// Akari: the first page would replace them, so nothing is kept before the inbox asks.
#[test]
fn nothing_joins_before_the_inbox_first_asks() {
    let mut state = ready_state();

    let events = create(&mut state, message(400_000_000_000_000_101, GENERAL));

    assert!(!told(&events), "{events:?}");
    assert_eq!(state.windows.mention_messages().count(), 0);
}

// The gateway's order across channels isn't the IDs' order.
#[test]
fn a_live_mention_takes_its_place_by_id() {
    let mut state = inbox();

    let newest = create(&mut state, message(400_000_000_000_000_103, GENERAL));
    let oldest = create(&mut state, message(400_000_000_000_000_101, THREAD));
    let between = create(&mut state, message(400_000_000_000_000_102, GENERAL));
    let again = create(&mut state, message(400_000_000_000_000_102, GENERAL));

    assert!(told(&newest) && told(&oldest) && told(&between));
    assert!(!told(&again), "{again:?}");
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_103,
            400_000_000_000_000_102,
            400_000_000_000_000_101
        ]
    );
}

#[test]
fn a_live_mention_older_than_the_pages_leaves_the_next_page_where_it_was() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );

    create(&mut state, message(400_000_000_000_000_270, GENERAL));

    assert_eq!(listed(&state).last(), Some(&400_000_000_000_000_270));
    assert_eq!(
        next_before(&mut state),
        Some(Some(400_000_000_000_000_275)),
        "the oldest message the pages listed, not the live one"
    );

    let mut short = ready_state();
    open(&mut short, true);
    load(
        &mut short,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 20),
    );
    for live in (274..=279).rev() {
        create(&mut short, message(400_000_000_000_000_000 + live, GENERAL));
    }
    open(&mut short, false);
    open(&mut short, true);
    assert_eq!(listed(&short).last(), Some(&400_000_000_000_000_275));
    assert!(short.mentions().has_more);
    assert_eq!(
        next_before(&mut short),
        Some(Some(400_000_000_000_000_280)),
        "closing cut a live row older than the pages, which go on from their own oldest"
    );
}

#[test]
fn live_inserts_leave_out_dms_own_system_and_blocked_messages() {
    let mut state = inbox();
    let mut own_poll = message(400_000_000_000_000_106, GENERAL);
    own_poll["type"] = 46.into();
    own_poll["author"]["id"] = ME.to_string().into();
    let mut pin_line = message(400_000_000_000_000_107, GENERAL);
    pin_line["type"] = 6.into();
    let mut own = message(400_000_000_000_000_108, GENERAL);
    own["author"]["id"] = ME.to_string().into();
    let mut ran = message(400_000_000_000_000_110, GENERAL);
    ran["interaction_metadata"] =
        json!({"id": "1", "type": 2, "user": {"id": BLOCKED.to_string(), "username": "b"}});

    create(&mut state, dm_message(400_000_000_000_000_104, DM));
    create(&mut state, dm_message(400_000_000_000_000_105, GROUP));
    create(&mut state, own_poll);
    create(&mut state, pin_line);
    create(&mut state, own);
    create(
        &mut state,
        mira(400_000_000_000_000_109, GENERAL, by(BLOCKED)),
    );
    create(&mut state, ran);
    let mut ignored = message(400_000_000_000_000_111, GENERAL);
    ignored["author"]["id"] = IGNORED.to_string().into();
    create(&mut state, ignored);

    assert_eq!(
        listed(&state),
        [400_000_000_000_000_106, 400_000_000_000_000_105],
        "a group DM stays, and a result of the user's own poll"
    );
}

#[test]
fn edits_reactions_and_deletes_reach_listed_messages() {
    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, message(400_000_000_000_000_102, GENERAL));

    let edited = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000101", "channel_id": GENERAL.to_string(),
            "content": "fixed", "edited_timestamp": "2026-10-01T12:00:00+00:00",
        }),
    );
    let reacted = apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "400000000000000101",
            "guild_id": G1.to_string(), "user_id": MIRA.to_string(),
            "emoji": {"id": null, "name": "🔥"}, "type": 0,
        }),
    );
    let same = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000101", "channel_id": GENERAL.to_string(),
            "content": "fixed", "edited_timestamp": "2026-10-01T12:00:00+00:00",
        }),
    );
    let older = apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000101", "channel_id": GENERAL.to_string(),
            "content": "older", "edited_timestamp": "2026-09-01T12:00:00+00:00",
        }),
    );
    let deleted = apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000102", "channel_id": GENERAL.to_string()}),
    );
    let elsewhere = apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000101", "channel_id": THREAD.to_string()}),
    );

    assert!(told(&edited) && told(&reacted) && told(&deleted));
    assert!(!told(&older), "{older:?}");
    assert!(!told(&same), "{same:?}");
    assert!(!told(&elsewhere), "{elsewhere:?}");
    let page = state.mentions();
    assert_eq!(listed(&state), [400_000_000_000_000_101]);
    assert_eq!(&*page.items[0].content, "fixed");
    let reactions = state.reactions(id(GENERAL), id(400_000_000_000_000_101));
    assert_eq!(reactions.len(), 1);
    assert_eq!(page.items[0].reactions.as_deref(), Some(&*reactions));
    assert_eq!(
        state
            .stored_message(id(GENERAL), id(400_000_000_000_000_101))
            .map(|message| message.content.to_string()),
        Some("fixed".to_owned()),
        "a listed message is one the store has, for its images"
    );
}

// The official client's inbox draws a row's reactions as a channel's (module 713024 hands it to
// 636922, whose 699352 leaves them interactive), also where no window has the message.
#[test]
fn a_row_only_the_list_has_is_reacted_to_and_acted_on() {
    use crate::state::ReactionEmoji;
    use crate::state::apply::reactions::OwnChange;

    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    let (channel, row) = (id(GENERAL), id(400_000_000_000_000_101));
    let now = state.now_millis();
    let emoji = ReactionEmoji::unicode("👍");

    let actions = state.message_actions(channel, row, now);
    let mut reacted = Vec::new();
    let wanted = state.want_reaction(channel, row, &emoji, OwnChange::React, now, &mut reacted);

    assert!(
        actions.react && actions.toggle_reaction && actions.copy_link,
        "{actions:?}"
    );
    assert!(wanted.is_some_and(|wanted| wanted.changed));
    assert!(told(&reacted.iter().map(describe).collect::<Vec<_>>()));
    let reactions = state.mentions().items[0].reactions().to_vec();
    assert_eq!((reactions.len(), reactions[0].me), (1, true));
    let mut unreacted = Vec::new();
    state.want_reaction(
        channel,
        row,
        &emoji,
        OwnChange::Unreact,
        now,
        &mut unreacted,
    );
    assert!(told(&unreacted.iter().map(describe).collect::<Vec<_>>()));
    assert!(state.mentions().items[0].reactions().is_empty());
}

#[test]
fn a_reply_to_a_row_only_the_list_has_is_held() {
    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    let (channel, row) = (id(GENERAL), id(400_000_000_000_000_101));
    let now = state.now_millis();
    assert!(state.message(channel, row).is_none());
    assert!(state.message_actions(channel, row, now).reply);

    let held = state.hold_reply(channel, row, now, &mut Vec::new());

    assert!(held);
    assert_eq!(state.held_reply(channel), Some(row));
    assert!(target_loaded(&state, GENERAL, 400_000_000_000_000_101));
    assert!(
        state.answered(channel, row, now).is_some(),
        "a reply to it sends"
    );
}

#[test]
fn the_check_and_recent_mention_delete_remove_a_row_at_once() {
    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, message(400_000_000_000_000_102, GENERAL));
    create(&mut state, message(400_000_000_000_000_103, GENERAL));
    let mut checked = Vec::new();

    state.remove_mention(id(400_000_000_000_000_101), &mut checked);
    let removed = apply(
        &mut state,
        "RECENT_MENTION_DELETE",
        json!({"message_id": "400000000000000102"}),
    );
    let unknown = apply(
        &mut state,
        "RECENT_MENTION_DELETE",
        json!({"message_id": "400000000000000109"}),
    );

    assert_eq!(
        checked.iter().map(describe).collect::<Vec<_>>(),
        [changed()]
    );
    assert_eq!(removed, [changed()]);
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_103]);

    apply(&mut state, "READY", ready_value());
    let (ask, _) = begin(&mut state, MentionsLoad::First);
    apply(
        &mut state,
        "RECENT_MENTION_DELETE",
        json!({"message_id": "400000000000000103"}),
    );
    finish(
        &mut state,
        ask.unwrap(),
        &[
            message(400_000_000_000_000_103, GENERAL),
            message(400_000_000_000_000_090, GENERAL),
        ],
        2,
    );
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_090],
        "a page that predates the removal leaves it out"
    );
}

#[test]
fn deleted_channels_threads_and_guilds_take_their_rows() {
    let mut state = inbox();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, message(400_000_000_000_000_102, THREAD));
    create(
        &mut state,
        message(400_000_000_000_000_103, 300_000_000_000_000_031),
    );
    create(&mut state, dm_message(400_000_000_000_000_104, GROUP));

    let thread = apply(
        &mut state,
        "THREAD_DELETE",
        json!({"id": THREAD.to_string(), "guild_id": G1.to_string(),
               "parent_id": GENERAL.to_string(), "type": 11}),
    );
    assert!(told(&thread), "{thread:?}");
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_104,
            400_000_000_000_000_103,
            400_000_000_000_000_101
        ]
    );

    apply(
        &mut state,
        "CHANNEL_DELETE",
        json!({"id": GROUP.to_string(), "type": 3}),
    );
    apply(&mut state, "GUILD_DELETE", json!({"id": G3.to_string()}));
    assert_eq!(listed(&state), [400_000_000_000_000_101]);
    assert_eq!(state.windows.mention_messages().count(), 1);
}

// The events of a store write: `apply`'s, then the list's look at which rows show.
fn written(state: &mut State, name: &str, data: Value) -> Vec<String> {
    let mut events = Vec::new();
    state.apply(dispatch(name, &data), &mut events);
    state.note_mentions(&mut events);
    events.iter().map(describe).collect()
}

#[test]
fn an_outage_hides_its_servers_rows_until_it_is_back() {
    let mut state = inbox();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(
        &mut state,
        message(400_000_000_000_000_103, 300_000_000_000_000_031),
    );
    state.note_mentions(&mut Vec::new());

    let down = written(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G3.to_string(), "unavailable": true}),
    );
    assert!(told(&down), "{down:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_101]);

    let back = written(&mut state, "GUILD_CREATE", guild_create(G3));
    assert!(told(&back), "{back:?}");
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_103, 400_000_000_000_000_101]
    );
    let again = written(&mut state, "GUILD_CREATE", guild_create(G3));
    assert!(!told(&again), "the same rows: {again:?}");
}

#[test]
fn a_channel_or_thread_that_becomes_known_shows_its_rows_with_an_event() {
    let mut state = ready_state();
    load(
        &mut state,
        MentionsLoad::First,
        &[
            message(400_000_000_000_000_299, 300_000_000_000_000_099),
            message(400_000_000_000_000_298, 300_000_000_000_000_098),
        ],
    );
    state.note_mentions(&mut Vec::new());
    assert!(listed(&state).is_empty());

    let other = written(
        &mut state,
        "THREAD_CREATE",
        thread_object(300_000_000_000_000_097),
    );
    let thread = written(
        &mut state,
        "THREAD_CREATE",
        thread_object(300_000_000_000_000_099),
    );
    let mut text = channel_guild_text_value();
    text["id"] = "300000000000000098".into();
    let channel = written(&mut state, "CHANNEL_CREATE", text);

    assert!(!told(&other), "no row waited for it: {other:?}");
    assert!(told(&thread), "{thread:?}");
    assert!(told(&channel), "{channel:?}");
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_299, 400_000_000_000_000_298]
    );
}

#[test]
fn a_channel_turning_age_restricted_hides_its_rows_with_an_event() {
    let mut state = inbox_where(|ready| ready["user"]["nsfw_allowed"] = Value::Null);
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    state.note_mentions(&mut Vec::new());

    let restricted = written(
        &mut state,
        "CHANNEL_UPDATE",
        json!({"id": GENERAL.to_string(), "nsfw": true}),
    );

    assert!(told(&restricted), "{restricted:?}");
    assert!(listed(&state).is_empty());
}

// Not the server's owner: GENERAL's overwrite for @everyone, `deny`, decides what the user sees
// unless their role allows it.
fn general_denies(deny: &str) -> Value {
    json!({
        "id": GENERAL.to_string(),
        "permission_overwrites": [{"id": G1.to_string(), "type": 0, "allow": "0", "deny": deny}]
    })
}

fn not_the_owner(ready: &mut Value) {
    ready["guilds"][0]["properties"]["owner_id"] = MIRA.to_string().into();
}

// Akari: the client's row (module 713024's `sS`) checks no permission.
#[test]
fn a_channel_the_user_may_no_longer_view_hides_its_rows_and_takes_no_live_ones() {
    let mut state = inbox_where(|ready| {
        not_the_owner(ready);
        ready["merged_members"][0][0]["roles"] = json!([]);
    });
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, message(400_000_000_000_000_102, THREAD));
    create(&mut state, dm_message(400_000_000_000_000_103, GROUP));
    state.note_mentions(&mut Vec::new());

    let hidden = written(&mut state, "CHANNEL_UPDATE", general_denies("1024"));
    assert!(told(&hidden), "{hidden:?}");
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_103],
        "a thread by its parent, and a group whatever a server says"
    );
    let live = written(
        &mut state,
        "MESSAGE_CREATE",
        message(400_000_000_000_000_104, GENERAL),
    );
    assert!(!told(&live), "{live:?}");

    let shown = written(&mut state, "CHANNEL_UPDATE", general_denies("0"));
    assert!(told(&shown), "{shown:?}");
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_103,
            400_000_000_000_000_102,
            400_000_000_000_000_101
        ],
        "hidden, not taken; the live one never joined"
    );
}

#[test]
fn a_role_that_no_longer_shows_a_channel_hides_its_rows() {
    let mut state = inbox_where(|ready| {
        not_the_owner(ready);
        ready["guilds"][0]["channels"][1]["permission_overwrites"] =
            general_denies("1024")["permission_overwrites"].clone();
    });
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    state.note_mentions(&mut Vec::new());
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_101],
        "the role is an admin"
    );

    let events = written(
        &mut state,
        "GUILD_ROLE_UPDATE",
        json!({
            "guild_id": G1.to_string(),
            "role": {"id": ROLE.to_string(), "name": "crew", "permissions": "0", "position": 1,
                     "color": 0, "hoist": false, "managed": false, "mentionable": true, "flags": 0}
        }),
    );

    assert!(told(&events), "{events:?}");
    assert!(listed(&state).is_empty());
}

fn mentions_changes(subscription: &crate::state::Subscription) -> usize {
    use futures_util::FutureExt;

    let mut count = 0;
    while subscription.buffered() > 0 {
        let Some(event) = subscription.next().now_or_never().flatten() else {
            break;
        };
        count += usize::from(matches!(event, StoreEvent::MentionsChanged));
    }
    count
}

// Rows in GENERAL and THREAD, taken by one write.
#[test]
fn a_write_says_mentions_changed_once_however_many_rows_it_takes() {
    use crate::state::{DEFAULT_LIMITS, Store};

    let store = Store::new(DEFAULT_LIMITS);
    store.apply(dispatch("READY", &ready_value()));
    let listed = |store: &Store| store.mentions().items.len();
    let fill = |store: &Store| {
        let ask = store.begin_mentions(MentionsLoad::First).unwrap();
        store.finish_mentions(
            ask,
            message_page(&[
                message(400_000_000_000_000_102, GENERAL),
                message(400_000_000_000_000_101, GENERAL),
                message(400_000_000_000_000_100, THREAD),
            ]),
            3,
        );
    };
    fill(&store);
    let subscription = store.subscribe();

    store.apply(dispatch(
        "MESSAGE_DELETE_BULK",
        &json!({"ids": ["400000000000000101", "400000000000000102"],
                "channel_id": GENERAL.to_string()}),
    ));
    assert_eq!(mentions_changes(&subscription), 1, "a bulk delete");
    assert_eq!(listed(&store), 1);

    store.apply(dispatch("READY", &ready_value()));
    fill(&store);
    mentions_changes(&subscription);
    store.apply(dispatch(
        "GUILD_DELETE",
        &json!({"id": G1.to_string(), "unavailable": true}),
    ));
    assert_eq!(mentions_changes(&subscription), 1, "an outage");
    assert_eq!(listed(&store), 0);

    store.apply(dispatch("GUILD_DELETE", &json!({"id": G1.to_string()})));
    assert_eq!(mentions_changes(&subscription), 1, "leaving");
}

#[test]
fn blocking_or_ignoring_an_author_removes_their_rows() {
    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(
        &mut state,
        mira(400_000_000_000_000_102, GENERAL, |message| {
            message["mentions"] = json!([{"id": ME.to_string(), "username": "me"}]);
            message["author"]["id"] = "100000000000000077".into();
        }),
    );

    let friended = apply(
        &mut state,
        "RELATIONSHIP_ADD",
        json!({"id": "100000000000000077", "type": 1, "user": {"id": "100000000000000077", "username": "kai"}}),
    );
    assert!(!told(&friended), "{friended:?}");
    let ignored = apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": "100000000000000077", "type": 1, "user_ignored": true}),
    );
    assert!(told(&ignored), "{ignored:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_101]);

    let blocked = apply(
        &mut state,
        "RELATIONSHIP_ADD",
        json!({"id": MIRA.to_string(), "type": 2, "user": {"id": MIRA.to_string(), "username": "mira"}}),
    );
    assert!(told(&blocked), "{blocked:?}");
    assert!(listed(&state).is_empty());
}

const KAI: u64 = 100_000_000_000_000_077;

// Kai's message that mentions the user.
fn kai(id: u64, channel: u64) -> Value {
    mira(id, channel, |message| {
        message["mentions"] = json!([{"id": ME.to_string(), "username": "me"}]);
        message["author"]["id"] = KAI.to_string().into();
    })
}

fn blocks_kai() -> Value {
    json!({"id": KAI.to_string(), "type": 2, "user": {"id": KAI.to_string(), "username": "kai"}})
}

// Akari: GUILD_CREATE lists only joined threads, so a server's return can't show the others.
#[test]
fn an_outage_takes_the_rows_of_threads_the_user_never_joined() {
    let mut state = inbox();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let mut unjoined = thread_object(300_000_000_000_000_098);
    unjoined["guild_id"] = G3.to_string().into();
    unjoined["parent_id"] = "300000000000000031".into();
    apply(&mut state, "THREAD_CREATE", unjoined);
    create(
        &mut state,
        message(400_000_000_000_000_101, 300_000_000_000_000_031),
    );
    create(
        &mut state,
        message(400_000_000_000_000_102, 300_000_000_000_000_098),
    );
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_102, 400_000_000_000_000_101]
    );

    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G3.to_string(), "unavailable": true}),
    );
    apply(&mut state, "GUILD_CREATE", guild_create(G3));

    assert_eq!(listed(&state), [400_000_000_000_000_101]);
    assert_eq!(
        state.windows.mention_messages().count(),
        1,
        "gone, not hidden"
    );
}

#[test]
fn a_channel_deleted_a_server_left_or_an_author_blocked_while_a_page_loads_reaches_it() {
    let mut state = ready_state();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();

    apply(
        &mut state,
        "THREAD_DELETE",
        json!({"id": THREAD.to_string(), "guild_id": G1.to_string(),
               "parent_id": GENERAL.to_string(), "type": 11}),
    );
    apply(&mut state, "GUILD_DELETE", json!({"id": G3.to_string()}));
    apply(&mut state, "RELATIONSHIP_ADD", blocks_kai());
    let mut ran = message(400_000_000_000_000_295, GENERAL);
    ran["interaction_metadata"] =
        json!({"id": "1", "type": 2, "user": {"id": KAI.to_string(), "username": "kai"}});
    finish(
        &mut state,
        ask,
        &[
            kai(400_000_000_000_000_299, GENERAL),
            message(400_000_000_000_000_298, THREAD),
            message(400_000_000_000_000_297, 300_000_000_000_000_031),
            message(400_000_000_000_000_296, GENERAL),
            ran,
            mira(400_000_000_000_000_294, GENERAL, by(BLOCKED)),
        ],
        6,
    );

    assert_eq!(
        listed(&state),
        [400_000_000_000_000_296],
        "an author blocked before the page too"
    );
    assert_eq!(
        state.windows.mention_messages().count(),
        1,
        "left out, not hidden"
    );
}

// Kai's mentions in #general, the newest first, from `newest` down.
fn kais(newest: u64, count: u64) -> Vec<Value> {
    (0..count).map(|n| kai(newest - n, GENERAL)).collect()
}

fn next_before(state: &mut State) -> Option<Option<u64>> {
    begin(state, MentionsLoad::More)
        .0
        .map(|ask| ask.before.map(Snowflake::get))
}

#[test]
fn a_full_page_whose_rows_are_all_left_out_still_says_more() {
    let mut state = ready_state();
    open(&mut state, true);
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(&mut state, "RELATIONSHIP_ADD", blocks_kai());

    finish(&mut state, ask, &kais(400_000_000_000_000_299, 25), 25);

    let page = state.mentions();
    assert!(page.items.is_empty());
    assert!(page.has_more);
    assert_eq!(
        next_before(&mut state),
        Some(Some(400_000_000_000_000_275)),
        "before the oldest message Discord listed"
    );
}

#[test]
fn the_next_page_goes_on_from_the_oldest_message_discord_listed() {
    let mut state = ready_state();
    open(&mut state, true);
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(&mut state, "RELATIONSHIP_ADD", blocks_kai());
    let mut page = page_of(400_000_000_000_000_299, 20);
    page.extend(kais(400_000_000_000_000_279, 5));

    finish(&mut state, ask, &page, 25);

    assert_eq!(listed(&state).len(), 20);
    assert_eq!(
        next_before(&mut state),
        Some(Some(400_000_000_000_000_275)),
        "not the oldest row, which would ask for Kai's again"
    );
}

// READY names BLOCKED as blocked and IGNORED as ignored.
#[test]
fn a_page_leaves_out_authors_blocked_or_ignored_before_it_and_still_pages_on() {
    let mut state = ready_state();
    open(&mut state, true);
    let mut ran = message(400_000_000_000_000_297, GENERAL);
    ran["interaction_metadata"] =
        json!({"id": "1", "type": 2, "user": {"id": BLOCKED.to_string(), "username": "b"}});
    let mut first = vec![
        message(400_000_000_000_000_299, GENERAL),
        mira(400_000_000_000_000_298, GENERAL, by(IGNORED)),
        ran,
    ];
    first.extend((0..22).map(|n| mira(400_000_000_000_000_296 - n, GENERAL, by(BLOCKED))));

    load(&mut state, MentionsLoad::First, &first);

    assert_eq!(listed(&state), [400_000_000_000_000_299]);
    assert!(state.mentions().has_more);
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    assert_eq!(ask.before, Some(id(400_000_000_000_000_275)));
    let blocked: Vec<Value> = (0..25)
        .map(|n| mira(400_000_000_000_000_274 - n, GENERAL, by(BLOCKED)))
        .collect();
    finish(&mut state, ask, &blocked, 25);
    assert_eq!(listed(&state), [400_000_000_000_000_299]);
    assert!(
        state.mentions().has_more,
        "a full page of them still says more"
    );
    assert_eq!(next_before(&mut state), Some(Some(400_000_000_000_000_250)));
}

#[test]
fn a_new_session_takes_the_rows_of_authors_blocked_meanwhile() {
    let mut state = inbox();
    create(&mut state, kai(400_000_000_000_000_101, GENERAL));
    create(&mut state, message(400_000_000_000_000_102, GENERAL));
    let mut ready = ready_value();
    ready["relationships"].as_array_mut().unwrap().push(
        json!({"id": KAI.to_string(), "user_id": KAI.to_string(), "type": 2,
                     "nickname": null, "user_ignored": false}),
    );

    let events = apply(&mut state, "READY", ready);

    assert!(told(&events), "{events:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_102]);
}

fn reply(id: u64, channel: u64, to: u64) -> Value {
    let mut reply = message(id, channel);
    reply["type"] = 19.into();
    reply["message_reference"] =
        json!({"message_id": to.to_string(), "channel_id": channel.to_string()});
    reply["referenced_message"] = plain(to, channel);
    reply
}

fn target_loaded(state: &State, channel: u64, target: u64) -> bool {
    matches!(
        state.reply_target(id(channel), id(target)),
        crate::state::ReplyTarget::Loaded(_)
    )
}

#[test]
fn a_listed_replys_message_stays_known_while_its_row_does() {
    let mut state = inbox();
    create(
        &mut state,
        reply(400_000_000_000_000_101, THREAD, 400_000_000_000_000_050),
    );
    create(
        &mut state,
        reply(400_000_000_000_000_102, THREAD, 400_000_000_000_000_051),
    );

    apply(
        &mut state,
        "RECENT_MENTION_DELETE",
        json!({"message_id": "400000000000000102"}),
    );
    assert!(target_loaded(&state, THREAD, 400_000_000_000_000_050));
    assert!(
        !target_loaded(&state, THREAD, 400_000_000_000_000_051),
        "let go with its row"
    );

    apply(
        &mut state,
        "RECENT_MENTION_DELETE",
        json!({"message_id": "400000000000000101"}),
    );
    assert!(!target_loaded(&state, THREAD, 400_000_000_000_000_050));
}

#[test]
fn a_listed_message_a_listed_reply_names_fills_its_target() {
    let mut state = inbox();
    let mut reply = message(400_000_000_000_000_101, THREAD);
    reply["type"] = 19.into();
    reply["message_reference"] =
        json!({"message_id": "400000000000000050", "channel_id": THREAD.to_string()});
    create(&mut state, reply);
    assert_eq!(
        state.reply_target(id(THREAD), id(400_000_000_000_000_050)),
        crate::state::ReplyTarget::NotLoaded
    );

    create(&mut state, message(400_000_000_000_000_050, THREAD));

    assert!(matches!(
        state.reply_target(id(THREAD), id(400_000_000_000_000_050)),
        crate::state::ReplyTarget::Loaded(_)
    ));
}

// A stranger's media in a group DM waits for its scan by default.
#[test]
fn a_listed_messages_media_is_scanned_and_its_wait_ends() {
    let mut state = inbox();
    let mut media = dm_message(400_000_000_000_000_101, GROUP);
    media["attachments"] = json!([{
        "id": "600000000000000001", "filename": "photo.png", "size": 1000,
        "url": "https://cdn.discordapp.com/attachments/1/600000000000000001/photo.png",
        "proxy_url": "https://media.discordapp.net/attachments/1/600000000000000001/photo.png",
        "width": 640, "height": 480,
    }]);
    let message_id = id(400_000_000_000_000_101);
    create(&mut state, dm_message(400_000_000_000_000_102, GROUP));

    create(&mut state, media);

    assert_eq!(state.scans_due(false), [(id(GROUP), vec![message_id])]);
    state.ask_scans(&[message_id]);
    apply(&mut state, "READY", ready_value());
    assert_eq!(state.scans_due(false), [], "asked once, a new session too");
    let mut events = Vec::new();
    state.settle_scans(id(GROUP), &[id(400_000_000_000_000_102)], &mut events);
    assert!(events.is_empty(), "nothing waited: {events:?}");
    state.settle_scans(id(GROUP), &[message_id], &mut events);
    assert_eq!(events.iter().map(describe).collect::<Vec<_>>(), [changed()]);
    let friended = apply(
        &mut state,
        "RELATIONSHIP_ADD",
        json!({"id": MIRA.to_string(), "type": 1, "user": {"id": MIRA.to_string(), "username": "mira"}}),
    );
    assert!(told(&friended), "a friend's media shows uncovered");
}

// A result of the user's own poll is listed, and theirs to delete.
#[test]
fn a_listed_messages_delete_dims_its_row() {
    let mut state = inbox();
    state.view_channel(id(GENERAL), &mut Vec::new());
    let mut own_poll = message(400_000_000_000_000_101, GENERAL);
    own_poll["type"] = 46.into();
    own_poll["author"]["id"] = ME.to_string().into();
    create(&mut state, own_poll);
    let mut events = Vec::new();
    let now = state.now_millis();

    let started = state.begin_delete(id(GENERAL), id(400_000_000_000_000_101), now, &mut events);

    assert!(started.is_some());
    assert!(told(&events.iter().map(describe).collect::<Vec<_>>()));
}

#[test]
fn the_first_page_replaces_the_list_and_says_more_when_it_held_25() {
    let mut state = ready_state();

    let (ask, began) = begin(&mut state, MentionsLoad::First);
    let ask = ask.unwrap();
    assert_eq!((ask.before, ask.filter), (None, MentionsFilter::default()));
    assert_eq!(began, [changed()]);
    assert_eq!(state.mentions().state, MentionsState::Loading);
    assert!(
        begin(&mut state, MentionsLoad::First).0.is_none(),
        "one at a time"
    );
    let landed = finish(&mut state, ask, &page_of(400_000_000_000_000_299, 25), 25);

    assert_eq!(landed, [changed()]);
    let page = state.mentions();
    assert_eq!(page.state, MentionsState::Loaded);
    assert!(page.has_more);
    assert_eq!(page.items.len(), 25);
    assert_eq!(page.items[0].id.get(), 400_000_000_000_000_299);
    assert!(
        begin(&mut state, MentionsLoad::First).0.is_none(),
        "loaded already"
    );

    apply(&mut state, "READY", ready_value());
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_399, 24),
    );
    let page = state.mentions();
    assert!(!page.has_more);
    assert_eq!(page.items.len(), 24);
    assert_eq!(page.items[0].id.get(), 400_000_000_000_000_399, "replaced");
}

#[test]
fn a_repeated_entry_still_counts_toward_a_full_page() {
    let mut state = ready_state();
    let (ask, _) = begin(&mut state, MentionsLoad::First);
    let mut page = page_of(400_000_000_000_000_299, 23);
    page.push(message(400_000_000_000_000_277, GENERAL));

    finish(&mut state, ask.unwrap(), &page, 25);

    assert!(state.mentions().has_more);
    assert_eq!(state.mentions().items.len(), 23, "a repeated entry once");
}

#[test]
fn the_next_page_goes_before_the_oldest_row_and_appends() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );
    create(&mut state, message(400_000_000_000_000_400, GENERAL));

    let (ask, began) = begin(&mut state, MentionsLoad::More);
    let ask = ask.unwrap();
    assert_eq!(ask.before, Some(id(400_000_000_000_000_275)));
    assert_eq!(began, [changed()]);
    let mut page = vec![message(400_000_000_000_000_275, GENERAL)];
    page.extend(page_of(400_000_000_000_000_274, 24));
    finish(&mut state, ask, &page, 25);

    let listed = listed(&state);
    assert_eq!(listed.len(), 50, "the repeated row once");
    assert_eq!(listed[0], 400_000_000_000_000_400);
    assert_eq!(listed[49], 400_000_000_000_000_251);
    assert!(state.mentions().has_more);

    let (ask, _) = begin(&mut state, MentionsLoad::More);
    finish(
        &mut state,
        ask.unwrap(),
        &[message(400_000_000_000_000_251, GENERAL)],
        25,
    );
    assert!(
        !state.mentions().has_more,
        "a page that goes back no further ends it"
    );
    assert!(begin(&mut state, MentionsLoad::More).0.is_none());
}

#[test]
fn a_failed_first_page_is_told_apart_from_an_empty_list() {
    let mut empty = ready_state();
    load(&mut empty, MentionsLoad::First, &[]);
    let mut failed = ready_state();
    let (ask, _) = begin(&mut failed, MentionsLoad::First);
    let mut events = Vec::new();

    failed.fail_mentions(ask.unwrap(), &mut events);

    let page = empty.mentions();
    assert_eq!(page.state, MentionsState::Loaded);
    assert!(page.items.is_empty() && !page.has_more);
    assert_eq!(failed.mentions().state, MentionsState::Failed);
    assert!(failed.mentions().items.is_empty());
    assert_eq!(events.iter().map(describe).collect::<Vec<_>>(), [changed()]);
    assert!(
        begin(&mut failed, MentionsLoad::First).0.is_some(),
        "asked again"
    );

    let mut later = ready_state();
    open(&mut later, true);
    load(
        &mut later,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );
    let (ask, _) = begin(&mut later, MentionsLoad::More);
    later.fail_mentions(ask.unwrap(), &mut Vec::new());
    let page = later.mentions();
    assert_eq!(page.state, MentionsState::Failed);
    assert_eq!((page.items.len(), page.has_more), (25, true));
    assert!(begin(&mut later, MentionsLoad::First).0.is_none());
    assert_eq!(
        begin(&mut later, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(Some(id(400_000_000_000_000_275))),
        "the next page asks again"
    );
}

#[test]
fn an_answer_to_an_older_ask_is_dropped() {
    let mut state = ready_state();
    let old = begin(&mut state, MentionsLoad::First).0.unwrap();
    let narrower = MentionsFilter::new(false, true, None);
    filter(&mut state, narrower);
    assert_eq!(state.mentions().state, MentionsState::NotLoaded);
    let new = begin(&mut state, MentionsLoad::First).0.unwrap();
    assert_eq!(new.filter, narrower);

    let late = finish(&mut state, old, &page_of(400_000_000_000_000_299, 1), 1);
    let mut events = Vec::new();
    state.fail_mentions(old, &mut events);
    state.abandon_mentions(old, &mut events);

    assert!(late.is_empty() && events.is_empty(), "{late:?} {events:?}");
    assert_eq!(state.mentions().state, MentionsState::Loading);
    assert!(listed(&state).is_empty());
    state.abandon_mentions(new, &mut events);
    assert_eq!(state.mentions().state, MentionsState::NotLoaded);
    assert_eq!(events.iter().map(describe).collect::<Vec<_>>(), [changed()]);
}

// Five live mentions: direct, @everyone, a role's, another server's and a group's.
fn five_listed() -> State {
    let mut state = ready_state();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    load(&mut state, MentionsLoad::First, &[]);
    create(&mut state, message(400_000_000_000_000_101, GENERAL));
    create(&mut state, mira(400_000_000_000_000_102, GENERAL, everyone));
    create(&mut state, mira(400_000_000_000_000_103, THREAD, role));
    create(
        &mut state,
        message(400_000_000_000_000_104, 300_000_000_000_000_031),
    );
    create(&mut state, dm_message(400_000_000_000_000_105, GROUP));
    state
}

#[test]
fn narrowing_the_filter_refilters_and_widening_keeps_the_rows_until_the_next_page() {
    let mut state = five_listed();
    let g1 = Some(Snowflake::new(G1));

    let no_roles = filter(&mut state, MentionsFilter::new(true, false, None));
    assert_eq!(no_roles, [changed()]);
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_105,
            400_000_000_000_000_104,
            400_000_000_000_000_102,
            400_000_000_000_000_101
        ],
        "a role's goes, @everyone stays"
    );
    assert_eq!(state.mentions().state, MentionsState::NotLoaded);
    filter(&mut state, MentionsFilter::new(false, false, None));
    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_105,
            400_000_000_000_000_104,
            400_000_000_000_000_101
        ]
    );
    filter(&mut state, MentionsFilter::new(false, false, g1));
    assert_eq!(listed(&state), [400_000_000_000_000_101]);

    let widened = filter(&mut state, MentionsFilter::default());
    let same = filter(&mut state, MentionsFilter::default());
    assert_eq!(widened, [changed()]);
    assert!(same.is_empty(), "{same:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_101]);
    assert_eq!(state.mentions().filter, MentionsFilter::default());

    filter(&mut state, MentionsFilter::new(true, true, g1));
    filter(
        &mut state,
        MentionsFilter::new(true, true, Some(Snowflake::new(G3))),
    );
    assert!(listed(&state).is_empty(), "another server's filter");

    let mut other = five_listed();
    filter(&mut other, MentionsFilter::new(false, true, None));
    assert_eq!(
        listed(&other),
        [
            400_000_000_000_000_105,
            400_000_000_000_000_104,
            400_000_000_000_000_103,
            400_000_000_000_000_101
        ],
        "with @everyone off a role's stays"
    );
}

// A thread the user joined, with a message past the join.
#[test]
fn a_joined_thread_a_page_brings_shows_its_badge() {
    let mut state = ready_state();
    let mut started = message(400_000_000_000_000_299, GENERAL);
    started["thread"] = thread_create_value();
    started["thread"]["id"] = "300000000000000099".into();
    started["thread"]["member"]["id"] = "300000000000000099".into();
    started["thread"]["last_message_id"] = "1566240355123200000".into();

    let events = load(&mut state, MentionsLoad::First, &[started]);

    assert!(events.contains(&"BadgeChanged(300000000000000099)".to_owned()));
    assert!(state.channel_badge(id(300_000_000_000_000_099)).unread);
}

#[test]
fn a_new_filter_starts_the_pages_over() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );

    filter(&mut state, MentionsFilter::new(false, true, None));

    assert_eq!(
        begin(&mut state, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(None)
    );
}

#[test]
fn a_new_session_keeps_the_rows_and_reads_not_loaded() {
    let mut state = ready_state();
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );

    let events = apply(&mut state, "READY", ready_value());

    assert!(told(&events), "{events:?}");
    let page = state.mentions();
    assert_eq!(page.state, MentionsState::NotLoaded);
    assert_eq!((page.items.len(), page.has_more), (25, true));
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(&mut state, "READY", ready_value());
    assert!(finish(&mut state, ask, &page_of(400_000_000_000_000_399, 1), 1).is_empty());
    assert_eq!(state.mentions().items.len(), 25);
    assert!(told(&create(
        &mut state,
        message(400_000_000_000_000_400, GENERAL)
    )));

    let mut never = ready_state();
    let quiet = apply(&mut never, "READY", ready_value());
    assert!(!told(&quiet), "{quiet:?}");
}

#[test]
fn the_next_page_after_a_new_session_starts_over() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );

    apply(&mut state, "READY", ready_value());

    assert_eq!(
        begin(&mut state, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(None)
    );
}

#[test]
fn closing_the_inbox_trims_to_25_and_says_more() {
    let mut state = ready_state();
    assert!(open(&mut state, true).is_empty());
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 24),
    );
    for live in 401..=403 {
        create(&mut state, message(400_000_000_000_000_000 + live, GENERAL));
    }
    assert_eq!(listed(&state).len(), 27);
    assert!(!state.mentions().has_more);

    let closed = open(&mut state, false);

    assert_eq!(closed, [changed()]);
    assert_eq!(listed(&state).len(), 25);
    assert!(state.mentions().has_more);
    create(&mut state, message(400_000_000_000_000_404, GENERAL));
    assert_eq!(listed(&state).len(), 25, "kept at 25 while closed");
    assert_eq!(listed(&state)[0], 400_000_000_000_000_404);
    assert!(open(&mut state, false).is_empty(), "nothing to cut");

    let (ask, asked) = begin(&mut state, MentionsLoad::More);
    assert!(
        ask.is_none() && asked.is_empty(),
        "closing would cut a later page away, so none is asked for while closed"
    );
    assert!(state.mentions().has_more);
    open(&mut state, true);
    assert!(begin(&mut state, MentionsLoad::More).0.is_some());
}

#[test]
fn closing_drops_a_later_page_on_its_way() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );
    create(&mut state, message(400_000_000_000_000_401, GENERAL));
    create(&mut state, message(400_000_000_000_000_402, GENERAL));
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();

    open(&mut state, false);
    let late = finish(&mut state, ask, &page_of(400_000_000_000_000_274, 25), 25);

    assert!(late.is_empty(), "{late:?}");
    assert_eq!(state.mentions().state, MentionsState::Loaded);
    assert_eq!(listed(&state).len(), 25);
    open(&mut state, true);
    assert_eq!(
        begin(&mut state, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(Some(id(400_000_000_000_000_277))),
        "from the row the list ends at now"
    );
}

// Closing with 25 rows cuts nothing, so the page goes on until a live mention makes 26.
#[test]
fn a_live_mention_while_closed_drops_a_later_page_on_its_way() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    assert!(open(&mut state, false).is_empty());
    assert_eq!(state.mentions().state, MentionsState::Loading);

    create(&mut state, message(400_000_000_000_000_401, GENERAL));
    let late = finish(&mut state, ask, &page_of(400_000_000_000_000_274, 25), 25);

    assert!(late.is_empty(), "{late:?}");
    assert_eq!(state.mentions().state, MentionsState::Loaded);
    assert_eq!(listed(&state).len(), 25);
    assert_eq!(listed(&state)[0], 400_000_000_000_000_401);
}

#[test]
fn an_abandoned_later_page_leaves_the_list_as_it_was() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 25),
    );
    let mut events = Vec::new();

    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    state.abandon_mentions(ask, &mut events);
    assert_eq!(state.mentions().state, MentionsState::Loaded);
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    state.fail_mentions(ask, &mut events);
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    state.abandon_mentions(ask, &mut events);

    assert_eq!(state.mentions().state, MentionsState::Failed);
    assert_eq!(
        (listed(&state).len(), state.mentions().has_more),
        (25, true)
    );
    assert_eq!(
        begin(&mut state, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(Some(id(400_000_000_000_000_275))),
        "asked again from the same row"
    );
}

#[test]
fn rows_of_channels_the_store_doesnt_have_are_left_out() {
    let mut state = ready_state();
    open(&mut state, true);
    let mut page = page_of(400_000_000_000_000_299, 24);
    page.push(message(400_000_000_000_000_275, 300_000_000_000_000_099));

    load(&mut state, MentionsLoad::First, &page);

    assert_eq!(listed(&state).len(), 24);
    assert_eq!(
        begin(&mut state, MentionsLoad::More)
            .0
            .map(|ask| ask.before),
        Some(Some(id(400_000_000_000_000_275))),
        "the hidden row still ends the list"
    );
}

fn nsfw_general(ready: &mut Value) {
    ready["guilds"][0]["channels"][1]["nsfw"] = true.into();
}

fn restricted_server(ready: &mut Value) {
    ready["guilds"][0]["properties"]["owner_configured_content_level"] = 3.into();
}

// Module 713024 draws no row where module 874850's `$v` holds: an age-restricted channel (a
// thread by its parent) or server, while Discord hasn't said the user may see NSFW content.
#[test]
fn rows_behind_the_age_gate_show_only_to_a_user_allowed_nsfw() {
    for restrict in [nsfw_general, restricted_server] {
        for (allowed, shown) in [
            (json!(true), true),
            (json!(false), false),
            (Value::Null, false),
        ] {
            let mut state = ready_where(|ready| {
                ready["user"]["nsfw_allowed"] = allowed.clone();
                restrict(ready);
            });
            load(
                &mut state,
                MentionsLoad::First,
                &[message(400_000_000_000_000_101, GENERAL)],
            );
            create(&mut state, message(400_000_000_000_000_102, THREAD));
            create(&mut state, dm_message(400_000_000_000_000_103, GROUP));

            let expected: &[u64] = if shown {
                &[
                    400_000_000_000_000_103,
                    400_000_000_000_000_102,
                    400_000_000_000_000_101,
                ]
            } else {
                &[400_000_000_000_000_103]
            };
            assert_eq!(listed(&state), expected, "nsfw_allowed {allowed}");
            assert_eq!(state.windows.mention_messages().count(), 3, "kept, hidden");
        }
    }
}

#[test]
fn changes_while_a_page_loads_reach_its_rows() {
    let mut state = ready_state();
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();

    create(&mut state, message(400_000_000_000_000_500, GENERAL));
    create(&mut state, message(400_000_000_000_000_290, GENERAL));
    assert_eq!(
        listed(&state),
        [400_000_000_000_000_500, 400_000_000_000_000_290],
        "shown while the page loads"
    );
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000298", "channel_id": GENERAL.to_string(),
            "content": "edited", "edited_timestamp": "2026-10-01T12:00:00+00:00",
        }),
    );
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000297", "channel_id": GENERAL.to_string()}),
    );
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "400000000000000296",
            "guild_id": G1.to_string(), "user_id": MIRA.to_string(),
            "emoji": {"id": null, "name": "🔥"}, "type": 0,
        }),
    );
    finish(&mut state, ask, &page_of(400_000_000_000_000_299, 4), 4);

    assert_eq!(
        listed(&state),
        [
            400_000_000_000_000_500,
            400_000_000_000_000_299,
            400_000_000_000_000_298,
            400_000_000_000_000_296
        ],
        "a live mention newer than the page stays; an older one the page lacks goes"
    );
    let page = state.mentions();
    assert_eq!(&*page.items[2].content, "edited");
    assert_eq!(page.items[3].reactions().len(), 1);
}

#[test]
fn a_flood_of_changes_while_a_page_loads_fails_it() {
    let mut state = ready_state();
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    let total = crate::state::windows::PINS_MAX_MISSED + 10;
    let ids: Vec<String> = (0..total).map(|n| (100_000 + n).to_string()).collect();
    apply(
        &mut state,
        "MESSAGE_DELETE_BULK",
        json!({"ids": ids, "channel_id": GENERAL.to_string()}),
    );

    let mut page = page_of(400_000_000_000_000_299, 1);
    page[0]["thread"] = json!({
        "id": "300000000000000099", "guild_id": G1.to_string(),
        "parent_id": GENERAL.to_string(), "type": 11, "name": "flood",
    });
    finish(&mut state, ask, &page, 1);

    assert_eq!(state.mentions().state, MentionsState::Failed);
    assert!(listed(&state).is_empty());
    assert!(state.channel(id(300_000_000_000_000_099)).is_none());
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 1),
    );
    assert_eq!(listed(&state), [400_000_000_000_000_299]);
}

#[test]
fn a_page_brings_its_threads_and_its_replies_messages() {
    let mut state = ready_state();
    let mut started = message(400_000_000_000_000_299, GENERAL);
    started["thread"] = json!({
        "id": "300000000000000099", "guild_id": G1.to_string(),
        "parent_id": GENERAL.to_string(), "type": 11, "name": "from a mention",
    });

    load(
        &mut state,
        MentionsLoad::First,
        &[
            started,
            reply(400_000_000_000_000_298, GENERAL, 400_000_000_000_000_050),
        ],
    );

    assert!(state.channel(id(300_000_000_000_000_099)).is_some());
    assert!(target_loaded(&state, GENERAL, 400_000_000_000_000_050));
}

#[test]
fn an_own_reaction_on_its_way_shows_on_a_page_that_predates_it() {
    use crate::state::ReactionEmoji;
    use crate::state::apply::reactions::OwnChange;

    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load_page(
        &mut state,
        GENERAL,
        LoadKind::Latest,
        &[400_000_000_000_000_101],
        true,
    );
    let emoji = ReactionEmoji::unicode("👍");
    state.want_reaction(
        id(GENERAL),
        id(400_000_000_000_000_101),
        &emoji,
        OwnChange::React,
        0,
        &mut Vec::new(),
    );

    load(
        &mut state,
        MentionsLoad::First,
        &[message(400_000_000_000_000_101, GENERAL)],
    );

    let row = &state.mentions().items[0];
    assert_eq!(row.reactions().len(), 1);
    assert!(row.reactions()[0].me);
    assert_eq!(row.reactions()[0].normal, 1);
}

#[test]
fn a_failed_pages_changes_never_reach_the_next_one() {
    let mut state = ready_state();
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    create(&mut state, message(400_000_000_000_000_500, GENERAL));
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000298", "channel_id": GENERAL.to_string()}),
    );
    state.remove_mention(id(400_000_000_000_000_299), &mut Vec::new());
    state.fail_mentions(ask, &mut Vec::new());

    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_299, 2),
    );

    assert_eq!(
        listed(&state),
        [400_000_000_000_000_299, 400_000_000_000_000_298],
        "Discord's answer to the later ask"
    );
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000101", "channel_id": GENERAL.to_string()}),
    );
    assert_eq!(
        state.windows.mentions_missed_len(),
        0,
        "kept only while loading"
    );
}

#[test]
fn a_replys_message_changed_while_the_page_loads_shows_as_it_is_now() {
    let mut state = ready_state();
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000050", "channel_id": GENERAL.to_string(),
            "content": "now", "edited_timestamp": "2026-10-01T12:00:00+00:00",
        }),
    );
    apply(
        &mut state,
        "MESSAGE_DELETE",
        json!({"id": "400000000000000051", "channel_id": GENERAL.to_string()}),
    );

    finish(
        &mut state,
        ask,
        &[
            reply(400_000_000_000_000_299, GENERAL, 400_000_000_000_000_050),
            reply(400_000_000_000_000_298, GENERAL, 400_000_000_000_000_051),
        ],
        2,
    );

    let crate::state::ReplyTarget::Loaded(edited) =
        state.reply_target(id(GENERAL), id(400_000_000_000_000_050))
    else {
        panic!("not loaded");
    };
    assert_eq!(&*edited.content, "now");
    assert_eq!(
        state.reply_target(id(GENERAL), id(400_000_000_000_000_051)),
        crate::state::ReplyTarget::Deleted
    );
}

#[test]
fn an_older_edit_heard_while_the_page_loads_leaves_its_newer_copy() {
    let mut state = ready_state();
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(
        &mut state,
        "MESSAGE_UPDATE",
        json!({
            "id": "400000000000000299", "channel_id": GENERAL.to_string(),
            "content": "older", "edited_timestamp": "2026-09-01T12:00:00+00:00",
        }),
    );
    let mut newer = message(400_000_000_000_000_299, GENERAL);
    newer["content"] = "newer".into();
    newer["edited_timestamp"] = "2026-10-01T12:00:00+00:00".into();

    finish(&mut state, ask, &[newer], 1);

    assert_eq!(&*state.mentions().items[0].content, "newer");
}

#[test]
fn a_reaction_while_the_page_loads_counts_once_when_a_window_has_the_message() {
    let mut state = ready_state();
    state.view_channel(id(GENERAL), &mut Vec::new());
    load_page(
        &mut state,
        GENERAL,
        LoadKind::Latest,
        &[400_000_000_000_000_299],
        true,
    );
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(), "message_id": "400000000000000299",
            "guild_id": G1.to_string(), "user_id": MIRA.to_string(),
            "emoji": {"id": null, "name": "🔥"}, "type": 0,
        }),
    );
    let mut counted = message(400_000_000_000_000_299, GENERAL);
    counted["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"}, "count": 1, "me": false, "me_burst": false,
        "burst_count": 0, "count_details": {"normal": 1, "burst": 0},
    }]);

    finish(&mut state, ask, &[counted], 1);

    assert_eq!(state.mentions().items[0].reactions()[0].normal, 1);
}

#[test]
fn rows_a_first_page_replaces_let_their_replies_messages_go() {
    let mut state = ready_state();
    load(
        &mut state,
        MentionsLoad::First,
        &[reply(
            400_000_000_000_000_299,
            THREAD,
            400_000_000_000_000_050,
        )],
    );
    assert!(target_loaded(&state, THREAD, 400_000_000_000_000_050));

    apply(&mut state, "READY", ready_value());
    load(
        &mut state,
        MentionsLoad::First,
        &[message(400_000_000_000_000_300, GENERAL)],
    );

    assert!(!target_loaded(&state, THREAD, 400_000_000_000_000_050));
}

#[test]
fn a_later_page_fills_the_message_a_listed_reply_names() {
    let mut state = ready_state();
    open(&mut state, true);
    let mut unnamed = reply(400_000_000_000_000_299, GENERAL, 400_000_000_000_000_050);
    unnamed
        .as_object_mut()
        .unwrap()
        .remove("referenced_message");
    let mut first = vec![unnamed];
    first.extend(page_of(400_000_000_000_000_298, 24));
    load(&mut state, MentionsLoad::First, &first);
    assert!(!target_loaded(&state, GENERAL, 400_000_000_000_000_050));

    load(
        &mut state,
        MentionsLoad::More,
        &[message(400_000_000_000_000_050, GENERAL)],
    );

    assert!(target_loaded(&state, GENERAL, 400_000_000_000_000_050));
}

#[test]
fn a_later_page_stays_ordered_around_an_older_live_mention_and_trims_cleanly() {
    let mut state = ready_state();
    open(&mut state, true);
    load(
        &mut state,
        MentionsLoad::First,
        &page_of(400_000_000_000_000_300, 25),
    );
    state.remove_mention(id(400_000_000_000_000_276), &mut Vec::new());
    create(&mut state, message(400_000_000_000_000_260, GENERAL));

    load(
        &mut state,
        MentionsLoad::More,
        &[
            message(400_000_000_000_000_270, GENERAL),
            message(400_000_000_000_000_250, GENERAL),
        ],
    );

    let tail: Vec<u64> = listed(&state).into_iter().skip(23).collect();
    assert_eq!(
        tail,
        [
            400_000_000_000_000_277,
            400_000_000_000_000_270,
            400_000_000_000_000_260,
            400_000_000_000_000_250,
        ]
    );

    open(&mut state, false);
    assert_eq!(listed(&state).len(), 25);
    assert_eq!(
        listed(&state).last().copied(),
        Some(400_000_000_000_000_270)
    );
}

#[test]
fn a_reaction_removed_while_mentions_load_doesnt_stop_the_users_wish() {
    use crate::state::ReactionEmoji;
    use crate::state::apply::reactions::{OwnChange, ReactionAsk};

    let mut state = ready_state();
    let mut reacted = message(400_000_000_000_000_101, GENERAL);
    reacted["reactions"] = json!([{
        "emoji": {"id": null, "name": "👍"}, "count": 1, "me": true, "me_burst": false,
        "burst_count": 0, "count_details": {"normal": 1, "burst": 0},
    }]);
    load(
        &mut state,
        MentionsLoad::First,
        std::slice::from_ref(&reacted),
    );
    // Reconnect marks the list stale so a fresh First page can be asked while the row stays.
    apply(&mut state, "READY", ready_value());
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();

    // While the page loads, another client or moderator clears reactions, then the user clicks 👍.
    apply(
        &mut state,
        "MESSAGE_REACTION_REMOVE_ALL",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": "400000000000000101",
        }),
    );
    let emoji = ReactionEmoji::unicode("👍");
    let mut events = Vec::new();
    let wish = state
        .want_reaction(
            id(GENERAL),
            id(400_000_000_000_000_101),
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

    // The page predates REMOVE_ALL and still lists me: true.
    finish(&mut state, ask, &[reacted], 1);
    assert_eq!(state.mentions().items[0].reactions().len(), 1);

    // If Discord refuses the PUT, the pill must roll back to empty rather than keep the stale wire copy.
    assert!(
        state.reaction_answered(wish.channel, wish.message, &wish.emoji, false),
        "refused PUT must report refusal after stale mentions page"
    );
    state.settle_reaction(wish.channel, wish.message, &wish.emoji, &mut events);
    assert!(
        state.mentions().items[0].reactions().is_empty(),
        "stale mentions page must not overwrite OwnReaction.discord when live removal was replayed"
    );
}

#[test]
fn a_guild_outage_keeps_a_listed_replys_preview_when_the_guild_returns() {
    const G3_CHAN: u64 = 300_000_000_000_000_031;
    let mut state = inbox();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    create(
        &mut state,
        reply(400_000_000_000_000_299, G3_CHAN, 400_000_000_000_000_050),
    );
    assert!(target_loaded(&state, G3_CHAN, 400_000_000_000_000_050));

    apply(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G3.to_string(), "unavailable": true}),
    );
    apply(&mut state, "GUILD_CREATE", guild_create(G3));

    assert!(target_loaded(&state, G3_CHAN, 400_000_000_000_000_050));
}

#[test]
fn a_new_session_keeps_an_unjoined_archived_thread_that_has_a_mention_row() {
    const ARCHIVED: u64 = 300_000_000_000_000_099;
    let mut state = ready_state();
    let mut archived = thread_object(ARCHIVED);
    archived["thread_metadata"]["archived"] = true.into();
    archived.as_object_mut().unwrap().remove("member");
    apply(&mut state, "THREAD_CREATE", archived);
    load(
        &mut state,
        MentionsLoad::First,
        &[message(400_000_000_000_000_299, ARCHIVED)],
    );
    assert_eq!(listed(&state), [400_000_000_000_000_299]);

    apply(&mut state, "READY", ready_value());

    assert!(state.channel(id(ARCHIVED)).is_some());
    assert_eq!(listed(&state), [400_000_000_000_000_299]);
}

// The store merges an available GUILD_CREATE through `add_guild`, not `State::apply`.
#[test]
fn a_server_back_through_the_store_shows_its_rows_with_an_event() {
    const G3_CHANNEL: u64 = 300_000_000_000_000_031;
    let mut state = inbox();
    apply(&mut state, "GUILD_CREATE", guild_create(G3));
    create(&mut state, message(400_000_000_000_000_103, G3_CHANNEL));
    state.note_mentions(&mut Vec::new());
    let down = written(
        &mut state,
        "GUILD_DELETE",
        json!({"id": G3.to_string(), "unavailable": true}),
    );
    assert!(told(&down), "{down:?}");
    assert!(listed(&state).is_empty());

    let DispatchEvent::GuildCreate(created) = dispatch("GUILD_CREATE", &guild_create(G3)) else {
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
    state.note_mentions(&mut events);
    let back: Vec<String> = events.iter().map(describe).collect();

    assert!(told(&back), "{back:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_103]);
}

fn own_membership(state: &mut State, thread: u64, joined: bool) -> Vec<String> {
    let mut events = Vec::new();
    let now = Timestamp::from_unix_millis(state.now_millis());
    state.set_own_membership(id(thread), joined.then_some(now), &mut events);
    state.note_mentions(&mut events);
    events.iter().map(describe).collect()
}

// Without MANAGE_THREADS the user sees a private thread only while they're in it.
#[test]
fn joining_or_leaving_a_private_thread_shows_or_hides_its_rows_with_an_event() {
    const PRIVATE: u64 = 300_000_000_000_000_098;
    let mut state = ready_where(|ready| {
        not_the_owner(ready);
        ready["merged_members"][0][0]["roles"] = json!([]);
    });
    let mut private = thread_object(PRIVATE);
    private["type"] = 12.into();
    private.as_object_mut().unwrap().remove("member");
    apply(&mut state, "THREAD_CREATE", private);
    load(
        &mut state,
        MentionsLoad::First,
        &[message(400_000_000_000_000_204, PRIVATE)],
    );
    state.note_mentions(&mut Vec::new());
    assert!(listed(&state).is_empty());

    let joined = written(
        &mut state,
        "THREAD_MEMBER_UPDATE",
        json!({
            "id": PRIVATE.to_string(),
            "guild_id": G1.to_string(),
            "user_id": ME.to_string(),
            "flags": 0,
            "join_timestamp": "2026-01-01T00:00:00.000000+00:00",
        }),
    );
    assert!(told(&joined), "{joined:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_204]);

    let left = own_membership(&mut state, PRIVATE, false);
    assert!(told(&left), "Leave Thread's answer: {left:?}");
    assert!(listed(&state).is_empty());

    let back = own_membership(&mut state, PRIVATE, true);
    assert!(told(&back), "Join Thread's answer: {back:?}");
    assert_eq!(listed(&state), [400_000_000_000_000_204]);
}

#[test]
fn a_reaction_already_counted_on_a_live_or_reloaded_mention_isnt_added_twice_by_the_page() {
    let mut state = inbox();
    create(&mut state, message(400_000_000_000_000_105, GENERAL));
    // Same gateway session, filter changes while #general's message window stays closed.
    filter(&mut state, MentionsFilter::new(false, true, None));
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();

    // Mira reacts while the first page loads; Discord's snapshot already includes her reaction.
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "user_id": MIRA.to_string(),
            "channel_id": GENERAL.to_string(),
            "message_id": "400000000000000105",
            "guild_id": G1.to_string(),
            "emoji": {"id": null, "name": "🔥"},
            "type": 0,
        }),
    );
    let mut row = message(400_000_000_000_000_105, GENERAL);
    row["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"}, "count": 1, "me": false, "me_burst": false,
        "burst_count": 0, "count_details": {"normal": 1, "burst": 0},
    }]);
    finish(&mut state, ask, &[row], 1);

    let page = state.mentions();
    let reactions = page.items[0].reactions();
    assert_eq!(reactions.len(), 1);
    assert_eq!(reactions[0].normal, 1);
}

// A row from before READY may have missed reactions while Akari was offline.
#[test]
fn a_row_from_an_earlier_session_doesnt_stand_for_the_page() {
    let mut state = ready_state();
    let mut fire = message(400_000_000_000_000_105, GENERAL);
    fire["reactions"] = json!([{
        "emoji": {"id": null, "name": "🔥"}, "count": 1, "me": false, "me_burst": false,
        "burst_count": 0, "count_details": {"normal": 1, "burst": 0},
    }]);
    load(&mut state, MentionsLoad::First, std::slice::from_ref(&fire));
    apply(&mut state, "READY", ready_value());
    let ask = begin(&mut state, MentionsLoad::First).0.unwrap();
    apply(
        &mut state,
        "MESSAGE_REACTION_ADD",
        json!({
            "user_id": MIRA.to_string(),
            "channel_id": GENERAL.to_string(),
            "message_id": "400000000000000105",
            "guild_id": G1.to_string(),
            "emoji": {"id": null, "name": "🔥"},
            "type": 0,
        }),
    );
    let mut page = fire.clone();
    page["reactions"] = json!([
        {"emoji": {"id": null, "name": "🔥"}, "count": 1, "me": false, "me_burst": false,
         "burst_count": 0, "count_details": {"normal": 1, "burst": 0}},
        {"emoji": {"id": null, "name": "👍"}, "count": 1, "me": false, "me_burst": false,
         "burst_count": 0, "count_details": {"normal": 1, "burst": 0}},
    ]);
    finish(&mut state, ask, &[page], 1);

    let counts: Vec<(Option<String>, u32)> = state.mentions().items[0]
        .reactions()
        .iter()
        .map(|reaction| {
            (
                reaction.emoji.name.as_deref().map(str::to_owned),
                reaction.normal,
            )
        })
        .collect();
    assert_eq!(
        counts,
        [(Some("🔥".to_owned()), 2), (Some("👍".to_owned()), 1)],
        "the offline 👍 the page brings stays"
    );
}

#[test]
fn a_row_only_the_mentions_list_holds_starts_threads_and_fills_replies() {
    let mut state = ready_state();
    let plain_target = message(400_000_000_000_000_101, GENERAL);
    let mut with_thread = message(400_000_000_000_000_103, GENERAL);
    with_thread["flags"] = (1_u64 << 5).into();
    let mut quiet = plain(400_000_000_000_000_104, GENERAL);
    quiet["author"]["id"] = ME.to_string().into();
    quiet["type"] = 19.into();
    quiet["message_reference"] = json!({
        "channel_id": GENERAL.to_string(),
        "message_id": "400000000000000101",
    });
    let first = begin(&mut state, MentionsLoad::First).0.unwrap();
    finish(&mut state, first, &[with_thread, plain_target], 25);

    assert!(
        state.can_start_thread(id(GENERAL), id(400_000_000_000_000_101), 0),
        "a listed mention can start a thread"
    );
    assert!(
        !state.may_start_thread(id(GENERAL), id(400_000_000_000_000_103), 0),
        "a listed mention that already has a thread may not start another"
    );
    assert!(
        state
            .answered(id(GENERAL), id(400_000_000_000_000_101), 0)
            .is_some(),
        "a listed mention answers a reply without holding a preview first"
    );

    // Load a reply whose wire payload omits `referenced_message`: `keep_referenced` fills it from
    // `listed_mention` (`101`), and editing that quiet reply preserves `quiet_reply: true`.
    open(&mut state, true);
    let ask = begin(&mut state, MentionsLoad::More).0.unwrap();
    finish(&mut state, ask, &[quiet], 1);
    assert!(
        target_loaded(&state, GENERAL, 400_000_000_000_000_101),
        "keep_referenced fills a reply target from listed_mention"
    );
    let mut events = Vec::new();
    let wanted = state
        .want_edit(
            id(GENERAL),
            id(400_000_000_000_000_104),
            "edited quietly",
            0,
            &mut events,
        )
        .unwrap();
    let asked = state
        .ask_edit(wanted.channel, wanted.message, &mut events)
        .unwrap();
    assert!(
        asked.quiet_reply,
        "editing a listed quiet reply keeps quiet_reply"
    );
}
