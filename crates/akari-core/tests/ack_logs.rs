// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use akari_core::model::Snowflake;
use akari_core::state::StoreEvent;
use akari_core::{MarkOutcome, MessageLoad};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, send, until};
use crate::support::{message_json, online_account, refusal};

const CHANNEL: u64 = 300_000_000_000_000_002;
const FIRST: u64 = 400_000_000_000_000_000;
const SECOND: u64 = 400_000_000_000_000_001;
const THIRD: u64 = 400_000_000_000_000_002;
const TOKEN: &str = "ack-log-test-token.secret";

fn page() -> Value {
    json!([
        message_json(THIRD, CHANNEL, "hello"),
        message_json(SECOND, CHANNEL, "hello"),
        message_json(FIRST, CHANNEL, "hello"),
    ])
}

#[tokio::test]
async fn mark_unread_logs_events_and_redacts_token_and_discord_error_message() {
    let logs = Logs::capture();
    let server = MockServer::builder().start().await;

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
        .respond_with(refusal(403, 50_001, "leak-ack-refusal"))
        .mount(&server)
        .await;

    let (account, subscription, mut ws) =
        online_account(&format!("{}/api/v9/", server.uri()), TOKEN, 1).await;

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
    let mut sync = message_json(THIRD + 1, CHANNEL, "sync");
    sync["timestamp"] = "2026-10-11T12:01:00.000000+00:00".into();
    send(
        &mut ws,
        json!({
            "op": 0,
            "s": 3,
            "t": "MESSAGE_CREATE",
            "d": sync
        }),
    )
    .await;
    until(&subscription, |event| {
        matches!(event, StoreEvent::MessageInserted { .. })
    })
    .await;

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
