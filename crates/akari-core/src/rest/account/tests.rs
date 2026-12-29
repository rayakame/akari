use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::gateway::fake::client_with;
use crate::model::Snowflake;

const TOKEN: &str = "account-rest-test-token.secret";
const CHANNEL: u64 = 300_000_000_000_000_002;
const MESSAGES: &str = "/api/v9/channels/300000000000000002/messages";

fn page() -> Value {
    static PAGE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| {
        serde_json::from_str(include_str!("../../../tests/fixtures/messages_page.json")).unwrap()
    })
    .clone()
}

fn created() -> Value {
    static CREATED: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    CREATED
        .get_or_init(|| {
            serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json"))
                .unwrap()
        })
        .clone()
}

async fn rest(server: &MockServer) -> AccountRest {
    let client = client_with(
        "ws://127.0.0.1:9/".to_owned(),
        format!("{}/api/v9/", server.uri()),
    );
    AccountRest::new(
        client,
        Token::new(TOKEN.to_owned()),
        Duration::from_millis(10),
    )
}

fn channel() -> ChannelId {
    Snowflake::new(CHANNEL)
}

fn body(nonce: &str) -> CreateMessage {
    CreateMessage::new("hello".to_owned(), nonce.to_owned())
}

async fn requests(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.unwrap()
}

fn rate_limited(retry_after: Option<f64>) -> ResponseTemplate {
    let mut body = json!({"message": "You are being rate limited.", "global": false});
    if let Some(retry_after) = retry_after {
        body["retry_after"] = retry_after.into();
    }
    ResponseTemplate::new(429).set_body_json(body)
}

fn chain(err: &dyn std::error::Error) -> String {
    let mut text = format!("{err} {err:?}");
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(&format!(" {cause} {cause:?}"));
        source = cause.source();
    }
    text
}

#[tokio::test]
async fn requests_carry_the_token_and_client_headers() {
    let server = MockServer::builder().start().await;
    Mock::given(method("GET"))
        .and(path(MESSAGES))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;

    rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 50)
        .await
        .unwrap();

    let sent = &requests(&server).await[0];
    assert!(sent.headers.get("x-super-properties").is_some());
}

#[tokio::test]
async fn list_queries_use_one_cursor() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let rest = rest(&server).await;
    let id = Snowflake::new(400_000_000_000_000_010);

    for query in [
        Query::Latest,
        Query::Before(id),
        Query::After(id),
        Query::Around(id),
    ] {
        rest.list_messages(channel(), query, 25).await.unwrap();
    }

    let queries: Vec<String> = requests(&server)
        .await
        .iter()
        .map(|request| request.url.query().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        queries,
        [
            "limit=25",
            "limit=25&before=400000000000000010",
            "limit=25&after=400000000000000010",
            "limit=25&around=400000000000000010",
        ]
    );
}

#[tokio::test]
async fn a_page_comes_back_oldest_first() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .and(query_param("limit", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(&server)
        .await;

    let messages = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap()
        .messages;

    assert_eq!(
        messages
            .iter()
            .map(|message| message.id.get())
            .collect::<Vec<_>>(),
        [
            400_000_000_000_000_010,
            400_000_000_000_000_011,
            400_000_000_000_000_012
        ]
    );
}

#[tokio::test]
async fn a_broken_message_in_a_page_is_skipped() {
    let server = MockServer::builder().start().await;
    let mut broken = page();
    broken[1]["author"] = json!({"username": "no id"});
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(broken))
        .mount(&server)
        .await;

    let page = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap();

    assert_eq!(page.messages.len(), 2);
    assert_eq!(page.received, 3);
}

#[tokio::test]
async fn a_429_is_retried_after_its_retry_after() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(rate_limited(Some(0.01)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(&server)
        .await;

    let messages = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap()
        .messages;

    assert_eq!(messages.len(), 3);
    assert_eq!(requests(&server).await.len(), 2);
}

#[tokio::test]
async fn a_429_without_a_delay_is_not_retried() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(rate_limited(None))
        .mount(&server)
        .await;

    let err = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    assert!(
        matches!(err, RequestError::RateLimited { retry_after: None }),
        "{err:?}"
    );
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn retries_stop_after_three() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(rate_limited(Some(0.01)))
        .mount(&server)
        .await;

    let err = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    assert!(
        matches!(
            err,
            RequestError::RateLimited {
                retry_after: Some(_)
            }
        ),
        "{err:?}"
    );
    assert_eq!(requests(&server).await.len(), 4);
}

#[tokio::test]
async fn a_long_rate_limit_fails_instead_of_waiting() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(rate_limited(Some(60.0)))
        .mount(&server)
        .await;
    let rest = rest(&server).await;

    let first = tokio::time::timeout(
        Duration::from_secs(2),
        rest.list_messages(channel(), Query::Latest, 3),
    )
    .await
    .expect("waited for the rate limit");
    let second = rest.list_messages(channel(), Query::Latest, 3).await;

    for result in [first, second] {
        assert!(
            matches!(
                result,
                Err(RequestError::RateLimited { retry_after: Some(wait) })
                    if wait > Duration::from_secs(50)
            ),
            "{result:?}"
        );
    }
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn a_server_error_says_so() {
    let server = MockServer::builder().start().await;
    let rest = rest(&server).await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let bare = rest
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    server.reset().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(503)
                .set_body_json(json!({"message": "503: Service Unavailable", "code": 0})),
        )
        .mount(&server)
        .await;
    let coded = rest
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    assert!(
        matches!(bare, RequestError::ServerError { status: 500 }),
        "{bare:?}"
    );
    assert!(
        matches!(coded, RequestError::ServerError { status: 503 }),
        "{coded:?}"
    );
}

#[tokio::test]
async fn a_502_is_retried_once() {
    let server = MockServer::builder().start().await;
    let rest = rest(&server).await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(&server)
        .await;
    let recovered = rest.list_messages(channel(), Query::Latest, 3).await;

    server.reset().await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(504))
        .mount(&server)
        .await;
    let failed = rest.list_messages(channel(), Query::Latest, 3).await;

    assert!(recovered.is_ok());
    assert!(failed.is_err());
    assert_eq!(requests(&server).await.len(), 2);
}

#[tokio::test]
async fn a_send_retry_keeps_its_nonce() {
    let server = MockServer::builder().start().await;
    Mock::given(method("POST"))
        .and(path(MESSAGES))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(created()))
        .mount(&server)
        .await;

    let message = rest(&server)
        .await
        .create_message(channel(), &body("1213141516171819200"))
        .await
        .unwrap();

    assert_eq!(message.id.get(), 400_000_000_000_000_003);
    let bodies: Vec<Value> = requests(&server)
        .await
        .iter()
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0], bodies[1]);
    assert_eq!(
        bodies[0],
        json!({"content": "hello", "nonce": "1213141516171819200", "tts": false, "flags": 0})
    );
}

#[tokio::test]
async fn a_401_stops_every_later_request() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"message": "401: Unauthorized", "code": 0})),
        )
        .mount(&server)
        .await;
    let rest = rest(&server).await;

    let first = rest
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();
    let second = rest
        .create_message(channel(), &body("1"))
        .await
        .unwrap_err();

    assert!(matches!(first, RequestError::Unauthorized), "{first:?}");
    assert!(matches!(second, RequestError::Unauthorized), "{second:?}");
    assert_eq!(requests(&server).await.len(), 1);
    assert!(rest.is_unauthorized());
}

#[tokio::test]
async fn a_captcha_is_reported_not_solved() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "captcha_key": ["captcha-required"],
            "captcha_service": "hcaptcha",
            "captcha_sitekey": "site-key",
            "captcha_rqdata": "rq-data",
            "captcha_rqtoken": "rq-token"
        })))
        .mount(&server)
        .await;

    let err = rest(&server)
        .await
        .create_message(channel(), &body("1"))
        .await
        .unwrap_err();

    let RequestError::CaptchaRequired(challenge) = err else {
        panic!("expected a captcha, got {err:?}");
    };
    assert_eq!(challenge.sitekey.as_deref(), Some("site-key"));
    assert_eq!(challenge.rqdata.as_deref(), Some("rq-data"));
}

#[tokio::test]
async fn api_errors_keep_status_code_and_message() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"message": "Missing Permissions", "code": 50013})),
        )
        .mount(&server)
        .await;

    let err = rest(&server)
        .await
        .create_message(channel(), &body("1"))
        .await
        .unwrap_err();

    assert!(
        matches!(&err, RequestError::Discord { status: 403, code: 50013, message } if message == "Missing Permissions"),
        "{err:?}"
    );
}

#[tokio::test]
async fn requests_after_close_fail_with_closed() {
    let server = MockServer::builder().start().await;
    let rest = rest(&server).await;

    rest.close();
    let err = rest
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    assert!(matches!(err, RequestError::Closed), "{err:?}");
    assert!(requests(&server).await.is_empty());
}

#[tokio::test]
async fn a_retry_waiting_when_the_account_closes_is_not_sent() {
    struct NotifyOnce {
        arrived: Arc<Notify>,
        response: ResponseTemplate,
    }
    impl Respond for NotifyOnce {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.arrived.notify_one();
            self.response.clone()
        }
    }

    let server = MockServer::builder().start().await;
    let arrived = Arc::new(Notify::new());
    Mock::given(path(MESSAGES))
        .respond_with(NotifyOnce {
            arrived: arrived.clone(),
            response: rate_limited(Some(0.3)),
        })
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(&server)
        .await;
    let rest = rest(&server).await;

    let (result, ()) = tokio::join!(rest.list_messages(channel(), Query::Latest, 3), async {
        tokio::time::timeout(Duration::from_secs(5), arrived.notified())
            .await
            .expect("rate-limited request never arrived");
        tokio::time::sleep(Duration::from_millis(100)).await;
        rest.close();
    });

    assert!(matches!(result, Err(RequestError::Closed)), "{result:?}");
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn errors_never_contain_the_token() {
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(403).set_body_json(json!({"message": "No", "code": 50001})),
        )
        .mount(&server)
        .await;
    let unreachable = AccountRest::new(
        client_with(
            "ws://127.0.0.1:9/".to_owned(),
            "http://127.0.0.1:9/api/v9/".to_owned(),
        ),
        Token::new(TOKEN.to_owned()),
        Duration::from_millis(10),
    );

    let api = rest(&server)
        .await
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();
    let network = unreachable
        .list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap_err();

    assert!(matches!(network, RequestError::Network(_)), "{network:?}");
    for err in [api, network] {
        assert!(!chain(&err).contains(TOKEN), "{}", chain(&err));
    }
}

#[test]
fn last_viewed_rounds_up() {
    let midnight = 1_792_022_400_000; // 2026-10-15T00:00:00.000Z

    assert_eq!(last_viewed(midnight), 4305);
    assert_eq!(last_viewed(midnight + 1), 4306);
    assert_eq!(last_viewed(midnight + 86_400_000), 4306);
}

#[tokio::test]
async fn the_date_header_is_read_as_discords_clock() {
    let noon = 1_792_065_600_000; // 2026-10-15T12:00:00Z
    let server = MockServer::builder().start().await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"message": "Unknown Channel", "code": 10003}))
                .insert_header("date", "Thu, 15 Oct 2026 12:00:00 GMT"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(MESSAGES))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([]))
                .insert_header("date", "the middle of October"),
        )
        .mount(&server)
        .await;
    let rest = rest(&server).await;
    let before = rest.server_now_millis();

    let refused = rest.list_messages(channel(), Query::Latest, 3).await;
    let first = rest.server_now_millis();
    rest.list_messages(channel(), Query::Latest, 3)
        .await
        .unwrap();
    let second = rest.server_now_millis();

    assert!(refused.is_err());
    assert_eq!(before, None);
    let first = first.unwrap();
    assert!((noon..noon + 5_000).contains(&first), "{first}");
    let second = second.unwrap();
    assert!(
        (first..noon + 5_000).contains(&second),
        "an unparsable Date is ignored: {second}"
    );
}

const ACK: &str = "/api/v9/channels/300000000000000002/messages/400000000000000010/ack";

fn message() -> MessageId {
    Snowflake::new(400_000_000_000_000_010)
}

fn limited_for(result: &Result<(), Failure>) -> Option<Duration> {
    match result {
        Err(Failure::Request(RequestError::RateLimited { retry_after })) => *retry_after,
        _ => None,
    }
}

fn held_for(result: &Result<(), Failure>) -> Option<Duration> {
    match result {
        Err(Failure::Held(wait)) => Some(*wait),
        _ => None,
    }
}

#[tokio::test]
async fn an_ack_hands_a_429_back_instead_of_retrying_it() {
    let server = MockServer::builder().start().await;
    Mock::given(path(ACK))
        .respond_with(rate_limited(Some(0.5)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(ACK))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": null})))
        .mount(&server)
        .await;
    let rest = rest(&server).await;

    let first = rest.ack(channel(), message(), 4305, AckBody::Channel).await;
    let second = rest.ack(channel(), message(), 4305, AckBody::Channel).await;

    let short = |wait: Duration| wait > Duration::ZERO && wait <= Duration::from_millis(500);
    assert!(limited_for(&first).is_some_and(short), "{first:?}");
    assert!(held_for(&second).is_some_and(short), "{second:?}");
    assert_eq!(requests(&server).await.len(), 1, "the 429 holds the route");
}

#[tokio::test]
async fn an_ack_fails_at_once_instead_of_waiting_for_its_bucket() {
    let server = MockServer::builder().start().await;
    Mock::given(path(ACK))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"token": null}))
                .insert_header("x-ratelimit-remaining", "0")
                .insert_header("x-ratelimit-reset-after", "5"),
        )
        .mount(&server)
        .await;
    let rest = rest(&server).await;

    rest.ack(channel(), message(), 4305, AckBody::Channel)
        .await
        .unwrap();
    let second = tokio::time::timeout(
        Duration::from_secs(1),
        rest.ack(channel(), message(), 4305, AckBody::Channel),
    )
    .await
    .expect("waited for the bucket");

    assert!(
        held_for(&second).is_some_and(|wait| wait > Duration::from_secs(3)),
        "{second:?}"
    );
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn an_ack_hands_a_502_back_instead_of_retrying_it() {
    let server = MockServer::builder().start().await;
    Mock::given(path(ACK))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(ACK))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": null})))
        .mount(&server)
        .await;

    let result = rest(&server)
        .await
        .ack(channel(), message(), 4305, AckBody::Channel)
        .await;

    assert!(
        matches!(
            result,
            Err(Failure::Request(RequestError::ServerError { status: 502 }))
        ),
        "{result:?}"
    );
    assert_eq!(requests(&server).await.len(), 1);
}

const SETTINGS_PROTO: &str = "/api/v9/users/@me/settings-proto/1";

// Only `settings`: the official client adds `required_data_version` to replay an offline edit.
#[tokio::test]
async fn a_settings_write_patches_the_proto_alone() {
    let server = MockServer::builder().start().await;
    Mock::given(method("PATCH"))
        .and(path(SETTINGS_PROTO))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"settings": "MgA="})))
        .expect(1)
        .mount(&server)
        .await;

    rest(&server)
        .await
        .patch_settings_proto(1, "MgIKAA==")
        .await
        .unwrap();

    let sent: Value = requests(&server).await[0].body_json().unwrap();
    assert_eq!(sent, json!({"settings": "MgIKAA=="}));
}

#[tokio::test]
async fn a_settings_write_waits_out_a_429() {
    let server = MockServer::builder().start().await;
    Mock::given(path(SETTINGS_PROTO))
        .respond_with(rate_limited(Some(0.05)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(SETTINGS_PROTO))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"settings": ""})))
        .mount(&server)
        .await;

    rest(&server)
        .await
        .patch_settings_proto(1, "MgA=")
        .await
        .unwrap();

    assert_eq!(requests(&server).await.len(), 2);
}

#[test]
fn a_deleted_reply_target_is_logged_as_its_own_kind() {
    assert_eq!(
        RequestError::ReplyTargetDeleted.kind(),
        "reply_target_deleted"
    );
}

mod mentions;
mod messages;
mod pins;
mod reactions;
