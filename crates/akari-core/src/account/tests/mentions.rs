use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request as Received, Respond, ResponseTemplate};

use super::preparer::Batches;
use super::*;
use crate::state::{MentionsFilter, MentionsState};

const MENTIONS: &str = "/api/v9/users/@me/mentions";
const GUILD: u64 = 200_000_000_000_000_001;
const NEWEST: u64 = 400_000_000_000_000_299;

struct Online {
    account: Account,
    subscription: Subscription,
    server: MockServer,
    connection: FakeConnection,
    _fake: FakeGateway,
}

// `count` mentions of the user, the newest first.
fn page(newest: u64, count: u64) -> ResponseTemplate {
    let messages: Vec<Value> = (0..count)
        .map(|n| message(0, newest - n)["d"].clone())
        .collect();
    ResponseTemplate::new(200).set_body_json(messages)
}

async fn inbox() -> Online {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    Online {
        account,
        subscription,
        server,
        connection,
        _fake: fake,
    }
}

impl Online {
    async fn answer(&self, verb: &str, answer: impl Respond + 'static) {
        Mock::given(method(verb))
            .and(path(MENTIONS))
            .respond_with(answer)
            .mount(&self.server)
            .await;
    }

    async fn lines(&self) -> Vec<String> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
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
            .mentions()
            .items
            .iter()
            .map(|row| row.id.get())
            .collect()
    }

    fn state(&self) -> MentionsState {
        self.account.store().mentions().state
    }
}

#[tokio::test]
async fn the_request_names_its_filter() {
    let online = inbox().await;
    online.answer("GET", page(NEWEST, 25)).await;

    online.account.load_mentions().await.unwrap();
    online.account.load_mentions().await.unwrap();
    online.account.load_more_mentions().await.unwrap();
    online.account.set_inbox_open(true);
    online.account.load_more_mentions().await.unwrap();
    let this_server = MentionsFilter::new(false, false, Some(Snowflake::new(GUILD)));
    online.account.set_mentions_filter(this_server);
    assert_eq!(online.state(), MentionsState::NotLoaded);
    online.account.load_mentions().await.unwrap();

    assert_eq!(
        online.lines().await,
        [
            format!("GET {MENTIONS}?limit=25&roles=true&everyone=true"),
            format!(
                "GET {MENTIONS}?before={}&limit=25&roles=true&everyone=true",
                NEWEST - 24
            ),
            format!("GET {MENTIONS}?limit=25&guild_id={GUILD}&roles=false&everyone=false"),
        ],
        "a loaded list asks nothing on a first page, nor a closed inbox for a later one"
    );
    assert_eq!(online.state(), MentionsState::Loaded);
    assert_eq!(online.account.store().mentions().filter, this_server);
    assert!(
        online
            .account
            .store()
            .message(Snowflake::new(GENERAL), Snowflake::new(NEWEST))
            .is_some(),
        "the store has a listed message, for its images"
    );
}

// The official client's `length >= 25` counts what its parser drops too (module 378939).
#[tokio::test]
async fn a_full_page_counts_the_entries_that_dont_decode() {
    let online = inbox().await;
    let mut entries: Vec<Value> = (0..23)
        .map(|n| message(0, NEWEST - n)["d"].clone())
        .collect();
    entries.extend([json!({"id": "not a message"}), json!(7)]);
    online
        .answer("GET", ResponseTemplate::new(200).set_body_json(entries))
        .await;

    online.account.load_mentions().await.unwrap();

    assert_eq!(online.listed().len(), 23);
    assert!(online.account.store().mentions().has_more);
}

// Akari: with no row to go on from, the next page would ask for the same entries again.
#[tokio::test]
async fn a_full_page_without_one_readable_message_ends_the_list() {
    let online = inbox().await;
    let entries: Vec<Value> = (0..25).map(|n| json!({"id": n})).collect();
    online
        .answer("GET", ResponseTemplate::new(200).set_body_json(entries))
        .await;

    online.account.load_mentions().await.unwrap();

    let page = online.account.store().mentions();
    assert_eq!(page.state, MentionsState::Loaded);
    assert!(page.items.is_empty() && !page.has_more);
}

#[tokio::test]
async fn the_check_sends_delete_and_undoes_nothing_on_a_refusal() {
    let online = inbox().await;
    online.answer("GET", page(NEWEST, 2)).await;
    Mock::given(method("DELETE"))
        .and(path(format!("{MENTIONS}/{NEWEST}")))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"message": "Missing Access", "code": 50001})),
        )
        .mount(&online.server)
        .await;
    online.account.load_mentions().await.unwrap();

    let removal = online.account.remove_mention(Snowflake::new(NEWEST));
    let mut removal = std::pin::pin!(removal);
    assert!(
        futures_util::poll!(removal.as_mut()).is_pending(),
        "Discord hasn't answered yet"
    );
    assert_eq!(online.listed(), [NEWEST - 1], "at once");
    let refused = removal.await;

    assert!(
        matches!(refused, Err(RequestError::Discord { code: 50001, .. })),
        "{refused:?}"
    );
    assert!(
        online
            .lines()
            .await
            .contains(&format!("DELETE {MENTIONS}/{NEWEST}"))
    );
    assert_eq!(online.listed(), [NEWEST - 1]);
    assert_eq!(online.state(), MentionsState::Loaded);
}

#[tokio::test]
async fn a_closed_account_removes_the_row_and_asks_nothing() {
    let online = inbox().await;
    online.answer("GET", page(NEWEST, 2)).await;
    online.account.load_mentions().await.unwrap();
    online.account.close();

    let removed = online.account.remove_mention(Snowflake::new(NEWEST)).await;
    let more = online.account.load_more_mentions().await;

    assert_eq!(online.listed(), [NEWEST - 1]);
    assert!(
        online
            .lines()
            .await
            .iter()
            .all(|line| !line.starts_with("DELETE")),
        "{:?}",
        online.lines().await
    );
    assert!(matches!(removed, Err(RequestError::Closed)), "{removed:?}");
    assert!(matches!(more, Err(RequestError::Closed)), "{more:?}");
    assert_eq!(online.lines().await.len(), 1);
}

#[tokio::test]
async fn a_rejected_token_on_either_route_closes_the_account() {
    for removal in [false, true] {
        let online = inbox().await;
        let rejected = ResponseTemplate::new(401)
            .set_body_json(json!({"message": "401: Unauthorized", "code": 0}));
        if removal {
            online.answer("GET", page(NEWEST, 1)).await;
            online.account.load_mentions().await.unwrap();
            Mock::given(method("DELETE"))
                .respond_with(rejected)
                .mount(&online.server)
                .await;
            let refused = online.account.remove_mention(Snowflake::new(NEWEST)).await;
            assert!(matches!(refused, Err(RequestError::Unauthorized)));
        } else {
            online.answer("GET", rejected).await;
            let refused = online.account.load_mentions().await;
            assert!(matches!(refused, Err(RequestError::Unauthorized)));
        }

        events_until(&online.subscription, "Closed(AuthenticationFailed)").await;
    }
}

#[tokio::test]
async fn a_failed_first_page_is_told_apart_and_asked_again() {
    let online = inbox().await;
    online.answer("GET", ResponseTemplate::new(500)).await;

    let failed = online.account.load_mentions().await;

    assert!(
        matches!(failed, Err(RequestError::ServerError { status: 500 })),
        "{failed:?}"
    );
    assert_eq!(online.state(), MentionsState::Failed);
    online.server.reset().await;
    online.answer("GET", page(NEWEST, 1)).await;
    online.account.load_mentions().await.unwrap();
    assert_eq!(online.listed(), [NEWEST]);
}

struct Held {
    arrived: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Respond for Held {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        let _ = self.arrived.send(());
        let _ = self.release.lock().unwrap().recv_timeout(WAIT);
        ResponseTemplate::new(200).set_body_json(json!([]))
    }
}

#[tokio::test]
async fn a_load_dropped_before_its_answer_can_be_asked_again() {
    let online = inbox().await;
    let (arrived, on_arrival) = std::sync::mpsc::channel();
    let (release, on_release) = std::sync::mpsc::channel();
    Mock::given(method("GET"))
        .and(path(MENTIONS))
        .respond_with(Held {
            arrived,
            release: std::sync::Mutex::new(on_release),
        })
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;

    let load = online.account.load_mentions();
    let arrival = async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while on_arrival.try_recv().is_err() {
            assert!(tokio::time::Instant::now() < deadline, "never asked");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::select! {
        _ = load => panic!("answered before the release"),
        () = arrival => {}
    }
    release.send(()).unwrap();

    assert_eq!(online.state(), MentionsState::NotLoaded);
    online.answer("GET", page(NEWEST, 1)).await;
    online.account.load_mentions().await.unwrap();
    assert_eq!(online.listed(), [NEWEST]);
}

#[tokio::test]
async fn the_hosts_preparer_sees_a_page_of_mentions_before_the_store_has_it() {
    let online = inbox().await;
    let batches = Batches::register(&online.account);
    online.answer("GET", page(NEWEST, 1)).await;

    online.account.load_mentions().await.unwrap();

    let seen = batches.seen();
    let page = seen.iter().find(|batch| batch.ids == [NEWEST]);
    assert!(
        page.is_some_and(|page| page.mentions_before.is_empty()),
        "{seen:?}"
    );
    assert_eq!(online.listed(), [NEWEST]);
}

#[tokio::test]
async fn closing_the_inbox_keeps_a_pages_worth() {
    let mut online = inbox().await;
    online.answer("GET", page(NEWEST, 25)).await;
    online.account.set_inbox_open(true);
    online.account.load_mentions().await.unwrap();
    online.connection.send(message(2, NEWEST + 1)).await;
    online.connection.send(rename(3, "synced")).await;
    events_until(&online.subscription, &format!("ChannelUpdated({GENERAL})")).await;
    assert_eq!(online.listed().len(), 26);

    online.account.set_inbox_open(false);

    assert_eq!(online.listed().len(), 25);
    assert!(online.account.store().mentions().has_more);
}

#[tokio::test]
async fn closing_the_account_while_mentions_load_leaves_the_list_as_it_was() {
    struct NotifyRateLimited {
        arrived: Arc<tokio::sync::Notify>,
    }

    impl Respond for NotifyRateLimited {
        fn respond(&self, _: &Received) -> ResponseTemplate {
            self.arrived.notify_one();
            ResponseTemplate::new(429).set_body_json(json!({
                "message": "rate limited",
                "retry_after": 0.5,
                "global": false,
            }))
        }
    }

    let online = inbox().await;
    let arrived = Arc::new(tokio::sync::Notify::new());
    Mock::given(method("GET"))
        .and(path(MENTIONS))
        .respond_with(NotifyRateLimited {
            arrived: arrived.clone(),
        })
        .up_to_n_times(1)
        .mount(&online.server)
        .await;

    let (result, ()) = tokio::join!(online.account.load_mentions(), async {
        tokio::time::timeout(Duration::from_secs(5), arrived.notified())
            .await
            .expect("rate-limited request never arrived");
        tokio::time::sleep(Duration::from_millis(50)).await;
        online.account.close();
    });

    assert!(matches!(result, Err(RequestError::Closed)), "{result:?}");
    assert_eq!(online.state(), MentionsState::NotLoaded);
}
