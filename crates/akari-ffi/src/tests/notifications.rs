use akari_core::model::MessageId;
use serde_json::json;

use super::fake::{FakeGateway, GENERAL, events_until, fixture, online};
use super::gateway::send;
use super::support::{USER, token};
use crate::subscription::StoreEvent;

const MENTION: MessageId = MessageId::new(1_580_000_000_000_000_001);

#[tokio::test]
async fn notification_events_carry_ids_only() {
    let gateway = FakeGateway::start().await;
    let account = gateway.client().account(token("t"), USER).unwrap();
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut ws = gateway
        .serve_ready_with(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]
                ["message_notifications"] = 3.into();
        })
        .await;
    events_until(&subscription, online).await;
    let mut message = fixture(include_str!(
        "../../../akari-core/tests/fixtures/message_create.json"
    ));
    message["id"] = MENTION.get().to_string().into();

    send(
        &mut ws,
        json!({"op": 0, "s": 2, "t": "MESSAGE_CREATE", "d": message}),
    )
    .await;
    let added = StoreEvent::NotificationAdded {
        channel_id: GENERAL,
        message_id: MENTION,
    };
    events_until(&subscription, |event| *event == added).await;
    account.set_open_channels(vec![GENERAL]);

    let cleared = StoreEvent::NotificationsCleared {
        channel_id: GENERAL,
    };
    events_until(&subscription, |event| *event == cleared).await;
    account.close();
}
