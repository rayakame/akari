use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use proptest::prelude::*;

use super::*;
use crate::model::{ChannelId, MessageId, Snowflake, UserId};

const CH: u64 = 1;
const OTHER: u64 = 999;
const LIMIT: usize = 5;

fn ch(id: u64) -> ChannelId {
    Snowflake::new(id)
}

fn cross_for(id: u64) -> Option<u64> {
    id.is_multiple_of(3).then_some(100 + (id % 5))
}

const BASE_MILLIS: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00+00:00

fn edit_ts(sec: u8) -> Timestamp {
    Timestamp::from_unix_millis(BASE_MILLIS + i64::from(sec) * 1_000)
}

fn wire_author() -> model::User {
    model::User {
        id: UserId::new(10),
        username: "alice".to_owned(),
        discriminator: "0".to_owned(),
        global_name: None,
        avatar: None,
        avatar_decoration_data: None,
        primary_guild: None,
        bot: false,
        system: false,
        banner: None,
        accent_color: None,
        public_flags: 0,
    }
}

fn alice() -> Arc<User> {
    static ALICE: std::sync::OnceLock<Arc<User>> = std::sync::OnceLock::new();
    ALICE
        .get_or_init(|| Arc::new(User::from_wire(wire_author())))
        .clone()
}

fn base_wire_msg(channel_id: ChannelId, id: u64, content: String) -> model::Message {
    model::Message {
        id: MessageId::new(id),
        channel_id,
        guild_id: None,
        author: wire_author(),
        member: None,
        content,
        timestamp: Timestamp::from_unix_millis(BASE_MILLIS),
        edited_timestamp: None,
        tts: false,
        mention_everyone: false,
        mentions: Vec::new(),
        mention_roles: Vec::new(),
        attachments: Vec::new(),
        embeds: Vec::new(),
        reactions: Vec::new(),
        sticker_items: Vec::new(),
        pinned: false,
        webhook_id: None,
        kind: MessageType::Default,
        flags: 0,
        message_reference: None,
        referenced_message: None,
        nonce: None,
        call: None,
        role_subscription_data: None,
        purchase_notification: None,
        actor: None,
        application: None,
        thread: None,
        poll: None,
        interaction_metadata: None,
    }
}

fn wire_msg_with_nonce(id: u64, edited_sec: Option<u8>, nonce: Option<u64>) -> model::Message {
    let cross_target = cross_for(id);
    let content = match edited_sec {
        Some(sec) => format!("m{id}-e{sec}"),
        None => format!("m{id}"),
    };
    let mut msg = base_wire_msg(ch(CH), id, content);
    if cross_target.is_some() {
        msg.kind = MessageType::Reply;
    }
    if let Some(nonce) = nonce {
        msg.nonce = Some(model::Nonce::Text(nonce.to_string()));
    }
    msg.edited_timestamp = edited_sec.map(edit_ts);
    if let Some(target_id) = cross_target {
        msg.message_reference = Some(model::MessageReference {
            kind: model::MessageReferenceType::Default,
            message_id: Some(MessageId::new(target_id)),
            channel_id: Some(ch(OTHER)),
            guild_id: None,
        });
        msg.referenced_message = Some(Some(Box::new(base_wire_msg(
            ch(OTHER),
            target_id,
            format!("t{target_id}"),
        ))));
    }
    msg
}

fn wire_msg(id: u64, edited_sec: Option<u8>) -> model::Message {
    wire_msg_with_nonce(id, edited_sec, None)
}

fn pending_msg(nonce: u64) -> Arc<Message> {
    Arc::new(Message::pending(
        MessageId::new(nonce),
        ch(CH),
        alice(),
        format!("p{nonce}"),
        0,
    ))
}

fn wire_update(id: u64, edited_sec: Option<u8>) -> MessageUpdate {
    MessageUpdate {
        id: MessageId::new(id),
        channel_id: ch(CH),
        guild_id: None,
        kind: None,
        author: None,
        webhook_id: None,
        content: Some(format!("u{id}-{edited_sec:?}")),
        edited_timestamp: Some(edited_sec.map(edit_ts)),
        mention_everyone: None,
        mentions: None,
        mention_roles: None,
        attachments: None,
        embeds: None,
        sticker_items: None,
        pinned: None,
        flags: None,
        call: None,
        thread: None,
    }
}

fn stored_msg(id: u64) -> Arc<Message> {
    let mut wire = wire_msg(id, None);
    wire.referenced_message.take();
    Arc::new(Message::from_wire(wire.into(), &mut |_| alice()))
}

#[derive(Debug, Clone)]
enum Op {
    View,
    Begin(LoadKind),
    Finish {
        ticket_idx: usize,
        ids: Vec<u64>,
        reached_end: bool,
    },
    Abort {
        ticket_idx: usize,
    },
    FillCache {
        ticket_idx: usize,
        ids: Vec<u64>,
    },
    Live {
        id: u64,
    },
    QueueOutbox,
    DeliverSent {
        id: u64,
        nonce_idx: usize,
    },
    Update {
        id: u64,
        edited_sec: Option<u8>,
    },
    Delete(u64),
    MarkStale {
        include_empty: bool,
    },
    SupersedeAround,
    DropChannel,
}

fn kind_strategy() -> impl Strategy<Value = LoadKind> {
    prop_oneof![
        Just(LoadKind::Latest),
        Just(LoadKind::Refresh),
        Just(LoadKind::Older),
        Just(LoadKind::Newer),
        (1u64..=16).prop_map(|id| LoadKind::Around(MessageId::new(id))),
    ]
}

fn ids_strategy() -> impl Strategy<Value = Vec<u64>> {
    prop::collection::vec(1u64..=16, 0..=6).prop_map(|ids| {
        let unique: BTreeSet<u64> = ids.into_iter().collect();
        unique.into_iter().collect()
    })
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        2 => Just(Op::View),
        5 => kind_strategy().prop_map(Op::Begin),
        5 => (any::<usize>(), ids_strategy(), any::<bool>()).prop_map(
            |(ticket_idx, ids, reached_end)| Op::Finish {
                ticket_idx,
                ids,
                reached_end,
            },
        ),
        2 => any::<usize>().prop_map(|ticket_idx| Op::Abort { ticket_idx }),
        2 => (any::<usize>(), ids_strategy()).prop_map(|(ticket_idx, ids)| Op::FillCache {
            ticket_idx,
            ids,
        }),
        4 => (1u64..=16).prop_map(|id| Op::Live { id }),
        2 => Just(Op::QueueOutbox),
        2 => (1u64..=16, any::<usize>())
            .prop_map(|(id, nonce_idx)| Op::DeliverSent { id, nonce_idx }),
        2 => (1u64..=16, prop::option::of(1u8..=59))
            .prop_map(|(id, edited_sec)| Op::Update { id, edited_sec }),
        3 => (1u64..=16).prop_map(Op::Delete),
        2 => any::<bool>().prop_map(|include_empty| Op::MarkStale { include_empty }),
        1 => Just(Op::SupersedeAround),
        1 => Just(Op::DropChannel),
    ]
}

fn assert_invariants(windows: &Windows, in_flight: &[LoadTicket], prev_epoch: &mut Option<u64>) {
    let channel = ch(CH);
    let other = ch(OTHER);

    if let Some(window) = windows.windows.get(&channel) {
        // Strictly increasing IDs and bounded by limit.
        assert!(window.messages.len() <= LIMIT);
        assert!(window.held.len() <= LIMIT);
        for pair in window.messages.windows(2) {
            assert!(
                pair[0].id < pair[1].id,
                "window.messages not strictly sorted"
            );
        }
        for pair in window.held.windows(2) {
            assert!(pair[0].id < pair[1].id, "window.held not strictly sorted");
        }

        // Held buffer and sent-while-holding invariants.
        if !window.holds_live() {
            assert!(
                window.held.is_empty(),
                "non-holding window must not retain held messages"
            );
            assert!(
                window.sent.is_empty(),
                "non-holding window must not retain sent IDs"
            );
            assert!(window.held_deleted.is_none());
            assert!(window.held_dropped.is_none());
        }
        assert!(
            window
                .sent
                .iter()
                .all(|id| Window::position(&window.held, *id).is_ok()),
            "window.sent must only reference messages currently in window.held"
        );

        // Missed buffer and load counters match in-flight tickets of the current generation.
        if windows.oldest_read().is_none() {
            assert!(
                windows.missed.is_empty(),
                "idle windows must not retain missed events"
            );
        }
        for &(number, ..) in &windows.missed {
            assert!(number <= windows.misses);
        }
        assert!(window.holding as usize <= window.reading.len());
        let expected_loading = in_flight
            .iter()
            .filter(|t| t.generation == window.generation)
            .count();
        let expected_holding = in_flight
            .iter()
            .filter(|t| t.generation == window.generation && t.holds)
            .count() as u32;
        assert_eq!(window.reading.len(), expected_loading);
        assert_eq!(window.holding, expected_holding);
        for ticket in in_flight
            .iter()
            .filter(|t| t.generation == window.generation)
        {
            assert!(
                window.reading.contains(&ticket.missed),
                "in-flight ticket's missed cursor missing from window.reading"
            );
        }

        // Fresh windows must clear from_disk, and existing windows keep viewed_at > 0.
        if !window.stale {
            assert!(!window.from_disk, "fresh window must not remain from_disk");
        }
        assert!(window.viewed_at > 0, "viewed_at must stay positive");

        // Monotonic stale_epoch while the window lives.
        if let Some(prev) = *prev_epoch {
            assert!(
                window.stale_epoch >= prev,
                "stale_epoch regressed from {prev} to {}",
                window.stale_epoch
            );
        }
        *prev_epoch = Some(window.stale_epoch);

        // Unviewed cross-channel reply targets must be empty whenever nothing references OTHER.
        let names_other = window
            .messages
            .iter()
            .chain(&window.held)
            .chain(&window.outbox)
            .any(|m| m.replied_to().is_some_and(|(c, _)| c == other));
        if !names_other {
            assert_eq!(
                windows.targets_len(other),
                0,
                "orphaned cross-channel reply targets leaked"
            );
        }
    } else {
        *prev_epoch = None;
        assert_eq!(
            windows.targets_len(other),
            0,
            "dropped window leaked cross-channel reply targets"
        );
    }

    // Cacheable windows must always satisfy freshness, loaded, and timestamp invariants.
    for (cached_ch, cached) in windows.cache_windows(LIMIT) {
        let w = &windows.windows[&cached_ch];
        assert!(w.filled && !w.loading() && w.latest && !w.stale);
        assert!(cached.viewed_at > 0);
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn windows_state_machine_invariants(ops in prop::collection::vec(op_strategy(), 1..=60)) {
        let mut windows = Windows::new(WindowLimits {
            channels: 2,
            messages: LIMIT,
        });
        let users: HashMap<UserId, Arc<User>> = HashMap::new();
        let mut in_flight: Vec<LoadTicket> = Vec::new();
        let mut nonces: Vec<u64> = Vec::new();
        let mut next_nonce: u64 = 10_000;
        let mut placing: u64 = 0;
        let mut prev_epoch: Option<u64> = None;

        for op in ops {
            let mut events = Vec::new();
            match op {
                Op::View => {
                    windows.view(ch(CH), &mut events);
                }
                Op::Begin(kind) => {
                    placing += 1;
                    let newest = windows
                        .messages(ch(CH))
                        .last()
                        .map(|m| m.id);
                    if let Some(ticket) =
                        windows.begin_load(ch(CH), kind, placing, newest, &mut events)
                    {
                        in_flight.push(ticket);
                    }
                }
                Op::Finish {
                    ticket_idx,
                    ids,
                    reached_end,
                } => {
                    if !in_flight.is_empty() {
                        let idx = ticket_idx % in_flight.len();
                        let ticket = in_flight.remove(idx);
                        let pre_window = windows
                            .windows
                            .get(&ch(CH))
                            .filter(|w| w.generation == ticket.generation)
                            .map(|w| (w.stale_epoch, w.latest));
                        let page: Vec<Admitted> =
                            ids.iter().map(|id| wire_msg(*id, None).into()).collect();
                        let outcome = windows
                            .finish_load(ticket, page, &users, reached_end, &mut events)
                            .outcome;
                        if let Some((epoch, pre_latest)) = pre_window
                            && ticket.stale_epoch != epoch
                            && (ticket.kind == LoadKind::Refresh
                                || (ticket.kind == LoadKind::Latest && pre_latest)
                                || (ticket.kind == LoadKind::Newer && reached_end))
                        {
                            prop_assert_eq!(outcome, PageOutcome::Outdated);
                        }
                    }
                }
                Op::Abort { ticket_idx } => {
                    if !in_flight.is_empty() {
                        let idx = ticket_idx % in_flight.len();
                        let ticket = in_flight.remove(idx);
                        windows.abort_load(ticket, &mut events);
                    }
                }
                Op::FillCache { ticket_idx, ids } => {
                    if !in_flight.is_empty() {
                        let idx = ticket_idx % in_flight.len();
                        let ticket = in_flight[idx];
                        let cached = CachedMessages {
                            messages: ids.iter().take(LIMIT).map(|id| stored_msg(*id)).collect(),
                            targets: HashMap::new(),
                        };
                        windows.fill_from_cache(ticket, cached, &mut events);
                    }
                }
                Op::Live { id } => {
                    windows.live(wire_msg(id, None).into(), &users, &mut events);
                }
                Op::QueueOutbox => {
                    next_nonce += 1;
                    let nonce = next_nonce;
                    if windows.queue(ch(CH), pending_msg(nonce), None, &mut events) {
                        nonces.push(nonce);
                    }
                }
                Op::DeliverSent { id, nonce_idx } => {
                    if !nonces.is_empty() {
                        let nonce = nonces.remove(nonce_idx % nonces.len());
                        windows.live(
                            wire_msg_with_nonce(id, None, Some(nonce)).into(),
                            &users,
                            &mut events,
                        );
                    }
                }
                Op::Update { id, edited_sec } => {
                    windows.update(&wire_update(id, edited_sec), &users, &mut events);
                }
                Op::Delete(id) => {
                    let msg_id = MessageId::new(id);
                    windows.delete(ch(CH), msg_id, &mut events);
                    if let Some(window) = windows.windows.get(&ch(CH)) {
                        prop_assert!(Window::position(&window.messages, msg_id).is_err());
                        prop_assert!(Window::position(&window.held, msg_id).is_err());
                    }
                }
                Op::MarkStale { include_empty } => {
                    if include_empty {
                        windows.mark_stale(&mut events);
                    } else {
                        windows.mark_loaded_stale(&mut events);
                    }
                }
                Op::SupersedeAround => {
                    placing += 1;
                    windows.supersede_around(ch(CH), placing);
                }
                Op::DropChannel => {
                    windows.drop_channel(ch(CH));
                    if !windows.windows.contains_key(&ch(CH)) {
                        prev_epoch = None;
                    }
                }
            }
            assert_invariants(&windows, &in_flight, &mut prev_epoch);
        }
    }
}
