// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;

use akari_core::model::Snowflake;
use akari_core::state::{StoreEvent, Subscription};
use akari_core::{DiscordClient, EditError, Endpoints, MessageLoad, RequestError, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, WAIT, accept, handshake, send};

const ME: u64 = 100_000_000_000_000_001;
const GENERAL: u64 = 300_000_000_000_000_002;
const BLOCKED: u64 = 400_000_000_000_000_071;
const TAKEN: u64 = 400_000_000_000_000_072;
const REFUSED: u64 = 400_000_000_000_000_073;
const KEPT: u64 = 400_000_000_000_000_074;
const FORBIDDEN: u64 = 400_000_000_000_000_075;
const GONE: u64 = 400_000_000_000_000_076;
const LIMITED: u64 = 400_000_000_000_000_077;
const THROTTLED: u64 = 400_000_000_000_000_078;
const REMOVED: u64 = 400_000_000_000_000_079;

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

fn mine(id: u64, content: &str, edited: Option<&str>) -> Value {
    json!({
        "id": id.to_string(),
        "type": 0,
        "content": content,
        "channel_id": GENERAL.to_string(),
        "author": {"id": ME.to_string(), "username": "akari_tester", "global_name": null,
                   "avatar": null, "discriminator": "0", "public_flags": 0},
        "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
        "pinned": false, "mention_everyone": false, "tts": false,
        "timestamp": "2026-10-11T12:00:00.000000+00:00", "edited_timestamp": edited,
        "flags": 0, "components": []
    })
}

async fn answer(server: &MockServer, verb: &str, message: u64, response: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(format!(
            "/api/v9/channels/{GENERAL}/messages/{message}"
        )))
        .respond_with(response)
        .mount(server)
        .await;
}

fn refusal(status: u16, code: u32, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"code": code, "message": message}))
}

fn limited(code: Option<u32>, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(429).set_body_json(
        json!({"code": code, "message": message, "retry_after": 0.01, "global": false}),
    )
}

// The lines name the request's IDs and the answer's kind, never the text or what Discord sent.
#[tokio::test]
async fn the_edit_and_delete_logs_hold_ids_and_kinds_only() {
    let logs = Logs::capture();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let server = MockServer::start().await;
    let page: Vec<Value> = [
        BLOCKED, TAKEN, REFUSED, KEPT, FORBIDDEN, GONE, LIMITED, THROTTLED, REMOVED,
    ]
    .map(|id| mine(id, "leak-old-text", None))
    .into();
    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{GENERAL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;
    let automod = refusal(400, 200_000, "leak-automod-reason");
    answer(&server, "PATCH", BLOCKED, automod).await;
    let taken = mine(
        TAKEN,
        "leak-answer-text",
        Some("2026-10-11T12:05:00.000000+00:00"),
    );
    let taken = ResponseTemplate::new(200).set_body_json(taken);
    answer(&server, "PATCH", TAKEN, taken).await;
    answer(
        &server,
        "PATCH",
        REFUSED,
        refusal(400, 50_006, "leak-edit-refusal"),
    )
    .await;
    answer(
        &server,
        "DELETE",
        KEPT,
        refusal(403, 50_013, "leak-delete-refusal"),
    )
    .await;
    answer(&server, "DELETE", REMOVED, ResponseTemplate::new(204)).await;
    let forbidden = refusal(403, 50_013, "leak-missing-permissions");
    answer(&server, "PATCH", FORBIDDEN, forbidden).await;
    answer(&server, "PATCH", GONE, refusal(404, 10_008, "leak-unknown")).await;
    let announcement = limited(Some(20_022), "leak-edit-limit");
    answer(&server, "PATCH", LIMITED, announcement).await;
    answer(
        &server,
        "PATCH",
        THROTTLED,
        limited(None, "leak-rate-limit"),
    )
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
            Token::new("edit-log-test-token.secret".to_owned()),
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
    account
        .load_messages(Snowflake::new(GENERAL), MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let channel = Snowflake::new(GENERAL);
    let blocked = account
        .edit_message(channel, Snowflake::new(BLOCKED), "leak-saved-text")
        .await;
    assert!(
        matches!(blocked, Err(EditError::MessageBlocked { .. })),
        "{blocked:?}"
    );
    let taken = account
        .edit_message(channel, Snowflake::new(TAKEN), "leak-saved-text")
        .await;
    assert!(taken.is_ok(), "{taken:?}");
    let refused = account
        .edit_message(channel, Snowflake::new(REFUSED), "leak-saved-text")
        .await;
    assert!(
        matches!(
            refused,
            Err(EditError::Request(RequestError::Discord { .. }))
        ),
        "{refused:?}"
    );
    let kept = account.delete_message(channel, Snowflake::new(KEPT)).await;
    assert!(
        matches!(kept, Err(RequestError::Discord { .. })),
        "{kept:?}"
    );
    let removed = account
        .delete_message(channel, Snowflake::new(REMOVED))
        .await;
    assert!(removed.is_ok(), "{removed:?}");
    type Expected = fn(&EditError) -> bool;
    let refusals: [(u64, Expected); 4] = [
        (FORBIDDEN, |err| matches!(err, EditError::Forbidden)),
        (GONE, |err| matches!(err, EditError::Deleted)),
        (LIMITED, |err| matches!(err, EditError::TooManyEdits { .. })),
        (THROTTLED, |err| {
            matches!(err, EditError::RateLimited { .. })
        }),
    ];
    for (message, expected) in refusals {
        let refused = account
            .edit_message(channel, Snowflake::new(message), "leak-saved-text")
            .await;
        assert!(refused.as_ref().is_err_and(expected), "{refused:?}");
    }
    account.close();

    let text = logs.text();
    let outcome = |name: &str, message: u64| {
        let line = text
            .lines()
            .find(|line| {
                line.contains("akari_core::account::edits")
                    && line.contains(&format!(" {name} "))
                    && line.contains(&format!("channel_id={GENERAL}"))
                    && line.contains(&format!("message_id={message}"))
            })
            .unwrap_or_else(|| panic!("no {name} line for {message}: {text}"));
        let (_, value) = line
            .split_once("outcome=")
            .unwrap_or_else(|| panic!("no outcome: {line}"));
        value.trim_matches('"').to_owned()
    };
    let kinds = [
        outcome("edit", BLOCKED),
        outcome("edit", TAKEN),
        outcome("edit", REFUSED),
        outcome("delete", KEPT),
        outcome("delete", REMOVED),
        outcome("edit", FORBIDDEN),
        outcome("edit", GONE),
        outcome("edit", LIMITED),
        outcome("edit", THROTTLED),
    ];
    for kind in &kinds {
        assert!(
            !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "not a kind: {kind}"
        );
    }
    assert_eq!(
        kinds,
        [
            "message_blocked",
            "done",
            "discord",
            "discord",
            "done",
            "forbidden",
            "deleted",
            "too_many_edits",
            "rate_limited",
        ]
    );
    assert!(!text.contains("leak-"), "{text}");
    assert!(!text.contains("edit-log-test-token"), "{text}");
}
