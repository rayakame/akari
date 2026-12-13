// Each test crate uses a different subset of these helpers.
#![allow(dead_code)]

pub mod gateway;
pub mod gif;
pub mod remote_auth;

use std::sync::{Arc, Condvar, Mutex, PoisonError};

use akari_core::model::{Snowflake, UserMarker};
use akari_core::properties::{Arch, ClientBuild, ClientProperties, DesktopOs, HostInfo};
use akari_core::state::{StoreEvent, Subscription};
use akari_core::{Account, DiscordClient, Endpoints, Token, TokenStore, TokenStoreError};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_tungstenite::WebSocketStream;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub struct NotifyRespond {
    pub arrived: Arc<Notify>,
    pub response: ResponseTemplate,
}

impl Respond for NotifyRespond {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.arrived.notify_one();
        self.response.clone()
    }
}

pub struct HeldRelease(Arc<(Mutex<bool>, Condvar)>);

impl HeldRelease {
    pub fn release(&self) {
        let mut open = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        *open = true;
        self.0.1.notify_all();
    }
}

impl Drop for HeldRelease {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct HeldRespond {
    arrived: Arc<Notify>,
    gate: Arc<(Mutex<bool>, Condvar)>,
    response: ResponseTemplate,
}

impl HeldRespond {
    pub fn new(response: ResponseTemplate) -> (Self, Arc<Notify>, HeldRelease) {
        let arrived = Arc::new(Notify::new());
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                arrived: arrived.clone(),
                gate: Arc::clone(&gate),
                response,
            },
            arrived,
            HeldRelease(gate),
        )
    }
}

impl Respond for HeldRespond {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.arrived.notify_one();
        let (mutex, cvar) = &*self.gate;
        let mut open = mutex.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = std::time::Instant::now() + gateway::WAIT;
        while !*open {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let (guard, waited) = cvar
                .wait_timeout(open, left)
                .unwrap_or_else(PoisonError::into_inner);
            open = guard;
            if waited.timed_out() {
                break;
            }
        }
        // A release that never comes fails the request instead of answering as if it had.
        if *open {
            self.response.clone()
        } else {
            ResponseTemplate::new(500)
        }
    }
}

pub struct TempDir(std::path::PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "akari-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn refusal(status: u16, code: u32, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"code": code, "message": message}))
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

pub fn message_json(id: u64, channel_id: u64, content: &str) -> Value {
    json!({
        "id": id.to_string(),
        "type": 0,
        "content": content,
        "channel_id": channel_id.to_string(),
        "author": {
            "id": "100000000000000002",
            "username": "mira",
            "global_name": "Mira",
            "avatar": null,
            "discriminator": "0",
            "public_flags": 0
        },
        "attachments": [],
        "embeds": [],
        "mentions": [],
        "mention_roles": [],
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "timestamp": "2026-10-11T12:00:00.000000+00:00",
        "edited_timestamp": null,
        "flags": 0,
        "components": []
    })
}

pub struct NoStore;

impl TokenStore for NoStore {
    fn load(&self, _: Snowflake<UserMarker>) -> Result<Option<Token>, TokenStoreError> {
        Ok(None)
    }
    fn save(&self, _: Snowflake<UserMarker>, _: &Token) -> Result<(), TokenStoreError> {
        Ok(())
    }
    fn delete(&self, _: Snowflake<UserMarker>) -> Result<(), TokenStoreError> {
        Ok(())
    }
}

pub fn properties() -> ClientProperties {
    let host = HostInfo {
        os: DesktopOs::MacOs,
        os_version: "26.0.0".to_owned(),
        kernel_release: "25.0.0".to_owned(),
        arch: Arch::Arm64,
        system_locale: "en-US".to_owned(),
    };
    ClientProperties::desktop(&host, &ClientBuild::current(DesktopOs::MacOs))
}

pub async fn rest_server() -> MockServer {
    let server = MockServer::builder().start().await;
    Mock::given(method("GET"))
        .and(path("/api/v9/experiments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fingerprint": "fp.1"})))
        .mount(&server)
        .await;
    server
}

pub fn client(rest: &MockServer, remote_auth: &remote_auth::RemoteAuthServer) -> DiscordClient {
    let endpoints = Endpoints {
        api: format!("{}/api/v9/", rest.uri()),
        remote_auth: remote_auth.url(),
        allow_plaintext: true,
        ..Endpoints::default()
    };
    DiscordClient::with_endpoints(properties(), Arc::new(NoStore), endpoints)
        .unwrap_or_else(|err| panic!("client setup failed: {err}"))
}

pub async fn online_account(
    api: &str,
    token: &str,
    user_id: u64,
) -> (Account, Subscription, WebSocketStream<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("bind failed: {err}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("no address: {err}"));
    let endpoints = Endpoints {
        gateway: format!("ws://{address}/"),
        api: api.to_owned(),
        allow_plaintext: true,
        ..Endpoints::default()
    };
    let client = DiscordClient::with_endpoints(properties(), Arc::new(NoStore), endpoints)
        .unwrap_or_else(|err| panic!("client setup failed: {err}"));
    let account = client
        .account(Token::new(token.to_owned()), Snowflake::new(user_id))
        .unwrap_or_else(|err| panic!("{err}"));
    let subscription = account.store().subscribe();
    account.connect().unwrap_or_else(|err| panic!("{err}"));
    let mut ws = gateway::accept(&listener).await;
    assert_eq!(gateway::handshake(&mut ws).await["op"], 2);
    let mut ready: Value = serde_json::from_str(include_str!("../fixtures/ready.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    ready["d"]["resume_gateway_url"] = format!("ws://{address}/resume").into();
    gateway::send(&mut ws, ready).await;
    gateway::until(&subscription, |event| matches!(event, StoreEvent::Ready)).await;
    (account, subscription, ws)
}
