use std::sync::Arc;
use std::time::Duration;

use akari_core::model::UserId;
use wiremock::{Mock, ResponseTemplate};

use super::support::{
    Call, MemoryStore, USER, block_on, host, local_client, rest_endpoints, token,
    unreachable_client, unreachable_endpoints,
};
use crate::client::DiscordClient;
use crate::errors::{ClientError, LogoutError, NetworkErrorKind, TokenStoreError};
use crate::runtime::{run, runtime, start};
use crate::{Endpoints, enable_logging};

#[test]
fn plaintext_and_malformed_endpoints_are_rejected() {
    let store = Arc::new(MemoryStore::default());
    let plaintext = Endpoints {
        api: "http://127.0.0.1:9/api/v9/".to_owned(),
        ..unreachable_endpoints()
    };
    let malformed = Endpoints {
        gateway: "not a url".to_owned(),
        ..unreachable_endpoints()
    };

    let plaintext = DiscordClient::with_endpoints(host(), store.clone(), plaintext, None, None);
    let malformed = DiscordClient::with_endpoints(host(), store, malformed, None, None);

    assert!(
        matches!(&plaintext, Err(ClientError::InvalidEndpoint { name }) if name == "api"),
        "{:?}",
        plaintext.err()
    );
    assert!(
        matches!(&malformed, Err(ClientError::InvalidEndpoint { name }) if name == "gateway"),
        "{:?}",
        malformed.err()
    );
}

#[test]
fn every_client_shares_one_runtime() {
    let first = unreachable_client(Arc::new(MemoryStore::default()));
    let second = unreachable_client(Arc::new(MemoryStore::default()));

    assert!(std::ptr::eq(first.runtime(), second.runtime()));
}

#[test]
fn tokens_round_trip_through_the_host_store() {
    let store = Arc::new(MemoryStore::default());
    let client = unreachable_client(store.clone());

    block_on(client.save_token(USER, token("first.token"))).unwrap();
    let loaded = block_on(client.load_token(USER)).unwrap().unwrap();
    block_on(client.save_token(UserId::new(7), loaded)).unwrap();

    assert_eq!(store.token(USER).as_deref(), Some("first.token"));
    assert_eq!(store.token(UserId::new(7)).as_deref(), Some("first.token"));
    assert_eq!(
        block_on(client.load_token(UserId::new(8)))
            .unwrap()
            .map(|_| ()),
        None
    );
}

#[test]
fn host_store_errors_keep_their_kind() {
    let store = Arc::new(MemoryStore::default());
    let client = unreachable_client(store.clone());

    *super::support::lock(&store.fail) = Some(TokenStoreError::Unavailable);
    let unavailable = block_on(client.load_token(USER)).map(|_| ());
    *super::support::lock(&store.fail) = Some(TokenStoreError::Backend {
        message: "keychain said no".to_owned(),
    });
    let backend = block_on(client.save_token(USER, token("t"))).map(|_| ());
    let unexpected = TokenStoreError::from(uniffi::UnexpectedUniFFICallbackError::new("boom"));

    assert_eq!(unavailable, Err(TokenStoreError::Unavailable));
    assert_eq!(
        backend,
        Err(TokenStoreError::Backend {
            message: "keychain said no".to_owned()
        })
    );
    assert!(
        matches!(&unexpected, TokenStoreError::Backend { message } if message.contains("boom")),
        "{unexpected:?}"
    );
}

#[tokio::test]
async fn forget_account_deletes_the_token_without_a_request() {
    let server = super::support::mock_server().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let store = MemoryStore::with(USER, "rejected.token");
    let client = local_client(rest_endpoints(&server), store.clone());

    client.forget_account(USER).await.unwrap();

    assert_eq!(store.token(USER), None);
    assert_eq!(store.calls(), [Call::Delete(USER.get())]);
}

#[tokio::test]
async fn end_session_posts_logout_with_that_token_and_keeps_the_store() {
    use wiremock::matchers::{body_json, header, method, path};
    let server = super::support::rest_server().await;
    Mock::given(method("POST"))
        .and(path("/api/v9/auth/logout"))
        .and(header("authorization", "session.token"))
        .and(body_json(serde_json::json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let store = MemoryStore::with(USER, "stored.token");
    let client = local_client(rest_endpoints(&server), store.clone());

    client.end_session(token("session.token")).await.unwrap();

    assert_eq!(store.token(USER).as_deref(), Some("stored.token"));
    assert!(store.calls().is_empty(), "{:?}", store.calls());
}

#[tokio::test]
async fn end_session_counts_a_rejected_token_as_done() {
    use wiremock::matchers::{method, path};
    let server = super::support::rest_server().await;
    Mock::given(method("POST"))
        .and(path("/api/v9/auth/logout"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(serde_json::json!({"message": "401: Unauthorized", "code": 0})),
        )
        .mount(&server)
        .await;
    let client = local_client(rest_endpoints(&server), Arc::new(MemoryStore::default()));

    assert_eq!(client.end_session(token("old.token")).await, Ok(()));
}

#[tokio::test]
async fn end_session_reports_rate_limits_and_network_errors() {
    use wiremock::matchers::{method, path};
    let server = super::support::rest_server().await;
    Mock::given(method("POST"))
        .and(path("/api/v9/auth/logout"))
        .respond_with(ResponseTemplate::new(429).set_body_json(
            serde_json::json!({"message": "You are being rate limited.", "retry_after": 2.5, "global": false}),
        ))
        .mount(&server)
        .await;
    let limited = local_client(rest_endpoints(&server), Arc::new(MemoryStore::default()));
    let unreachable = unreachable_client(Arc::new(MemoryStore::default()));

    assert!(matches!(
        limited.end_session(token("t")).await,
        Err(LogoutError::RateLimited {
            retry_after: Some(_)
        })
    ));
    assert_eq!(
        unreachable.end_session(token("t")).await,
        Err(LogoutError::Network {
            kind: NetworkErrorKind::Connect
        })
    );
}

#[test]
fn logout_deletes_the_token_when_discord_is_unreachable() {
    let store = MemoryStore::with(USER, "stored.token");
    let client = unreachable_client(store.clone());

    let result = block_on(client.logout(USER));

    assert_eq!(
        result,
        Err(LogoutError::Network {
            kind: NetworkErrorKind::Connect
        })
    );
    assert_eq!(store.token(USER), None);
    assert!(store.calls().contains(&Call::Delete(USER.get())));
}

#[test]
fn async_methods_work_without_a_tokio_context() {
    let store = MemoryStore::with(USER, "stored.token");
    let client = unreachable_client(store.clone());

    let loaded = std::thread::spawn(move || {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let loaded = block_on(client.load_token(USER)).map(|token| token.is_some());
        let logout = block_on(client.logout(USER));
        (loaded, logout)
    })
    .join()
    .unwrap();

    assert_eq!(loaded.0, Ok(true));
    assert!(
        matches!(loaded.1, Err(LogoutError::Network { .. })),
        "{:?}",
        loaded.1
    );
}

#[test]
fn a_panic_in_run_reaches_the_awaiting_caller() {
    let runtime = runtime().unwrap();

    let caught = std::panic::catch_unwind(|| {
        block_on(run(runtime, async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            panic!("boom in the task");
        }))
    });

    let payload = caught.unwrap_err();
    let message = payload
        .downcast_ref::<&str>()
        .map(ToString::to_string)
        .or_else(|| payload.downcast_ref::<String>().cloned());
    assert_eq!(message.as_deref(), Some("boom in the task"));
}

#[test]
fn enable_logging_rejects_a_bad_filter() {
    assert_eq!(
        enable_logging("akari_core=nonsense[".to_owned()),
        Err(ClientError::InvalidLogFilter)
    );
}

#[test]
fn concurrent_first_starts_build_one_runtime() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, OnceLock};

    let cell = Box::leak(Box::new(OnceLock::new()));
    let builds = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(8));
    let callers: Vec<_> = (0..8)
        .map(|_| {
            let (cell, builds, barrier) = (&*cell, builds.clone(), barrier.clone());
            std::thread::spawn(move || {
                // Inside an async context, where dropping a spare runtime panics.
                let local = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap();
                local.block_on(async {
                    barrier.wait();
                    start(cell, || {
                        builds.fetch_add(1, Ordering::SeqCst);
                        tokio::runtime::Builder::new_multi_thread()
                            .worker_threads(1)
                            .build()
                    })
                    .map(|runtime| std::ptr::from_ref(runtime) as usize)
                })
            })
        })
        .collect();

    let started: Vec<_> = callers
        .into_iter()
        .map(|caller| caller.join().expect("a caller panicked").unwrap())
        .collect();

    assert_eq!(builds.load(Ordering::SeqCst), 1);
    assert!(started.iter().all(|runtime| *runtime == started[0]));
}

#[tokio::test]
async fn warm_up_returns_at_once() {
    use wiremock::matchers::{method, path};
    let server = super::support::rest_server().await;
    Mock::given(method("GET"))
        .and(path("/api/v9/gateway"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(2)))
        .expect(1)
        .mount(&server)
        .await;
    let client = local_client(
        rest_endpoints(&server),
        MemoryStore::with(USER, "stored.token"),
    );

    let started = std::time::Instant::now();
    client.warm_up();
    let returned = started.elapsed();
    tokio::time::timeout(Duration::from_secs(1), async {
        while server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    assert!(returned < Duration::from_millis(500), "{returned:?}");
}

#[test]
fn the_host_sends_the_macos_version_and_its_kernel_gives_the_sdk_version() {
    use akari_core::properties::{Arch, ClientBuild, ClientProperties, DesktopOs};

    let host = host().into_core(DesktopOs::MacOs, Arch::Arm64);
    let properties = ClientProperties::desktop(&host, &ClientBuild::current(DesktopOs::MacOs));

    assert_eq!(properties.os_version, "26.0.0");
    assert_eq!(properties.os_sdk_version.as_deref(), Some("25"));
    assert_eq!(properties.system_locale, "en-US");
}
