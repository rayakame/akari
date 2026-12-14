use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use wiremock::matchers::path_regex;

use super::reactions::{flaky, rest_at};
use super::*;
use crate::state::MentionsFilter;

const MENTIONS: &str = "/api/v9/users/@me/mentions";
const MESSAGE: u64 = 400_000_000_000_000_003;
const GUILD: u64 = 200_000_000_000_000_001;

fn mention(id: u64) -> Value {
    let mut message = created();
    message["id"] = id.to_string().into();
    message
}

async fn answering(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::builder().start().await;
    Mock::given(path_regex("/mentions"))
        .respond_with(answer)
        .mount(&server)
        .await;
    server
}

fn lines(requests: &[Request]) -> Vec<String> {
    requests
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

#[tokio::test]
async fn the_mentions_request_names_its_filter_and_cursor_as_the_official_client_does() {
    let server = answering(ResponseTemplate::new(200).set_body_json(json!([]))).await;
    let rest = rest(&server).await;
    let this_server = MentionsFilter::new(false, false, Some(Snowflake::new(GUILD)));

    rest.list_mentions(None, 25, &MentionsFilter::default())
        .await
        .unwrap();
    rest.list_mentions(Some(Snowflake::new(MESSAGE)), 25, &this_server)
        .await
        .unwrap();

    assert_eq!(
        lines(&requests(&server).await),
        [
            format!("GET {MENTIONS}?limit=25&roles=true&everyone=true"),
            format!(
                "GET {MENTIONS}?before={MESSAGE}&limit=25&guild_id={GUILD}&roles=false&everyone=false"
            ),
        ]
    );
}

#[tokio::test]
async fn a_mention_that_does_not_read_is_skipped_and_still_counted() {
    let server = answering(
        ResponseTemplate::new(200).set_body_json(json!([mention(MESSAGE), {"id": "nope"}])),
    )
    .await;

    let page = rest(&server)
        .await
        .list_mentions(None, 25, &MentionsFilter::default())
        .await
        .unwrap();

    assert_eq!(page.received, 2);
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, Snowflake::new(MESSAGE));
}

#[tokio::test]
async fn an_answer_that_is_no_list_of_mentions_is_unexpected() {
    let server = answering(ResponseTemplate::new(200).set_body_json(json!({"messages": []}))).await;

    let answer = rest(&server)
        .await
        .list_mentions(None, 25, &MentionsFilter::default())
        .await;

    assert!(
        matches!(answer, Err(RequestError::UnexpectedResponse)),
        "{answer:?}"
    );
}

#[tokio::test]
async fn removing_a_mention_deletes_it_by_the_messages_id() {
    let server = answering(ResponseTemplate::new(204)).await;

    rest(&server)
        .await
        .delete_mention(Snowflake::new(MESSAGE))
        .await
        .unwrap();

    assert_eq!(
        lines(&requests(&server).await),
        [format!("DELETE {MENTIONS}/{MESSAGE}")]
    );
}

#[tokio::test]
async fn both_mentions_requests_are_asked_once_more_after_a_connection_that_broke() {
    let (listing, listed) = flaky(1).await;
    let (removing, removed) = flaky(1).await;

    let page = rest_at(listing)
        .list_mentions(None, 25, &MentionsFilter::default())
        .await;
    let removal = rest_at(removing)
        .delete_mention(Snowflake::new(MESSAGE))
        .await;

    assert!(page.is_ok(), "{page:?}");
    assert!(removal.is_ok(), "{removal:?}");
    assert_eq!(listed.load(Ordering::SeqCst), 2);
    assert_eq!(removed.load(Ordering::SeqCst), 2);
}

// Reads requests on any connection, counting them, and answers each with 204 once a permit lets it.
async fn gated() -> (String, Arc<AtomicUsize>, Arc<tokio::sync::Semaphore>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (counter, permits) = (asked.clone(), gate.clone());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (counter, permits) = (counter.clone(), permits.clone());
            tokio::spawn(async move {
                let mut pending = Vec::new();
                let mut chunk = [0; 4096];
                while let Ok(read) = stream.read(&mut chunk).await {
                    if read == 0 {
                        return;
                    }
                    pending.extend_from_slice(&chunk[..read]);
                    while let Some(end) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                        pending.drain(..end + 4);
                        counter.fetch_add(1, Ordering::SeqCst);
                        permits.acquire().await.unwrap().forget();
                        let answer = b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n";
                        if stream.write_all(answer).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (format!("http://{address}/api/v9/"), asked, gate)
}

// One route for every message: the official client's `MENTIONS_MESSAGE_ID` names no channel.
#[tokio::test]
async fn removals_of_different_messages_go_out_one_at_a_time() {
    let (api, asked, gate) = gated().await;
    let rest = Arc::new(rest_at(api));

    let first = tokio::spawn({
        let rest = rest.clone();
        async move { rest.delete_mention(Snowflake::new(MESSAGE)).await }
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while asked.load(Ordering::SeqCst) == 0 {
        assert!(tokio::time::Instant::now() < deadline, "never asked");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let second = tokio::spawn({
        let rest = rest.clone();
        async move { rest.delete_mention(Snowflake::new(MESSAGE + 1)).await }
    });
    let lane = RouteKey::new(Method::Delete, MENTION, 0);
    while rest.limiter.on_lane(&lane) < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the second removal never queued behind the first"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let while_held = asked.load(Ordering::SeqCst);
    gate.add_permits(2);
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();

    assert_eq!(
        while_held, 1,
        "the second removal didn't wait for the first"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}
