use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request as Received, Respond, ResponseTemplate};

use super::preparer::Batches;
use super::*;
use crate::state::PinsState;
use crate::{PIN_LIMIT, PinError};

const TARGET: u64 = 400_000_000_000_000_003;
const THREAD: u64 = 300_000_000_000_000_020;
const STARTER_ROW: u64 = 400_000_000_000_000_031;
const PINS: &str = "/api/v9/channels/300000000000000002/messages/pins";
const ACK: &str = "/api/v9/channels/300000000000000002/pins/ack";
const PINNED_AT: &str = "2026-10-02T09:30:00.250000+00:00";

fn target() -> MessageId {
    Snowflake::new(TARGET)
}

fn refusal(status: u16, code: u32, text: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"message": text, "code": code}))
}

fn pin(id: u64, pinned_at: &str) -> Value {
    let mut message = message(0, id)["d"].clone();
    message["pinned"] = true.into();
    json!({"pinned_at": pinned_at, "message": message})
}

fn listed(pins: &[Value], more: bool) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"items": pins, "has_more": more}))
}

struct Online {
    account: Account,
    subscription: Subscription,
    server: MockServer,
    connection: FakeConnection,
    seq: u64,
    _fake: FakeGateway,
}

async fn pinning() -> Online {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let (account, subscription, mut connection) = sending(&mut fake, &server).await;
    connection.send(message(2, TARGET)).await;
    events_until(&subscription, &format!("MessageInserted({TARGET})")).await;
    Online {
        account,
        subscription,
        server,
        connection,
        seq: 2,
        _fake: fake,
    }
}

struct Held {
    arrived: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    answer: ResponseTemplate,
}

impl Respond for Held {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        let _ = self.arrived.send(());
        let _ = self.release.lock().unwrap().recv_timeout(WAIT);
        self.answer.clone()
    }
}

async fn arrival(signal: &std::sync::mpsc::Receiver<()>) {
    timeout(WAIT, async {
        while signal.try_recv().is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("the request never arrived");
}

impl Online {
    async fn answer(&self, verb: &str, path: &str, answer: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path_regex(path))
            .respond_with(answer)
            .mount(&self.server)
            .await;
    }

    async fn hold(
        &self,
        verb: &str,
        path: &str,
        answer: ResponseTemplate,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (arrived, on_arrival) = std::sync::mpsc::channel();
        let (release, on_release) = std::sync::mpsc::channel();
        Mock::given(method(verb))
            .and(path_regex(path))
            .respond_with(Held {
                arrived,
                release: std::sync::Mutex::new(on_release),
                answer,
            })
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&self.server)
            .await;
        (on_arrival, release)
    }

    async fn dispatch(&mut self, name: &str, data: Value) {
        self.seq += 1;
        self.connection
            .send(json!({"op": 0, "s": self.seq, "t": name, "d": data}))
            .await;
    }

    async fn events(&mut self) -> Vec<String> {
        self.seq += 1;
        sync(&mut self.connection, &self.subscription, self.seq).await
    }

    async fn lines(&self) -> Vec<String> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() != MESSAGES)
            .map(|request| {
                let query = request
                    .url
                    .query()
                    .map(|query| format!("?{query}"))
                    .unwrap_or_default();
                format!("{} {}{query}", request.method, request.url.path())
            })
            .collect()
    }

    fn listed(&self) -> Vec<u64> {
        self.account
            .store()
            .pins(general())
            .items
            .iter()
            .map(|item| item.message.id.get())
            .collect()
    }

    fn state(&self) -> PinsState {
        self.account.store().pins(general()).state
    }

    fn pinned(&self) -> bool {
        self.account
            .store()
            .message(general(), target())
            .is_some_and(|message| message.pinned)
    }
}

#[tokio::test]
async fn the_first_page_of_pins_lands_in_the_store_and_the_next_follows_it() {
    let mut online = pinning().await;
    online
        .answer(
            "GET",
            "/pins$",
            listed(&[pin(TARGET, PINNED_AT), pin(TARGET - 1, PINNED_AT)], true),
        )
        .await;

    online.account.load_pins(general()).await.unwrap();

    assert_eq!(online.listed(), [TARGET, TARGET - 1]);
    assert_eq!(online.state(), PinsState::Loaded);
    let mut events = online.events().await;
    events.retain(|event| event.starts_with("Pins"));
    assert_eq!(
        events,
        [
            format!("PinsChanged({GENERAL})"),
            format!("PinsChanged({GENERAL})"),
        ]
    );
    online.server.reset().await;
    online
        .answer(
            "GET",
            "/pins$",
            listed(&[pin(TARGET - 2, PINNED_AT)], false),
        )
        .await;

    online.account.load_more_pins(general()).await.unwrap();
    online.account.load_more_pins(general()).await.unwrap();
    online.account.load_pins(general()).await.unwrap();

    assert_eq!(
        online.lines().await,
        [format!(
            "GET {PINS}?limit=25&before=2026-10-02T09%3A30%3A00.250Z"
        )],
        "the last page, then nothing more to ask"
    );
    assert_eq!(online.listed(), [TARGET, TARGET - 1, TARGET - 2]);
    assert!(!online.account.store().pins(general()).has_more);
}

#[tokio::test]
async fn a_failed_first_page_is_told_apart_and_asked_again() {
    let online = pinning().await;
    online
        .answer("GET", "/pins$", ResponseTemplate::new(500))
        .await;

    let failed = online.account.load_pins(general()).await;

    assert!(
        matches!(failed, Err(RequestError::ServerError { status: 500 })),
        "{failed:?}"
    );
    assert_eq!(online.state(), PinsState::Failed);
    assert!(online.listed().is_empty());
    online.server.reset().await;
    online.answer("GET", "/pins$", listed(&[], false)).await;
    online.account.load_pins(general()).await.unwrap();
    assert_eq!(online.state(), PinsState::Loaded);
}

#[tokio::test]
async fn a_load_dropped_before_its_answer_can_be_asked_again() {
    let online = pinning().await;
    let (arrived, release) = online.hold("GET", "/pins$", listed(&[], false)).await;

    let load = online.account.load_pins(general());
    tokio::select! {
        _ = load => panic!("answered before the release"),
        () = arrival(&arrived) => {}
    }
    release.send(()).unwrap();

    assert_eq!(online.state(), PinsState::NotLoaded);
    online.answer("GET", "/pins$", listed(&[], false)).await;
    online.account.load_pins(general()).await.unwrap();
    assert_eq!(online.state(), PinsState::Loaded);
}

#[tokio::test]
async fn the_hosts_preparer_sees_a_page_of_pins_before_the_store_has_it() {
    let online = pinning().await;
    let batches = Batches::register(&online.account);
    online
        .answer(
            "GET",
            "/pins$",
            listed(&[pin(TARGET + 5, PINNED_AT)], false),
        )
        .await;

    online.account.load_pins(general()).await.unwrap();

    let seen = batches.seen();
    assert!(
        seen.iter().any(|batch| batch.ids == [TARGET + 5]),
        "{seen:?}"
    );
}

// D162: nothing changes until the gateway says so.
#[tokio::test]
async fn a_pin_puts_the_message_under_the_pins_and_the_gateway_shows_it() {
    let mut online = pinning().await;
    online
        .answer("PUT", "/pins/", ResponseTemplate::new(204))
        .await;

    online.account.pin(general(), target()).await.unwrap();

    assert_eq!(online.lines().await, [format!("PUT {PINS}/{TARGET}")]);
    assert!(!online.pinned(), "not before the gateway");
    let mut echo = message(0, TARGET)["d"].clone();
    echo["pinned"] = true.into();
    online.dispatch("MESSAGE_UPDATE", echo).await;
    online.events().await;
    assert!(online.pinned());
    let actions = online.account.store().message_actions(general(), target());
    assert!(actions.unpin && !actions.pin);
}

#[tokio::test]
async fn an_unpin_from_the_list_reaches_a_message_outside_the_window() {
    let online = pinning().await;
    let outside = TARGET + 50;
    online
        .answer("GET", "/pins$", listed(&[pin(outside, PINNED_AT)], false))
        .await;
    online
        .answer("DELETE", "/pins/", ResponseTemplate::new(204))
        .await;
    online.account.load_pins(general()).await.unwrap();

    online
        .account
        .unpin(general(), Snowflake::new(outside))
        .await
        .unwrap();

    assert!(
        online
            .lines()
            .await
            .contains(&format!("DELETE {PINS}/{outside}"))
    );
}

#[tokio::test]
async fn a_pin_the_message_doesnt_allow_is_refused_before_asking() {
    let online = pinning().await;

    let unknown = online.account.pin(general(), Snowflake::new(77)).await;
    let not_pinned = online.account.unpin(general(), target()).await;

    for refused in [unknown, not_pinned] {
        assert!(
            matches!(
                refused,
                Err(PinError::Request(RequestError::InvalidRequest))
            ),
            "{refused:?}"
        );
    }
    assert!(online.lines().await.is_empty());
}

#[tokio::test]
async fn each_refusal_of_a_pin_is_told_apart() {
    type Expected = fn(&PinError) -> bool;
    let cases: [(ResponseTemplate, Expected); 9] = [
        (
            refusal(400, 30003, "Maximum number of pins reached (250)"),
            |err| matches!(err, PinError::TooMany { limit: PIN_LIMIT }),
        ),
        (refusal(400, 50083, "Thread is archived"), |err| {
            matches!(err, PinError::Archived)
        }),
        (
            refusal(400, 50021, "Cannot execute action on a system message"),
            |err| matches!(err, PinError::SystemMessage),
        ),
        (
            refusal(
                400,
                50019,
                "A message can only be pinned to the channel it was sent in",
            ),
            |err| matches!(err, PinError::WrongChannel),
        ),
        (refusal(403, 50001, "Missing Access"), |err| {
            matches!(err, PinError::Forbidden)
        }),
        (refusal(403, 50013, "Missing Permissions"), |err| {
            matches!(err, PinError::Forbidden)
        }),
        (refusal(403, 40333, "Something else"), |err| {
            matches!(err, PinError::Forbidden)
        }),
        (refusal(404, 10008, "Unknown Message"), |err| {
            matches!(err, PinError::Gone)
        }),
        (
            refusal(400, 12345, "Something new"),
            |err| matches!(err, PinError::Request(RequestError::Discord { code: 12345, message, .. }) if message == "Something new"),
        ),
    ];
    for (index, (answer, expected)) in cases.into_iter().enumerate() {
        let online = pinning().await;
        online.answer("PUT", "/pins/", answer).await;

        let err = online
            .account
            .pin(general(), target())
            .await
            .expect_err("refused");

        assert!(expected(&err), "case {index}: {err:?}");
        if matches!(err, PinError::Gone) {
            assert!(
                online
                    .account
                    .store()
                    .message(general(), target())
                    .is_none(),
                "case {index}: gone message remained"
            );
        }
        assert_eq!(online.lines().await.len(), 1, "case {index}: asked once");
    }
}

#[tokio::test]
async fn a_rate_limit_or_a_server_error_is_returned_as_it_is() {
    let limited = pinning().await;
    limited
        .answer(
            "PUT",
            "/pins/",
            ResponseTemplate::new(429).set_body_json(
                json!({"message": "You are being rate limited.", "retry_after": 0.02, "global": false}),
            ),
        )
        .await;
    let broken = pinning().await;
    broken
        .answer("PUT", "/pins/", ResponseTemplate::new(500))
        .await;

    let rate_limited = limited.account.pin(general(), target()).await;
    let server_error = broken.account.pin(general(), target()).await;

    assert!(
        matches!(
            rate_limited,
            Err(PinError::Request(RequestError::RateLimited {
                retry_after: Some(_)
            }))
        ),
        "{rate_limited:?}"
    );
    assert_eq!(limited.lines().await.len(), 2, "waited out once");
    assert!(
        matches!(
            server_error,
            Err(PinError::Request(RequestError::ServerError { status: 500 }))
        ),
        "{server_error:?}"
    );
}

// What the user wanted: the pin went with the message.
#[tokio::test]
async fn unpinning_a_message_that_is_gone_is_done() {
    let online = pinning().await;
    online
        .answer("GET", "/pins$", listed(&[pin(TARGET, PINNED_AT)], false))
        .await;
    online
        .answer("DELETE", "/pins/", refusal(404, 10008, "Unknown Message"))
        .await;
    online.account.load_pins(general()).await.unwrap();

    let unpinned = online.account.unpin(general(), target()).await;

    assert!(unpinned.is_ok(), "{unpinned:?}");
    assert!(
        online.account.store().pins(general()).items.is_empty(),
        "gone message remained in pins"
    );
    assert!(
        online
            .account
            .store()
            .message(general(), target())
            .is_none(),
        "gone message remained in window"
    );
}

#[tokio::test]
async fn an_unpin_refused_otherwise_is_returned() {
    let online = pinning().await;
    online
        .answer("GET", "/pins$", listed(&[pin(TARGET, PINNED_AT)], false))
        .await;
    online
        .answer(
            "DELETE",
            "/pins/",
            refusal(403, 50013, "Missing Permissions"),
        )
        .await;
    online.account.load_pins(general()).await.unwrap();

    let refused = online.account.unpin(general(), target()).await;

    assert!(matches!(refused, Err(PinError::Forbidden)), "{refused:?}");
}

async fn archived_thread(online: &mut Online) {
    online.account.view_channel(Snowflake::new(THREAD));
    let mut sent = message(0, TARGET + 1)["d"].clone();
    sent["channel_id"] = THREAD.to_string().into();
    online.dispatch("MESSAGE_CREATE", sent).await;
    let mut archived: Value = serde_json::from_str(READY).unwrap();
    let mut archived = archived["d"]["guilds"][0]["threads"][0].take();
    archived["thread_metadata"]["archived"] = true.into();
    online.dispatch("THREAD_UPDATE", archived).await;
    online.events().await;
}

#[tokio::test]
async fn an_archived_thread_is_opened_before_a_pin_or_an_unpin() {
    let mut online = pinning().await;
    online
        .answer(
            "PATCH",
            &format!("/channels/{THREAD}$"),
            ResponseTemplate::new(200).set_body_json(json!({})),
        )
        .await;
    online
        .answer("PUT", "/pins/", ResponseTemplate::new(204))
        .await;
    archived_thread(&mut online).await;
    let (thread, id) = (Snowflake::new(THREAD), Snowflake::new(TARGET + 1));

    online.account.pin(thread, id).await.unwrap();

    assert_eq!(
        online.lines().await,
        [
            format!("PATCH /api/v9/channels/{THREAD}"),
            format!("PUT /api/v9/channels/{THREAD}/messages/pins/{}", TARGET + 1),
        ]
    );
}

#[tokio::test]
async fn an_archived_thread_that_couldnt_be_opened_is_neither_pinned_nor_unpinned() {
    let mut online = pinning().await;
    online
        .answer(
            "PATCH",
            &format!("/channels/{THREAD}$"),
            refusal(403, 50013, "Missing Permissions"),
        )
        .await;
    online
        .answer("PUT", "/pins/", ResponseTemplate::new(204))
        .await;
    archived_thread(&mut online).await;
    let (thread, id) = (Snowflake::new(THREAD), Snowflake::new(TARGET + 1));

    let refused = online.account.pin(thread, id).await;

    assert!(matches!(refused, Err(PinError::Forbidden)), "{refused:?}");
    assert_eq!(
        online.lines().await,
        [format!("PATCH /api/v9/channels/{THREAD}")]
    );
}

// As in the official client, a thread's starter row offers nothing, whatever its original allows.
#[tokio::test]
async fn a_starter_row_is_neither_pinned_nor_unpinned() {
    let mut online = pinning().await;
    online.account.view_channel(Snowflake::new(THREAD));
    let mut row = message(0, STARTER_ROW)["d"].clone();
    row["channel_id"] = THREAD.to_string().into();
    row["type"] = 21.into();
    row["content"] = "".into();
    row["message_reference"] = json!({
        "message_id": TARGET.to_string(), "channel_id": GENERAL.to_string(),
        "guild_id": "200000000000000001",
    });
    row["referenced_message"] = message(0, TARGET)["d"].clone();
    online.dispatch("MESSAGE_CREATE", row).await;
    online.events().await;
    let (thread, starter) = (Snowflake::new(THREAD), Snowflake::new(STARTER_ROW));
    let original = |online: &Online| online.account.store().message_actions(general(), target());
    assert!(original(&online).pin);

    let pinned = online.account.pin(thread, starter).await;
    let mut update = message(0, TARGET)["d"].clone();
    update["pinned"] = true.into();
    online.dispatch("MESSAGE_UPDATE", update).await;
    online.events().await;
    assert!(original(&online).unpin);
    let unpinned = online.account.unpin(thread, starter).await;

    for refused in [pinned, unpinned] {
        assert!(
            matches!(
                refused,
                Err(PinError::Request(RequestError::InvalidRequest))
            ),
            "{refused:?}"
        );
    }
    assert!(online.lines().await.is_empty());
}

fn pins_update(time: &str) -> Value {
    json!({
        "channel_id": GENERAL.to_string(), "guild_id": "200000000000000001",
        "last_pin_timestamp": time,
    })
}

// The dot shows: #general's mute in the fixture has ended, and its newest pin is unseen.
async fn unread_pins(online: &mut Online) {
    online
        .dispatch("CHANNEL_PINS_UPDATE", pins_update(PINNED_AT))
        .await;
    online.events().await;
    assert!(online.account.store().pins_unread(general()));
}

#[tokio::test]
async fn acking_pins_takes_the_dot_at_once_and_posts_once() {
    let mut online = pinning().await;
    online
        .answer("POST", "/pins/ack$", ResponseTemplate::new(204))
        .await;
    online.account.ack_pins(general());
    unread_pins(&mut online).await;

    online.account.ack_pins(general());
    online.account.ack_pins(general());

    assert!(!online.account.store().pins_unread(general()));
    assert!(
        online
            .events()
            .await
            .contains(&format!("PinsUnreadChanged({GENERAL})"))
    );
    timeout(WAIT, async {
        while online.lines().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("no ack");
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("pin ack did not settle");
    assert_eq!(online.lines().await, [format!("POST {ACK}")]);
}

// The official client's ackPins returns before its request where canTrackUnreads leaves the
// channel out, as for the dot.
#[tokio::test]
async fn acking_pins_posts_nothing_in_an_archived_thread_or_a_resource_channel() {
    let mut online = pinning().await;
    online
        .answer("POST", "/pins/ack$", ResponseTemplate::new(204))
        .await;
    let thread = Snowflake::new(THREAD);
    unread_pins(&mut online).await;
    let mut thread_pins = pins_update(PINNED_AT);
    thread_pins["channel_id"] = THREAD.to_string().into();
    online.dispatch("CHANNEL_PINS_UPDATE", thread_pins).await;
    online.events().await;
    assert!(online.account.store().pins_unread(thread));
    let ready: Value = serde_json::from_str(READY).unwrap();
    let active = ready["d"]["guilds"][0]["threads"][0].clone();
    let mut archived = active.clone();
    archived["thread_metadata"]["archived"] = true.into();
    online.dispatch("THREAD_UPDATE", archived).await;
    online
        .dispatch(
            "CHANNEL_UPDATE",
            json!({"id": GENERAL.to_string(), "guild_id": "200000000000000001", "flags": 128}),
        )
        .await;
    // `events` ends at #general's next update, which this one would be.
    events_until(&online.subscription, &format!("ChannelUpdated({GENERAL})")).await;
    assert!(!online.account.store().pins_unread(thread));
    assert!(!online.account.store().pins_unread(general()));

    online.account.ack_pins(thread);
    online.account.ack_pins(general());

    online.dispatch("THREAD_UPDATE", active).await;
    online.events().await;
    assert!(online.account.store().pins_unread(thread), "active again");
    online.account.ack_pins(thread);
    ack_requests(&online, 1).await;
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("pin ack did not settle");
    assert_eq!(
        online.lines().await,
        [format!("POST /api/v9/channels/{THREAD}/pins/ack")]
    );
}

async fn ack_requests(online: &Online, settled: usize) -> Vec<String> {
    timeout(WAIT, async {
        loop {
            let lines = online.lines().await;
            if lines.len() >= settled {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fewer acks than expected")
}

#[tokio::test]
async fn a_pins_ack_that_failed_is_asked_again_up_to_three_times() {
    let mut online = pinning().await;
    Mock::given(method("POST"))
        .and(path_regex("/pins/ack$"))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;
    online
        .answer("POST", "/pins/ack$", ResponseTemplate::new(204))
        .await;
    unread_pins(&mut online).await;

    online.account.ack_pins(general());

    assert_eq!(ack_requests(&online, 2).await.len(), 2);
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("pin ack did not settle");
    assert_eq!(online.lines().await.len(), 2, "done after the second");

    let mut failing = pinning().await;
    failing
        .answer("POST", "/pins/ack$", ResponseTemplate::new(503))
        .await;
    unread_pins(&mut failing).await;
    failing.account.ack_pins(general());
    assert_eq!(ack_requests(&failing, 3).await.len(), 3);
    timeout(WAIT, failing.account.wait_pin_acks())
        .await
        .expect("failing pin ack did not settle");
    assert_eq!(failing.lines().await.len(), 3, "never a fourth");
    assert!(
        !failing.account.store().pins_unread(general()),
        "no rollback, as the official client"
    );
}

#[tokio::test]
async fn a_refused_pins_ack_is_not_asked_again() {
    let mut online = pinning().await;
    online
        .answer("POST", "/pins/ack$", refusal(403, 50001, "Missing Access"))
        .await;
    unread_pins(&mut online).await;

    online.account.ack_pins(general());

    assert_eq!(ack_requests(&online, 1).await.len(), 1);
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("refused pin ack did not settle");
    assert_eq!(online.lines().await.len(), 1);
}

#[tokio::test]
async fn a_rate_limited_pins_ack_is_asked_again_after_its_wait() {
    let mut online = pinning().await;
    Mock::given(method("POST"))
        .and(path_regex("/pins/ack$"))
        .respond_with(ResponseTemplate::new(429).set_body_json(
            json!({"message": "You are being rate limited.", "retry_after": 0.05, "global": false}),
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;
    online
        .answer("POST", "/pins/ack$", ResponseTemplate::new(204))
        .await;
    unread_pins(&mut online).await;

    online.account.ack_pins(general());

    assert_eq!(ack_requests(&online, 2).await.len(), 2);
}

// Answers in turn, the last one again for every later request, and keeps when each arrived.
struct Timed {
    answers: Vec<ResponseTemplate>,
    arrived: Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
}

impl Respond for Timed {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        let mut arrived = self.arrived.lock().unwrap();
        arrived.push(std::time::Instant::now());
        self.answers[(arrived.len() - 1).min(self.answers.len() - 1)].clone()
    }
}

async fn acked_after(answers: Vec<ResponseTemplate>, count: usize) -> Vec<Duration> {
    let mut online = pinning().await;
    let arrived = Arc::new(std::sync::Mutex::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path_regex("/pins/ack$"))
        .respond_with(Timed {
            answers,
            arrived: Arc::clone(&arrived),
        })
        .mount(&online.server)
        .await;
    unread_pins(&mut online).await;

    online.account.ack_pins(general());

    ack_requests(&online, count).await;
    let arrived = arrived.lock().unwrap();
    arrived.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

// The rate limit's wait is the try's own: no try goes to the route the limiter holds meanwhile.
#[tokio::test]
async fn a_rate_limited_pins_ack_waits_its_retry_after() {
    let limited = ResponseTemplate::new(429).set_body_json(
        json!({"message": "You are being rate limited.", "retry_after": 0.3, "global": false}),
    );
    let failed = ResponseTemplate::new(502);

    let gaps = acked_after(vec![limited, failed, ResponseTemplate::new(204)], 3).await;

    assert!(gaps[0] >= Duration::from_millis(290), "{gaps:?}");
}

#[tokio::test]
async fn a_pins_ack_held_by_the_limiter_waits_until_its_route_is_free() {
    let exhausted = ResponseTemplate::new(502)
        .insert_header("x-ratelimit-remaining", "0")
        .insert_header("x-ratelimit-reset-after", "0.3");

    let gaps = acked_after(vec![exhausted, ResponseTemplate::new(204)], 2).await;

    assert!(gaps[0] >= Duration::from_millis(290), "{gaps:?}");
}

#[tokio::test]
async fn a_failed_pins_acks_tries_wait_at_least_the_step_and_then_twice_it() {
    let failed = ResponseTemplate::new(502);

    let gaps = acked_after(vec![failed.clone(), failed, ResponseTemplate::new(204)], 3).await;

    assert!(gaps[0] >= ACK_RETRY, "{gaps:?}");
    assert!(gaps[1] >= 2 * ACK_RETRY, "{gaps:?}");
}

#[tokio::test]
async fn a_pins_ack_answered_401_ends_the_session() {
    let mut online = pinning().await;
    online
        .answer("POST", "/pins/ack$", ResponseTemplate::new(401))
        .await;
    unread_pins(&mut online).await;

    online.account.ack_pins(general());

    timeout(WAIT, async {
        while !matches!(
            online.account.store().connection(),
            ConnectionState::Closed { .. }
        ) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the session didn't end");
}

#[tokio::test]
async fn a_closed_account_asks_for_no_pins_and_changes_none() {
    let online = pinning().await;
    online.account.close();

    let first = online.account.load_pins(general()).await;
    let more = online.account.load_more_pins(general()).await;
    let pinned = online.account.pin(general(), target()).await;
    let unpinned = online.account.unpin(general(), target()).await;

    assert!(matches!(first, Err(RequestError::Closed)), "{first:?}");
    assert!(matches!(more, Err(RequestError::Closed)), "{more:?}");
    for refused in [pinned, unpinned] {
        assert!(
            matches!(refused, Err(PinError::Request(RequestError::Closed))),
            "{refused:?}"
        );
    }
    assert_eq!(online.state(), PinsState::NotLoaded);
    assert!(online.lines().await.is_empty());
}

#[tokio::test]
async fn a_pin_answered_401_ends_the_session() {
    let online = pinning().await;
    online
        .answer("PUT", "/pins/", ResponseTemplate::new(401))
        .await;

    let failed = online.account.pin(general(), target()).await;

    assert!(
        matches!(failed, Err(PinError::Request(RequestError::Unauthorized))),
        "{failed:?}"
    );
    assert!(matches!(
        online.account.store().connection(),
        ConnectionState::Closed { .. }
    ));
}

#[tokio::test]
async fn a_pins_page_answered_401_ends_the_session() {
    let online = pinning().await;
    online
        .answer("GET", "/pins$", ResponseTemplate::new(401))
        .await;

    let failed = online.account.load_pins(general()).await;

    assert!(
        matches!(failed, Err(RequestError::Unauthorized)),
        "{failed:?}"
    );
    assert!(matches!(
        online.account.store().connection(),
        ConnectionState::Closed { .. }
    ));
}

#[tokio::test]
async fn closing_account_cancels_long_pin_ack_backoff_and_closed_account_ignores_ack_pins() {
    let mut online = pinning().await;
    let limited = ResponseTemplate::new(429).set_body_json(
        json!({"message": "You are being rate limited.", "retry_after": 3600.0, "global": false}),
    );
    online.answer("POST", "/pins/ack$", limited).await;
    unread_pins(&mut online).await;

    let weak_shared = Arc::downgrade(&online.account.shared);
    online.account.ack_pins(general());
    timeout(WAIT, async {
        while online.lines().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("first pin ack never arrived");

    // Calling close() and dropping Account must cancel the 3600s sleep and release Shared at once.
    online.account.close();
    // Closed account must ignore subsequent ack_pins calls.
    online.account.ack_pins(general());
    drop(online);
    timeout(WAIT, async {
        while weak_shared.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("detached ack_pins retry task retained Shared after Account::close()");
}

#[tokio::test]
async fn concurrent_pin_acks_for_same_channel_run_serially_with_one_followup() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    struct GatedAck {
        in_flight: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
        entered: Arc<tokio::sync::Notify>,
        release: Mutex<mpsc::Receiver<()>>,
        count: Arc<AtomicUsize>,
    }

    impl Respond for GatedAck {
        fn respond(&self, _: &Received) -> ResponseTemplate {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            let n = self.count.fetch_add(1, Ordering::SeqCst) + 1;
            self.entered.notify_one();
            if n == 1 {
                let _ = self.release.lock().unwrap().recv_timeout(WAIT);
            }
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            ResponseTemplate::new(204)
        }
    }

    let mut online = pinning().await;
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(tokio::sync::Notify::new());
    let (release_tx, release_rx) = mpsc::channel();
    let count = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path_regex("/pins/ack$"))
        .respond_with(GatedAck {
            in_flight: in_flight.clone(),
            peak: peak.clone(),
            entered: entered.clone(),
            release: Mutex::new(release_rx),
            count: count.clone(),
        })
        .mount(&online.server)
        .await;

    unread_pins(&mut online).await;
    online.account.ack_pins(general());
    timeout(WAIT, entered.notified())
        .await
        .expect("first ack never entered");

    // Fire 3 more CHANNEL_PINS_UPDATE + ack_pins while the first is still in flight.
    for minute in 2..=4 {
        online
            .dispatch(
                "CHANNEL_PINS_UPDATE",
                json!({
                    "channel_id": GENERAL.to_string(),
                    "guild_id": G1.to_string(),
                    "last_pin_timestamp": format!("2026-10-02T09:3{minute}:00+00:00"),
                }),
            )
            .await;
        let _ = online.events().await;
        assert!(online.account.store().pins_unread(general()));
        online.account.ack_pins(general());
    }
    timeout(WAIT, async {
        while count.load(Ordering::SeqCst) < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first pin ack never reached responder");
    tokio::task::yield_now().await;
    assert_eq!(
        peak.load(Ordering::SeqCst),
        1,
        "must not fan out concurrent pin acks"
    );

    let _ = release_tx.send(());
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("follow-up pin ack did not settle");
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "at most one follow-up ack should run"
    );
    assert_eq!(peak.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn retry_attempt_covers_ack_claimed_during_failed_first_attempt() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    struct GatedRetryAck {
        entered: Arc<tokio::sync::Notify>,
        release: Mutex<mpsc::Receiver<()>>,
        count: Arc<AtomicUsize>,
    }

    impl Respond for GatedRetryAck {
        fn respond(&self, _: &Received) -> ResponseTemplate {
            let n = self.count.fetch_add(1, Ordering::SeqCst) + 1;
            self.entered.notify_one();
            if n == 1 {
                let _ = self.release.lock().unwrap().recv_timeout(WAIT);
                return ResponseTemplate::new(503);
            }
            ResponseTemplate::new(204)
        }
    }

    let mut online = pinning().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let (release_tx, release_rx) = mpsc::channel();
    let count = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path_regex("/pins/ack$"))
        .respond_with(GatedRetryAck {
            entered: entered.clone(),
            release: Mutex::new(release_rx),
            count: count.clone(),
        })
        .mount(&online.server)
        .await;

    unread_pins(&mut online).await;
    online.account.ack_pins(general());
    timeout(WAIT, entered.notified())
        .await
        .expect("first ack attempt never entered");

    // A second ack_pins while attempt 1 is in flight marks repeat = true.
    online
        .dispatch(
            "CHANNEL_PINS_UPDATE",
            json!({
                "channel_id": GENERAL.to_string(),
                "guild_id": G1.to_string(),
                "last_pin_timestamp": "2026-10-02T09:32:00+00:00",
            }),
        )
        .await;
    let _ = online.events().await;
    assert!(online.account.store().pins_unread(general()));
    online.account.ack_pins(general());

    // Attempt 1 fails with 503; attempt 2 clears repeat via begin_attempt and covers both acks.
    let _ = release_tx.send(());
    timeout(WAIT, online.account.wait_pin_acks())
        .await
        .expect("retry attempt did not settle");
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "retry attempt should cover the ack claimed during failed attempt 1 without a third POST"
    );
}
