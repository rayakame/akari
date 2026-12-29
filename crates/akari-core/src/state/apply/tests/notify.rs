use super::status::{proto, quiet_field, status_field};
use super::*;
use crate::gateway::PresenceStatus;
use crate::model::iso;
use crate::state::{NotificationBody, NotificationKind};

// IDs from 2026-12, past every read position and thread start in the fixture.
pub(super) const NEW: u64 = 1_580_000_000_000_000_000;
const UNJOINED: u64 = 300_000_000_000_000_021;
const ORPHAN: u64 = 300_000_000_000_000_022;
const JUN: u64 = 100_000_000_000_000_003;
const BLOCKED: u64 = 100_000_000_000_000_004;
const SPAMMER: u64 = 1 << 20;

type Edit = fn(&mut Value);

pub(super) fn overrides(ready: &mut Value) -> &mut Value {
    &mut ready["user_guild_settings"]["entries"][0]["channel_overrides"]
}

// #general inherits its guild's "only mentions" (its timed mute ended), the DM isn't muted and
// the joined thread notifies every message.
pub(super) fn notifying(edit: impl FnOnce(&mut Value)) -> State {
    ready_where(|ready| {
        overrides(ready)[1]["message_notifications"] = 3.into();
        ready["user_guild_settings"]["entries"][1]["channel_overrides"][0]["muted"] = false.into();
        ready["guilds"][0]["threads"][0]["member"]["flags"] = (1 | 2).into();
        edit(ready);
    })
}

pub(super) fn added(channel: u64, message: u64) -> String {
    format!("NotificationAdded({channel}, {message})")
}

pub(super) fn cleared(channel: u64) -> String {
    format!("NotificationsCleared({channel})")
}

// The notification events a dispatch made.
pub(super) fn notified(state: &mut State, name: &str, data: Value) -> Vec<String> {
    apply(state, name, data)
        .into_iter()
        .filter(|event| event.starts_with("Notification"))
        .collect()
}

fn create(state: &mut State, message: Value) -> Vec<String> {
    notified(state, "MESSAGE_CREATE", message)
}

fn id_of(value: &Value) -> u64 {
    value.as_str().unwrap().parse().unwrap()
}

// Whether the message made its notification.
pub(super) fn notifies(state: &mut State, message: Value) -> bool {
    let wanted = added(id_of(&message["channel_id"]), id_of(&message["id"]));
    create(state, message).contains(&wanted)
}

// Mira's message mentioning the user, the `n`th new one.
pub(super) fn mention(n: u64, channel: u64) -> Value {
    if [DM, GROUP].contains(&channel) {
        dm_message(NEW + n, channel)
    } else {
        message(NEW + n, channel)
    }
}

// Mira's message mentioning nobody.
pub(super) fn chat(n: u64, channel: u64) -> Value {
    let mut message = mention(n, channel);
    message["mentions"] = json!([]);
    message
}

// READY's read state for the channel, at `message`.
pub(super) fn read_to(ready: &mut Value, channel: u64, message: u64) {
    let entries = ready["read_state"]["entries"].as_array_mut().unwrap();
    let id = channel.to_string();
    match entries.iter_mut().find(|entry| entry["id"] == id.as_str()) {
        Some(entry) => entry["last_message_id"] = message.to_string().into(),
        None => entries.push(json!({"id": id, "last_message_id": message.to_string()})),
    }
}

pub(super) fn kept(state: &State, channel: u64) -> Vec<u64> {
    state
        .notification_ids(Snowflake::new(channel))
        .iter()
        .map(|id| id.get())
        .collect()
}

fn mentions(state: &State, channel: u64) -> u32 {
    read_state(state, channel).map_or(0, |(_, count)| count)
}

fn isolated(text: &str) -> String {
    format!("\u{2068}{text}\u{2069}")
}

#[test]
fn a_fresh_mention_in_a_channel_nobody_views_notifies_once() {
    let mut state = notifying(|_| {});
    let id = NEW + 1;

    let first = create(&mut state, mention(1, GENERAL));
    let again = create(&mut state, mention(1, GENERAL));

    assert_eq!(first, [added(GENERAL, id)]);
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(kept(&state, GENERAL), [id]);
    let record = state
        .notification(Snowflake::new(GENERAL), Snowflake::new(id))
        .unwrap();
    assert_eq!(
        (record.channel_id.get(), record.message_id.get()),
        (GENERAL, id)
    );
    assert_eq!(record.guild_id, Some(Snowflake::new(G1)));
    assert_eq!(record.kind, NotificationKind::Message);
    assert_eq!(
        &*record.title,
        format!(
            "{} ({}, {})",
            isolated("Mira"),
            isolated("#general"),
            isolated("Text Channels")
        )
    );
    assert_eq!(record.body, NotificationBody::Content);
    assert_eq!(record.author.id.get(), MIRA);
    assert!(Arc::ptr_eq(&record.author, &record.message.author));
    assert_eq!(
        (record.message.id.get(), &*record.message.content),
        (id, "hi")
    );
}

#[test]
fn own_and_silent_messages_never_notify_but_silent_ones_still_count() {
    let mut state = notifying(|_| {});
    let mut silent = mention(1, GENERAL);
    silent["flags"] = 4096.into();
    let mut own = mention(2, GENERAL);
    own["author"]["id"] = ME.to_string().into();

    assert!(create(&mut state, silent).is_empty());
    assert_eq!(mentions(&state, GENERAL), 3, "the silent mention counts");
    assert!(create(&mut state, own).is_empty(), "the user's own");
    assert!(
        notifies(&mut state, mention(3, GENERAL)),
        "the next one does"
    );
}

#[test]
fn the_users_own_poll_result_is_judged_as_anyone_elses() {
    let mut state = notifying(|_| {});
    let mine = |n: u64, kind: u8| {
        let mut message = chat(n, GROUP);
        message["author"]["id"] = ME.to_string().into();
        message["type"] = kind.into();
        message
    };

    assert!(!notifies(&mut state, mine(1, 0)), "the user's own message");
    assert!(
        notifies(&mut state, mine(2, 46)),
        "the result of the user's poll"
    );
}

#[test]
fn mutes_beat_mentions() {
    let cases: [(&str, u64, Edit); 5] = [
        ("guild", GENERAL, |ready| {
            ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
        }),
        ("category", GENERAL, |ready| {
            overrides(ready)[0]["muted"] = true.into();
        }),
        ("channel", GENERAL, |ready| {
            overrides(ready)[1]["mute_config"] = Value::Null;
        }),
        ("DM", DM, |ready| {
            ready["user_guild_settings"]["entries"][1]["channel_overrides"][0]["muted"] =
                true.into();
        }),
        ("thread", THREAD, |ready| {
            ready["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
        }),
    ];

    for (mute, channel, edit) in cases {
        let unmuted = notifies(&mut notifying(|_| {}), mention(1, channel));
        assert!(unmuted, "{mute} unmuted");
        let mut muted = notifying(edit);
        let before = mentions(&muted, channel);
        assert!(!notifies(&mut muted, mention(1, channel)), "{mute}");
        assert_eq!(mentions(&muted, channel), before + 1, "{mute}: the badge");
    }
}

#[test]
fn a_timed_mute_that_ended_lets_mentions_notify() {
    let ending = |offset: i64| {
        notifying(move |ready| {
            overrides(ready)[1]["mute_config"]["end_time"] = iso(wall_millis() + offset).into();
        })
    };

    assert!(notifies(&mut ending(-60_000), mention(1, GENERAL)), "ended");
    assert!(
        !notifies(&mut ending(60_000), mention(1, GENERAL)),
        "ends later"
    );
}

#[test]
fn levels_resolve_from_the_channel_its_category_the_guild_and_its_default() {
    let levels: [(&str, Edit, bool, bool); 7] = [
        ("the guild's only mentions", |_| {}, false, true),
        (
            "the channel's all",
            |ready| overrides(ready)[1]["message_notifications"] = 0.into(),
            true,
            true,
        ),
        (
            "the channel's nothing",
            |ready| overrides(ready)[1]["message_notifications"] = 2.into(),
            false,
            false,
        ),
        (
            "the category's all",
            |ready| overrides(ready)[0]["message_notifications"] = 0.into(),
            true,
            true,
        ),
        (
            "the category's nothing",
            |ready| overrides(ready)[0]["message_notifications"] = 2.into(),
            false,
            false,
        ),
        (
            "the guild's all",
            |ready| ready["user_guild_settings"]["entries"][0]["message_notifications"] = 0.into(),
            true,
            true,
        ),
        (
            "the guild's default",
            |ready| {
                ready["user_guild_settings"]["entries"][0]["message_notifications"] = 3.into();
                ready["guilds"][0]["properties"]["default_message_notifications"] = 0.into();
            },
            true,
            true,
        ),
    ];

    for (level, edit, every, mentioned) in levels {
        let mut state = notifying(edit);
        assert_eq!(notifies(&mut state, chat(1, GENERAL)), every, "{level}");
        assert_eq!(
            notifies(&mut state, mention(2, GENERAL)),
            mentioned,
            "{level}: a mention"
        );
    }
}

fn with_thread_flags(flags: u64, edit: Edit) -> State {
    notifying(move |ready| {
        ready["guilds"][0]["threads"][0]["member"]["flags"] = flags.into();
        edit(ready);
    })
}

#[test]
fn only_joined_threads_notify_by_their_own_flags_else_the_parents_level() {
    let mut unjoined = notifying(|_| {});
    apply(&mut unjoined, "THREAD_CREATE", thread_object(UNJOINED));
    assert!(!notifies(&mut unjoined, mention(1, UNJOINED)), "not joined");
    assert_eq!(mentions(&unjoined, UNJOINED), 1, "the badge counts it");

    let mut all = with_thread_flags(1 | 2, |_| {});
    assert!(notifies(&mut all, chat(1, THREAD)), "all messages");
    let mut only = with_thread_flags(1 | 4, |_| {});
    assert!(!notifies(&mut only, chat(1, THREAD)), "only mentions");
    assert!(notifies(&mut only, mention(2, THREAD)), "only mentions");
    let mut nothing = with_thread_flags(1 | 8, |_| {});
    assert!(!notifies(&mut nothing, mention(1, THREAD)), "nothing");

    let mut inherits = with_thread_flags(1, |_| {});
    assert!(
        !notifies(&mut inherits, chat(1, THREAD)),
        "the parent's level"
    );
    assert!(
        notifies(&mut inherits, mention(2, THREAD)),
        "the parent's level"
    );
    let mut parent_all = with_thread_flags(1, |ready| {
        overrides(ready)[1]["message_notifications"] = 0.into();
    });
    assert!(
        notifies(&mut parent_all, chat(1, THREAD)),
        "the parent's all"
    );

    // Module 607508: without its parent a thread of no level of its own inherits nothing.
    let mut orphaned = notifying(|ready| {
        ready["user_guild_settings"]["entries"][0]["message_notifications"] = 0.into();
    });
    let mut orphan = thread_create_value();
    orphan["id"] = ORPHAN.to_string().into();
    orphan["parent_id"] = "300000000000000099".into();
    orphan["member"]["flags"] = 1.into();
    orphan.as_object_mut().unwrap().remove("newly_created");
    apply(&mut orphaned, "THREAD_CREATE", orphan);
    assert!(!notifies(&mut orphaned, mention(1, ORPHAN)), "no parent");
}

#[test]
fn inside_a_thread_the_guilds_suppress_settings_dont_apply() {
    let everyone = |n: u64, channel: u64| {
        let mut message = chat(n, channel);
        message["content"] = "@everyone".into();
        message["mention_everyone"] = true.into();
        message
    };
    let mut state = with_thread_flags(1 | 4, |_| {});

    assert!(notifies(&mut state, everyone(1, THREAD)), "the thread");
    assert!(!notifies(&mut state, everyone(2, GENERAL)), "its channel");
}

#[test]
fn a_muted_parent_or_guild_silences_a_thread_whatever_its_flags() {
    let muted_channel: Edit = |ready| {
        overrides(ready)[1]["mute_config"] = Value::Null;
    };
    let muted_guild: Edit = |ready| {
        ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
    };
    let muted_category: Edit = |ready| {
        overrides(ready)[0]["muted"] = true.into();
    };
    let quiet_category: Edit = |ready| {
        overrides(ready)[0]["message_notifications"] = 2.into();
    };
    let thread_notifies =
        |flags: u64, edit: Edit| notifies(&mut with_thread_flags(flags, edit), chat(1, THREAD));

    assert!(!thread_notifies(1 | 2, muted_channel), "a muted channel");
    assert!(!thread_notifies(1 | 2, muted_guild), "a muted guild");
    let mut inherited = with_thread_flags(1, muted_category);
    assert!(
        !notifies(&mut inherited, mention(1, THREAD)),
        "a muted category"
    );
    // As the official client's code reads, not seen live: only a thread's inheritance sees the
    // category, which K skips.
    assert!(thread_notifies(1 | 2, muted_category), "its own level");
    assert!(
        thread_notifies(1 | 2, quiet_category),
        "a category at nothing"
    );
}

#[test]
fn every_dm_message_notifies_unless_the_dm_is_muted() {
    let mut state = notifying(|_| {});
    let mut removal = chat(2, GROUP);
    removal["type"] = 2.into();

    assert!(notifies(&mut state, chat(1, DM)), "a DM");
    assert!(notifies(&mut state, chat(1, GROUP)), "a group");
    assert!(!notifies(&mut state, removal), "someone left the group");
    assert!(
        !notifies(&mut ready_state(), mention(1, DM)),
        "the fixture's DM is muted"
    );
}

#[test]
fn message_requests_and_spam_dms_never_notify() {
    for flag in ["is_message_request", "is_spam"] {
        let mut state = notifying(|ready| ready["private_channels"][0][flag] = true.into());
        assert!(!notifies(&mut state, mention(1, DM)), "{flag}");
        let mut state = notifying(|ready| ready["private_channels"][1][flag] = true.into());
        assert!(!notifies(&mut state, mention(1, GROUP)), "a group's {flag}");
    }
}

#[test]
fn blocked_ignored_and_likely_spammer_authors_never_notify() {
    let mut state = notifying(|_| {});
    let from = |n: u64, author: u64, public_flags: u64| {
        let mut message = chat(n, GROUP);
        message["author"]["id"] = author.to_string().into();
        message["author"]["public_flags"] = public_flags.into();
        message
    };

    assert!(!notifies(&mut state, from(1, JUN, 0)), "ignored");
    assert!(!notifies(&mut state, from(2, BLOCKED, 0)), "blocked");
    assert!(
        !notifies(&mut state, from(3, MIRA, 64 | SPAMMER)),
        "a spammer"
    );
    assert!(notifies(&mut state, from(4, MIRA, 64)));

    // An app's answer to a command, by the user who ran it (module 994500).
    let ran_by = |n: u64, user: u64| {
        let mut message = from(n, MIRA, 0);
        message["type"] = 20.into();
        message["interaction_metadata"] = json!({
            "id": "900000000000000001",
            "type": 2,
            "user": {"id": user.to_string(), "username": "someone", "avatar": null},
        });
        message
    };
    let counted = mentions(&state, GROUP);
    assert!(
        !notifies(&mut state, ran_by(5, JUN)),
        "run by an ignored user"
    );
    assert!(
        !notifies(&mut state, ran_by(6, BLOCKED)),
        "run by a blocked user"
    );
    assert_eq!(mentions(&state, GROUP), counted, "nor do they count");
    assert!(notifies(&mut state, ran_by(7, MIRA)));
}

#[test]
fn an_age_gated_channel_notifies_only_after_the_agreement() {
    let mut state = notifying(|ready| ready["guilds"][0]["channels"][1]["nsfw"] = true.into());

    assert!(!notifies(&mut state, mention(1, GENERAL)));
    state.agree_to_age_restricted(Snowflake::new(G1), &mut Vec::new());
    assert!(notifies(&mut state, mention(2, GENERAL)));
}

#[test]
fn dnd_and_quiet_mode_silence_every_notification() {
    let with = |fields: Vec<Vec<u8>>| {
        notifying(move |ready| ready["user_settings_proto"] = proto(&fields).into())
    };
    let a_minute_ago = u64::try_from(wall_millis() - 60_000).unwrap();
    let mut chosen = notifying(|_| {});
    chosen.choose_status(PresenceStatus::DoNotDisturb);

    assert!(notifies(&mut with(vec![]), chat(1, GROUP)), "online");
    assert!(
        !notifies(&mut with(vec![status_field("dnd", 0)]), chat(1, GROUP)),
        "do not disturb"
    );
    assert!(
        !notifies(&mut with(vec![quiet_field(true, 0)]), chat(1, GROUP)),
        "quiet mode"
    );
    assert!(
        notifies(
            &mut with(vec![status_field("dnd", a_minute_ago)]),
            chat(1, GROUP)
        ),
        "an expired status"
    );
    assert!(!notifies(&mut chosen, chat(1, GROUP)), "chosen here");
}

#[test]
fn voice_channel_text_notifies_only_on_a_mention() {
    let mut state = notifying(|ready| {
        ready["user_guild_settings"]["entries"][0]["message_notifications"] = 0.into();
    });

    assert!(!notifies(&mut state, chat(1, VOICE)), "for those connected");
    assert!(notifies(&mut state, mention(2, VOICE)));
    assert!(notifies(&mut state, chat(1, GENERAL)), "a text channel");
}

#[test]
fn the_open_channel_and_the_thread_beside_it_notify_only_while_the_window_is_unfocused() {
    let mut state = notifying(|_| {});
    let open = [Snowflake::new(GENERAL), Snowflake::new(THREAD)];
    state.set_open(&open, &mut Vec::new());

    assert!(
        !notifies(&mut state, mention(1, GENERAL)),
        "the open channel"
    );
    assert!(
        !notifies(&mut state, chat(1, THREAD)),
        "the thread beside it"
    );
    assert!(notifies(&mut state, mention(1, VOICE)), "another channel");

    state.set_focused(false, &mut Vec::new());
    assert!(notifies(&mut state, mention(2, GENERAL)));
    assert!(notifies(&mut state, chat(2, THREAD)));
}

#[test]
fn a_thread_starter_message_is_judged_and_titled_by_its_parent() {
    let starter = |n: u64, channel: u64| {
        let mut message = mention(n, channel);
        message["type"] = 21.into();
        message["content"] = "".into();
        message
    };
    let mut state = with_thread_flags(1 | 8, |_| {});
    let mut orphan = thread_create_value();
    orphan["id"] = ORPHAN.to_string().into();
    orphan["parent_id"] = "300000000000000099".into();
    orphan["member"]["flags"] = (1 | 2).into();
    orphan.as_object_mut().unwrap().remove("newly_created");
    apply(&mut state, "THREAD_CREATE", orphan);

    assert!(
        notifies(&mut state, starter(1, THREAD)),
        "its channel's mention"
    );
    let record = state
        .notification(Snowflake::new(THREAD), Snowflake::new(NEW + 1))
        .unwrap();
    assert_eq!(
        &*record.title,
        format!(
            "{} ({}, {})",
            isolated("Mira"),
            isolated("#general"),
            isolated("Text Channels")
        )
    );
    assert!(!notifies(&mut state, starter(1, ORPHAN)), "no parent");
    assert!(notifies(&mut state, chat(2, ORPHAN)), "the orphan itself");
    state.set_open(&[Snowflake::new(GENERAL)], &mut Vec::new());
    assert!(
        !notifies(&mut state, starter(2, THREAD)),
        "its channel is open"
    );
}

#[test]
fn opt_in_servers_notify_only_in_picked_channels() {
    let opt_in = |flags: u64| {
        notifying(move |ready| {
            ready["user_guild_settings"]["entries"][0]["flags"] = (4096 | 1 << 14).into();
            overrides(ready)[1]["message_notifications"] = 0.into();
            overrides(ready)[1]["flags"] = flags.into();
        })
    };

    assert!(!notifies(&mut opt_in(0), mention(1, GENERAL)), "not picked");
    assert!(notifies(&mut opt_in(1 << 12), chat(1, GENERAL)), "picked");
}

// The client's notification rule asks the user's setting alone, where its unread rule also needs
// the COMMUNITY feature (modules 543465 and 395504).
#[test]
fn a_server_that_left_community_still_notifies_only_in_picked_channels() {
    let opt_in = |flags: u64| {
        notifying(move |ready| {
            ready["guilds"][0]["properties"]["features"] = json!([]);
            ready["user_guild_settings"]["entries"][0]["flags"] = (4096 | 1 << 14).into();
            overrides(ready)[1]["message_notifications"] = 0.into();
            overrides(ready)[1]["flags"] = flags.into();
        })
    };

    let mut unpicked = opt_in(0);
    let before = mentions(&unpicked, GENERAL);
    assert!(
        !notifies(&mut unpicked, mention(1, GENERAL)),
        "not picked, mentioned"
    );
    assert_eq!(mentions(&unpicked, GENERAL), before + 1, "the badge");
    assert!(
        !notifies(&mut unpicked, chat(2, GENERAL)),
        "not picked, plain"
    );
    assert!(notifies(&mut opt_in(1 << 12), chat(1, GENERAL)), "picked");
}

#[test]
fn a_changelog_message_never_notifies() {
    let mut state = notifying(|_| {});
    let mut changelog = chat(1, GROUP);
    changelog["type"] = 47.into();

    assert!(!notifies(&mut state, changelog));
    assert!(notifies(&mut state, chat(2, GROUP)));
}

#[test]
fn history_pages_and_the_cache_never_notify() {
    let mut state = notifying(|_| {});
    state.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    let page = load_page(
        &mut state,
        GENERAL,
        LoadKind::Latest,
        &[NEW + 1, NEW + 2],
        true,
    );
    let (_, mut windows) = state.cache_parts(50);
    let cached = windows.remove(0).1;

    let mut restored = notifying(|_| {});
    restored.view_channel(Snowflake::new(GENERAL), &mut Vec::new());
    let mut events = Vec::new();
    let ticket = restored
        .begin_load(Snowflake::new(GENERAL), LoadKind::Latest, 1, &mut events)
        .unwrap();
    let cached = crate::state::CachedMessages {
        messages: cached.messages,
        targets: cached.targets,
    };
    restored.fill_from_cache(ticket, cached, &mut events);

    assert_eq!(message_ids(&state, GENERAL), Some(vec![NEW + 1, NEW + 2]));
    assert!(!page.iter().any(|event| event.starts_with("Notification")));
    assert!(
        events
            .iter()
            .all(|event| !describe(event).starts_with("Notification"))
    );
    assert_eq!(
        restored
            .messages(Snowflake::new(GENERAL))
            .unwrap()
            .messages
            .len(),
        2
    );
    assert!(kept(&state, GENERAL).is_empty() && kept(&restored, GENERAL).is_empty());
}
