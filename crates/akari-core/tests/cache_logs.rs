// The only test in its binary: tracing caches callsite interest process-wide, so parallel
// tests racing a thread-local subscriber can hide the logs this test checks.
mod support;

use std::sync::Arc;

use akari_core::model::Snowflake;
use akari_core::state::StoreEvent;
use akari_core::{DiscordClient, Endpoints, MessageLoad, Token};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::gateway::{Logs, accept, handshake, send, until};

const ME: u64 = 100_000_000_000_000_001;
const GENERAL: u64 = 300_000_000_000_000_002;
const TOKEN: &str = "cache-log-test-token.secret";

fn page() -> Value {
    let mut message = support::message_json(400_000_000_000_000_077, GENERAL, "secret-content-77");
    message["author"] = json!({"id": "424242424242424242", "username": "Mira-Name", "global_name": "Mira-Global",
                               "avatar": null, "discriminator": "0", "public_flags": 0});
    message["attachments"] = json!([{"id": "500", "filename": "secret-file-name.png", "size": 1,
                                     "url": "https://cdn.example/a", "proxy_url": "https://media.example/a"}]);
    json!([message])
}

fn names(ready: &Value) -> Vec<String> {
    let mut names = Vec::new();
    let mut collect = |value: &Value| {
        for key in ["name", "username", "global_name"] {
            if let Some(name) = value[key].as_str() {
                names.push(name.to_owned());
            }
        }
    };
    collect(&ready["user"]);
    for guild in ready["guilds"].as_array().into_iter().flatten() {
        collect(guild);
        collect(&guild["properties"]);
        for channel in guild["channels"].as_array().into_iter().flatten() {
            collect(channel);
        }
    }
    for user in ready["users"].as_array().into_iter().flatten() {
        collect(user);
    }
    names.retain(|name| name.len() > 3);
    names
}

#[tokio::test]
async fn the_cache_log_holds_numbers_only() {
    let logs = Logs::capture();
    let dir = support::TempDir::new("cache-logs");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let server = MockServer::builder().start().await;
    Mock::given(path(format!("/api/v9/channels/{GENERAL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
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
            .unwrap_or_else(|err| panic!("client setup failed: {err}"))
            .with_cache(dir.path().to_path_buf());
    let account = client
        .account(Token::new(TOKEN.to_owned()), Snowflake::new(ME))
        .unwrap_or_else(|err| panic!("{err}"));
    let subscription = account.store().subscribe();
    account.connect().unwrap_or_else(|err| panic!("{err}"));
    let mut ws = accept(&listener).await;
    handshake(&mut ws).await;
    let mut ready: Value = serde_json::from_str(include_str!("fixtures/ready.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    ready["d"]["resume_gateway_url"] = format!("ws://{address}/resume").into();
    let secrets = names(&ready["d"]);
    send(&mut ws, ready).await;
    until(&subscription, |event| matches!(event, StoreEvent::Ready)).await;
    account
        .load_messages(Snowflake::new(GENERAL), MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    account.flush_cache().await;
    account.close();
    drop(account);

    let again = client
        .account(Token::new(TOKEN.to_owned()), Snowflake::new(ME))
        .unwrap_or_else(|err| panic!("{err}"));
    let restored = again.store().subscribe();
    until(&restored, |event| matches!(event, StoreEvent::Restored)).await;
    again
        .load_messages(Snowflake::new(GENERAL), MessageLoad::Latest { limit: 50 })
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    again.flush_cache().await;
    again.close();
    // After close, this returns once the flusher has written close's snapshot.
    again.flush_cache().await;

    let text = logs.text();
    let cache: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("akari_core::cache"))
        .collect();
    for wanted in ["cache written", "cache opened"] {
        assert!(
            cache.iter().any(|line| line.contains(wanted)),
            "no {wanted:?}: {text}"
        );
    }
    let written: Vec<&&str> = cache
        .iter()
        .filter(|line| line.contains("cache written"))
        .collect();
    assert!(
        written.iter().all(|line| line.contains("snapshot_ms=")),
        "{text}"
    );
    // Close's write is logged even when it has nothing to write, for its snapshot time.
    let last = cache.last().copied().unwrap_or_default();
    assert!(
        last.contains("cache written") && last.contains("channels=0 windows=0 messages=0"),
        "{text}"
    );
    let mut forbidden = secrets;
    forbidden.extend(
        [
            "secret-content-77",
            "secret-file-name",
            "Mira-Name",
            "Mira-Global",
            "424242424242424242",
            "100000000000000001",
            "cache-log-test-token",
        ]
        .map(str::to_owned),
    );
    assert!(forbidden.len() > 8, "{forbidden:?}");
    for line in &cache {
        for secret in &forbidden {
            assert!(!line.contains(secret.as_str()), "{secret} in {line}");
        }
    }
    assert!(!text.contains("cache-log-test-token"), "{text}");
}
