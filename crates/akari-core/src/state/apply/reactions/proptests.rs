use proptest::prelude::*;

use super::*;
use crate::model::{Snowflake, User as WireUser};
use crate::state::User;

#[derive(Debug, Clone)]
enum Op {
    ClickAdd,
    ClickRemove(bool),
    Ask,
    Answer(bool),
    HearAdd(bool),
    HearRemove(bool),
    HearRemoveEmoji,
    HearClear,
    Ready,
    SyncDiscord(bool, bool),
    Project {
        wire_normal: bool,
        wire_burst: bool,
        others_normal: u32,
        others_burst: u32,
    },
    Settle,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::ClickAdd),
        any::<bool>().prop_map(Op::ClickRemove),
        Just(Op::Ask),
        any::<bool>().prop_map(Op::Answer),
        any::<bool>().prop_map(Op::HearAdd),
        any::<bool>().prop_map(Op::HearRemove),
        Just(Op::HearRemoveEmoji),
        Just(Op::HearClear),
        Just(Op::Ready),
        (any::<bool>(), any::<bool>()).prop_map(|(n, b)| Op::SyncDiscord(n, b)),
        (any::<bool>(), any::<bool>(), 0u32..3, 0u32..3).prop_map(
            |(wire_normal, wire_burst, others_normal, others_burst)| Op::Project {
                wire_normal,
                wire_burst,
                others_normal,
                others_burst,
            },
        ),
        Just(Op::Settle),
    ]
}

fn sample_message(reactions: Vec<Reaction>) -> Arc<Message> {
    static AUTHOR: std::sync::OnceLock<Arc<User>> = std::sync::OnceLock::new();
    let author = AUTHOR
        .get_or_init(|| {
            Arc::new(User::from_wire(WireUser {
                id: Snowflake::new(9),
                username: "a".to_owned(),
                discriminator: String::new(),
                global_name: None,
                avatar: None,
                avatar_decoration_data: None,
                primary_guild: None,
                bot: false,
                system: false,
                banner: None,
                accent_color: None,
                public_flags: 0,
            }))
        })
        .clone();
    let mut msg = Message::pending(
        Snowflake::new(10),
        Snowflake::new(1),
        author,
        String::new(),
        0,
    );
    if !reactions.is_empty() {
        msg.reactions = Some(Arc::from(reactions));
    }
    Arc::new(msg)
}

fn assert_invariants(own: &OwnReaction) {
    if let Some(next) = own.next() {
        assert!(own.want.is_some());
        if next.add {
            assert!(!next.burst);
            assert!(!own.discord.any());
        } else {
            assert!(own.discord.has(next.burst));
        }
    }
    if own.want.is_none() {
        assert_eq!(own.shown(), own.discord);
    }
    if let Some(asked) = own.asked {
        assert!(!asked.stale_echo || asked.echoed);
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn own_reaction_state_machine_invariants(
        init_normal in any::<bool>(),
        init_burst in any::<bool>(),
        ops in prop::collection::vec(op_strategy(), 1..60),
    ) {
        let emoji = ReactionEmoji {
            id: None,
            name: Some("👍".into()),
            animated: false,
        };
        let other = ReactionEmoji::unicode("🔥");
        let mut own = OwnReaction {
            channel: ChannelId::new(1),
            message: MessageId::new(10),
            emoji: emoji.clone(),
            want: None,
            discord: Mine {
                normal: init_normal,
                burst: init_burst,
            },
            asked: None,
            owed: VecDeque::new(),
        };
        let mut shown = own.discord;

        for op in ops {
            match op {
                Op::ClickAdd => {
                    let changed = !shown.any();
                    own.click(None, changed, shown);
                    shown = own.shown();
                }
                Op::ClickRemove(burst) => {
                    let changed = shown.has(burst);
                    own.click(Some(burst), changed, shown);
                    shown = own.shown();
                }
                Op::Ask => {
                    if own.asked.is_none()
                        && let Some(ask) = own.next()
                    {
                        own.asked = Some(Asked {
                            ask,
                            echoed: false,
                            stale_echo: false,
                            clicked: false,
                        });
                    }
                }
                Op::Answer(done) => {
                    let _ = own.answered(done, false);
                }
                Op::HearAdd(burst) => {
                    let change = ReactionChange::Add {
                        emoji: emoji.clone(),
                        burst,
                        mine: true,
                        only_once: false,
                    };
                    let heard = own.hear(&change);
                    if heard == OwnHeard::Other {
                        shown.set(burst, true);
                    }
                }
                Op::HearRemove(burst) => {
                    let change = ReactionChange::Remove {
                        emoji: emoji.clone(),
                        burst,
                        mine: true,
                    };
                    let heard = own.hear(&change);
                    if heard == OwnHeard::Other {
                        shown.set(burst, false);
                    }
                }
                Op::HearRemoveEmoji => {
                    let heard = own.hear(&ReactionChange::RemoveEmoji(emoji.clone()));
                    assert_eq!(heard, OwnHeard::Other);
                    assert_eq!(own.discord, Mine::default());
                    if own.want.is_none() {
                        shown = Mine::default();
                    }
                }
                Op::HearClear => {
                    let heard = own.hear(&ReactionChange::RemoveAll);
                    assert_eq!(heard, OwnHeard::Other);
                    if own.want.is_none() {
                        shown = Mine::default();
                    }
                }
                Op::Ready => {
                    own.owed.clear();
                    if let Some(asked) = &mut own.asked
                        && asked.echoed
                    {
                        asked.stale_echo = true;
                    }
                }
                Op::SyncDiscord(normal, burst) => {
                    own.sync_discord(None, Mine { normal, burst });
                }
                Op::Project {
                    wire_normal,
                    wire_burst,
                    others_normal,
                    others_burst,
                } => {
                    let init_normal_count = others_normal + u32::from(wire_normal);
                    let init_burst_count = others_burst + u32::from(wire_burst);
                    let had_entry = init_normal_count > 0 || init_burst_count > 0;
                    let mut initial = Vec::new();
                    if had_entry {
                        initial.push(Reaction {
                            emoji: emoji.clone(),
                            normal: init_normal_count,
                            burst: init_burst_count,
                            me: wire_normal,
                            me_burst: wire_burst,
                        });
                    }
                    initial.push(Reaction {
                        emoji: other.clone(),
                        normal: 1,
                        burst: 0,
                        me: false,
                        me_burst: false,
                    });
                    let mut msg = sample_message(initial);
                    let mut changes = Vec::new();
                    own.push_wish_diff(&msg, &mut changes);
                    OwnReaction::sort_changes(&mut changes);
                    let first_remove = changes
                        .iter()
                        .position(|change| matches!(change, ReactionChange::Remove { .. }));
                    let last_add = changes
                        .iter()
                        .rposition(|change| matches!(change, ReactionChange::Add { .. }));
                    if let (Some(add_idx), Some(rem_idx)) = (last_add, first_remove) {
                        assert!(add_idx < rem_idx);
                    }
                    reactions::react(&mut msg, &changes);

                    let want_shown = own.shown();
                    let expected_normal = others_normal + u32::from(want_shown.normal);
                    let expected_burst = others_burst + u32::from(want_shown.burst);
                    let found = msg
                        .reactions()
                        .iter()
                        .enumerate()
                        .find(|(_, r)| r.emoji.same(&emoji));
                    if expected_normal == 0 && expected_burst == 0 {
                        assert!(found.is_none());
                    } else {
                        let (idx, reaction) = found.expect("projected reaction must exist");
                        assert_eq!(reaction.normal, expected_normal);
                        assert_eq!(reaction.burst, expected_burst);
                        assert_eq!(reaction.me, want_shown.normal);
                        assert_eq!(reaction.me_burst, want_shown.burst);
                        if had_entry {
                            assert_eq!(idx, 0, "existing emoji keeps its row position");
                        }
                    }
                }
                Op::Settle => {
                    if own.asked.is_none() && own.next().is_none() {
                        own.want = None;
                        shown = own.discord;
                    }
                }
            }
            assert_invariants(&own);
        }

        // Draining remaining requests always terminates in at most 2 asks and converges.
        if own.asked.is_some() {
            let _ = own.answered(true, false);
        }
        let mut steps = 0;
        while let Some(ask) = own.next() {
            steps += 1;
            assert!(steps <= 2, "drain exceeded 2 requests: {own:?}");
            own.asked = Some(Asked {
                ask,
                echoed: false,
                stale_echo: false,
                clicked: false,
            });
            let _ = own.answered(true, false);
            assert_invariants(&own);
        }
        own.want = None;
        assert_eq!(own.shown(), own.discord);
    }
}
