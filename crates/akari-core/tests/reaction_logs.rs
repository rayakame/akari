// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;

use akari_core::model::Snowflake;
use akari_core::state::{ReactionEmoji, StoreEvent};
use akari_core::{DiscordClient, Endpoints, MessageLoad, ReactionError, ReactionLocation, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, accept, handshake, send};

const CHANNEL: u64 = 300_000_000_000_000_002;
const MESSAGE: u64 = 400_000_000_000_000_003;

#[tokio::test]
async fn the_reaction_log_records_ids_and_outcome_kinds_without_secrets() {
    let logs = Logs::capture();
    let server = MockServer::start().await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));

    let message = json!([{
        "id": MESSAGE.to_string(),
        "type": 0,
        "content": "leak-message-body",
        "channel_id": CHANNEL.to_string(),
        "author": {"id": "100000000000000002", "username": "mira", "global_name": "Mira",
                   "avatar": null, "discriminator": "0", "public_flags": 0},
        "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
        "pinned": false, "mention_everyone": false, "tts": false,
        "timestamp": "2026-10-11T12:00:00.000000+00:00", "edited_timestamp": null,
        "flags": 0, "components": []
    }]);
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
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"code": 50013, "message": "leak-reaction-refusal"})),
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
        .account(
            Token::new("reaction-log-test-token.secret".to_owned()),
            Snowflake::new(1),
        )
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
    })
    .await
    .unwrap_or_else(|_| panic!("ready never arrived"));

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
