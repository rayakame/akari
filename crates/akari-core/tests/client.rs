mod support;

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akari_core::auth::LogoutError;
use akari_core::model::{Snowflake, UserMarker};
use akari_core::{DiscordClient, Endpoints, Token, TokenStore, TokenStoreError};
use serde_json::json;
use support::NotifyRespond;
use support::gateway::WAIT;
use tokio::sync::Notify;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACCOUNT: Snowflake<UserMarker> = Snowflake::new(100_000_000_000_000_001);

#[derive(Default)]
struct MemoryStore {
    tokens: Mutex<HashMap<u64, String>>,
}

impl MemoryStore {
    fn holds(&self, account: Snowflake<UserMarker>) -> bool {
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&account.get())
    }
}

impl TokenStore for MemoryStore {
    fn load(&self, account: Snowflake<UserMarker>) -> Result<Option<Token>, TokenStoreError> {
        Ok(self
            .tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&account.get())
            .map(|token| Token::new(token.clone())))
    }

    fn save(&self, account: Snowflake<UserMarker>, token: &Token) -> Result<(), TokenStoreError> {
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account.get(), token.expose().to_owned());
        Ok(())
    }

    fn delete(&self, account: Snowflake<UserMarker>) -> Result<(), TokenStoreError> {
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&account.get());
        Ok(())
    }
}

fn client_with(api: String, store: Arc<dyn TokenStore>) -> DiscordClient {
    let endpoints = Endpoints {
        api,
        allow_plaintext: true,
        ..Endpoints::default()
    };
    DiscordClient::with_endpoints(support::properties(), store, endpoints)
        .unwrap_or_else(|err| panic!("client setup failed: {err}"))
}

fn client(server: &MockServer, store: Arc<dyn TokenStore>) -> DiscordClient {
    client_with(format!("{}/api/v9/", server.uri()), store)
}

#[tokio::test]
async fn saved_tokens_load_back() {
    let client = client_with(
        "http://127.0.0.1:9/api/v9/".to_owned(),
        Arc::new(MemoryStore::default()),
    );

    client
        .save_token(ACCOUNT, &Token::new("abc".to_owned()))
        .await
        .unwrap();

    let token = client.load_token(ACCOUNT).await.unwrap();
    assert_eq!(token.as_ref().map(Token::expose), Some("abc"));
    assert!(
        client
            .load_token(Snowflake::new(2))
            .await
            .unwrap()
            .is_none()
    );
}

struct BlockingStore {
    signal: Mutex<mpsc::Receiver<()>>,
}

impl TokenStore for BlockingStore {
    fn load(&self, _: Snowflake<UserMarker>) -> Result<Option<Token>, TokenStoreError> {
        // Only arrives if another task can run while this call blocks.
        self.signal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| TokenStoreError::Backend("blocked the runtime".to_owned()))?;
        Ok(None)
    }

    fn save(&self, _: Snowflake<UserMarker>, _: &Token) -> Result<(), TokenStoreError> {
        Ok(())
    }

    fn delete(&self, _: Snowflake<UserMarker>) -> Result<(), TokenStoreError> {
        Ok(())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn store_calls_run_off_the_runtime_thread() {
    let (send, receive) = mpsc::channel();
    let store = BlockingStore {
        signal: Mutex::new(receive),
    };
    let client = client_with("http://127.0.0.1:9/api/v9/".to_owned(), Arc::new(store));

    let signal = tokio::spawn(async move { send.send(()) });
    let loaded = client.load_token(ACCOUNT).await;

    assert!(loaded.is_ok(), "{loaded:?}");
    assert!(
        tokio::time::timeout(WAIT, signal)
            .await
            .expect("signal task timed out")
            .unwrap()
            .is_ok()
    );
}

#[tokio::test]
async fn logout_ends_the_session_and_deletes_the_token() {
    let server = MockServer::builder().start().await;
    Mock::given(method("POST"))
        .and(path("/api/v9/auth/logout"))
        .and(header("authorization", "stored-token"))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    let client = client(&server, store.clone());
    client
        .save_token(ACCOUNT, &Token::new("stored-token".to_owned()))
        .await
        .unwrap();

    client.logout(ACCOUNT).await.unwrap();

    assert!(!store.holds(ACCOUNT));
}

#[tokio::test]
async fn logout_with_a_dead_token_still_succeeds() {
    let server = MockServer::builder().start().await;
    Mock::given(path("/api/v9/auth/logout"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"message": "401: Unauthorized", "code": 0})),
        )
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    let client = client(&server, store.clone());
    client
        .save_token(ACCOUNT, &Token::new("dead".to_owned()))
        .await
        .unwrap();

    client.logout(ACCOUNT).await.unwrap();

    assert!(!store.holds(ACCOUNT));
}

#[tokio::test]
async fn logout_offline_deletes_the_token_and_reports_the_network() {
    let store = Arc::new(MemoryStore::default());
    let client = client_with("http://127.0.0.1:1/api/v9/".to_owned(), store.clone());
    client
        .save_token(ACCOUNT, &Token::new("offline".to_owned()))
        .await
        .unwrap();

    let err = client.logout(ACCOUNT).await.unwrap_err();

    assert!(matches!(err, LogoutError::Network(_)), "{err:?}");
    assert!(!store.holds(ACCOUNT));
}

#[tokio::test]
async fn logout_without_a_token_is_not_logged_in() {
    let server = MockServer::builder().start().await;
    let client = client(&server, Arc::new(MemoryStore::default()));

    let err = client.logout(ACCOUNT).await.unwrap_err();

    assert!(matches!(err, LogoutError::NotLoggedIn));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn end_session_logs_out_a_token_without_touching_the_store() {
    let server = MockServer::builder().start().await;
    Mock::given(method("POST"))
        .and(path("/api/v9/auth/logout"))
        .and(header("authorization", "replaced-token"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    let client = client(&server, store.clone());
    client
        .save_token(ACCOUNT, &Token::new("current-token".to_owned()))
        .await
        .unwrap();

    client
        .end_session(&Token::new("replaced-token".to_owned()))
        .await
        .unwrap();

    assert!(store.holds(ACCOUNT));
}

#[tokio::test]
async fn ending_an_already_dead_session_succeeds() {
    let server = MockServer::builder().start().await;
    Mock::given(path("/api/v9/auth/logout"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"message": "401: Unauthorized", "code": 0})),
        )
        .mount(&server)
        .await;
    let client = client(&server, Arc::new(MemoryStore::default()));

    assert!(
        client
            .end_session(&Token::new("dead".to_owned()))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn forget_account_deletes_the_token_without_a_request() {
    let server = MockServer::builder().start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    let client = client(&server, store.clone());
    client
        .save_token(ACCOUNT, &Token::new("rejected.token".to_owned()))
        .await
        .unwrap();

    client.forget_account(ACCOUNT).await.unwrap();

    assert!(!store.holds(ACCOUNT));
}

const CHANNEL: u64 = 300_000_000_000_000_002;

async fn mount_gateway(server: &MockServer, delay: Duration) -> Arc<Notify> {
    let arrived = Arc::new(Notify::new());
    Mock::given(method("GET"))
        .and(path("/api/v9/gateway"))
        .respond_with(NotifyRespond {
            arrived: arrived.clone(),
            response: ResponseTemplate::new(200)
                .set_body_json(json!({"url": "wss://gateway.discord.gg"}))
                .set_delay(delay),
        })
        .mount(server)
        .await;
    arrived
}

async fn mount_messages(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v9/channels/{CHANNEL}/messages")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_warm_up_sends_no_token() {
    let server = MockServer::builder().start().await;
    mount_gateway(&server, Duration::ZERO).await;
    let client = client(&server, Arc::new(MemoryStore::default()));
    let account = client
        .account(Token::new("warm-up-test-token.secret".to_owned()), ACCOUNT)
        .unwrap_or_else(|err| panic!("{err}"));

    client.warm_up().await;

    let requests = server
        .received_requests()
        .await
        .unwrap_or_else(|| panic!("recording is on"));
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.url.path(), "/api/v9/gateway");
    assert!(request.headers.get("authorization").is_none());
    assert!(request.headers.get("x-fingerprint").is_none());
    assert!(request.headers.get("user-agent").is_some());
    assert!(request.headers.get("x-super-properties").is_some());
    account.close();
}

#[tokio::test]
async fn a_load_after_the_warm_up_reuses_its_connection() {
    let server = MockServer::builder().start().await;
    mount_gateway(&server, Duration::ZERO).await;
    mount_messages(&server).await;
    let client = client(&server, Arc::new(MemoryStore::default()));
    let account = client
        .account(Token::new("warm-up-test-token.secret".to_owned()), ACCOUNT)
        .unwrap_or_else(|err| panic!("{err}"));

    client.warm_up().await;
    let report = account
        .load_messages(
            Snowflake::new(CHANNEL),
            akari_core::MessageLoad::Latest { limit: 50 },
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("a page was loaded"));

    assert!(!report.new_connection, "{report:?}");
    account.close();
}

#[tokio::test]
async fn a_load_during_the_warm_up_uses_its_connection() {
    let server = MockServer::builder().start().await;
    let arrived = mount_gateway(&server, Duration::from_millis(150)).await;
    mount_messages(&server).await;
    let client = Arc::new(client(&server, Arc::new(MemoryStore::default())));
    let account = client
        .account(Token::new("warm-up-test-token.secret".to_owned()), ACCOUNT)
        .unwrap_or_else(|err| panic!("{err}"));
    let warming = tokio::spawn({
        let client = client.clone();
        async move { client.warm_up().await }
    });
    tokio::time::timeout(WAIT, arrived.notified())
        .await
        .unwrap_or_else(|_| panic!("the warm-up never arrived"));

    let report = account
        .load_messages(
            Snowflake::new(CHANNEL),
            akari_core::MessageLoad::Latest { limit: 50 },
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("a page was loaded"));
    tokio::time::timeout(WAIT, warming)
        .await
        .unwrap_or_else(|_| panic!("the warm-up never finished"))
        .unwrap_or_else(|err| panic!("{err}"));

    assert!(!report.new_connection, "{report:?}");
    account.close();
}

#[tokio::test]
async fn a_dropped_warm_up_holds_no_load() {
    let server = MockServer::builder().start().await;
    let arrived = mount_gateway(&server, Duration::from_secs(2)).await;
    mount_messages(&server).await;
    let client = client(&server, Arc::new(MemoryStore::default()));
    let account = client
        .account(Token::new("warm-up-test-token.secret".to_owned()), ACCOUNT)
        .unwrap_or_else(|err| panic!("{err}"));

    tokio::select! {
        () = client.warm_up() => panic!("warm-up finished while delayed"),
        res = tokio::time::timeout(WAIT, arrived.notified()) => {
            res.unwrap_or_else(|_| panic!("the warm-up never arrived"));
        }
    }
    let report = account
        .load_messages(
            Snowflake::new(CHANNEL),
            akari_core::MessageLoad::Latest { limit: 50 },
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("a page was loaded"));

    assert!(report.queued < Duration::from_millis(250), "{report:?}");
    account.close();
}

#[tokio::test]
async fn the_warm_up_never_fails_and_holds_a_load_briefly_at_most() {
    let server = MockServer::builder().start().await;
    // Longer than the cap on how long a load waits behind it, which the load's limit sits between.
    let arrived = mount_gateway(&server, Duration::from_millis(1500)).await;
    mount_messages(&server).await;
    let client = Arc::new(client(&server, Arc::new(MemoryStore::default())));
    let account = client
        .account(Token::new("warm-up-test-token.secret".to_owned()), ACCOUNT)
        .unwrap_or_else(|err| panic!("{err}"));
    let warming = tokio::spawn({
        let client = client.clone();
        async move { client.warm_up().await }
    });
    tokio::time::timeout(WAIT, arrived.notified())
        .await
        .unwrap_or_else(|_| panic!("the warm-up never arrived"));

    let loaded = tokio::time::timeout(
        Duration::from_secs(1),
        account.load_messages(
            Snowflake::new(CHANNEL),
            akari_core::MessageLoad::Latest { limit: 50 },
        ),
    )
    .await;
    let unreachable = client_with(
        "http://127.0.0.1:9/api/v9/".to_owned(),
        Arc::new(MemoryStore::default()),
    );
    unreachable.warm_up().await;

    assert!(matches!(loaded, Ok(Ok(_))), "{loaded:?}");
    warming.abort();
    account.close();
}
