use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request as Received, Respond, ResponseTemplate};

use super::{events_until, ready_payload, start, start_with};
use crate::gateway::fake::{FakeGateway, WAIT};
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

#[tokio::test]
async fn an_ack_while_marking_unread_still_clears_notifications() {
    struct Hold {
        arrived: std::sync::mpsc::Sender<()>,
        release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl Respond for Hold {
        fn respond(&self, _: &Received) -> ResponseTemplate {
            let _ = self.arrived.send(());
            let _ = self.release.lock().unwrap().recv_timeout(WAIT);
            ResponseTemplate::new(200).set_body_json(json!({"token": null}))
        }
    }

    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    Mock::given(method("POST"))
        .and(path_regex(r"^/api/v9/channels/\d+/messages/\d+/ack$"))
        .respond_with(Hold {
            arrived: arrived_tx,
            release: std::sync::Mutex::new(release_rx),
        })
        .mount(&server)
        .await;

    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    let ready = ready_payload(1, &fake, |ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
            3.into();
    });
    connection.send(ready).await;
    events_until(&subscription, "Online").await;
    account.set_window_focused(false);

    // Put a message in the channel's window so mark_unread can mark it.
    let general = Snowflake::new(GENERAL);
    account.view_channel(general);
    connection.send(mention(2, NEW + 1, GENERAL)).await;
    events_until(&subscription, &added(GENERAL, NEW + 1)).await;

    let marking = account.mark_unread(general, Snowflake::new(NEW + 1));
    tokio::pin!(marking);
    tokio::select! {
        biased;
        result = &mut marking => panic!("answered before release: {result:?}"),
        res = tokio::task::spawn_blocking(move || arrived_rx.recv_timeout(WAIT).unwrap()) => {
            res.unwrap();
        }
    }

    // Another session acks the channel while mark_unread is still in flight.
    connection
        .send(json!({
            "op": 0,
            "s": 3,
            "t": "MESSAGE_ACK",
            "d": {
                "channel_id": GENERAL.to_string(),
                "message_id": (NEW + 1).to_string(),
                "version": 1,
                "ack_type": 0,
                "manual": false
            }
        }))
        .await;
    // Sync the pump with a follow-up dispatch on another channel.
    connection.send(mention(4, NEW + 2, VOICE)).await;
    let events = events_until(&subscription, &added(VOICE, NEW + 2)).await;

    assert!(
        events.iter().any(|event| event
            == &format!(
                "{:?}",
                StoreEvent::NotificationsCleared {
                    channel_id: general
                }
            )),
        "expected NotificationsCleared in {events:?}"
    );
    assert!(account.store().notification_ids(general).is_empty());

    release_tx.send(()).unwrap();
    marking.await.unwrap();
}

// Module 534765 clears on every MESSAGE_ACK, the echo of the user's own Mark Unread too.
#[tokio::test]
async fn the_echo_of_the_users_own_mark_clears_notifications() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/api/v9/channels/\d+/messages/\d+/ack$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": null})))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    let ready = ready_payload(1, &fake, |ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
            3.into();
    });
    connection.send(ready).await;
    events_until(&subscription, "Online").await;
    account.set_window_focused(false);
    let general = Snowflake::new(GENERAL);
    account.view_channel(general);
    connection.send(mention(2, NEW + 1, GENERAL)).await;
    events_until(&subscription, &added(GENERAL, NEW + 1)).await;

    account
        .mark_unread(general, Snowflake::new(NEW + 1))
        .await
        .unwrap();
    let marked = account.store().read_state(general).unwrap().acked.unwrap();
    assert!(marked.get() < NEW + 1);
    assert_eq!(account.store().notification_ids(general).len(), 1);

    connection
        .send(json!({
            "op": 0,
            "s": 3,
            "t": "MESSAGE_ACK",
            "d": {
                "channel_id": GENERAL.to_string(),
                "message_id": marked.get().to_string(),
                "version": 2,
                "ack_type": 0,
                "manual": true,
                "mention_count": 1
            }
        }))
        .await;
    connection.send(mention(4, NEW + 2, VOICE)).await;
    let events = events_until(&subscription, &added(VOICE, NEW + 2)).await;

    let cleared = format!(
        "{:?}",
        StoreEvent::NotificationsCleared {
            channel_id: general
        }
    );
    assert!(events.contains(&cleared), "{events:?}");
    assert!(account.store().notification_ids(general).is_empty());
    assert_eq!(
        account.store().read_state(general).unwrap().acked,
        Some(marked),
        "the echo is left out of the store"
    );
}

#[tokio::test]
async fn disconnecting_as_ready_lands_still_coalesces_the_next_resume() {
    let mut fake = FakeGateway::start().await;
    let account = start(&fake);
    let subscription = account.store().subscribe();
    let (parked, release) = account.store().park_next_conversion();

    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    let ready = ready_payload(1, &fake, |ready| {
        ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]["message_notifications"] =
            3.into();
    });
    connection.send(ready).await;
    tokio::task::spawn_blocking(move || parked.recv_timeout(WAIT).unwrap())
        .await
        .unwrap();

    account.disconnect();
    events_until(&subscription, "Offline").await;
    release.send(()).unwrap();
    events_until(&subscription, "Ready").await;

    account.connect().unwrap();
    let mut resumed = fake.accept().await;
    assert_eq!(resumed.handshake(60_000).await["op"], 6);
    resumed.send(mention(2, NEW + 1, GENERAL)).await;
    resumed.send(mention(3, NEW + 2, GENERAL)).await;
    resumed.dispatch(4, "RESUMED").await;

    let events = events_until(&subscription, "Online").await;
    let notifications: Vec<&String> = events
        .iter()
        .filter(|event| event.starts_with("NotificationAdded"))
        .collect();
    assert_eq!(notifications, [&added(GENERAL, NEW + 2)], "{events:?}");
    assert_eq!(
        account.store().notification_ids(Snowflake::new(GENERAL)),
        [Snowflake::new(NEW + 2)]
    );
}
