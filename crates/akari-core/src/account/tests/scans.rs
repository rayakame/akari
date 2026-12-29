use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;
use crate::state::MediaCover;

const DM: u64 = 300_000_000_000_000_010;
const SCAN: &str = "/api/v9/channels/300000000000000010/explicit-media";
const STRANGER: u64 = 100_000_000_000_000_002;

fn dm_message(seq: u64, id: u64, scanned: bool) -> Value {
    let mut message: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/message_create.json")).unwrap();
    message["id"] = id.to_string().into();
    message["channel_id"] = DM.to_string().into();
    message["author"]["id"] = STRANGER.to_string().into();
    let fields = message.as_object_mut().unwrap();
    fields.remove("guild_id");
    fields.remove("member");
    let mut image = json!({
        "id": format!("6000000000000{id:05}"), "filename": "photo.png", "size": 1000,
        "url": "https://cdn.discordapp.com/attachments/1/2/photo.png",
        "proxy_url": "https://media.discordapp.net/attachments/1/2/photo.png",
        "width": 640, "height": 480,
    });
    if scanned {
        image["content_scan_version"] = 4.into();
    }
    message["attachments"] = json!([image]);
    json!({"op": 0, "s": seq, "t": "MESSAGE_CREATE", "d": message})
}

fn cover(account: &Account, id: u64) -> Option<MediaCover> {
    let store = account.store();
    let message = store
        .message(Snowflake::new(DM), Snowflake::new(id))
        .expect("the message");
    store.shown_attachments(&message)[0].cover
}

async fn scans(server: &MockServer) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path() == SCAN)
        .collect()
}

fn asked(request: &Request) -> Vec<String> {
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    serde_json::from_value(body["message_ids"].clone()).unwrap()
}

// A stranger's unscanned image in a viewed DM is asked for once, PATCHed with its ID, and stops
// waiting after the wait (test timing) whether Discord answers or not.
#[tokio::test]
async fn unscanned_media_is_asked_for_once_and_stops_waiting() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.view_channel(Snowflake::new(DM));

    connection.send(dm_message(2, 10, false)).await;
    connection.send(dm_message(3, 11, true)).await;
    events_until(&subscription, "MessageInserted(11)").await;
    assert_eq!(cover(&account, 10), Some(MediaCover::Pending));

    events_until(&subscription, "MessageUpdated(10)").await;
    assert_eq!(cover(&account, 10), None);
    let requests = scans(&server).await;
    assert_eq!(requests.len(), 1, "once");
    assert_eq!(requests[0].method.as_str(), "PATCH");
    assert_eq!(asked(&requests[0]), ["10"]);
    assert!(requests[0].headers.get("authorization").is_some());
}

// The docs' limit: 1–75 message IDs per request; a page of 80 needs two.
#[tokio::test]
async fn a_page_of_messages_goes_in_chunks_of_75() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let page: Vec<Value> = (0..80)
        .rev()
        .map(|index| dm_message(0, 100 + index, false)["d"].clone())
        .collect();
    Mock::given(method("GET"))
        .and(path("/api/v9/channels/300000000000000010/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let _connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;

    account
        .load_messages(Snowflake::new(DM), MessageLoad::Latest { limit: 80 })
        .await
        .unwrap();
    events_until(&subscription, "MessageUpdated(179)").await;

    let mut sizes: Vec<usize> = scans(&server)
        .await
        .iter()
        .map(|request| asked(request).len())
        .collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [5, 75]);
}

// A failed request still ends the wait: the media shows.
#[tokio::test]
async fn a_failed_scan_still_ends_the_wait() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.view_channel(Snowflake::new(DM));

    connection.send(dm_message(2, 10, false)).await;

    events_until(&subscription, "MessageUpdated(10)").await;
    assert_eq!(cover(&account, 10), None);
}

// Review: the wait ends on time while the request hangs (its timeouts are 10 and 30 s).
#[tokio::test]
async fn the_wait_ends_on_time_while_the_request_hangs() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(204).set_delay(Duration::from_secs(20)))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.view_channel(Snowflake::new(DM));

    connection.send(dm_message(2, 10, false)).await;

    events_until(&subscription, "MessageUpdated(10)").await;
    assert_eq!(cover(&account, 10), None);
}

// Review: an ask that failed for a while is asked again with the next READY, not with every new
// message.
#[tokio::test]
async fn a_failed_ask_is_asked_again_with_the_next_ready() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.view_channel(Snowflake::new(DM));

    connection.send(dm_message(2, 10, false)).await;
    events_until(&subscription, "MessageUpdated(10)").await;
    connection.send(dm_message(3, 11, false)).await;
    events_until(&subscription, "MessageUpdated(11)").await;
    let asked_ids = |requests: Vec<Request>| requests.iter().map(asked).collect::<Vec<_>>();
    assert_eq!(
        asked_ids(scans(&server).await),
        [["10"], ["11"]],
        "not with a message"
    );

    connection.send(ready_payload(4, &fake, |_| {})).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while scans(&server).await.len() < 3 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(asked_ids(scans(&server).await), [["10"], ["11"], ["10"]]);
}

// A 401 on a scan means the token is gone, as on every other request.
#[tokio::test]
async fn a_401_on_a_scan_closes_the_account() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.view_channel(Snowflake::new(DM));

    connection.send(dm_message(2, 10, false)).await;

    assert_eq!(connection.client_close_code().await, Some(1000));
    events_until(&subscription, "Closed(AuthenticationFailed)").await;
}

#[tokio::test]
async fn pinned_unscanned_media_is_scanned_without_viewing_the_channel_and_does_not_retry_failed_asks()
 {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    // First PATCH fails (for message 9 in the window); later PATCHes succeed (for pinned 10).
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let mut pinned = dm_message(0, 10, false)["d"].clone();
    pinned["pinned"] = true.into();
    Mock::given(method("GET"))
        .and(path("/api/v9/channels/300000000000000010/messages/pins"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{
                "pinned_at": "2026-10-02T09:30:00.250000+00:00",
                "message": pinned,
            }],
            "has_more": false,
        })))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;

    // Message 9 fails its scan while DM is viewed, then DM is closed by viewing another channel.
    account.view_channel(Snowflake::new(DM));
    connection.send(dm_message(2, 9, false)).await;
    events_until(&subscription, "MessageUpdated(9)").await;

    // Load pins for DM: must scan pinned message 10 via PinsChanged without retrying failed 9.
    account.load_pins(Snowflake::new(DM)).await.unwrap();
    events_until(&subscription, &format!("PinsChanged({DM})")).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let store = account.store();
        let page = store.pins(Snowflake::new(DM));
        if let Some(item) = page.items.first()
            && store.shown_attachments(&item.message)[0].cover.is_none()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let store = account.store();
    let item = &store.pins(Snowflake::new(DM)).items[0];
    assert_eq!(store.shown_attachments(&item.message)[0].cover, None);
    let asked_ids: Vec<Vec<String>> = scans(&server).await.iter().map(asked).collect();
    assert_eq!(asked_ids, [["9"], ["10"]]);
}

// A mention in a group no window shows is the inbox's row, whose media is asked for too.
#[tokio::test]
async fn a_listed_mentions_media_is_asked_for() {
    const GROUP_SCAN: &str = "/api/v9/channels/300000000000000011/explicit-media";
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(GROUP_SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v9/users/@me/mentions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    let mut connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    account.load_mentions().await.unwrap();
    let mut mention = dm_message(2, 12, false);
    mention["d"]["channel_id"] = "300000000000000011".into();

    connection.send(mention).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut asked_ids = Vec::new();
    while asked_ids.is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
        asked_ids = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == GROUP_SCAN)
            .map(asked)
            .collect();
    }

    assert_eq!(asked_ids, [["12"]]);
}

#[tokio::test]
async fn hidden_mention_rows_wait_to_scan_until_the_user_may_view_the_channel() {
    const CHANNEL_SCAN: &str = "/api/v9/channels/300000000000000002/explicit-media";
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(CHANNEL_SCAN))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let mut hidden_mention = dm_message(0, 12, false)["d"].clone();
    hidden_mention["channel_id"] = GENERAL.to_string().into();
    hidden_mention["guild_id"] = "200000000000000001".into();
    Mock::given(method("GET"))
        .and(path("/api/v9/users/@me/mentions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([hidden_mention])))
        .mount(&server)
        .await;

    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    connection
        .send(ready_payload(1, &fake, |ready| {
            ready["user"]["nsfw_allowed"] = false.into();
            ready["guilds"][0]["properties"]["owner_id"] = STRANGER.to_string().into();
            ready["merged_members"][0][0]["roles"] = json!([]);
            ready["guilds"][0]["channels"][1]["permission_overwrites"] = json!([{
                "id": "200000000000000001", "type": 0, "allow": "0", "deny": "1024",
            }]);
        }))
        .await;
    events_until(&subscription, "Online").await;

    account.load_mentions().await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(account.store().mentions().items.is_empty());
    let while_hidden: Vec<Vec<String>> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == CHANNEL_SCAN)
        .map(asked)
        .collect();
    assert!(
        while_hidden.is_empty(),
        "must not scan a hidden mention row: {while_hidden:?}"
    );

    connection
        .send(json!({
            "op": 0, "s": 2, "t": "CHANNEL_UPDATE",
            "d": {
                "id": GENERAL.to_string(),
                "guild_id": "200000000000000001",
                "type": 0,
                "name": "general",
                "permission_overwrites": [],
            }
        }))
        .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut asked_ids = Vec::new();
    while asked_ids.is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
        asked_ids = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == CHANNEL_SCAN)
            .map(asked)
            .collect();
    }
    assert_eq!(asked_ids, [["12"]]);
}
