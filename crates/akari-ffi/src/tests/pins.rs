use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::fake::{FakeGateway, GENERAL, MESSAGE, events_until, fixture, online};
use super::gateway::send;
use super::support::{USER, token};
use crate::account::Account;
use crate::errors::{PinError, RequestError};
use crate::records::{PinsPage, PinsState};
use crate::subscription::{StoreEvent, StoreSubscription};

const PINNED_AT: &str = "2026-10-02T09:30:00.250000+00:00";
const PINNED_MILLIS: u64 = 1_790_933_400_250;

struct Pinning {
    account: Arc<Account>,
    subscription: Arc<StoreSubscription>,
    server: MockServer,
    ws: WebSocketStream<TcpStream>,
}

fn message_json() -> Value {
    let mut message = fixture(include_str!(
        "../../../akari-core/tests/fixtures/message_create.json"
    ));
    message.as_object_mut().unwrap().remove("nonce");
    message
}

async fn pinning() -> Pinning {
    let server = super::support::mock_server().await;
    let gateway = FakeGateway::start().await;
    let account = gateway
        .client_with_api(&format!("{}/api/v9/", server.uri()))
        .account(token("t"), USER)
        .unwrap();
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut ws = gateway.serve_ready().await;
    events_until(&subscription, online).await;
    account.view_channel(GENERAL);
    send(
        &mut ws,
        json!({"op": 0, "s": 2, "t": "MESSAGE_CREATE", "d": message_json()}),
    )
    .await;
    events_until(&subscription, |event| {
        matches!(event, StoreEvent::MessageInserted { .. })
    })
    .await;
    Pinning {
        account,
        subscription,
        server,
        ws,
    }
}

impl Pinning {
    async fn answer(&self, verb: &str, path: &str, answer: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path_regex(path))
            .respond_with(answer)
            .mount(&self.server)
            .await;
    }

    fn pins(&self) -> PinsPage {
        self.account.store().pins(GENERAL)
    }

    async fn pins_changed(&self) {
        events_until(&self.subscription, |event| {
            *event
                == StoreEvent::PinsChanged {
                    channel_id: GENERAL,
                }
        })
        .await;
    }
}

fn listed(more: bool) -> ResponseTemplate {
    let mut message = message_json();
    message["pinned"] = true.into();
    message["content"] = "**pinned** text".into();
    ResponseTemplate::new(200).set_body_json(json!({
        "items": [{"pinned_at": PINNED_AT, "message": message}],
        "has_more": more,
    }))
}

#[tokio::test]
async fn a_page_of_pins_crosses_as_records_with_their_times_and_formatted_text() {
    let pinning = pinning().await;
    assert_eq!(pinning.pins().state, PinsState::NotLoaded);
    pinning.answer("GET", "/pins$", listed(true)).await;

    pinning.account.load_pins(GENERAL).await.unwrap();
    pinning.pins_changed().await;

    let page = pinning.pins();
    assert_eq!(page.state, PinsState::Loaded);
    assert!(page.has_more);
    assert_eq!(page.items.len(), 1);
    let item = &page.items[0];
    assert_eq!(item.message.id, MESSAGE);
    assert_eq!(item.message.content, "**pinned** text");
    assert!(item.message.pinned);
    assert_eq!(item.message.formatted.blocks.len(), 1);
    assert_eq!(
        item.pinned_at,
        UNIX_EPOCH + Duration::from_millis(PINNED_MILLIS)
    );
    let actions = pinning.account.store().message_actions(GENERAL, MESSAGE);
    assert!(actions.unpin);
    pinning.account.close();
}

#[tokio::test]
async fn a_failed_first_load_reads_failed_and_the_next_page_follows() {
    let pinning = pinning().await;
    pinning
        .answer("GET", "/pins$", ResponseTemplate::new(500))
        .await;

    let failed = pinning.account.load_pins(GENERAL).await;

    assert_eq!(failed, Err(RequestError::ServerError { status: 500 }));
    assert_eq!(pinning.pins().state, PinsState::Failed);
    assert!(pinning.pins().items.is_empty());
    pinning.server.reset().await;
    pinning.answer("GET", "/pins$", listed(true)).await;
    pinning.account.load_pins(GENERAL).await.unwrap();
    pinning.account.load_more_pins(GENERAL).await.unwrap();
    let asked: Vec<String> = pinning
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter_map(|request| request.url.query().map(str::to_owned))
        .collect();
    assert_eq!(
        asked,
        ["limit=25", "limit=25&before=2026-10-02T09%3A30%3A00.250Z"]
    );
    pinning.account.close();
}

#[tokio::test]
async fn pinning_and_unpinning_cross_with_their_errors() {
    let pinning = pinning().await;
    pinning
        .answer(
            "PUT",
            "/pins/",
            ResponseTemplate::new(400).set_body_json(
                json!({"message": "Maximum number of pins reached (250)", "code": 30003}),
            ),
        )
        .await;

    let too_many = pinning.account.pin(GENERAL, MESSAGE).await;
    let not_pinned = pinning.account.unpin(GENERAL, MESSAGE).await;

    assert_eq!(too_many, Err(PinError::TooMany { limit: 250 }));
    assert_eq!(
        not_pinned,
        Err(PinError::Request {
            error: RequestError::InvalidRequest
        })
    );
    assert!(too_many.unwrap_err().to_string().contains("250"));
    pinning.account.close();
}

#[test]
fn every_pin_error_crosses_with_what_the_ui_says() {
    use akari_core::PinError as Core;

    let cases = [
        (
            Core::TooMany { limit: 250 },
            PinError::TooMany { limit: 250 },
        ),
        (Core::Archived, PinError::Archived),
        (Core::SystemMessage, PinError::SystemMessage),
        (Core::WrongChannel, PinError::WrongChannel),
        (Core::Forbidden, PinError::Forbidden),
        (Core::Gone, PinError::Gone),
        (
            Core::Request(akari_core::RequestError::ServerError { status: 502 }),
            PinError::Request {
                error: RequestError::ServerError { status: 502 },
            },
        ),
    ];
    for (core, expected) in cases {
        assert_eq!(PinError::from(core), expected);
    }
}

// Answers once the test lets it, on the server's own thread; a dropped sender lets it too.
struct Held(Mutex<mpsc::Receiver<()>>, ResponseTemplate);

impl Respond for Held {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        if let Ok(gate) = self.0.lock() {
            let _ = gate.recv();
        }
        self.1.clone()
    }
}

#[tokio::test]
async fn a_page_on_its_way_reads_loading() {
    let pinning = pinning().await;
    let (release, gate) = mpsc::channel();
    Mock::given(method("GET"))
        .and(path_regex("/pins$"))
        .respond_with(Held(Mutex::new(gate), listed(false)))
        .mount(&pinning.server)
        .await;
    let account = Arc::clone(&pinning.account);

    let loading = tokio::spawn(async move { account.load_pins(GENERAL).await });
    pinning.pins_changed().await;
    let state = pinning.pins().state;
    release.send(()).unwrap();

    // Akari's runtime runs the load past an abort: it ends here, while this test has the server.
    loading.await.unwrap().unwrap();
    assert_eq!(state, PinsState::Loading);
    pinning.account.close();
}

#[tokio::test]
async fn acking_pins_takes_the_dot_and_says_so() {
    let mut pinning = pinning().await;
    pinning
        .answer("POST", "/pins/ack$", ResponseTemplate::new(204))
        .await;
    send(
        &mut pinning.ws,
        json!({"op": 0, "s": 3, "t": "CHANNEL_PINS_UPDATE", "d": {
            "channel_id": GENERAL.get().to_string(), "last_pin_timestamp": PINNED_AT,
        }}),
    )
    .await;
    events_until(&pinning.subscription, |event| {
        matches!(event, StoreEvent::PinsUnreadChanged { .. })
    })
    .await;
    assert!(pinning.account.store().pins_unread(GENERAL));

    pinning.account.ack_pins(GENERAL);

    assert!(!pinning.account.store().pins_unread(GENERAL));
    events_until(&pinning.subscription, |event| {
        *event
            == StoreEvent::PinsUnreadChanged {
                channel_id: GENERAL,
            }
    })
    .await;
    pinning.account.close();
}

#[tokio::test]
async fn reading_an_evicted_pin_logs_parsed_on_read() {
    use akari_core::MessagePreparer;
    use std::io::Write;
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);
    struct Guard(Arc<Mutex<Vec<u8>>>);
    impl Write for Guard {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Buffer {
        type Writer = Guard;
        fn make_writer(&'a self) -> Self::Writer {
            Guard(Arc::clone(&self.0))
        }
    }

    let pinning = pinning().await;
    let mut first = message_json();
    first["id"] = "400000000000000001".into();
    first["pinned"] = true.into();
    first["content"] = "**first**".into();
    let mut second = message_json();
    second["id"] = "400000000000000002".into();
    second["pinned"] = true.into();
    second["content"] = "**second**".into();
    pinning
        .answer(
            "GET",
            "/pins$",
            ResponseTemplate::new(200).set_body_json(json!({
                "items": [
                    {"pinned_at": PINNED_AT, "message": first},
                    {"pinned_at": "2026-10-02T09:29:00.000000+00:00", "message": second},
                ],
                "has_more": false,
            })),
        )
        .await;
    pinning.account.load_pins(GENERAL).await.unwrap();

    let core = pinning.account.store().core().clone();
    let items: Vec<_> = core
        .pins(GENERAL)
        .items
        .into_iter()
        .map(|item| item.message)
        .collect();
    let small = crate::contents::Contents::with_capacity(1);
    small.prepare(&items);
    let store = crate::store::Store::new(core, small, crate::runtime::runtime().unwrap());

    let buf = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(Buffer(Arc::clone(&buf)))
        .finish();
    let _page = tracing::subscriber::with_default(subscriber, || store.pins(GENERAL));

    assert!(store.content_stats().misses > 0);
    let output = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
    assert!(
        output.contains("akari_ffi::content")
            && output.contains("parsed on read")
            && output.contains(&format!("channel_id={}", GENERAL.get())),
        "expected parsed on read log, got: {output:?}"
    );
    pinning.account.close();
}
