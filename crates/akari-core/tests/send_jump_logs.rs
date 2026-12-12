// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use akari_core::MessageLoad;
use akari_core::model::Snowflake;
use serde_json::json;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::Logs;
use crate::support::{message_json, online_account, refusal};

const CHANNEL: u64 = 300_000_000_000_000_002;
const TOKEN: &str = "send-jump-log-test-token.secret";
const SENT_BODY: &str = "secret-message-body-sentinel";

#[tokio::test]
async fn failed_jump_on_send_does_not_log_discord_error_message() {
    let logs = Logs::capture();
    let server = MockServer::builder().start().await;

    let alice = json!({
        "id": "100000000000000001",
        "username": "alice",
        "global_name": "Alice",
        "avatar": null,
        "discriminator": "0",
        "public_flags": 0
    });
    let mut older = message_json(400_000_000_000_000_001, CHANNEL, "older");
    older["author"] = alice.clone();
    let around_page = json!([older]);
    let mut sent_message = message_json(400_000_000_000_000_099, CHANNEL, SENT_BODY);
    sent_message["author"] = alice;
    sent_message["timestamp"] = "2026-10-11T12:01:00.000000+00:00".into();

    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .and(query_param("around", "400000000000000001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(around_page))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .and(query_param_is_missing("around"))
        .respond_with(refusal(403, 50_001, "leak-jump-refusal"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(sent_message))
        .mount(&server)
        .await;

    let (account, _subscription, _ws) =
        online_account(&format!("{}/api/v9/", server.uri()), TOKEN, 1).await;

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
