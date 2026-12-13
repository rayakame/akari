use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::*;
use crate::gateway::PresenceStatus;
use crate::gateway::settings_proto::encode::{Wire, field};
use crate::state::{DEFAULT_LIMITS, Store};

const MINUTE: Duration = Duration::from_secs(60);

pub(super) fn status_field(status: &str, expires_at_ms: u64) -> Vec<u8> {
    let status = field(1, Wire::Bytes(status.as_bytes().to_vec()));
    field(
        11,
        Wire::Bytes(
            [
                field(1, Wire::Bytes(status)),
                field(4, Wire::Fixed64(expires_at_ms)),
            ]
            .concat(),
        ),
    )
}

pub(super) fn quiet_field(on: bool, ends_at_ms: u64) -> Vec<u8> {
    let on = field(1, Wire::Varint(u64::from(on)));
    field(
        7,
        Wire::Bytes(
            [
                field(5, Wire::Bytes(on)),
                field(6, Wire::Fixed64(ends_at_ms)),
            ]
            .concat(),
        ),
    )
}

pub(super) fn proto(fields: &[Vec<u8>]) -> String {
    STANDARD.encode(fields.concat())
}

fn ready_with(store: &Store, proto: &str) {
    let mut ready = ready_value();
    ready["user_settings_proto"] = proto.into();
    store.apply(dispatch("READY", &ready));
}

fn store_with(proto: &str) -> Store {
    let store = Store::new(DEFAULT_LIMITS);
    ready_with(&store, proto);
    store
}

fn update(store: &Store, proto: &str, partial: bool) {
    let update = json!({"settings": {"type": 1, "proto": proto}, "partial": partial});
    store.apply(dispatch("USER_SETTINGS_PROTO_UPDATE", &update));
}

// A minute from the store's now, in the proto's milliseconds.
fn in_a_minute(store: &Store) -> u64 {
    u64::try_from(store.now().unix_millis()).unwrap() + 60_000
}

#[tokio::test(start_paused = true)]
async fn the_status_counts_until_its_expiry_then_reads_online() {
    let store = Store::new(DEFAULT_LIMITS);
    ready_with(&store, &proto(&[status_field("dnd", in_a_minute(&store))]));
    let lasting = store_with(&proto(&[status_field("dnd", 0)]));
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);

    tokio::time::advance(MINUTE + Duration::from_millis(1)).await;

    assert_eq!(store.status(), PresenceStatus::Online);
    assert_eq!(lasting.status(), PresenceStatus::DoNotDisturb);
}

#[test]
fn an_end_past_the_year_9999_reads_as_none() {
    let far = 9_007_199_254_740_991;

    let store = store_with(&proto(&[status_field("dnd", far), quiet_field(true, far)]));

    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(store.quiet_mode());
}

#[test]
fn each_status_a_user_can_choose_reads_as_itself_and_others_as_online() {
    let read = |status: &str| store_with(&proto(&[status_field(status, 0)])).status();

    assert_eq!(read("online"), PresenceStatus::Online);
    assert_eq!(read("idle"), PresenceStatus::Idle);
    assert_eq!(read("dnd"), PresenceStatus::DoNotDisturb);
    assert_eq!(read("invisible"), PresenceStatus::Invisible);
    for other in ["", "unknown", "offline", "streaming", "DND"] {
        assert_eq!(read(other), PresenceStatus::Online, "{other:?}");
    }
    assert_eq!(store_with("").status(), PresenceStatus::Online);
}

#[tokio::test(start_paused = true)]
async fn quiet_mode_ends_at_its_end() {
    let store = Store::new(DEFAULT_LIMITS);
    ready_with(&store, &proto(&[quiet_field(true, in_a_minute(&store))]));
    let lasting = store_with(&proto(&[quiet_field(true, 0)]));
    assert!(store.quiet_mode());

    tokio::time::advance(MINUTE + Duration::from_millis(1)).await;

    assert!(!store.quiet_mode());
    assert!(lasting.quiet_mode());
    assert!(!store_with(&proto(&[quiet_field(false, 0)])).quiet_mode());
    assert!(!store_with("").quiet_mode());
}

#[test]
fn a_partial_update_keeps_the_status_and_a_full_one_without_it_clears_it() {
    let store = store_with(&proto(&[status_field("dnd", 0), quiet_field(true, 0)]));
    let versions = proto(&[field(1, Wire::Bytes(field(3, Wire::Varint(9))))]);

    update(&store, &versions, true);
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(store.quiet_mode());

    update(&store, &proto(&[status_field("idle", 0)]), true);
    assert_eq!(store.status(), PresenceStatus::Idle);
    assert!(store.quiet_mode());

    update(&store, &proto(&[quiet_field(false, 0)]), true);
    assert_eq!(store.status(), PresenceStatus::Idle);
    assert!(!store.quiet_mode());

    update(&store, &proto(&[quiet_field(true, 0)]), false);
    assert_eq!(store.status(), PresenceStatus::Online);
    assert!(store.quiet_mode());

    update(&store, &proto(&[status_field("dnd", 0)]), false);
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(!store.quiet_mode());
}

#[test]
fn a_chosen_status_counts_until_the_settings_name_another() {
    let store = store_with(&proto(&[status_field("online", 0)]));

    store.choose_status(PresenceStatus::DoNotDisturb);
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);

    update(&store, &proto(&[status_field("online", 0)]), true);
    update(&store, &proto(&[quiet_field(true, 0)]), true);
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);

    update(&store, &proto(&[status_field("idle", 0)]), true);
    assert_eq!(store.status(), PresenceStatus::Idle);

    store.choose_status(PresenceStatus::Invisible);
    ready_with(&store, &proto(&[status_field("idle", 0)]));
    assert_eq!(store.status(), PresenceStatus::Invisible);
    ready_with(&store, &proto(&[status_field("online", 0)]));
    assert_eq!(store.status(), PresenceStatus::Online);
}

#[test]
fn online_named_in_the_settings_ends_a_chosen_status() {
    let store = store_with("");
    store.choose_status(PresenceStatus::DoNotDisturb);

    update(&store, &proto(&[status_field("online", 0)]), true);

    assert_eq!(store.status(), PresenceStatus::Online);
}

#[test]
fn a_status_chosen_before_the_first_ready_outlasts_it() {
    let store = Store::new(DEFAULT_LIMITS);
    store.choose_status(PresenceStatus::Idle);

    ready_with(&store, &proto(&[status_field("online", 0)]));

    assert_eq!(store.status(), PresenceStatus::Idle);
}

#[test]
fn an_unreadable_proto_keeps_the_status_and_quiet_mode() {
    let store = store_with(&proto(&[status_field("dnd", 0), quiet_field(true, 0)]));

    update(&store, "not base64!", false);
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(store.quiet_mode());

    ready_with(&store, &STANDARD.encode([0x72, 0x09]));
    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(store.quiet_mode());
}
