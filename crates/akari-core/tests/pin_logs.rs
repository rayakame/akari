// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;
use std::time::Duration;

use akari_core::model::Snowflake;
use akari_core::state::{StoreEvent, Subscription};
use akari_core::{DiscordClient, Endpoints, MessageLoad, PinError, RequestError, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, accept, handshake, send};

const ME: u64 = 100_000_000_000_000_001;
const GENERAL: u64 = 300_000_000_000_000_002;
const TARGET: u64 = 400_000_000_000_000_081;
const PINNED: u64 = 400_000_000_000_000_082;
const PINNED_AT: &str = "2026-10-02T09:30:00.250000+00:00";

async fn until(subscription: &Subscription, wanted: fn(&StoreEvent) -> bool) {
    timeout(WAIT, async {
        while let Some(event) = subscription.next().await {
            if wanted(&event) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the event never arrived"));
}

async fn until_log(logs: &Logs, needle: &str, limit: Duration) {
    timeout(limit, async {
        while !logs.text().contains(needle) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("log line {needle:?} never appeared:\n{}", logs.text()));
}

fn message(id: u64, content: &str, pinned: bool, attachments: Value) -> Value {
    json!({
        "id": id.to_string(),
        "type": 0,
        "content": content,
        "channel_id": GENERAL.to_string(),
        "author": {"id": ME.to_string(), "username": "akari_tester", "global_name": null,
                   "avatar": null, "discriminator": "0", "public_flags": 0},
        "attachments": attachments, "embeds": [], "mentions": [], "mention_roles": [],
        "pinned": pinned, "mention_everyone": false, "tts": false,
        "timestamp": "2026-10-11T12:00:00.000000+00:00", "edited_timestamp": null,
        "flags": 0, "components": []
    })
}

fn refusal(status: u16, code: u32, text: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"code": code, "message": text}))
}

#[tokio::test]
async fn the_pin_logs_hold_ids_counts_and_kinds_only() {
    let logs = Logs::capture();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let server = MockServer::start().await;

    let messages_path = format!("/api/v9/channels/{GENERAL}/messages");
    let pins_path = format!("/api/v9/channels/{GENERAL}/messages/pins");
    let target_pin_path = format!("/api/v9/channels/{GENERAL}/messages/pins/{TARGET}");
    let pinned_pin_path = format!("/api/v9/channels/{GENERAL}/messages/pins/{PINNED}");
    let ack_path = format!("/api/v9/channels/{GENERAL}/pins/ack");

    let page = vec![message(TARGET, "leak-window-text", false, json!([]))];
    Mock::given(method("GET"))
        .and(path(&messages_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;

    // 1. First load_pins fails with a Discord refusal body.
    Mock::given(method("GET"))
        .and(path(&pins_path))
        .respond_with(refusal(403, 50_001, "leak-pins-load-refusal"))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // 2. Second load_pins succeeds with content + signed CDN attachment URL.
    let signed = "https://cdn.discordapp.com/attachments/1/2/photo.png?ex=1&is=2&hm=leak-cdn-sig";
    let pinned_msg = message(
        PINNED,
        "leak-pin-content",
        true,
        json!([{
            "id": "400000000000000099",
            "filename": "photo.png",
            "size": 123,
            "url": signed,
            "proxy_url": signed,
        }]),
    );
    Mock::given(method("GET"))
        .and(path(&pins_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{"pinned_at": PINNED_AT, "message": pinned_msg}],
            "has_more": false,
        })))
        .mount(&server)
        .await;

    // 3. Pin fails once with 30003, then succeeds; unpin succeeds.
    Mock::given(method("PUT"))
        .and(path(&target_pin_path))
        .respond_with(refusal(400, 30_003, "leak-pin-refusal"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(&target_pin_path))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(&pinned_pin_path))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    // 4. Pins ack: succeeds once, then refused once, then 500s until given up.
    Mock::given(method("POST"))
        .and(path(&ack_path))
        .respond_with(ResponseTemplate::new(204))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(&ack_path))
        .respond_with(refusal(403, 50_013, "leak-ack-refusal"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(&ack_path))
        .respond_with(ResponseTemplate::new(500).set_body_string("leak-ack-500"))
        .mount(&server)
        .await;

    let endpoints = Endpoints {
        gateway: format!("ws://{address}/"),
        api: format!("{}/api/v9/", server.uri()),
        allow_plaintext: true,
        ..Endpoints::default()
    };
    let client =
        DiscordClient::with_endpoints(support::properties(), Arc::new(support::NoStore), endpoints)
            .unwrap_or_else(|err| panic!("client setup failed: {err}"));
    let account = client
        .account(
            Token::new("pin-log-test-token.secret".to_owned()),
            Snowflake::new(ME),
        )
        .unwrap_or_else(|err| panic!("{err}"));
    let subscription = account.store().subscribe();
    account.connect().unwrap_or_else(|err| panic!("{err}"));
    let mut ws = accept(&listener).await;
    handshake(&mut ws).await;
    let mut ready: Value = serde_json::from_str(include_str!("fixtures/ready.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    ready["d"]["resume_gateway_url"] = format!("ws://{address}/resume").into();
    send(&mut ws, ready).await;
    until(&subscription, |event| matches!(event, StoreEvent::Ready)).await;

    let channel = Snowflake::new(GENERAL);
    account
        .load_messages(channel, MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let failed_load = account.load_pins(channel).await;
    assert!(
        matches!(failed_load, Err(RequestError::Discord { .. })),
        "{failed_load:?}"
    );
    account
        .load_pins(channel)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let refused_pin = account.pin(channel, Snowflake::new(TARGET)).await;
    assert!(
        matches!(refused_pin, Err(PinError::TooMany { .. })),
        "{refused_pin:?}"
    );
    account
        .pin(channel, Snowflake::new(TARGET))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    account
        .unpin(channel, Snowflake::new(PINNED))
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    for (seq, (ts, expected)) in (2u64..).zip([
        ("2099-01-01T00:00:01.000000+00:00", "pins acked"),
        ("2099-01-01T00:00:02.000000+00:00", "pins ack refused"),
        ("2099-01-01T00:00:03.000000+00:00", "pins ack given up"),
    ]) {
        send(
            &mut ws,
            json!({
                "op": 0,
                "s": seq,
                "t": "CHANNEL_PINS_UPDATE",
                "d": {"channel_id": GENERAL.to_string(), "last_pin_timestamp": ts},
            }),
        )
        .await;
        until(&subscription, |event| {
            matches!(event, StoreEvent::PinsUnreadChanged { .. })
        })
        .await;
        assert!(account.store().pins_unread(channel));
        account.ack_pins(channel);
        until(&subscription, |event| {
            matches!(event, StoreEvent::PinsUnreadChanged { .. })
        })
        .await;
        until_log(&logs, expected, WAIT).await;
    }

    account.close();

    let text = logs.text();
    let has = |target: &str, needle: &str| {
        text.lines()
            .any(|line| line.contains(target) && line.contains(needle))
    };
    assert!(
        has(
            "akari_core::load",
            &format!("pins failed channel_id={GENERAL} first=true outcome=\"discord\"")
        ),
        "missing pins failed line:\n{text}"
    );
    assert!(
        has(
            "akari_core::load",
            &format!("pins loaded channel_id={GENERAL} first=true pins=1 more=false")
        ),
        "missing pins loaded line:\n{text}"
    );
    assert!(
        has(
            "akari_core::account::pins",
            &format!("pin channel_id={GENERAL} message_id={TARGET} pin=true outcome=\"discord\"")
        ),
        "missing refused pin line:\n{text}"
    );
    assert!(
        has(
            "akari_core::account::pins",
            &format!("pin channel_id={GENERAL} message_id={TARGET} pin=true outcome=\"done\"")
        ),
        "missing done pin line:\n{text}"
    );
    assert!(
        has(
            "akari_core::account::pins",
            &format!("pin channel_id={GENERAL} message_id={PINNED} pin=false outcome=\"done\"")
        ),
        "missing done unpin line:\n{text}"
    );
    assert!(
        has(
            "akari_core::acks",
            &format!("pins acked channel_id={GENERAL}")
        ),
        "missing pins acked line:\n{text}"
    );
    assert!(
        has(
            "akari_core::acks",
            &format!("pins ack refused channel_id={GENERAL} outcome=\"discord\"")
        ),
        "missing pins ack refused line:\n{text}"
    );
    assert!(
        has(
            "akari_core::acks",
            &format!("pins ack given up channel_id={GENERAL}")
        ),
        "missing pins ack given up line:\n{text}"
    );
    assert!(!text.contains("leak-"), "leaked body/content:\n{text}");
    assert!(
        !text.contains("pin-log-test-token"),
        "leaked token:\n{text}"
    );
}
