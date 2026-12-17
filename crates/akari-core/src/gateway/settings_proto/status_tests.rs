use super::encode::{Wire, field};
use super::*;

// 2026-10-01T12:00:00Z.
const ENDS: u64 = 1_790_856_000_000;

fn decode(fields: &[Vec<u8>]) -> Result<PreloadedSettings, ProtoError> {
    decode_preloaded(&STANDARD.encode(fields.concat()))
}

fn wrapped(number: u64, value: Wire) -> Vec<u8> {
    field(number, Wire::Bytes(field(1, value)))
}

fn every_wire_type(number: u64) -> Vec<u8> {
    [
        field(number, Wire::Varint(300)),
        field(number, Wire::Fixed64(7)),
        field(number, Wire::Bytes(b"skip me".to_vec())),
        field(number, Wire::Fixed32(9)),
    ]
    .concat()
}

fn status(fields: &[Vec<u8>]) -> Vec<u8> {
    field(11, Wire::Bytes(fields.concat()))
}

fn notifications(fields: &[Vec<u8>]) -> Vec<u8> {
    field(7, Wire::Bytes(fields.concat()))
}

#[test]
fn the_settings_proto_reads_the_status_and_its_expiry() {
    let settings = decode(&[status(&[
        wrapped(1, Wire::Bytes(b"dnd".to_vec())),
        every_wire_type(2),
        every_wire_type(3),
        field(4, Wire::Fixed64(ENDS)),
        every_wire_type(5),
    ])])
    .unwrap();

    assert_eq!(
        settings.status,
        Some(StatusProto {
            status: Some("dnd".to_owned()),
            expires_at_ms: Some(ENDS),
        })
    );
    assert_eq!(settings.notifications, None);
    assert_eq!(decode(&[]).unwrap().status, None);
    assert_eq!(
        decode(&[status(&[])]).unwrap().status,
        Some(StatusProto::default())
    );
    assert_eq!(
        decode(&[
            status(&[wrapped(1, Wire::Bytes(b"idle".to_vec()))]),
            status(&[field(4, Wire::Fixed64(ENDS))]),
        ])
        .unwrap()
        .status,
        Some(StatusProto {
            status: Some("idle".to_owned()),
            expires_at_ms: Some(ENDS),
        }),
        "a repeated field merges"
    );
    assert_eq!(
        decode(&[
            status(&[wrapped(1, Wire::Bytes(b"idle".to_vec()))]),
            status(&[field(1, Wire::Bytes(Vec::new()))]),
        ])
        .unwrap()
        .status
        .and_then(|status| status.status),
        Some("idle".to_owned()),
        "an empty wrapper merges into the earlier one"
    );

    assert_eq!(
        decode(&[field(11, Wire::Varint(1))]),
        Err(ProtoError::Malformed { offset: 0 })
    );
    for wrong in [
        field(1, Wire::Fixed64(1)),
        field(4, Wire::Varint(1)),
        field(4, Wire::Bytes(Vec::new())),
    ] {
        assert_eq!(
            decode(&[status(&[wrong])]),
            Err(ProtoError::Malformed { offset: 2 })
        );
    }
}

#[test]
fn the_settings_proto_reads_quiet_mode_and_its_end() {
    let settings = decode(&[notifications(&[
        every_wire_type(1),
        every_wire_type(3),
        wrapped(5, Wire::Varint(1)),
        field(6, Wire::Fixed64(ENDS)),
        every_wire_type(7),
    ])])
    .unwrap();

    assert_eq!(
        settings.notifications,
        Some(NotificationsProto {
            quiet_mode: Some(true),
            focus_mode_expires_at_ms: Some(ENDS),
        })
    );
    assert_eq!(settings.status, None);
    assert_eq!(decode(&[]).unwrap().notifications, None);
    assert_eq!(
        decode(&[notifications(&[field(5, Wire::Bytes(Vec::new()))])])
            .unwrap()
            .notifications,
        Some(NotificationsProto {
            quiet_mode: Some(false),
            focus_mode_expires_at_ms: None,
        }),
        "an empty wrapper is false"
    );
    assert_eq!(
        decode(&[
            notifications(&[wrapped(5, Wire::Varint(1))]),
            notifications(&[field(6, Wire::Fixed64(ENDS))]),
        ])
        .unwrap()
        .notifications,
        Some(NotificationsProto {
            quiet_mode: Some(true),
            focus_mode_expires_at_ms: Some(ENDS),
        }),
        "a repeated field merges"
    );

    assert_eq!(
        decode(&[field(7, Wire::Fixed32(1))]),
        Err(ProtoError::Malformed { offset: 0 })
    );
    for wrong in [
        field(5, Wire::Varint(1)),
        field(6, Wire::Varint(1)),
        field(6, Wire::Fixed32(1)),
    ] {
        assert_eq!(
            decode(&[notifications(&[wrong])]),
            Err(ProtoError::Malformed { offset: 2 })
        );
    }
}
