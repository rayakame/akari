// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use akari_core::model::Snowflake;
use akari_core::state::ReactionEmoji;
use akari_core::{MessageLoad, ReactionError, ReactionLocation};
use serde_json::json;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::Logs;
use crate::support::{message_json, online_account, refusal};

const CHANNEL: u64 = 300_000_000_000_000_002;
const MESSAGE: u64 = 400_000_000_000_000_003;

#[tokio::test]
async fn the_reaction_log_records_ids_and_outcome_kinds_without_secrets() {
    let logs = Logs::capture();
    let server = MockServer::builder().start().await;

    let message = json!([message_json(MESSAGE, CHANNEL, "leak-message-body")]);
    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(message))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(format!(
            "^/api/v9/channels/{CHANNEL}/messages/{MESSAGE}/reactions/"
        )))
        .respond_with(ResponseTemplate::new(204))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path_regex(format!(
            "^/api/v9/channels/{CHANNEL}/messages/{MESSAGE}/reactions/"
        )))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(format!(
            "^/api/v9/channels/{CHANNEL}/messages/{MESSAGE}/reactions/"
        )))
        .respond_with(refusal(403, 50_013, "leak-reaction-refusal"))
        .mount(&server)
        .await;

    let (account, _subscription, _ws) = online_account(
        &format!("{}/api/v9/", server.uri()),
        "reaction-log-test-token.secret",
        1,
    )
    .await;

    let channel = Snowflake::new(CHANNEL);
    let message = Snowflake::new(MESSAGE);
    account
        .load_messages(channel, MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let emoji = ReactionEmoji::unicode("❤️");
    account
        .react(channel, message, &emoji, ReactionLocation::InlineButton)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    account
        .unreact(channel, message, &emoji, ReactionLocation::InlineButton)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let refused = account
        .react(channel, message, &emoji, ReactionLocation::InlineButton)
        .await;
    assert!(
        matches!(refused, Err(ReactionError::Forbidden)),
        "{refused:?}"
    );
    account.close();

    let text = logs.text();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("reaction") && line.contains("outcome="))
        .collect();
    assert_eq!(lines.len(), 3, "expected 3 reaction logs:\n{text}");
    assert!(
        lines[0].contains(&format!("channel_id={CHANNEL}"))
            && lines[0].contains(&format!("message_id={MESSAGE}"))
            && lines[0].contains("add=true")
            && lines[0].contains("outcome=\"done\""),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains("add=false") && lines[1].contains("outcome=\"done\""),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains("add=true") && lines[2].contains("outcome=\"discord\""),
        "{}",
        lines[2]
    );
    for secret in ["leak-", "reaction-log-test-token"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}
