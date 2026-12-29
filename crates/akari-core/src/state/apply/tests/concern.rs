use super::*;
use crate::state::apply::concern::{Concern, Counted, Mentions, Muted, Place, Suppress};

const ROLE: u64 = 500_000_000_000_000_002;
const JUN: u64 = 100_000_000_000_000_003;
const BLOCKED: u64 = 100_000_000_000_000_004;
const UNJOINED: u64 = 300_000_000_000_000_021;
const SPAMMER: u64 = 1 << 20;

fn concern(state: &State, message: Value) -> Concern {
    let message: model::Message = serde_json::from_str(&message.to_string()).unwrap();
    let channel = state.channel(message.channel_id).unwrap();
    let now = Timestamp::from_unix_millis(state.now_millis());
    state.concern(&channel, &message, now).unwrap()
}

fn mentions(state: &State, message: Value) -> Mentions {
    concern(state, message).mentions
}

fn dm_plain(id: u64, channel: u64) -> Value {
    let mut message = dm_message(id, channel);
    message["mentions"] = json!([]);
    message
}

fn by(mut message: Value, author: u64, public_flags: u64) -> Value {
    message["author"]["id"] = author.to_string().into();
    message["author"]["public_flags"] = public_flags.into();
    message
}

// A reply to `to`'s message, with the ping when it mentions them.
fn reply_to(to: u64, mentions: &[u64]) -> Value {
    let mut reply = plain(400_000_000_000_000_101, GENERAL);
    reply["type"] = 19.into();
    reply["message_reference"] =
        json!({"message_id": "400000000000000003", "channel_id": GENERAL.to_string()});
    reply["referenced_message"] = by(message(400_000_000_000_000_003, GENERAL), to, 0);
    reply["mentions"] = mentions
        .iter()
        .map(|user| json!({"id": user.to_string(), "username": "someone"}))
        .collect();
    reply
}

fn with_roles(roles: &[u64]) -> Value {
    let mut message = plain(400_000_000_000_000_102, GENERAL);
    message["mention_roles"] = roles.iter().map(u64::to_string).collect();
    message
}

#[test]
fn the_classifier_tells_direct_reply_everyone_and_role_mentions_apart() {
    let state = ready_state();
    let direct = Mentions {
        direct: true,
        ..Mentions::default()
    };

    assert_eq!(
        mentions(&state, reply_to(ME, &[ME])),
        Mentions {
            reply: true,
            ..direct
        }
    );
    assert_eq!(mentions(&state, reply_to(ME, &[])), Mentions::default());
    assert_eq!(mentions(&state, reply_to(MIRA, &[MIRA, ME])), direct);
    let mut starter = reply_to(ME, &[ME]);
    starter["type"] = 21.into();
    assert_eq!(mentions(&state, starter), direct, "a thread's starter");
    assert_eq!(
        mentions(&state, message(400_000_000_000_000_103, GENERAL)),
        direct
    );

    let everyone = Mentions {
        everyone: true,
        ..Mentions::default()
    };
    for content in ["@everyone", "@here"] {
        let mut message = plain(400_000_000_000_000_104, GENERAL);
        message["content"] = content.into();
        message["mention_everyone"] = true.into();
        let concern = concern(&state, message);
        assert_eq!(concern.mentions, everyone, "{content}");
        assert_eq!(
            concern.suppress,
            Suppress {
                everyone: true,
                roles: false
            }
        );
        assert!(!concern.mentions.any(concern.suppress), "{content}");
        assert!(concern.mentions.any(Suppress::default()), "{content}");
    }

    let role = Mentions {
        role: true,
        ..Mentions::default()
    };
    assert_eq!(mentions(&state, with_roles(&[ROLE])), role);
    assert_eq!(
        mentions(&state, with_roles(&[500_000_000_000_000_009])),
        Mentions::default()
    );
    let memberless = ready_where(|ready| ready["merged_members"][0] = json!([]));
    assert_eq!(
        mentions(&memberless, with_roles(&[ROLE])),
        Mentions::default()
    );
}

#[test]
fn suppression_hides_everyone_and_role_mentions_but_never_a_direct_one() {
    let all = Suppress {
        everyone: true,
        roles: true,
    };
    let only = |mentions: Mentions| mentions.any(all);

    assert!(only(Mentions {
        direct: true,
        ..Mentions::default()
    }));
    assert!(!only(Mentions {
        everyone: true,
        role: true,
        ..Mentions::default()
    }));
    assert!(
        Mentions {
            role: true,
            ..Mentions::default()
        }
        .any(Suppress {
            everyone: true,
            roles: false
        })
    );
    assert!(!Mentions::default().any(Suppress::default()));
}

#[test]
fn the_classifier_places_dms_groups_channels_voice_chats_and_threads() {
    let mut state = ready_where(|ready| {
        ready["guilds"][0]["threads"][0]["member"]["flags"] = (1 | 4).into();
    });
    apply(&mut state, "THREAD_CREATE", thread_object(UNJOINED));
    let guild = Snowflake::new(G1);

    assert_eq!(
        concern(&state, dm_plain(400_000_000_000_000_105, DM)).place,
        Place::Dm {
            request: false,
            spam: false
        }
    );
    assert_eq!(
        concern(&state, dm_plain(400_000_000_000_000_106, GROUP)).place,
        Place::GroupDm {
            request: false,
            spam: false
        }
    );
    assert_eq!(
        concern(&state, plain(400_000_000_000_000_107, GENERAL)).place,
        Place::Channel { guild }
    );
    assert_eq!(
        concern(&state, plain(400_000_000_000_000_108, VOICE)).place,
        Place::Voice { guild }
    );
    assert_eq!(
        concern(&state, plain(400_000_000_000_000_109, THREAD)).place,
        Place::Thread {
            guild,
            joined: true,
            own: Some(NotificationLevel::OnlyMentions)
        }
    );
    assert_eq!(
        concern(&state, plain(400_000_000_000_000_110, UNJOINED)).place,
        Place::Thread {
            guild,
            joined: false,
            own: None
        }
    );

    let requests = ready_where(|ready| {
        ready["private_channels"][0]["is_message_request"] = true.into();
        ready["private_channels"][0]["is_spam"] = true.into();
    });
    assert_eq!(
        concern(&requests, dm_plain(400_000_000_000_000_111, DM)).place,
        Place::Dm {
            request: true,
            spam: true
        }
    );
}

#[test]
fn the_classifier_tells_each_mute_apart() {
    let fixture = ready_state();
    // The fixture's channel mute ended; its DM is muted without an end.
    assert_eq!(
        concern(&fixture, plain(400_000_000_000_000_112, GENERAL)).muted,
        Muted::default()
    );
    assert_eq!(
        concern(&fixture, dm_plain(400_000_000_000_000_113, DM)).muted,
        Muted {
            channel: true,
            ..Muted::default()
        }
    );

    let muted = ready_where(|ready| {
        let entry = &mut ready["user_guild_settings"]["entries"][0];
        entry["muted"] = true.into();
        entry["channel_overrides"][0]["muted"] = true.into();
        ready["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
        ready["user_guild_settings"]["entries"][1]["muted"] = true.into();
    });
    assert_eq!(
        concern(&muted, plain(400_000_000_000_000_114, GENERAL)).muted,
        Muted {
            guild: true,
            parent: true,
            ..Muted::default()
        }
    );
    assert_eq!(
        concern(&muted, plain(400_000_000_000_000_115, THREAD)).muted,
        Muted {
            guild: true,
            thread: true,
            grandparent: true,
            ..Muted::default()
        }
    );
    assert_eq!(
        concern(&muted, dm_plain(400_000_000_000_000_116, GROUP)).muted,
        Muted {
            guild: true,
            ..Muted::default()
        }
    );

    let channel = ready_where(|ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["mute_config"] =
            Value::Null;
    });
    assert_eq!(
        concern(&channel, plain(400_000_000_000_000_117, GENERAL)).muted,
        Muted {
            channel: true,
            ..Muted::default()
        }
    );
    assert_eq!(
        concern(&channel, plain(400_000_000_000_000_118, THREAD)).muted,
        Muted {
            parent: true,
            ..Muted::default()
        }
    );
}

#[test]
fn a_threads_level_goes_through_the_category_where_the_gate_level_skips_it() {
    use NotificationLevel::{AllMessages, Nothing, OnlyMentions};
    let levels = |state: &State, channel: u64| {
        let concern = concern(state, plain(400_000_000_000_000_119, channel));
        (concern.level, concern.gate_level)
    };

    let fixture = ready_state();
    assert_eq!(levels(&fixture, GENERAL), (Nothing, Nothing));
    assert_eq!(levels(&fixture, THREAD), (Nothing, Nothing));
    assert_eq!(levels(&fixture, VOICE), (OnlyMentions, OnlyMentions));

    let category = ready_where(|ready| {
        let overrides = &mut ready["user_guild_settings"]["entries"][0]["channel_overrides"];
        overrides[0]["message_notifications"] = 0.into();
        overrides[1]["message_notifications"] = 3.into();
    });
    assert_eq!(levels(&category, GENERAL), (AllMessages, AllMessages));
    assert_eq!(levels(&category, THREAD), (AllMessages, OnlyMentions));

    let entry = ready_where(|ready| {
        ready["user_guild_settings"]["entries"][0]["message_notifications"] = 0.into();
    });
    assert_eq!(levels(&entry, VOICE), (AllMessages, AllMessages));
    let default = ready_where(|ready| {
        ready["user_guild_settings"]["entries"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        ready["guilds"][0]["properties"]["default_message_notifications"] = 0.into();
    });
    assert_eq!(levels(&default, VOICE), (AllMessages, AllMessages));
}

#[test]
fn the_classifier_knows_ignored_and_spamming_authors_and_hidden_channels() {
    let state = ready_where(|ready| {
        ready["guilds"][0]["properties"]["owner_id"] = MIRA.to_string().into();
        ready["merged_members"][0][0]["roles"] = json!([]);
        ready["guilds"][0]["channels"][1]["permission_overwrites"] =
            json!([{"id": G1.to_string(), "type": 0, "allow": "0", "deny": "1024"}]);
    });
    let from = |author: u64, public_flags: u64| {
        concern(
            &state,
            by(plain(400_000_000_000_000_120, VOICE), author, public_flags),
        )
    };

    assert!(!from(MIRA, 64).ignored_author);
    assert!(from(JUN, 0).ignored_author, "ignored");
    assert!(from(BLOCKED, 0).ignored_author, "blocked");
    assert!(!from(MIRA, 64).likely_spammer);
    assert!(from(MIRA, 64 | SPAMMER).likely_spammer);

    assert!(from(MIRA, 64).visible);
    assert!(!concern(&state, plain(400_000_000_000_000_121, GENERAL)).visible);
    assert!(concern(&state, dm_plain(400_000_000_000_000_122, DM)).visible);
    assert!(!concern(&state, dm_plain(400_000_000_000_000_123, GROUP)).removal);
    let mut removal = dm_plain(400_000_000_000_000_124, GROUP);
    removal["type"] = 2.into();
    assert!(concern(&state, removal).removal);
}

// Community servers with "Channels & Roles": the user's picks are channels and categories.
fn opt_in(edit: impl FnOnce(&mut Value)) -> State {
    ready_where(|ready| {
        let entry = &mut ready["user_guild_settings"]["entries"][0];
        entry["flags"] = (4096 | 1 << 14).into();
        entry["channel_overrides"][1]["message_notifications"] = 0.into();
        edit(ready);
    })
}

#[test]
fn an_unpicked_channel_lets_no_message_through() {
    let gates = |state: &State, channel: u64| {
        let concern = concern(state, plain(400_000_000_000_000_125, channel));
        (
            concern.unpicked,
            concern.allows_no_messages(),
            concern.allows_all_messages(),
        )
    };

    let unpicked = opt_in(|_| {});
    assert_eq!(gates(&unpicked, GENERAL), (true, true, false));
    let picked = opt_in(|ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["flags"] =
            (1024 | 1 << 12).into();
    });
    assert_eq!(gates(&picked, GENERAL), (false, false, true));
    let category = opt_in(|ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][0]["flags"] =
            (1 << 12).into();
    });
    assert_eq!(gates(&category, GENERAL), (false, false, true));
    assert_eq!(
        gates(&category, THREAD),
        (true, true, false),
        "only the thread and its channel count"
    );
    let not_community = opt_in(|ready| {
        ready["guilds"][0]["properties"]["features"] = json!(["NEWS"]);
    });
    assert_eq!(
        gates(&not_community, GENERAL),
        (true, true, false),
        "the setting alone, as in module 543465"
    );
    assert_eq!(
        gates(&ready_state(), DM),
        (false, true, false),
        "the fixture's DM is muted"
    );
}

#[test]
fn mutes_and_the_gate_level_decide_whether_all_or_no_messages_may_notify() {
    let all = |edit: fn(&mut Value)| {
        ready_where(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
                0.into();
            edit(ready);
        })
    };
    let gates = |state: &State, channel: u64| {
        let concern = concern(state, plain(400_000_000_000_000_126, channel));
        (concern.allows_no_messages(), concern.allows_all_messages())
    };

    assert_eq!(gates(&all(|_| {}), GENERAL), (false, true));
    assert_eq!(gates(&ready_state(), GENERAL), (true, false), "nothing");
    assert_eq!(gates(&ready_state(), VOICE), (false, false), "mentions");
    for (mute, edit) in [
        (
            "guild",
            (|ready: &mut Value| {
                ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
            }) as fn(&mut Value),
        ),
        ("category", |ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][0]["muted"] =
                true.into();
        }),
        ("channel", |ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["mute_config"] =
                Value::Null;
        }),
    ] {
        assert_eq!(gates(&all(edit), GENERAL), (true, false), "{mute}");
    }
    let thread_muted = all(|ready| {
        ready["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
    });
    assert_eq!(
        gates(&thread_muted, THREAD),
        (false, true),
        "the rule reads the thread's own mute"
    );
}

#[test]
fn a_user_with_discords_spammer_flag_is_a_likely_spammer() {
    let user = |public_flags: u64| {
        let wire =
            json!({"id": MIRA.to_string(), "username": "mira", "public_flags": public_flags});
        User::from_wire(serde_json::from_str(&wire.to_string()).unwrap())
    };

    assert!(user(64 | SPAMMER).likely_spammer());
    assert!(!user(64).likely_spammer());
}

#[test]
fn a_silent_message_keeps_its_flag_and_still_counts() {
    let mut state = viewing(GENERAL);
    let mut silent = message(400_000_000_000_000_127, GENERAL);
    silent["flags"] = 4096.into();

    apply(&mut state, "MESSAGE_CREATE", silent);

    let stored = state
        .message(
            Snowflake::new(GENERAL),
            Snowflake::new(400_000_000_000_000_127),
        )
        .unwrap();
    assert_ne!(stored.flags & Message::SUPPRESS_NOTIFICATIONS, 0);
    assert_eq!(
        read_state(&state, GENERAL),
        Some((Some(400_000_000_000_000_002), 3))
    );
}

#[test]
fn every_message_counts_only_where_all_messages_notify_unmuted_outside_voice_chats() {
    let counts = |edit: fn(&mut Value), channel: u64| {
        let state = ready_where(|ready| {
            let entry = &mut ready["user_guild_settings"]["entries"][0];
            entry["message_notifications"] = 0.into();
            entry["channel_overrides"][1]["message_notifications"] = 0.into();
            edit(ready);
        });
        concern(&state, plain(400_000_000_000_000_128, channel)).counts(true)
            == Some(Counted::EveryMessage)
    };

    assert!(counts(|_| {}, GENERAL));
    assert!(!counts(|_| {}, VOICE), "a voice chat");
    assert!(
        !counts(
            |ready| {
                ready["user_guild_settings"]["entries"][0]["muted"] = true.into();
            },
            GENERAL
        ),
        "a muted guild"
    );
    assert!(
        !counts(
            |ready| {
                ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["mute_config"] =
                    Value::Null;
            },
            GENERAL
        ),
        "a muted channel"
    );
    assert!(
        !counts(
            |ready| {
                ready["guilds"][0]["threads"][0]["member"]["muted"] = true.into();
            },
            THREAD
        ),
        "a muted thread"
    );
    assert!(
        counts(
            |ready| {
                ready["user_guild_settings"]["entries"][0]["channel_overrides"][0]["muted"] =
                    true.into();
            },
            GENERAL
        ),
        "a muted category"
    );
}

#[test]
fn everyone_in_a_muted_group_dm_counts_unless_suppressed() {
    let mut everyone = dm_message(400_000_000_000_000_129, GROUP);
    everyone["mentions"] = json!([]);
    everyone["mention_everyone"] = true.into();

    let allowed = ready_where(|ready| {
        ready["user_guild_settings"]["entries"][1]["channel_overrides"]
            .as_array_mut()
            .unwrap()
            .push(json!({"channel_id": GROUP.to_string(), "muted": true}));
    });
    assert_eq!(
        concern(&allowed, everyone.clone()).counts(false),
        Some(Counted::Mention)
    );

    let suppressed = ready_where(|ready| {
        ready["user_guild_settings"]["entries"][1]["suppress_everyone"] = true.into();
        ready["user_guild_settings"]["entries"][1]["channel_overrides"]
            .as_array_mut()
            .unwrap()
            .push(json!({"channel_id": GROUP.to_string(), "muted": true}));
    });
    assert_eq!(concern(&suppressed, everyone).counts(false), None);
}

#[test]
fn every_message_in_a_thread_follows_its_own_level_and_its_parents_mutes() {
    let counts = |edit: fn(&mut Value)| {
        let state = ready_where(|ready| {
            let entry = &mut ready["user_guild_settings"]["entries"][0];
            entry["message_notifications"] = 0.into();
            entry["channel_overrides"][1]["message_notifications"] = 0.into();
            ready["guilds"][0]["threads"][0]["member"]["flags"] = 1.into();
            edit(ready);
        });
        concern(&state, plain(400_000_000_000_000_130, THREAD)).counts(true)
            == Some(Counted::EveryMessage)
    };

    assert!(counts(|_| {}), "inherits parent's all messages");
    assert!(
        !counts(|ready| {
            ready["guilds"][0]["threads"][0]["member"]["flags"] = (1 | 4).into();
        }),
        "own ONLY_MENTIONS beats parent's all messages"
    );
    assert!(
        counts(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
                1.into();
            ready["guilds"][0]["threads"][0]["member"]["flags"] = (1 | 2).into();
        }),
        "own ALL_MESSAGES beats parent's only mentions"
    );
    assert!(
        !counts(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["mute_config"] =
                Value::Null;
        }),
        "inheriting stops under a muted parent channel"
    );
    assert!(
        !counts(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][0]["muted"] =
                true.into();
        }),
        "inheriting stops under a muted category"
    );
    assert!(
        !counts(|ready| {
            ready["guilds"][0]["threads"][0]["parent_id"] = "300000000000000099".into();
        }),
        "a thread without its channel in the store: no permissions, so nothing counts"
    );
}
