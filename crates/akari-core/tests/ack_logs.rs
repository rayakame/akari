// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;

use akari_core::model::Snowflake;
use akari_core::state::StoreEvent;
use akari_core::{DiscordClient, Endpoints, MarkOutcome, MessageLoad, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, accept, handshake, send};

const CHANNEL: u64 = 300_000_000_000_000_002;
const FIRST: u64 = 400_000_000_000_000_000;
const SECOND: u64 = 400_000_000_000_000_001;
const THIRD: u64 = 400_000_000_000_000_002;
const TOKEN: &str = "ack-log-test-token.secret";

fn page() -> Value {
    let message = |id: u64| {
        json!({
            "id": id.to_string(),
            "type": 0,
            "content": "hello",
            "channel_id": CHANNEL.to_string(),
            "author": {
                "id": "100000000000000002",
                "username": "mira",
                "global_name": "Mira",
                "avatar": null,
                "discriminator": "0",
                "public_flags": 0
            },
            "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
            "pinned": false, "mention_everyone": false, "tts": false,
            "timestamp": "2026-10-11T12:00:00.000000+00:00", "edited_timestamp": null,
            "flags": 0, "components": []
        })
    };
    json!([message(THIRD), message(SECOND), message(FIRST)])
}

#[tokio::test]
async fn mark_unread_logs_events_and_redacts_token_and_discord_error_message() {
    let logs = Logs::capture();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v9/channels/{CHANNEL}/messages/{SECOND}/ack"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": null})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v9/channels/{CHANNEL}/messages/{FIRST}/ack"
        )))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"code": 50001, "message": "leak-ack-refusal"})),
        )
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
        .account(Token::new(TOKEN.to_owned()), Snowflake::new(1))
        .unwrap_or_else(|err| panic!("{err}"));
    let subscription = account.store().subscribe();
    account.connect().unwrap_or_else(|err| panic!("{err}"));

    let mut ws = accept(&listener).await;
    assert_eq!(handshake(&mut ws).await["op"], 2);
    let mut ready: Value = serde_json::from_str(include_str!("fixtures/ready.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    ready["d"]["resume_gateway_url"] = format!("ws://{address}/resume").into();
    send(&mut ws, ready).await;

    timeout(WAIT, async {
        while let Some(event) = subscription.next().await {
            if matches!(event, StoreEvent::Ready) {
                return;
            }
        }
        panic!("store closed before READY");
    })
    .await
    .unwrap_or_else(|_| panic!("READY never arrived"));

    account
        .load_messages(Snowflake::new(CHANNEL), MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // 1. Confirmed Mark Unread and its own manual MESSAGE_ACK echo.
    let outcome = account
        .mark_unread(Snowflake::new(CHANNEL), Snowflake::new(THIRD))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(outcome, MarkOutcome::Marked);

    send(
        &mut ws,
        json!({
            "op": 0,
            "s": 2,
            "t": "MESSAGE_ACK",
            "d": {
                "channel_id": CHANNEL.to_string(),
                "message_id": SECOND.to_string(),
                "manual": true,
                "mention_count": 0,
                "version": 6
            }
        }),
    )
    .await;
    // Sync the gateway loop so the MESSAGE_ACK dispatch is processed before the second mark.
    send(
        &mut ws,
        json!({
            "op": 0,
            "s": 3,
            "t": "MESSAGE_CREATE",
            "d": {
                "id": (THIRD + 1).to_string(),
                "type": 0,
                "content": "sync",
                "channel_id": CHANNEL.to_string(),
                "author": {
                    "id": "100000000000000002",
                    "username": "mira",
                    "global_name": "Mira",
                    "avatar": null,
                    "discriminator": "0",
                    "public_flags": 0
                },
                "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
                "pinned": false, "mention_everyone": false, "tts": false,
                "timestamp": "2026-10-11T12:01:00.000000+00:00", "edited_timestamp": null,
                "flags": 0, "components": []
            }
        }),
    )
    .await;
    timeout(WAIT, async {
        while let Some(event) = subscription.next().await {
            if matches!(event, StoreEvent::MessageInserted { .. }) {
                return;
            }
        }
        panic!("store closed before sync message");
    })
    .await
    .unwrap_or_else(|_| panic!("sync message never arrived"));

    // 2. Refused Mark Unread.
    let refused = account
        .mark_unread(Snowflake::new(CHANNEL), Snowflake::new(SECOND))
        .await;
    assert!(refused.is_err(), "expected 403 refusal, got {refused:?}");

    account.close();

    let text = logs.text();
    assert!(text.contains("marked unread"), "missing mark log: {text}");
    assert!(
        text.contains("the mark's own echo left out"),
        "missing own-echo log: {text}"
    );
    let refused_line = text
        .lines()
        .find(|line| line.contains("ack refused"))
        .unwrap_or_else(|| panic!("missing ack refused log: {text}"));
    assert!(
        refused_line.contains("error=\"discord\"") || refused_line.contains("error=discord"),
        "{refused_line}"
    );
    assert!(
        text.contains("refused ack undone"),
        "missing refused ack undone log: {text}"
    );
    assert!(!text.contains(TOKEN), "token leaked into logs: {text}");
    assert!(
        !text.contains("leak-ack-refusal"),
        "Discord API error message leaked into logs: {refused_line}"
    );
}
