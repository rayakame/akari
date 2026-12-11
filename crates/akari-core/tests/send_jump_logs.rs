// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;

use akari_core::model::Snowflake;
use akari_core::state::StoreEvent;
use akari_core::{DiscordClient, Endpoints, MessageLoad, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, accept, handshake, send};

const CHANNEL: u64 = 300_000_000_000_000_002;
const TOKEN: &str = "send-jump-log-test-token.secret";
const SENT_BODY: &str = "secret-message-body-sentinel";

#[tokio::test]
async fn failed_jump_on_send_does_not_log_discord_error_message() {
    let logs = Logs::capture();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let server = MockServer::start().await;

    let around_page = json!([{
        "id": "400000000000000001",
        "type": 0,
        "content": "older",
        "channel_id": CHANNEL.to_string(),
        "author": {
            "id": "100000000000000001",
            "username": "alice",
            "global_name": "Alice",
            "avatar": null,
            "discriminator": "0",
            "public_flags": 0
        },
        "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
        "pinned": false, "mention_everyone": false, "tts": false,
        "timestamp": "2026-10-11T12:00:00.000000+00:00", "edited_timestamp": null,
        "flags": 0, "components": []
    }]);
    let sent_message = json!({
        "id": "400000000000000099",
        "type": 0,
        "content": SENT_BODY,
        "channel_id": CHANNEL.to_string(),
        "author": {
            "id": "100000000000000001",
            "username": "alice",
            "global_name": "Alice",
            "avatar": null,
            "discriminator": "0",
            "public_flags": 0
        },
        "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
        "pinned": false, "mention_everyone": false, "tts": false,
        "timestamp": "2026-10-11T12:01:00.000000+00:00", "edited_timestamp": null,
        "flags": 0, "components": []
    });

    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .and(query_param("around", "400000000000000001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(around_page))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .and(query_param_is_missing("around"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"code": 50001, "message": "leak-jump-refusal"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(sent_message))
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
        .load_messages(
            Snowflake::new(CHANNEL),
            MessageLoad::Around {
                id: Snowflake::new(400_000_000_000_000_001),
                limit: 1,
            },
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let window = account
        .store()
        .messages(Snowflake::new(CHANNEL))
        .unwrap_or_else(|| panic!("no window after around load"));
    assert!(!window.latest, "expected detached window");

    account
        .send_message(Snowflake::new(CHANNEL), SENT_BODY.to_owned(), None)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    account.close();

    let text = logs.text();
    let line = text
        .lines()
        .find(|line| line.contains("couldn't jump to the present before sending"))
        .unwrap_or_else(|| panic!("no jump failure line: {text}"));
    assert!(!text.contains("leak-jump-refusal"), "{line}");
    assert!(!text.contains(TOKEN), "token leaked into logs: {text}");
    assert!(
        !text.contains(SENT_BODY),
        "message body leaked into logs: {text}"
    );
    assert!(
        line.contains(&format!("channel_id={CHANNEL}")),
        "missing channel_id in log line: {line}"
    );
    assert!(
        line.contains("error=\"discord\"") || line.contains("error=discord"),
        "{line}"
    );
}
