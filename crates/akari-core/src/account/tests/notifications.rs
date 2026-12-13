use serde_json::{Value, json};

use super::{events_until, ready_payload, start};
use crate::gateway::fake::FakeGateway;
use crate::model::Snowflake;
use crate::state::StoreEvent;

// IDs from 2026-12, past every read position in the fixture.
const NEW: u64 = 1_580_000_000_000_000_000;
const GENERAL: u64 = 300_000_000_000_000_002;
const VOICE: u64 = 300_000_000_000_000_003;

fn mention(seq: u64, id: u64, channel: u64) -> Value {
    let mut message: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    message["id"] = id.to_string().into();
    message["channel_id"] = channel.to_string().into();
    json!({"op": 0, "s": seq, "t": "MESSAGE_CREATE", "d": message})
}

fn added(channel: u64, message: u64) -> String {
    format!(
        "{:?}",
        StoreEvent::NotificationAdded {
            channel_id: Snowflake::new(channel),
            message_id: Snowflake::new(message),
        }
    )
}

#[tokio::test]
async fn a_resume_through_the_gateway_coalesces_the_replay() {
    let mut fake = FakeGateway::start().await;
    let account = start(&fake);
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    // #general at its guild's "only mentions".
    let ready = ready_payload(1, &fake, |ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
            3.into();
    });
    connection.send(ready).await;
    events_until(&subscription, "Online").await;

    connection.close(4000).await;
    let mut resumed = fake.accept().await;
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
    let missed = [(1, GENERAL), (1, VOICE), (2, GENERAL), (2, VOICE)];
    for (seq, (n, channel)) in (2..).zip(missed) {
        resumed.send(mention(seq, NEW + n, channel)).await;
    }
    resumed.dispatch(6, "RESUMED").await;

    let events = events_until(&subscription, "Online").await;
    let notifications: Vec<&String> = events
        .iter()
        .filter(|event| event.starts_with("NotificationAdded"))
        .collect();
    assert_eq!(notifications.len(), 2, "{events:?}");
    assert_eq!(
        events[events.len() - 3..],
        [
            added(GENERAL, NEW + 2),
            added(VOICE, NEW + 2),
            "Online".to_owned()
        ]
    );
    assert_eq!(
        account.store().notification_ids(Snowflake::new(GENERAL)),
        [Snowflake::new(NEW + 2)]
    );
}
