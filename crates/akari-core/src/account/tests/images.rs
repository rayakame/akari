use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::cache::tests::TempDir;
use crate::gateway::fake::client_with_media;
use crate::media::sniff::tests::{png_bytes, webp_bytes};
use crate::media::{AnimatedFormat, EmbedSlot, ImageError, ImageKey, ImageRequest};
use crate::state::ImageHash;

const ME: u64 = 100_000_000_000_000_001;
const AUTHOR: u64 = 100_000_000_000_000_002;
const HASH: &str = "0123456789abcdef0123456789abcdef";
const MESSAGE: u64 = 400_000_000_000_000_050;
const ATTACHMENT: u64 = 400_000_000_000_000_051;
const AVATAR_PATH: &str = "/avatars/100000000000000002/0123456789abcdef0123456789abcdef.webp";
const REFRESH: &str = "/api/v9/attachments/refresh-urls";

struct Online {
    account: Account,
    server: MockServer,
    dir: TempDir,
    _connection: FakeConnection,
    _fake: FakeGateway,
}

impl Online {
    fn uri(&self) -> String {
        self.server.uri()
    }

    fn image_directory(&self) -> std::path::PathBuf {
        self.dir.path().join(ME.to_string())
    }

    async fn requests_to(&self, wanted: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|request| request.url.path() == wanted)
            .collect()
    }
}

async fn connected() -> Online {
    connected_with(None, TempDir::new()).await
}

// With the CDN at `cdn` instead of the mock server, keeping images under `dir`.
async fn connected_with(cdn: Option<String>, dir: TempDir) -> Online {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let client = match cdn {
        None => client_with_media(fake.url(), &server.uri()),
        Some(cdn) => crate::gateway::fake::client_with_endpoints(
            crate::Endpoints {
                gateway: fake.url(),
                api: format!("{}/api/v9/", server.uri()),
                cdn: cdn.clone(),
                media: cdn,
                allow_plaintext: true,
                ..crate::Endpoints::default()
            },
            Arc::new(crate::gateway::fake::NoStore),
        ),
    }
    .with_image_cache(dir.path().to_path_buf());
    let account = Account::start_as(
        client,
        Token::new(TOKEN.to_owned()),
        timing(),
        DEFAULT_LIMITS,
        Snowflake::new(ME),
    )
    .unwrap();
    let subscription = account.store().subscribe();
    let connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    Online {
        account,
        server,
        dir,
        _connection: connection,
        _fake: fake,
    }
}

fn avatar() -> ImageKey {
    ImageKey::Avatar {
        user: Snowflake::new(AUTHOR),
        hash: ImageHash::parse(HASH),
    }
}

fn request(key: ImageKey, side: u32) -> ImageRequest {
    ImageRequest {
        key,
        width: side,
        height: side,
        animated: None,
    }
}

fn webp(side: u32) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "image/webp")
        .set_body_bytes(webp_bytes(side, side, false))
}

fn png(width: u32, height: u32) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "image/png")
        .set_body_bytes(png_bytes(width, height, false))
}

async fn serve(server: &MockServer, at: &str, answer: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(answer)
        .mount(server)
        .await;
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn signature(ex: i64) -> String {
    format!("ex={ex:x}&is={:x}&hm=5eed", ex - 86_400)
}

fn attachment_path() -> String {
    format!("/attachments/{GENERAL}/{ATTACHMENT}/photo.png")
}

fn attachment_json(online: &Online, ex: i64) -> Value {
    attachment_json_at(&online.uri(), ex)
}

// An attachment whose links point at `host`.
fn attachment_json_at(host: &str, ex: i64) -> Value {
    let link = format!("{host}{}?{}&", attachment_path(), signature(ex));
    json!({
        "id": ATTACHMENT.to_string(),
        "filename": "photo.png",
        "size": 2000,
        "url": link,
        "proxy_url": link,
        "width": 1920,
        "height": 1080,
        "content_type": "image/png",
    })
}

fn attachment_key() -> ImageKey {
    ImageKey::Attachment {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        id: Snowflake::new(ATTACHMENT),
    }
}

// The message the attachment and embed tests ask about, loaded into #general.
async fn load_message(online: &Online, edit: impl FnOnce(&mut Value)) {
    let mut message = message(0, MESSAGE)["d"].clone();
    message.as_object_mut().unwrap().remove("nonce");
    edit(&mut message);
    Mock::given(method("GET"))
        .and(path(MESSAGES))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([message])))
        .mount(&online.server)
        .await;
    online
        .account
        .load_messages(general(), MessageLoad::Latest { limit: 50 })
        .await
        .unwrap();
}

#[tokio::test]
async fn an_avatar_is_fetched_without_the_token_or_discords_headers() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;

    let file = online.account.image(request(avatar(), 80)).await.unwrap();

    assert_eq!((file.width, file.height), (80, 80));
    assert!(!file.animated);
    assert!(!file.from_disk);
    assert!(file.path.starts_with(online.image_directory()));
    assert_eq!(
        std::fs::read(&file.path).unwrap(),
        webp_bytes(80, 80, false)
    );
    let requests = online.requests_to(AVATAR_PATH).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.url.query(), Some("size=80"));
    for header in [
        "authorization",
        "x-super-properties",
        "x-discord-locale",
        "x-fingerprint",
        "cookie",
    ] {
        assert!(!request.headers.contains_key(header), "{header}");
    }
    let agent = online
        .account
        .shared
        .rest
        .client()
        .properties()
        .browser_user_agent
        .clone();
    assert_eq!(request.headers["user-agent"], agent.as_str());
}

#[tokio::test]
async fn the_second_ask_is_answered_from_disk() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;

    let first = online.account.image(request(avatar(), 80)).await.unwrap();
    let smaller = online.account.image(request(avatar(), 40)).await.unwrap();

    assert!(smaller.from_disk, "the larger file answers a smaller box");
    assert_eq!(smaller.path, first.path);
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 1);
}

#[tokio::test]
async fn waiters_for_the_same_image_share_one_download() {
    let online = connected().await;
    serve(
        &online.server,
        AVATAR_PATH,
        webp(80).set_delay(Duration::from_millis(200)),
    )
    .await;

    let answers =
        futures_util::future::join_all((0..5).map(|_| online.account.image(request(avatar(), 80))))
            .await;

    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 1);
}

#[tokio::test]
async fn the_last_waiter_gone_cancels_the_download() {
    let online = connected().await;
    Mock::given(path(AVATAR_PATH))
        .respond_with(webp(80).set_delay(Duration::from_secs(5)))
        .up_to_n_times(1)
        .mount(&online.server)
        .await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    let account = Arc::new(online.account);
    let first = {
        let account = account.clone();
        tokio::spawn(async move { account.image(request(avatar(), 80)).await })
    };
    while online
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|r| r.url.path() != AVATAR_PATH)
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    first.abort();
    let _ = first.await;
    let second = account.image(request(avatar(), 80)).await;

    assert!(second.is_ok(), "{second:?}");
    let requests: Vec<_> = online
        .server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path() == AVATAR_PATH)
        .collect();
    assert_eq!(requests.len(), 2, "a new download, not the cancelled one");
}

// Holds each request until the test releases it, counting how many are held at once.
struct ConcurrencyGate {
    in_flight: std::sync::atomic::AtomicUsize,
    peak: std::sync::atomic::AtomicUsize,
    arrived: std::sync::atomic::AtomicUsize,
    entered: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
}

impl ConcurrencyGate {
    fn new() -> Self {
        Self {
            in_flight: std::sync::atomic::AtomicUsize::new(0),
            peak: std::sync::atomic::AtomicUsize::new(0),
            arrived: std::sync::atomic::AtomicUsize::new(0),
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Semaphore::new(0),
        }
    }

    async fn wait_arrived(&self, target: usize) {
        use std::sync::atomic::Ordering;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let notified = self.entered.notified();
                if self.arrived.load(Ordering::SeqCst) >= target {
                    return;
                }
                notified.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected {target} requests to arrive"));
    }
}

#[tokio::test]
async fn at_most_eight_downloads_run_at_once() {
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let gate = Arc::new(ConcurrencyGate::new());
    let body = webp_bytes(80, 80, false);
    let response = {
        let mut raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(&body);
        Arc::new(raw)
    };
    let server = {
        let gate = gate.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let gate = gate.clone();
                let response = response.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0_u8; 512];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let now = gate.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    gate.peak.fetch_max(now, Ordering::SeqCst);
                    gate.arrived.fetch_add(1, Ordering::SeqCst);
                    gate.entered.notify_waiters();

                    let _permit = gate.release.acquire().await.unwrap();
                    gate.in_flight.fetch_sub(1, Ordering::SeqCst);
                    let _ = stream.write_all(&response).await;
                    let _ = stream.shutdown().await;
                });
            }
        })
    };

    let online = connected_with(Some(format!("http://{addr}")), TempDir::new()).await;
    let account = Arc::new(online.account);
    let keys: Vec<ImageKey> = (0..20)
        .map(|n| ImageKey::Avatar {
            user: Snowflake::new(AUTHOR + n),
            hash: ImageHash::parse(HASH),
        })
        .collect();
    let all = {
        let account = account.clone();
        tokio::spawn(async move {
            futures_util::future::join_all(
                keys.into_iter().map(|key| account.image(request(key, 80))),
            )
            .await
        })
    };

    gate.wait_arrived(8).await;
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    assert_eq!(gate.arrived.load(Ordering::SeqCst), 8);
    assert_eq!(gate.in_flight.load(Ordering::SeqCst), 8);
    assert_eq!(gate.peak.load(Ordering::SeqCst), 8);

    // Release one slot at a time so each completion hands off to exactly one queued download.
    for expected in 9..=20 {
        gate.release.add_permits(1);
        gate.wait_arrived(expected).await;
        assert_eq!(
            gate.peak.load(Ordering::SeqCst),
            8,
            "concurrency exceeded 8 at arrival {expected}"
        );
    }

    gate.release.add_permits(8);
    let answers = all.await.unwrap();
    server.abort();

    assert!(answers.iter().all(Result::is_ok));
    assert_eq!(gate.arrived.load(Ordering::SeqCst), 20);
    assert_eq!(gate.peak.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn server_errors_are_tried_three_times() {
    let online = connected().await;
    Mock::given(path(AVATAR_PATH))
        .respond_with(ResponseTemplate::new(503))
        .mount(&online.server)
        .await;

    let failed = online.account.image(request(avatar(), 80)).await;

    assert_eq!(failed, Err(ImageError::Unavailable));
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 3);
}

#[tokio::test]
async fn a_server_error_then_success_answers() {
    let online = connected().await;
    Mock::given(path(AVATAR_PATH))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(2)
        .mount(&online.server)
        .await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;

    assert!(online.account.image(request(avatar(), 80)).await.is_ok());
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 3);
}

#[tokio::test]
async fn a_429_pauses_that_host() {
    let online = connected().await;
    let other = "/avatars/100000000000000009/0123456789abcdef0123456789abcdef.webp";
    Mock::given(path(AVATAR_PATH))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0.3"))
        .up_to_n_times(1)
        .mount(&online.server)
        .await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    serve(&online.server, other, webp(80)).await;
    let started = std::time::Instant::now();

    let limited = online.account.image(request(avatar(), 80)).await;
    let after = online
        .account
        .image(request(
            ImageKey::Avatar {
                user: Snowflake::new(100_000_000_000_000_009),
                hash: ImageHash::parse(HASH),
            },
            80,
        ))
        .await;

    assert!(limited.is_ok() && after.is_ok());
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "waited out Retry-After"
    );
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 2);
}

#[tokio::test]
async fn a_404_is_remembered_for_the_session() {
    let online = connected().await;
    Mock::given(path(AVATAR_PATH))
        .respond_with(ResponseTemplate::new(404))
        .mount(&online.server)
        .await;

    assert_eq!(
        online.account.image(request(avatar(), 80)).await,
        Err(ImageError::NotFound)
    );
    assert_eq!(
        online.account.image(request(avatar(), 160)).await,
        Err(ImageError::NotFound)
    );
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 1);
}

#[tokio::test]
async fn redirects_are_refused() {
    let online = connected().await;
    Mock::given(path(AVATAR_PATH))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/elsewhere", online.uri())),
        )
        .mount(&online.server)
        .await;
    serve(&online.server, "/elsewhere", webp(80)).await;

    assert!(online.account.image(request(avatar(), 80)).await.is_err());
    assert!(online.requests_to("/elsewhere").await.is_empty());
}

#[tokio::test]
async fn only_images_are_kept() {
    let online = connected().await;
    let page = "/avatars/100000000000000002/0123456789abcdef0123456789abcdef.webp";
    Mock::given(path(page))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_bytes(webp_bytes(80, 80, false)),
        )
        .up_to_n_times(1)
        .mount(&online.server)
        .await;
    Mock::given(path(page))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/webp")
                .set_body_bytes(b"<html>not an image</html>".to_vec()),
        )
        .mount(&online.server)
        .await;

    assert_eq!(
        online.account.image(request(avatar(), 80)).await,
        Err(ImageError::NotAnImage)
    );
    assert_eq!(
        online.account.image(request(avatar(), 80)).await,
        Err(ImageError::NotAnImage)
    );
    assert_eq!(
        std::fs::read_dir(online.image_directory().join("files"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn bodies_and_pixels_have_caps() {
    let online = connected().await;
    let huge = "/avatars/100000000000000003/0123456789abcdef0123456789abcdef.webp";
    let mut body = webp_bytes(80, 80, false);
    body.resize(crate::media::MAX_BODY + 1, 0);
    serve(
        &online.server,
        huge,
        ResponseTemplate::new(200)
            .insert_header("content-type", "image/webp")
            .set_body_bytes(body),
    )
    .await;
    serve(
        &online.server,
        AVATAR_PATH,
        ResponseTemplate::new(200)
            .insert_header("content-type", "image/webp")
            .set_body_bytes(webp_bytes(10_000, 10_000, false)),
    )
    .await;

    let too_many_bytes = online
        .account
        .image(request(
            ImageKey::Avatar {
                user: Snowflake::new(100_000_000_000_000_003),
                hash: ImageHash::parse(HASH),
            },
            80,
        ))
        .await;
    let too_many_pixels = online.account.image(request(avatar(), 80)).await;

    assert_eq!(too_many_bytes, Err(ImageError::TooLarge));
    assert_eq!(too_many_pixels, Err(ImageError::TooLarge));
}

#[tokio::test]
async fn offline_answers_from_disk_and_fails_fast_otherwise() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    online.account.image(request(avatar(), 80)).await.unwrap();

    online.account.disconnect();
    let cached = online.account.image(request(avatar(), 80)).await;
    let uncached = online
        .account
        .image(request(ImageKey::DefaultAvatar { index: 3 }, 80))
        .await;

    assert!(cached.unwrap().from_disk);
    assert_eq!(uncached, Err(ImageError::Unavailable));
    assert!(online.requests_to("/embed/avatars/3.png").await.is_empty());
}

#[tokio::test]
async fn a_closed_account_has_no_images() {
    let online = connected().await;

    online.account.close();

    assert_eq!(
        online.account.image(request(avatar(), 80)).await,
        Err(ImageError::Closed)
    );
}

#[tokio::test]
async fn default_avatars_are_the_cdns_pngs() {
    let online = connected().await;
    serve(&online.server, "/embed/avatars/5.png", png(256, 256)).await;

    let file = online
        .account
        .image(request(ImageKey::DefaultAvatar { index: 5 }, 80))
        .await
        .unwrap();
    let again = online
        .account
        .image(request(ImageKey::DefaultAvatar { index: 5 }, 320))
        .await
        .unwrap();

    assert_eq!((file.width, file.height), (256, 256));
    assert!(again.from_disk, "the source's own size answers any box");
    let requests = online.requests_to("/embed/avatars/5.png").await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.query(), None);
    assert_eq!(
        online
            .account
            .image(request(ImageKey::DefaultAvatar { index: 6 }, 80))
            .await,
        Err(ImageError::UnknownKey)
    );
}

#[tokio::test]
async fn an_animation_is_asked_in_the_hosts_form() {
    let online = connected().await;
    let animated = "a_0123456789abcdef0123456789abcdef";
    let gif = format!("/avatars/{AUTHOR}/{animated}.gif");
    let mut body = b"GIF89a".to_vec();
    body.extend([80, 0, 80, 0, 0, 0, 0]);
    for _ in 0..2 {
        body.extend([0x2c, 0, 0, 0, 0, 80, 0, 80, 0, 0, 2, 2, 0x4c, 0x01, 0]);
    }
    body.push(0x3b);
    serve(
        &online.server,
        &gif,
        ResponseTemplate::new(200)
            .insert_header("content-type", "image/gif")
            .set_body_bytes(body),
    )
    .await;

    let file = online
        .account
        .image(ImageRequest {
            key: ImageKey::Avatar {
                user: Snowflake::new(AUTHOR),
                hash: ImageHash::parse(animated),
            },
            width: 80,
            height: 80,
            animated: Some(AnimatedFormat::Gif),
        })
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!(
        online.requests_to(&gif).await[0].url.query(),
        Some("size=80")
    );
}

// A media post's thumbnail isn't among the attachments a message shows, but its key is an
// attachment's like any other.
#[tokio::test]
async fn a_thumbnail_attachment_is_found_by_its_key() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        let mut tile = attachment_json(&online, fresh);
        tile["flags"] = (1 << 1).into();
        message["attachments"] = json!([tile]);
    })
    .await;
    serve(&online.server, &attachment_path(), png(1024, 576)).await;
    let store = online.account.store();
    let message = store
        .message(general(), Snowflake::new(MESSAGE))
        .expect("the message");
    assert!(store.shown_attachments(&message).is_empty());
    let tile = store.shown_thumbnail(&message).expect("a thumbnail");
    assert_eq!(message.attachments[tile.index].id.get(), ATTACHMENT);

    let file = online
        .account
        .image(ImageRequest {
            key: attachment_key(),
            width: 800,
            height: 450,
            animated: None,
        })
        .await
        .unwrap();

    assert_eq!((file.width, file.height), (1024, 576));
    assert_eq!(online.requests_to(&attachment_path()).await.len(), 1);
}

#[tokio::test]
async fn an_attachment_comes_from_the_proxy_at_the_boxs_size() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, fresh)]);
    })
    .await;
    serve(&online.server, &attachment_path(), png(1024, 576)).await;

    let file = online
        .account
        .image(ImageRequest {
            key: attachment_key(),
            width: 800,
            height: 450,
            animated: None,
        })
        .await
        .unwrap();

    assert_eq!((file.width, file.height), (1024, 576));
    let requests = online.requests_to(&attachment_path()).await;
    let query = requests[0].url.query().unwrap().to_owned();
    assert!(query.starts_with(&signature(fresh)), "{query}");
    assert!(
        query.ends_with("format=webp&quality=lossless&width=1024&height=576"),
        "{query}"
    );
    assert!(
        online.requests_to(REFRESH).await.is_empty(),
        "the link wasn't due"
    );
}

#[tokio::test]
async fn an_expiring_link_is_renewed_first() {
    let online = connected().await;
    let stale = now_seconds() + 60;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, stale)]);
    })
    .await;
    let renewed = format!(
        "{}{}?{}&",
        online.uri(),
        attachment_path(),
        signature(fresh)
    );
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let original = body["attachment_urls"][0].as_str().unwrap().to_owned();
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": original, "refreshed": renewed}]}),
            )
        })
        .expect(1)
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .and(query_param("ex", format!("{fresh:x}")))
        .respond_with(png(1024, 576))
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .respond_with(ResponseTemplate::new(403))
        .mount(&online.server)
        .await;

    let file = online
        .account
        .image(ImageRequest {
            key: attachment_key(),
            width: 800,
            height: 450,
            animated: None,
        })
        .await;

    assert!(file.is_ok(), "{file:?}");
    let original = online
        .account
        .original_url(&attachment_key())
        .await
        .unwrap();
    assert!(
        original.contains(&format!("ex={fresh:x}")),
        "the renewed link is kept"
    );
}

#[tokio::test]
async fn a_denied_link_past_its_expiry_is_renewed_once() {
    let online = connected().await;
    let past = now_seconds() - 600;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, past)]);
    })
    .await;
    let renewals = Arc::new(Mutex::new(0));
    let counted = renewals.clone();
    let uri = online.uri();
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let original = body["attachment_urls"][0].as_str().unwrap().to_owned();
            let mut renewals = counted.lock().unwrap();
            *renewals += 1;
            // The first renewal is past its expiry too, as with a skewed clock.
            let ex = if *renewals == 1 { past + 1 } else { fresh };
            let refreshed = format!("{uri}{}?{}&", attachment_path(), signature(ex));
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": original, "refreshed": refreshed}]}),
            )
        })
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .and(query_param("ex", format!("{fresh:x}")))
        .respond_with(png(1024, 576))
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .respond_with(ResponseTemplate::new(403))
        .mount(&online.server)
        .await;

    let file = online
        .account
        .image(ImageRequest {
            key: attachment_key(),
            width: 800,
            height: 450,
            animated: None,
        })
        .await;

    assert!(file.is_ok(), "{file:?}");
    assert_eq!(*renewals.lock().unwrap(), 2);
}

#[tokio::test]
async fn an_unknown_message_or_one_off_discords_hosts() {
    let online = connected().await;
    assert_eq!(
        online.account.image(request(attachment_key(), 80)).await,
        Err(ImageError::UnknownKey)
    );
    load_message(&online, |message| {
        let mut elsewhere = attachment_json(&online, now_seconds() + 86_400);
        elsewhere["proxy_url"] = "https://example.com/photo.png".into();
        message["attachments"] = json!([elsewhere]);
    })
    .await;

    assert_eq!(
        online.account.image(request(attachment_key(), 80)).await,
        Err(ImageError::Unsupported)
    );
}

#[tokio::test]
async fn an_embed_image_and_its_icons() {
    let online = connected().await;
    let image = format!("{}/external/abc/https/example.com/card.png", online.uri());
    let icon = format!("{}/external/def/https/example.com/icon.png", online.uri());
    load_message(&online, |message| {
        message["embeds"] = json!([{
            "type": "rich",
            "url": "https://example.com/",
            "image": {"url": "https://example.com/card.png", "proxy_url": image, "width": 1200, "height": 630},
            "author": {"name": "Example", "icon_url": "https://example.com/icon.png", "proxy_icon_url": icon},
        }]);
    })
    .await;
    serve(
        &online.server,
        "/external/abc/https/example.com/card.png",
        png(1024, 538),
    )
    .await;
    serve(
        &online.server,
        "/external/def/https/example.com/icon.png",
        png(64, 64),
    )
    .await;
    let embed = |slot| ImageKey::EmbedMedia {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        embed: 0,
        slot,
    };

    let card = online
        .account
        .image(ImageRequest {
            key: embed(EmbedSlot::Image),
            width: 800,
            height: 420,
            animated: None,
        })
        .await
        .unwrap();
    let author = online
        .account
        .image(request(embed(EmbedSlot::AuthorIcon), 48))
        .await
        .unwrap();

    assert_eq!(card.width, 1024);
    assert_eq!(author.width, 64);
    assert_eq!(
        online
            .account
            .image(request(embed(EmbedSlot::FooterIcon), 40))
            .await,
        Err(ImageError::UnknownKey)
    );
    assert_eq!(
        online
            .account
            .original_url(&embed(EmbedSlot::Image))
            .await
            .unwrap(),
        "https://example.com/card.png"
    );
}

// A video embed's poster when it has no thumbnail: the proxy's still of the video, as the
// official client asks it (`format=webp`); the original is Discord's copy, for playback.
#[tokio::test]
async fn an_embeds_video_gives_its_still_and_its_copy() {
    let online = connected().await;
    let video = format!("{}/external/vid/https/example.com/clip.mp4", online.uri());
    load_message(&online, |message| {
        message["embeds"] = json!([{
            "type": "gifv",
            "url": "https://example.com/clip",
            "video": {"url": "https://example.com/clip.mp4", "proxy_url": video, "width": 640, "height": 360},
        }]);
    })
    .await;
    serve(
        &online.server,
        "/external/vid/https/example.com/clip.mp4",
        png(640, 360),
    )
    .await;
    let key = ImageKey::EmbedMedia {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        embed: 0,
        slot: EmbedSlot::Video,
    };

    let still = online
        .account
        .image(ImageRequest {
            key: key.clone(),
            width: 400,
            height: 225,
            animated: None,
        })
        .await
        .unwrap();

    assert_eq!(still.width, 640);
    let asked = online
        .requests_to("/external/vid/https/example.com/clip.mp4")
        .await;
    assert!(
        asked[0]
            .url
            .query()
            .unwrap_or_default()
            .contains("format=webp"),
        "{:?}",
        asked[0].url
    );
    assert_eq!(online.account.original_url(&key).await.unwrap(), video);
}

#[tokio::test]
async fn original_url_rejects_non_http_schemes_for_embeds_and_attachments() {
    let online = connected().await;
    let proxy = format!("{}/external/sig/https/example.com/card.png", online.uri());
    load_message(&online, |message| {
        message["attachments"] = json!([
            {
                "id": ATTACHMENT.to_string(),
                "filename": "report.pdf",
                "size": 128,
                "url": "file:///etc/passwd",
                "proxy_url": "file:///etc/passwd",
            },
            {
                "id": (ATTACHMENT + 1).to_string(),
                "filename": "other.pdf",
                "size": 128,
                "url": "https://evil.example/attachments/1/2/other.pdf",
                "proxy_url": "https://evil.example/attachments/1/2/other.pdf",
            },
        ]);
        message["embeds"] = json!([{
            "type": "image",
            "image": {
                "url": "file:///etc/passwd",
                "proxy_url": proxy,
                "width": 640,
                "height": 360,
            },
        }]);
    })
    .await;

    let embed_key = ImageKey::EmbedMedia {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        embed: 0,
        slot: EmbedSlot::Image,
    };
    let untrusted_attachment = ImageKey::Attachment {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        id: Snowflake::new(ATTACHMENT + 1),
    };
    assert_eq!(
        online.account.original_url(&embed_key).await,
        Err(ImageError::Unsupported)
    );
    assert_eq!(
        online.account.original_url(&attachment_key()).await,
        Err(ImageError::Unsupported)
    );
    assert_eq!(
        online.account.original_url(&untrusted_attachment).await,
        Err(ImageError::Unsupported)
    );
}

#[tokio::test]
async fn a_file_gone_from_disk_is_fetched_again() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    let first = online.account.image(request(avatar(), 80)).await.unwrap();
    std::fs::remove_file(&first.path).unwrap();

    let again = online.account.image(request(avatar(), 80)).await.unwrap();

    assert!(!again.from_disk);
    assert!(again.path.exists());
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 2);
}

#[tokio::test]
async fn clearing_images_deletes_them() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    let first = online.account.image(request(avatar(), 80)).await.unwrap();

    online.account.clear_images().await;

    assert!(!first.path.exists());
    assert!(
        !online
            .account
            .image(request(avatar(), 80))
            .await
            .unwrap()
            .from_disk
    );
}

#[tokio::test]
async fn saving_an_original_streams_it() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, fresh)]);
    })
    .await;
    let original = vec![9_u8; 300_000];
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(original.clone()),
        )
        .mount(&online.server)
        .await;
    let destination = online.dir.path().join("saved.png");

    let written = online
        .account
        .save_original(&attachment_key(), &destination)
        .await
        .unwrap();

    assert_eq!(written, 300_000);
    assert_eq!(std::fs::read(&destination).unwrap(), original);
    let request = &online.requests_to(&attachment_path()).await[0];
    let query = request.url.query().unwrap();
    assert!(
        !query.contains("width") && !query.contains("format"),
        "{query}"
    );
}

#[tokio::test]
async fn forgetting_the_account_deletes_its_images() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    online.account.image(request(avatar(), 80)).await.unwrap();
    let client = online.account.shared.rest.client().clone();

    client.forget_account(Snowflake::new(ME)).await.unwrap();

    assert!(!online.image_directory().exists());
}

// The first avatar is refused once with a 429; notes when each request arrived.
#[derive(Clone, Default)]
struct RateLimited(Arc<Mutex<Vec<(String, std::time::Instant)>>>);

impl Respond for RateLimited {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut arrivals = self.0.lock().unwrap();
        let first = arrivals.is_empty();
        arrivals.push((request.url.path().to_owned(), std::time::Instant::now()));
        if first {
            ResponseTemplate::new(429).insert_header("retry-after", "0.3")
        } else {
            webp(80)
        }
    }
}

#[tokio::test]
async fn a_429_holds_back_other_downloads_from_that_host() {
    let online = connected().await;
    let arrivals = RateLimited::default();
    Mock::given(method("GET"))
        .respond_with(arrivals.clone())
        .mount(&online.server)
        .await;
    let account = Arc::new(online.account);
    let limited = {
        let account = account.clone();
        tokio::spawn(async move { account.image(request(avatar(), 80)).await })
    };
    while arrivals.0.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;

    let other = account
        .image(request(
            ImageKey::Avatar {
                user: Snowflake::new(100_000_000_000_000_009),
                hash: ImageHash::parse(HASH),
            },
            80,
        ))
        .await;

    assert!(other.is_ok() && limited.await.unwrap().is_ok());
    let arrivals = arrivals.0.lock().unwrap().clone();
    let refused = arrivals[0].1;
    let others: Vec<_> = arrivals[1..].iter().map(|(_, at)| *at - refused).collect();
    assert!(
        others
            .iter()
            .all(|after| *after >= Duration::from_millis(300)),
        "{others:?}"
    );
}

// Answers every request with a chunked body of `bytes`, so no Content-Length tells its size.
async fn chunked_cdn(bytes: usize) -> String {
    let mut body = webp_bytes(80, 80, false);
    body.resize(bytes, 0);
    chunked_cdn_with("image/webp", body).await
}

// Answers every request with `body`, chunked: no length ahead of it.
async fn chunked_cdn_with(content_type: &'static str, body: Vec<u8>) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut request = [0; 4096];
                let _ = stream.read(&mut request).await;
                let mut answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ntransfer-encoding: chunked\r\n\r\n"
                )
                .into_bytes();
                for chunk in body.chunks(16 * 1024) {
                    answer.extend(format!("{:x}\r\n", chunk.len()).as_bytes());
                    answer.extend(chunk);
                    answer.extend(b"\r\n");
                }
                answer.extend(b"0\r\n\r\n");
                let _ = stream.write_all(&answer).await;
            });
        }
    });
    format!("http://{address}/")
}

#[tokio::test]
async fn a_body_without_a_length_is_capped_while_it_streams() {
    let online = connected_with(
        Some(chunked_cdn(crate::media::MAX_BODY + 1).await),
        TempDir::new(),
    )
    .await;

    assert_eq!(
        online.account.image(request(avatar(), 80)).await,
        Err(ImageError::TooLarge)
    );
}

#[tokio::test]
async fn a_source_smaller_than_asked_answers_larger_asks() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(128)).await;

    let first = online.account.image(request(avatar(), 160)).await.unwrap();
    let larger = online.account.image(request(avatar(), 320)).await.unwrap();

    assert_eq!(
        first.width, 128,
        "the CDN never answers larger than the source"
    );
    assert!(larger.from_disk, "nothing larger exists");
    assert_eq!(online.requests_to(AVATAR_PATH).await.len(), 1);
}

#[tokio::test]
async fn forgetting_the_account_mid_download_leaves_nothing_behind() {
    let online = connected().await;
    serve(
        &online.server,
        AVATAR_PATH,
        webp(80).set_delay(Duration::from_millis(300)),
    )
    .await;
    let account = Arc::new(online.account);
    let downloading = {
        let account = account.clone();
        tokio::spawn(async move { account.image(request(avatar(), 80)).await })
    };
    while online.server.received_requests().await.unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let client = account.shared.rest.client().clone();

    client.forget_account(Snowflake::new(ME)).await.unwrap();
    let late = downloading.await.unwrap();
    let after = account.image(request(avatar(), 80)).await;

    assert!(late.is_err(), "{late:?}");
    assert_eq!(after, Err(ImageError::Unavailable));
    assert!(!online.dir.path().join(ME.to_string()).exists());
    assert_eq!(
        online
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == AVATAR_PATH)
            .count(),
        1,
        "nothing downloads after the account is forgotten"
    );
}

// The first request is refused with a 429; the next seven hold every slot for a while.
#[derive(Clone, Default)]
struct Crowded(Arc<Mutex<Vec<(String, std::time::Instant)>>>);

impl Respond for Crowded {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut arrivals = self.0.lock().unwrap();
        let first = arrivals.is_empty();
        arrivals.push((request.url.path().to_owned(), std::time::Instant::now()));
        if first {
            // Refused only once every slot is taken.
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0.4")
                .set_delay(Duration::from_millis(200))
        } else if arrivals.len() <= 8 {
            webp(80).set_delay(Duration::from_millis(800))
        } else {
            webp(80)
        }
    }
}

#[tokio::test]
async fn a_429_holds_back_requests_already_waiting_for_a_slot() {
    let online = connected().await;
    let arrivals = Crowded::default();
    Mock::given(method("GET"))
        .respond_with(arrivals.clone())
        .mount(&online.server)
        .await;
    let account = Arc::new(online.account);
    let key = |n: u64| ImageKey::Avatar {
        user: Snowflake::new(AUTHOR + n),
        hash: ImageHash::parse(HASH),
    };
    let mut tasks = Vec::new();
    for n in 0..8 {
        let account = account.clone();
        tasks.push(tokio::spawn(async move {
            account.image(request(key(n), 80)).await
        }));
        while arrivals.0.lock().unwrap().len() <= n as usize {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    // Queued behind the eight; the 429 frees a slot during its own pause.
    let queued = {
        let account = account.clone();
        tokio::spawn(async move { account.image(request(key(20), 80)).await })
    };

    for task in tasks {
        assert!(task.await.unwrap().is_ok());
    }
    assert!(queued.await.unwrap().is_ok());
    let arrivals = arrivals.0.lock().unwrap().clone();
    let paused_until = arrivals[0].1 + Duration::from_millis(600);
    for (path, at) in &arrivals[8..] {
        assert!(*at >= paused_until, "{path} came during the pause");
    }
}

#[tokio::test]
async fn a_link_discord_wont_renew_is_not_found_for_the_session() {
    let online = connected().await;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, now_seconds() - 600)]);
    })
    .await;
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"refreshed_urls": []})))
        .mount(&online.server)
        .await;
    let ask = || ImageRequest {
        key: attachment_key(),
        width: 800,
        height: 450,
        animated: None,
    };

    assert_eq!(online.account.image(ask()).await, Err(ImageError::NotFound));
    assert_eq!(online.account.image(ask()).await, Err(ImageError::NotFound));
    assert_eq!(online.requests_to(REFRESH).await.len(), 1);
}

#[tokio::test]
async fn images_go_where_ready_says_the_account_is() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let dir = TempDir::new();
    let client =
        client_with_media(fake.url(), &server.uri()).with_image_cache(dir.path().to_path_buf());
    // The host thought it was another account; READY names ME.
    let account = Account::start_as(
        client,
        Token::new(TOKEN.to_owned()),
        timing(),
        DEFAULT_LIMITS,
        Snowflake::new(100_000_000_000_000_077),
    )
    .unwrap();
    let subscription = account.store().subscribe();
    let _connection = online(&mut fake, &account).await;
    events_until(&subscription, "Online").await;
    serve(&server, AVATAR_PATH, webp(80)).await;

    let file = account.image(request(avatar(), 80)).await.unwrap();

    assert!(
        file.path.starts_with(dir.path().join(ME.to_string())),
        "{:?}",
        file.path
    );
    assert!(
        !dir.path()
            .join("100000000000000077")
            .join("files")
            .read_dir()
            .is_ok_and(|mut files| files.next().is_some())
    );
}

#[tokio::test]
async fn two_accounts_of_one_user_share_its_directory() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let dir = TempDir::new();
    let client =
        client_with_media(fake.url(), &server.uri()).with_image_cache(dir.path().to_path_buf());
    let start = || {
        Account::start_as(
            client.clone(),
            Token::new(TOKEN.to_owned()),
            timing(),
            DEFAULT_LIMITS,
            Snowflake::new(ME),
        )
        .unwrap()
    };
    let (first, second) = (start(), start());
    let _one = online(&mut fake, &first).await;
    let _two = online(&mut fake, &second).await;
    for account in [&first, &second] {
        while !matches!(account.store().connection(), ConnectionState::Online) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let other = "/avatars/100000000000000009/0123456789abcdef0123456789abcdef.webp";
    serve(
        &server,
        AVATAR_PATH,
        webp(80).set_delay(Duration::from_millis(100)),
    )
    .await;
    serve(
        &server,
        other,
        webp(96).set_delay(Duration::from_millis(100)),
    )
    .await;

    let (mine, theirs) = tokio::join!(
        first.image(request(avatar(), 80)),
        second.image(request(
            ImageKey::Avatar {
                user: Snowflake::new(100_000_000_000_000_009),
                hash: ImageHash::parse(HASH),
            },
            96
        ))
    );

    let (mine, theirs) = (mine.unwrap(), theirs.unwrap());
    assert_eq!((mine.width, theirs.width), (80, 96));
    assert_eq!(
        std::fs::read(&mine.path).unwrap(),
        webp_bytes(80, 80, false)
    );
    assert_eq!(
        std::fs::read(&theirs.path).unwrap(),
        webp_bytes(96, 96, false)
    );
}

#[tokio::test]
async fn forgetting_the_account_before_its_first_ask_keeps_the_directory_gone() {
    let online = connected().await;
    serve(&online.server, AVATAR_PATH, webp(80)).await;
    let client = online.account.shared.rest.client().clone();

    client.forget_account(Snowflake::new(ME)).await.unwrap();
    let after = online.account.image(request(avatar(), 80)).await;

    assert_eq!(after, Err(ImageError::Unavailable));
    assert!(!online.image_directory().exists());
    assert!(
        online.requests_to(AVATAR_PATH).await.is_empty(),
        "nothing downloads for a forgotten account"
    );
}

#[tokio::test]
async fn a_second_account_of_a_forgotten_user_gets_no_images_either() {
    let mut first = connected().await;
    serve(&first.server, AVATAR_PATH, webp(80)).await;
    let client = first.account.shared.rest.client().clone();
    let second = Account::start_as(
        client.clone(),
        Token::new(TOKEN.to_owned()),
        timing(),
        DEFAULT_LIMITS,
        Snowflake::new(ME),
    )
    .unwrap();
    let _connection = online(&mut first._fake, &second).await;
    while !matches!(second.store().connection(), ConnectionState::Online) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    client.forget_account(Snowflake::new(ME)).await.unwrap();
    let after = second.image(request(avatar(), 80)).await;

    assert_eq!(after, Err(ImageError::Unavailable));
    assert!(!first.image_directory().exists());
}

#[tokio::test]
async fn an_account_opened_again_after_a_forget_has_images() {
    let mut first = connected().await;
    serve(&first.server, AVATAR_PATH, webp(80)).await;
    let client = first.account.shared.rest.client().clone();
    client.forget_account(Snowflake::new(ME)).await.unwrap();

    let reopened = Account::start_as(
        client.clone(),
        Token::new(TOKEN.to_owned()),
        timing(),
        DEFAULT_LIMITS,
        Snowflake::new(ME),
    )
    .unwrap();
    let _connection = online(&mut first._fake, &reopened).await;
    while !matches!(reopened.store().connection(), ConnectionState::Online) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let file = reopened.image(request(avatar(), 80)).await;

    assert!(file.is_ok(), "{file:?}");
    assert!(first.image_directory().exists());
}

#[tokio::test]
async fn clearing_caches_keeps_the_images_of_an_open_account_that_hasnt_asked_yet() {
    let dir = TempDir::new();
    let root = dir.path().to_path_buf();
    {
        let earlier = connected_with(None, dir).await;
        serve(&earlier.server, AVATAR_PATH, webp(80)).await;
        earlier.account.image(request(avatar(), 80)).await.unwrap();
        earlier.account.close();
        // The directory outlives this run: a new TempDir handle takes it over below.
        std::mem::forget(earlier.dir);
    }
    let later = connected_with(None, TempDir::at(root)).await;
    serve(&later.server, AVATAR_PATH, webp(80)).await;
    let client = later.account.shared.rest.client().clone();

    client.clear_caches().await;
    let file = later.account.image(request(avatar(), 80)).await.unwrap();

    assert!(file.from_disk, "an open account's kept images stay");
    assert!(later.requests_to(AVATAR_PATH).await.is_empty());
}

#[tokio::test]
async fn a_proxy_answer_a_pixel_under_the_box_is_not_the_source() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, fresh)]);
    })
    .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .and(query_param("width", "600"))
        .respond_with(png(599, 337))
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .and(query_param("width", "1024"))
        .respond_with(png(1024, 576))
        .mount(&online.server)
        .await;
    let ask = |width, height| ImageRequest {
        key: attachment_key(),
        width,
        height,
        animated: None,
    };

    let small = online.account.image(ask(550, 310)).await.unwrap();
    let large = online.account.image(ask(1000, 563)).await.unwrap();

    assert_eq!((small.width, small.height), (599, 337));
    assert!(!large.from_disk, "an answer under the box isn't the source");
    assert_eq!((large.width, large.height), (1024, 576));
}

#[tokio::test]
async fn a_proxy_answer_of_the_sources_size_answers_every_ask() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, fresh)]);
    })
    .await;
    Mock::given(method("GET"))
        .and(path(attachment_path()))
        .respond_with(png(1920, 1080))
        .mount(&online.server)
        .await;
    let ask = |width, height| ImageRequest {
        key: attachment_key(),
        width,
        height,
        animated: None,
    };

    let first = online.account.image(ask(1500, 844)).await.unwrap();
    let larger = online.account.image(ask(1900, 1069)).await.unwrap();

    assert_eq!((first.width, first.height), (1920, 1080));
    assert!(larger.from_disk, "the source's own size answers every ask");
}

// A CDN that announces 300 000 bytes and sends 1 000, then closes.
async fn partial_cdn() -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut request = [0; 4096];
                let _ = stream.read(&mut request).await;
                let mut answer =
                    b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 300000\r\n\r\n"
                        .to_vec();
                answer.extend(vec![7_u8; 1000]);
                let _ = stream.write_all(&answer).await;
                let _ = stream.flush().await;
            });
        }
    });
    format!("http://{address}/")
}

// A CDN that sends `first` bytes, says when they're out, and sends the `rest` once released.
async fn held_cdn(
    first: usize,
    rest: usize,
) -> (
    String,
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, out) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).await;
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\n\r\n",
            first + rest
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&vec![1_u8; first]).await.unwrap();
        let _ = sent.send(());
        let _ = released.await;
        stream.write_all(&vec![2_u8; rest]).await.unwrap();
        stream.flush().await.unwrap();
    });
    (format!("http://{address}/"), out, release)
}

// A folder with a file the user chose to replace.
fn chosen_file(online: &Online) -> std::path::PathBuf {
    let folder = online.dir.path().join("saves");
    std::fs::create_dir_all(&folder).unwrap();
    let destination = folder.join("photo.png");
    std::fs::write(&destination, b"the old file").unwrap();
    destination
}

fn files_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// The part files in the account's image folder, of every launch.
fn parts(dir: &TempDir) -> Vec<String> {
    let Ok(runs) = std::fs::read_dir(dir.path().join(ME.to_string()).join("tmp")) else {
        return Vec::new();
    };
    runs.flat_map(|run| files_in(&run.unwrap().path()))
        .collect()
}

#[tokio::test]
async fn a_failed_save_keeps_the_file_that_was_there() {
    let cdn = partial_cdn().await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json_at(&cdn, fresh)]);
    })
    .await;
    let destination = chosen_file(&online);

    let saved = online
        .account
        .save_original(&attachment_key(), &destination)
        .await;

    assert_eq!(saved, Err(ImageError::Unavailable));
    assert_eq!(std::fs::read(&destination).unwrap(), b"the old file");
    assert_eq!(files_in(destination.parent().unwrap()), ["photo.png"]);
    assert_eq!(parts(&online.dir), Vec::<String>::new());
}

#[tokio::test]
async fn a_cancelled_save_keeps_the_file_that_was_there() {
    let (cdn, sent, _release) = held_cdn(32 << 20, 1000).await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json_at(&cdn, fresh)]);
    })
    .await;
    let destination = chosen_file(&online);
    let account = Arc::new(online.account);
    let folder = destination.parent().unwrap().to_path_buf();
    let saving = {
        let account = account.clone();
        let destination = destination.clone();
        tokio::spawn(async move { account.save_original(&attachment_key(), &destination).await })
    };
    // More is out than the sockets can buffer: the save has taken most of it and is writing.
    tokio::time::timeout(Duration::from_secs(10), sent)
        .await
        .unwrap()
        .unwrap();

    saving.abort();
    let _ = saving.await;

    assert_eq!(std::fs::read(&destination).unwrap(), b"the old file");
    assert_eq!(files_in(&folder), ["photo.png"]);
    assert_eq!(parts(&online.dir), Vec::<String>::new());
}

// A sandboxed app may write the file its save panel chose, and nothing else in that folder.
#[tokio::test]
async fn a_save_writes_nothing_beside_the_chosen_file() {
    const FIRST: usize = 32 << 20;
    let (cdn, sent, release) = held_cdn(FIRST, 1000).await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json_at(&cdn, fresh)]);
    })
    .await;
    let destination = chosen_file(&online);
    let account = Arc::new(online.account);
    let folder = destination.parent().unwrap().to_path_buf();
    let saving = {
        let account = account.clone();
        let destination = destination.clone();
        tokio::spawn(async move { account.save_original(&attachment_key(), &destination).await })
    };
    // More is out than the sockets can buffer: the save has taken most of it and is writing.
    tokio::time::timeout(Duration::from_secs(10), sent)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        files_in(&folder),
        ["photo.png"],
        "while the save is writing"
    );
    assert_eq!(std::fs::read(&destination).unwrap(), b"the old file");
    assert_eq!(parts(&online.dir).len(), 1, "the part is the account's");

    release.send(()).unwrap();
    let saved = saving.await.unwrap();

    assert_eq!(saved, Ok(FIRST as u64 + 1000));
    assert_eq!(files_in(&folder), ["photo.png"]);
    assert_eq!(
        std::fs::metadata(&destination).unwrap().len(),
        FIRST as u64 + 1000
    );
    assert_eq!(parts(&online.dir), Vec::<String>::new());
}

// Notes when each request arrived; images take two seconds, the attachment answers at once.
#[derive(Clone, Default)]
struct SlowImages(Arc<Mutex<Vec<(String, std::time::Instant)>>>);

impl Respond for SlowImages {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let at = request.url.path().to_owned();
        self.0
            .lock()
            .unwrap()
            .push((at.clone(), std::time::Instant::now()));
        if at == attachment_path() {
            png(1920, 1080)
        } else {
            webp(80).set_delay(Duration::from_secs(2))
        }
    }
}

#[tokio::test]
async fn a_save_isnt_held_back_by_the_image_downloads() {
    let online = connected().await;
    let fresh = now_seconds() + 86_400;
    load_message(&online, |message| {
        message["attachments"] = json!([attachment_json(&online, fresh)]);
    })
    .await;
    let arrivals = SlowImages::default();
    Mock::given(method("GET"))
        .respond_with(arrivals.clone())
        .mount(&online.server)
        .await;
    let account = Arc::new(online.account);
    let keys: Vec<ImageKey> = (0..8)
        .map(|n| ImageKey::Avatar {
            user: Snowflake::new(AUTHOR + n),
            hash: ImageHash::parse(HASH),
        })
        .collect();
    let images = {
        let account = account.clone();
        tokio::spawn(async move {
            futures_util::future::join_all(
                keys.into_iter().map(|key| account.image(request(key, 80))),
            )
            .await
        })
    };
    while arrivals.0.lock().unwrap().len() < 8 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let destination = online.dir.path().join("saved.png");

    let saved = account.save_original(&attachment_key(), &destination).await;

    assert!(saved.is_ok(), "{saved:?}");
    let (first_image, save) = {
        let arrivals = arrivals.0.lock().unwrap();
        let first_image = arrivals.iter().map(|(_, at)| *at).min().unwrap();
        let save = arrivals
            .iter()
            .find(|(at, _)| *at == attachment_path())
            .map(|(_, when)| *when)
            .unwrap();
        (first_image, save)
    };
    // No image slot frees before the first image's two seconds are over.
    assert!(
        save < first_image + Duration::from_secs(2),
        "the save waited {:?} for an image slot",
        save - first_image
    );
    assert!(images.await.unwrap().iter().all(Result::is_ok));
}

// A 4 × 4 GIF shaped as the one Chris reported (delta frames over disposal 1, 40 ms, looping);
// `padding` bytes of comment stand in for the proxy's heavier copy of the same frames.
fn delta_gif(frames: usize, padding: usize) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend([4, 0, 4, 0, 0x81, 0, 0]);
    bytes.extend([0, 0, 0, 0xff, 0xff, 0xff, 0x58, 0x65, 0xf2, 0, 0, 0]);
    bytes.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00");
    let mut left = padding;
    if left > 0 {
        bytes.extend([0x21, 0xfe]);
        while left > 0 {
            let block = left.min(255);
            bytes.push(block as u8);
            bytes.extend(std::iter::repeat_n(b'.', block));
            left -= block;
        }
        bytes.push(0);
    }
    for frame in 0..frames {
        // Disposal 1 for every frame; the deltas' index 3 is transparent.
        let packed = if frame == 0 { 0x04 } else { 0x05 };
        bytes.extend([0x21, 0xf9, 4, packed, 4, 0, 3, 0]);
        bytes.extend([0x2c, 0, 0, 0, 0, 4, 0, 4, 0, 0]);
        // LZW at 3 bits, a clear before every two of the 16 pixels so the width never grows.
        let pixel = if frame == 0 { 0 } else { 3 };
        let mut codes = Vec::new();
        for pair in 0..8 {
            codes.push(4);
            codes.push(if frame > 0 && pair == frame % 8 {
                1
            } else {
                pixel
            });
            codes.push(pixel);
        }
        codes.push(5);
        let mut data = Vec::new();
        let (mut buffer, mut bits) = (0u32, 0);
        for code in codes {
            buffer |= code << bits;
            bits += 3;
            while bits >= 8 {
                data.push(buffer as u8);
                buffer >>= 8;
                bits -= 8;
            }
        }
        if bits > 0 {
            data.push(buffer as u8);
        }
        bytes.push(2);
        bytes.push(data.len() as u8);
        bytes.extend(data);
        bytes.push(0);
    }
    bytes.push(0x3b);
    bytes
}

// A GIF attachment whose CDN link is `/attachments/…` and whose proxy link is `/proxy/…`, so the
// test server tells them apart.
async fn load_gif(online: &Online, size: usize, fresh: i64) -> (String, String) {
    load_gif_of(online, size, fresh, 4).await
}

// As `load_gif`, the GIF `side` pixels square.
async fn load_gif_of(online: &Online, size: usize, fresh: i64, side: u32) -> (String, String) {
    let original = format!("/attachments/{GENERAL}/{ATTACHMENT}/loop.gif");
    let proxied = format!("/proxy{original}");
    let link = |at: &str| format!("{}{at}?{}&", online.uri(), signature(fresh));
    let attachment = json!({
        "id": ATTACHMENT.to_string(), "filename": "loop.gif", "size": size,
        "url": link(&original), "proxy_url": link(&proxied),
        "width": side, "height": side, "content_type": "image/gif",
    });
    load_message(online, |message| {
        message["attachments"] = json!([attachment])
    })
    .await;
    (original, proxied)
}

fn gif_answer(bytes: Vec<u8>) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "image/gif")
        .set_body_bytes(bytes)
}

fn playing(key: ImageKey) -> ImageRequest {
    ImageRequest {
        key,
        width: 8,
        height: 8,
        animated: Some(AnimatedFormat::Gif),
    }
}

#[tokio::test]
async fn a_gif_whose_proxy_copy_is_over_the_cap_comes_from_the_original() {
    let online = connected().await;
    let original = delta_gif(3, 0);
    let inflated = delta_gif(3, crate::media::MAX_BODY + 1);
    let fresh = now_seconds() + 86_400;
    let (cdn, proxy) = load_gif(&online, original.len(), fresh).await;
    serve(&online.server, &proxy, gif_answer(inflated)).await;
    serve(&online.server, &cdn, gif_answer(original.clone())).await;

    let file = online
        .account
        .image(playing(attachment_key()))
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!((file.width, file.height), (4, 4));
    assert_eq!(std::fs::read(&file.path).unwrap(), original);
    assert_eq!(online.requests_to(&proxy).await.len(), 1, "the proxy first");
    let fetched = online.requests_to(&cdn).await;
    assert_eq!(fetched.len(), 1);
    assert_eq!(
        fetched[0].url.query(),
        Some(signature(fresh).as_str()),
        "as uploaded, with its signature"
    );
}

// An upload past what Akari streams: its length says so, and nothing of it is kept.
#[tokio::test]
async fn a_gif_too_large_every_way_stays_too_large() {
    let online = connected().await;
    let size = crate::media::MAX_STREAMED + 1;
    let (cdn, proxy) = load_gif(&online, size, now_seconds() + 86_400).await;
    serve(&online.server, &proxy, gif_answer(delta_gif(3, size))).await;
    serve(&online.server, &cdn, gif_answer(delta_gif(3, size))).await;

    let file = online.account.image(playing(attachment_key())).await;
    let again = online.account.image(playing(attachment_key())).await;

    assert_eq!(file, Err(ImageError::TooLarge));
    assert_eq!(again, Err(ImageError::TooLarge));
    assert_eq!(online.requests_to(&proxy).await.len(), 1, "not asked again");
    assert_eq!(online.requests_to(&cdn).await.len(), 1, "not asked again");
    assert_eq!(parts_left(&online), 0);
}

// A denied original, its link past its expiry, is renewed as the original, not as the proxy's.
#[tokio::test]
async fn a_denied_original_is_renewed_as_the_original() {
    let online = connected().await;
    let past = now_seconds() - 600;
    let fresh = now_seconds() + 86_400;
    let original = delta_gif(3, 0);
    let (cdn, proxy) = load_gif(&online, original.len(), past).await;
    let renewals = Arc::new(Mutex::new(0));
    let counted = renewals.clone();
    let uri = online.uri();
    let renewed_path = cdn.clone();
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let asked = body["attachment_urls"][0].as_str().unwrap().to_owned();
            let mut renewals = counted.lock().unwrap();
            *renewals += 1;
            // Two renewals past their expiry too, as with a skewed clock.
            let ex = if *renewals < 3 {
                past + *renewals
            } else {
                fresh
            };
            let refreshed = format!("{uri}{renewed_path}?{}&", signature(ex));
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": asked, "refreshed": refreshed}]}),
            )
        })
        .mount(&online.server)
        .await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(cdn.clone()))
        .and(query_param("ex", format!("{fresh:x}")))
        .respond_with(gif_answer(original.clone()))
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(cdn))
        .respond_with(ResponseTemplate::new(403))
        .mount(&online.server)
        .await;

    let file = online.account.image(playing(attachment_key())).await;

    assert_eq!(
        std::fs::read(file.expect("the original").path).unwrap(),
        original
    );
    assert_eq!(*renewals.lock().unwrap(), 3);
}

// A denied upload says nothing about the proxy's still of it, which still loads.
#[tokio::test]
async fn a_denied_original_leaves_the_still_alone() {
    let online = connected().await;
    let (cdn, proxy) = load_gif(&online, delta_gif(3, 0).len(), now_seconds() + 86_400).await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .and(query_param("format", "webp"))
        .respond_with(png(4, 4))
        .mount(&online.server)
        .await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)),
    )
    .await;
    serve(&online.server, &cdn, ResponseTemplate::new(404)).await;
    assert_eq!(
        online.account.image(playing(attachment_key())).await,
        Err(ImageError::NotFound)
    );

    let still = online
        .account
        .image(ImageRequest {
            key: attachment_key(),
            width: 8,
            height: 8,
            animated: None,
        })
        .await;

    assert!(still.is_ok(), "{still:?}");
}

// The upload gets its own tries, whatever the proxy's took.
#[tokio::test]
async fn the_original_has_its_own_tries() {
    let online = connected().await;
    let original = delta_gif(3, 0);
    let (cdn, proxy) = load_gif(&online, original.len(), now_seconds() + 86_400).await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&online.server)
        .await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(cdn.clone()))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;
    serve(&online.server, &cdn, gif_answer(original.clone())).await;

    let file = online.account.image(playing(attachment_key())).await;

    assert_eq!(
        std::fs::read(file.expect("the original").path).unwrap(),
        original
    );
}

// A GIF attachment's link posted as text: Discord embeds it, the thumbnail's `url` the CDN link
// and its `proxy_url` the media proxy's.
async fn load_gif_link(online: &Online, fresh: i64) -> (String, String) {
    let original = format!("/attachments/{GENERAL}/{ATTACHMENT}/loop.gif");
    let proxied = format!("/proxy{original}");
    let link = |at: &str| format!("{}{at}?{}&", online.uri(), signature(fresh));
    load_message(online, |message| {
        message["embeds"] = json!([{
            "type": "image", "url": link(&original),
            "thumbnail": {"url": link(&original), "proxy_url": link(&proxied),
                          "width": 4, "height": 4, "content_type": "image/gif"},
        }]);
    })
    .await;
    (original, proxied)
}

fn thumbnail_key() -> ImageKey {
    ImageKey::EmbedMedia {
        channel: general(),
        message: Snowflake::new(MESSAGE),
        embed: 0,
        slot: EmbedSlot::Thumbnail,
    }
}

#[tokio::test]
async fn an_embedded_gif_link_whose_proxy_copy_is_over_the_cap_comes_from_the_upload() {
    let online = connected().await;
    let original = delta_gif(3, 0);
    let fresh = now_seconds() + 86_400;
    let (cdn, proxy) = load_gif_link(&online, fresh).await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)),
    )
    .await;
    serve(&online.server, &cdn, gif_answer(original.clone())).await;

    let file = online
        .account
        .image(playing(thumbnail_key()))
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!(std::fs::read(&file.path).unwrap(), original);
    assert_eq!(online.requests_to(&proxy).await.len(), 1, "the proxy first");
    let fetched = online.requests_to(&cdn).await;
    assert_eq!(fetched.len(), 1);
    assert_eq!(
        fetched[0].url.query(),
        Some(signature(fresh).as_str()),
        "as uploaded, with its signature"
    );
    let again = online
        .account
        .image(playing(thumbnail_key()))
        .await
        .unwrap();
    assert!(again.from_disk);
}

// The embed doesn't say what the upload weighs: it's asked for display, then streamed, and
// remembered as too heavy.
#[tokio::test]
async fn an_embedded_gif_link_too_large_every_way_stays_too_large() {
    let online = connected().await;
    let (cdn, proxy) = load_gif_link(&online, now_seconds() + 86_400).await;
    let inflated = delta_gif(3, crate::media::MAX_STREAMED + 1);
    serve(&online.server, &proxy, gif_answer(inflated.clone())).await;
    serve(&online.server, &cdn, gif_answer(inflated)).await;

    let file = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(file, Err(ImageError::TooLarge));
    assert_eq!(online.requests_to(&proxy).await.len(), 1);
    assert_eq!(online.requests_to(&cdn).await.len(), 2);
    let again = online.account.image(playing(thumbnail_key())).await;
    assert_eq!(again, Err(ImageError::TooLarge));
    assert_eq!(online.requests_to(&proxy).await.len(), 1, "not asked again");
    assert_eq!(online.requests_to(&cdn).await.len(), 2, "not asked again");
    assert_eq!(parts_left(&online), 0);
    let still = online
        .account
        .image(ImageRequest {
            animated: None,
            ..playing(thumbnail_key())
        })
        .await;
    assert_ne!(still, Err(ImageError::NotFound), "nothing marked missing");
}

// Another site's GIF, `proxy` the path of the media proxy's copy.
async fn load_external_gif(online: &Online, host: &str) -> &'static str {
    let proxy = "/external/abc/https/example.com/loop.gif";
    let proxied = format!("{}{proxy}", host.trim_end_matches('/'));
    load_message(online, |message| {
        message["embeds"] = json!([{
            "type": "image", "url": "https://example.com/loop.gif",
            "thumbnail": {"url": "https://example.com/loop.gif", "proxy_url": proxied,
                          "width": 4, "height": 4},
        }]);
    })
    .await;
    proxy
}

// Files of downloads that never made it into the index.
fn parts_left(online: &Online) -> usize {
    let Ok(runs) = std::fs::read_dir(online.image_directory().join("tmp")) else {
        return 0;
    };
    runs.flatten()
        .map(|run| std::fs::read_dir(run.path()).map_or(0, Iterator::count))
        .sum()
}

fn playing_webp(key: ImageKey) -> ImageRequest {
    ImageRequest {
        animated: Some(AnimatedFormat::WebP),
        ..playing(key)
    }
}

async fn serve_webp(online: &Online, proxy: &str, bytes: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path(proxy))
        .and(query_param("format", "webp"))
        .and(query_param("animated", "true"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/webp")
                .set_body_bytes(bytes),
        )
        .mount(&online.server)
        .await;
}

fn asked_as_webp(requests: &[Request]) -> usize {
    requests
        .iter()
        .filter(|request| {
            request
                .url
                .query()
                .is_some_and(|query| query.contains("format=webp"))
        })
        .count()
}

// Akari fetches only from Discord: another site's GIF has no upload, so the proxy's copy is
// streamed to disk.
#[tokio::test]
async fn another_sites_gif_over_the_cap_is_streamed_from_the_proxy() {
    let online = connected().await;
    let proxy = load_external_gif(&online, &online.uri()).await;
    let copy = delta_gif(3, crate::media::MAX_BODY + 1);
    serve(&online.server, proxy, gif_answer(copy.clone())).await;

    let file = online
        .account
        .image(playing(thumbnail_key()))
        .await
        .unwrap();
    let again = online
        .account
        .image(playing(thumbnail_key()))
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!((file.width, file.height), (4, 4));
    assert_eq!(std::fs::read(&file.path).unwrap(), copy);
    assert!(again.from_disk);
    let asked = online.requests_to(proxy).await;
    assert_eq!(asked.len(), 2, "for display, then streamed");
    assert_eq!(asked_as_webp(&asked), 0, "this host plays GIFs");
    assert_eq!(parts_left(&online), 0);
}

// Where animated WebP plays, the proxy's WebP at the box's size comes before any heavy file;
// a host that plays GIFs never gets it.
#[tokio::test]
async fn a_gif_over_the_cap_plays_as_the_proxys_webp_where_webp_plays() {
    let online = connected().await;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let fresh = now_seconds() + 86_400;
    let (cdn, proxy) = load_gif(&online, upload.len(), fresh).await;
    serve_webp(&online, &proxy, webp_bytes(4, 4, true)).await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    serve(&online.server, &cdn, gif_answer(upload.clone())).await;

    let file = online
        .account
        .image(playing_webp(attachment_key()))
        .await
        .unwrap();
    let again = online
        .account
        .image(playing_webp(attachment_key()))
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!(std::fs::read(&file.path).unwrap(), webp_bytes(4, 4, true));
    assert!(again.from_disk);
    assert_eq!(again.path, file.path);
    let asked = online.requests_to(&proxy).await;
    assert_eq!(asked.len(), 2, "the GIF, then the WebP");
    assert_eq!(
        asked[1].url.query(),
        Some(format!("{}&format=webp&animated=true", signature(fresh)).as_str())
    );
    assert!(online.requests_to(&cdn).await.is_empty());

    let gif = online
        .account
        .image(playing(attachment_key()))
        .await
        .unwrap();

    assert_eq!(std::fs::read(&gif.path).unwrap(), upload, "never the WebP");
    assert_eq!(online.requests_to(&cdn).await.len(), 1);
}

// An upload over the display cap on a host that plays GIFs: streamed as uploaded, with its
// signature.
#[tokio::test]
async fn a_gif_upload_over_the_cap_is_streamed_to_disk() {
    let online = connected().await;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let fresh = now_seconds() + 86_400;
    let (cdn, proxy) = load_gif(&online, upload.len(), fresh).await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY * 2)),
    )
    .await;
    serve(&online.server, &cdn, gif_answer(upload.clone())).await;

    let file = online
        .account
        .image(playing(attachment_key()))
        .await
        .unwrap();
    let again = online
        .account
        .image(playing(attachment_key()))
        .await
        .unwrap();

    assert!(file.animated);
    assert_eq!((file.width, file.height), (4, 4));
    assert_eq!(std::fs::read(&file.path).unwrap(), upload);
    assert!(again.from_disk);
    let asked = online.requests_to(&proxy).await;
    assert_eq!(asked.len(), 1);
    assert_eq!(asked_as_webp(&asked), 0);
    let fetched = online.requests_to(&cdn).await;
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].url.query(), Some(signature(fresh).as_str()));
    assert_eq!(parts_left(&online), 0);
}

// The proxy's WebP over the cap too (16.78 MB for the GIF Chris reported, at its full size), or
// answered as a still: the upload is streamed instead.
#[tokio::test]
async fn a_webp_that_doesnt_fit_or_play_gives_way_to_the_streamed_file() {
    let mut heavy = webp_bytes(4, 4, true);
    heavy.resize(crate::media::MAX_BODY + 1, 0);
    for webp in [heavy, webp_bytes(4, 4, false)] {
        let online = connected().await;
        let upload = delta_gif(3, crate::media::MAX_BODY + 1);
        let (cdn, proxy) = load_gif(&online, upload.len(), now_seconds() + 86_400).await;
        serve_webp(&online, &proxy, webp).await;
        serve(&online.server, &proxy, gif_answer(upload.clone())).await;
        serve(&online.server, &cdn, gif_answer(upload.clone())).await;

        let file = online
            .account
            .image(playing_webp(attachment_key()))
            .await
            .unwrap();

        assert!(file.animated);
        assert_eq!(std::fs::read(&file.path).unwrap(), upload);
        assert_eq!(asked_as_webp(&online.requests_to(&proxy).await), 1);
        assert_eq!(parts_left(&online), 0);
    }
}

// A heavy file with one frame has nothing to play: it isn't kept.
#[tokio::test]
async fn a_streamed_still_stays_too_large() {
    let online = connected().await;
    let proxy = load_external_gif(&online, &online.uri()).await;
    serve(
        &online.server,
        proxy,
        gif_answer(delta_gif(1, crate::media::MAX_BODY + 1)),
    )
    .await;

    let file = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(file, Err(ImageError::TooLarge));
    assert_eq!(parts_left(&online), 0);
}

#[tokio::test]
async fn a_streamed_body_without_a_length_is_capped_while_it_streams() {
    let cdn = chunked_cdn_with("image/gif", delta_gif(3, crate::media::MAX_STREAMED + 1)).await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    load_external_gif(&online, &cdn).await;

    let file = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(file, Err(ImageError::TooLarge));
    assert_eq!(parts_left(&online), 0);
}

// A stream that fails says nothing about the file's weight: the next ask tries again.
#[tokio::test]
async fn a_failed_stream_is_unavailable_and_asked_again() {
    let online = connected().await;
    let proxy = load_external_gif(&online, &online.uri()).await;
    let copy = delta_gif(3, crate::media::MAX_BODY + 1);
    Mock::given(method("GET"))
        .and(path(proxy))
        .respond_with(gif_answer(copy.clone()))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(proxy))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(3)
        .with_priority(2)
        .mount(&online.server)
        .await;
    serve(&online.server, proxy, gif_answer(copy.clone())).await;

    let failed = online.account.image(playing(thumbnail_key())).await;
    let after_failing = online.requests_to(proxy).await.len();
    let later = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(failed, Err(ImageError::Unavailable));
    assert_eq!(
        after_failing, 4,
        "for display, then three tries at the stream"
    );
    assert_eq!(
        later.map(|file| std::fs::read(file.path).unwrap()),
        Ok(copy)
    );
    assert_eq!(parts_left(&online), 0);
}

// Discord won't sign the upload's link again while the proxy still has its copy: the upload is
// gone, the still isn't.
#[tokio::test]
async fn a_refused_renewal_of_the_upload_marks_nothing_missing() {
    let online = connected().await;
    let past = now_seconds() - 600;
    let (cdn, proxy) = load_gif_link(&online, past).await;
    let renewals = Arc::new(Mutex::new(0));
    let counted = renewals.clone();
    let uri = online.uri();
    let renewed_path = cdn.clone();
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let asked = body["attachment_urls"][0].as_str().unwrap().to_owned();
            let mut renewals = counted.lock().unwrap();
            *renewals += 1;
            // Past their expiry twice, as with a skewed clock; the third isn't answered.
            let refreshed = match *renewals {
                3 => {
                    return ResponseTemplate::new(200).set_body_json(json!({"refreshed_urls": []}));
                }
                count @ 1..3 => format!("{uri}{renewed_path}?{}&", signature(past + count)),
                _ => format!("{uri}{renewed_path}?{}&", signature(now_seconds() + 86_400)),
            };
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": asked, "refreshed": refreshed}]}),
            )
        })
        .mount(&online.server)
        .await;
    serve(
        &online.server,
        &proxy,
        gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)),
    )
    .await;
    serve(&online.server, &cdn, ResponseTemplate::new(403)).await;

    let playing_file = online.account.image(playing(thumbnail_key())).await;
    let still = online
        .account
        .image(ImageRequest {
            animated: None,
            ..playing(thumbnail_key())
        })
        .await;

    assert_eq!(playing_file, Err(ImageError::NotFound));
    assert_eq!(
        *renewals.lock().unwrap(),
        4,
        "the still's link is signed again"
    );
    assert_eq!(still, Err(ImageError::TooLarge), "asked, not known missing");
}

// CodeRabbit on #61: an ask remembered as over the cap is still answered by a file another size
// brought since.
#[tokio::test]
async fn a_file_kept_since_answers_an_ask_that_was_over_the_cap() {
    let online = connected().await;
    let file = format!("/attachments/{GENERAL}/{ATTACHMENT}/photo.png");
    let link = format!(
        "{}{file}?{}&",
        online.uri(),
        signature(now_seconds() + 86_400)
    );
    load_message(&online, |message| {
        message["attachments"] = json!([{
            "id": ATTACHMENT.to_string(), "filename": "photo.png", "size": 4000,
            "url": link, "proxy_url": link, "width": 2048, "height": 2048,
        }]);
    })
    .await;
    Mock::given(method("GET"))
        .and(path(file.clone()))
        .and(query_param("width", "128"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(vec![0; crate::media::MAX_BODY + 1]),
        )
        .mount(&online.server)
        .await;
    serve(&online.server, &file, png(1024, 1024)).await;
    let small = request(attachment_key(), 128);

    let first = online.account.image(small.clone()).await;
    let larger = online.account.image(request(attachment_key(), 1024)).await;
    let again = online.account.image(small).await;

    assert_eq!(first, Err(ImageError::TooLarge));
    assert_eq!(larger.map(|file| file.width), Ok(1024));
    assert_eq!(
        again.map(|file| (file.width, file.from_disk)),
        Ok((1024, true))
    );
}

// `gif` with a header that says `side` pixels square.
fn sized(mut gif: Vec<u8>, side: u16) -> Vec<u8> {
    gif[6..8].copy_from_slice(&side.to_le_bytes());
    gif[8..10].copy_from_slice(&side.to_le_bytes());
    gif
}

fn asking(key: ImageKey, side: u32, animated: AnimatedFormat) -> ImageRequest {
    ImageRequest {
        key,
        width: side,
        height: side,
        animated: Some(animated),
    }
}

// Another site's GIF whose proxy copy is over the display cap when asked for display; what the
// stream gets is mounted by the test.
async fn load_heavy_external_gif(online: &Online) -> &'static str {
    let proxy = load_external_gif(online, &online.uri()).await;
    Mock::given(method("GET"))
        .and(path(proxy))
        .respond_with(gif_answer(delta_gif(3, crate::media::MAX_BODY + 1)))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&online.server)
        .await;
    proxy
}

fn html(content_type: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", content_type)
        .set_body_bytes(b"<html>not here</html>".to_vec())
}

#[tokio::test]
async fn a_streamed_files_weight_is_what_the_directory_counts() {
    let online = connected().await;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let (cdn, proxy) = load_gif(&online, upload.len(), now_seconds() + 86_400).await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    serve(&online.server, &cdn, gif_answer(upload.clone())).await;

    online
        .account
        .image(playing(attachment_key()))
        .await
        .unwrap();

    let index = rusqlite::Connection::open(online.image_directory().join("index.sqlite")).unwrap();
    let counted: i64 = index
        .query_row("SELECT sum(bytes) FROM images", [], |row| row.get(0))
        .unwrap();
    assert_eq!(counted, upload.len() as i64);
}

// The stream gets a GIF with more pixels than Akari decodes.
#[tokio::test]
async fn a_streamed_gif_over_the_pixel_cap_stays_too_large() {
    let online = connected().await;
    let proxy = load_heavy_external_gif(&online).await;
    let huge = sized(delta_gif(3, crate::media::MAX_BODY + 1), 9000);
    serve(&online.server, proxy, gif_answer(huge)).await;

    let file = online.account.image(playing(thumbnail_key())).await;
    let again = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(file, Err(ImageError::TooLarge));
    assert_eq!(again, Err(ImageError::TooLarge));
    assert_eq!(online.requests_to(proxy).await.len(), 2, "not asked again");
    assert_eq!(parts_left(&online), 0);
}

#[tokio::test]
async fn a_streamed_answer_that_is_gone_is_not_found_and_marks_nothing() {
    let online = connected().await;
    let proxy = load_heavy_external_gif(&online).await;
    Mock::given(method("GET"))
        .and(path(proxy))
        .and(query_param("format", "webp"))
        .respond_with(png(4, 4))
        .mount(&online.server)
        .await;
    serve(&online.server, proxy, ResponseTemplate::new(404)).await;

    let file = online.account.image(playing(thumbnail_key())).await;
    let still = online
        .account
        .image(ImageRequest {
            animated: None,
            ..playing(thumbnail_key())
        })
        .await;

    assert_eq!(file, Err(ImageError::NotFound));
    assert!(still.is_ok(), "{still:?}");
    assert_eq!(parts_left(&online), 0);
}

// Not an image by its type costs only its headers; not one by its bytes was streamed whole, and
// isn't streamed again this session.
#[tokio::test]
async fn a_streamed_answer_that_isnt_an_image_is_not_an_image() {
    for (content_type, asks) in [("text/html", 3), ("image/gif", 2)] {
        let online = connected().await;
        let proxy = load_heavy_external_gif(&online).await;
        serve(&online.server, proxy, html(content_type)).await;

        let file = online.account.image(playing(thumbnail_key())).await;
        let again = online.account.image(playing(thumbnail_key())).await;

        assert_eq!(file, Err(ImageError::NotAnImage), "{content_type}");
        assert_eq!(again, Err(ImageError::NotAnImage), "{content_type}");
        assert_eq!(
            online.requests_to(proxy).await.len(),
            asks,
            "{content_type}"
        );
        assert_eq!(parts_left(&online), 0);
    }
}

#[tokio::test]
async fn a_429_during_a_stream_waits_and_tries_again() {
    let online = connected().await;
    let proxy = load_heavy_external_gif(&online).await;
    let copy = delta_gif(3, crate::media::MAX_BODY + 1);
    Mock::given(method("GET"))
        .and(path(proxy))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0.1"))
        .up_to_n_times(1)
        .with_priority(2)
        .mount(&online.server)
        .await;
    serve(&online.server, proxy, gif_answer(copy.clone())).await;

    let file = online.account.image(playing(thumbnail_key())).await;

    assert_eq!(file.map(|file| std::fs::read(file.path).unwrap()), Ok(copy));
    assert_eq!(online.requests_to(proxy).await.len(), 3);
}

// The WebP ask's own failures: gone, failing three times, failing once, not an image.
#[tokio::test]
async fn a_webp_that_fails_gives_way_to_the_streamed_file() {
    let failing = |status: u16, times: u64| {
        Mock::given(method("GET"))
            .and(query_param("format", "webp"))
            .respond_with(ResponseTemplate::new(status))
            .up_to_n_times(times)
            .with_priority(1)
    };
    for (case, asked, kept_as_webp) in [
        ("gone", 1, false),
        ("down", 3, false),
        ("down once", 2, true),
        ("html", 1, false),
    ] {
        let online = connected().await;
        let upload = delta_gif(3, crate::media::MAX_BODY + 1);
        let (cdn, proxy) = load_gif(&online, upload.len(), now_seconds() + 86_400).await;
        match case {
            "gone" => failing(404, 1).mount(&online.server).await,
            "down" => failing(503, 3).mount(&online.server).await,
            "down once" => failing(503, 1).mount(&online.server).await,
            _ => {
                Mock::given(method("GET"))
                    .and(query_param("format", "webp"))
                    .respond_with(html("text/html"))
                    .with_priority(1)
                    .mount(&online.server)
                    .await;
            }
        }
        serve_webp(&online, &proxy, webp_bytes(4, 4, true)).await;
        serve(&online.server, &proxy, gif_answer(upload.clone())).await;
        serve(&online.server, &cdn, gif_answer(upload.clone())).await;

        let file = online
            .account
            .image(playing_webp(attachment_key()))
            .await
            .unwrap_or_else(|err| panic!("{case}: {err}"));

        let expected = if kept_as_webp {
            webp_bytes(4, 4, true)
        } else {
            upload
        };
        assert!(std::fs::read(&file.path).unwrap() == expected, "{case}");
        assert_eq!(
            asked_as_webp(&online.requests_to(&proxy).await),
            asked,
            "{case}"
        );
    }
}

// A GIF answered where the WebP was asked for is no WebP to keep.
#[tokio::test]
async fn a_gif_answered_for_the_webp_isnt_kept_as_one() {
    let online = connected().await;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let (cdn, proxy) = load_gif(&online, upload.len(), now_seconds() + 86_400).await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .and(query_param("format", "webp"))
        .respond_with(gif_answer(delta_gif(3, 0)))
        .mount(&online.server)
        .await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    serve(&online.server, &cdn, gif_answer(upload.clone())).await;

    let file = online
        .account
        .image(playing_webp(attachment_key()))
        .await
        .unwrap();

    assert_eq!(std::fs::read(&file.path).unwrap(), upload);
}

// The WebP might have fitted: the upload being too heavy says nothing for the session.
#[tokio::test]
async fn a_failed_webp_and_an_upload_too_heavy_are_asked_again() {
    let online = connected().await;
    let size = crate::media::MAX_STREAMED + 1;
    let (cdn, proxy) = load_gif(&online, size, now_seconds() + 86_400).await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .and(query_param("format", "webp"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(3)
        .with_priority(1)
        .mount(&online.server)
        .await;
    serve_webp(&online, &proxy, webp_bytes(4, 4, true)).await;
    serve(&online.server, &proxy, gif_answer(delta_gif(3, size))).await;
    serve(&online.server, &cdn, gif_answer(delta_gif(3, size))).await;

    let first = online.account.image(playing_webp(attachment_key())).await;
    let later = online.account.image(playing_webp(attachment_key())).await;

    assert_eq!(first, Err(ImageError::Unavailable));
    assert_eq!(
        later.map(|file| std::fs::read(file.path).unwrap()),
        Ok(webp_bytes(4, 4, true))
    );
}

// What was too large for one box says nothing about a smaller one, whose WebP fits.
#[tokio::test]
async fn a_smaller_box_plays_after_a_larger_one_was_too_large() {
    let online = connected().await;
    let size = crate::media::MAX_STREAMED + 1;
    let (cdn, proxy) = load_gif_of(&online, size, now_seconds() + 86_400, 2048).await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .and(query_param("format", "webp"))
        .and(query_param("width", "128"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/webp")
                .set_body_bytes(webp_bytes(128, 128, true)),
        )
        .mount(&online.server)
        .await;
    let mut heavy = webp_bytes(2048, 2048, true);
    heavy.resize(crate::media::MAX_BODY + 1, 0);
    serve_webp(&online, &proxy, heavy).await;
    serve(&online.server, &proxy, gif_answer(delta_gif(3, size))).await;
    serve(&online.server, &cdn, gif_answer(delta_gif(3, size))).await;
    let ask = |side| asking(attachment_key(), side, AnimatedFormat::WebP);

    let large = online.account.image(ask(2048)).await;
    let asked = online.server.received_requests().await.unwrap().len();
    let small = online.account.image(ask(128)).await;
    let large_again = online.account.image(ask(2048)).await;

    assert_eq!(large, Err(ImageError::TooLarge));
    assert_eq!(
        small.map(|file| (file.width, file.animated)),
        Ok((128, true))
    );
    assert_eq!(large_again, Err(ImageError::TooLarge));
    assert_eq!(
        online.server.received_requests().await.unwrap().len(),
        asked + 2,
        "the small box's GIF and WebP, nothing for the large one again"
    );
}

// The list's box and the viewer's ask for the same heavy GIF at once: one stream, and the
// second is answered by the file the first kept.
#[tokio::test]
async fn asks_at_two_sizes_share_one_stream() {
    let online = connected().await;
    let upload = sized(delta_gif(3, crate::media::MAX_BODY + 1), 2048);
    let (cdn, proxy) = load_gif_of(&online, upload.len(), now_seconds() + 86_400, 2048).await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    serve(
        &online.server,
        &cdn,
        gif_answer(upload.clone()).set_delay(Duration::from_millis(300)),
    )
    .await;
    let ask = |side| asking(attachment_key(), side, AnimatedFormat::Gif);

    let (small, large) = tokio::join!(
        online.account.image(ask(128)),
        online.account.image(ask(2048))
    );

    for file in [small, large] {
        assert_eq!(std::fs::read(file.unwrap().path).unwrap(), upload);
    }
    assert_eq!(online.requests_to(&cdn).await.len(), 1);
}

// A link due for a new signature gets it once, for the WebP and for the stream.
#[tokio::test]
async fn a_heavy_gifs_due_link_is_renewed_for_the_webp_and_the_stream() {
    let online = connected().await;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let due = now_seconds() + 60;
    let fresh = now_seconds() + 86_400;
    let (cdn, proxy) = load_gif(&online, upload.len(), due).await;
    let renewed = format!("{}{cdn}?{}&", online.uri(), signature(fresh));
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let asked = body["attachment_urls"][0].as_str().unwrap().to_owned();
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": asked, "refreshed": renewed}]}),
            )
        })
        .mount(&online.server)
        .await;
    let mut heavy = webp_bytes(4, 4, true);
    heavy.resize(crate::media::MAX_BODY + 1, 0);
    serve_webp(&online, &proxy, heavy).await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    serve(&online.server, &cdn, gif_answer(upload.clone())).await;

    let file = online.account.image(playing_webp(attachment_key())).await;

    assert!(file.is_ok(), "{file:?}");
    let signed = format!("ex={fresh:x}");
    let asked: Vec<Request> = online
        .server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path().ends_with(".gif"))
        .collect();
    assert_eq!(asked.len(), 3, "the GIF, the WebP, the upload");
    for request in &asked {
        assert!(
            request
                .url
                .query()
                .is_some_and(|query| query.contains(&signed)),
            "{}",
            request.url.path()
        );
    }
    assert_eq!(online.requests_to(REFRESH).await.len(), 1);
}

// A denied stream, its link past its expiry (a skewed clock), is renewed once and streamed.
#[tokio::test]
async fn a_denied_stream_past_its_expiry_is_renewed_once() {
    let online = connected().await;
    let past = now_seconds() - 600;
    let fresh = now_seconds() + 86_400;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let (cdn, proxy) = load_gif(&online, upload.len(), past).await;
    let renewals = Arc::new(Mutex::new(0));
    let counted = renewals.clone();
    let uri = online.uri();
    let renewed_path = cdn.clone();
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let asked = body["attachment_urls"][0].as_str().unwrap().to_owned();
            let mut renewals = counted.lock().unwrap();
            *renewals += 1;
            let ex = if *renewals < 3 {
                past + *renewals
            } else {
                fresh
            };
            let refreshed = format!("{uri}{renewed_path}?{}&", signature(ex));
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": asked, "refreshed": refreshed}]}),
            )
        })
        .mount(&online.server)
        .await;
    serve(&online.server, &proxy, gif_answer(upload.clone())).await;
    Mock::given(method("GET"))
        .and(path(cdn.clone()))
        .and(query_param("ex", format!("{fresh:x}")))
        .respond_with(gif_answer(upload.clone()))
        .mount(&online.server)
        .await;
    serve(&online.server, &cdn, ResponseTemplate::new(403)).await;

    let file = online.account.image(playing(attachment_key())).await;

    assert_eq!(
        file.map(|file| std::fs::read(file.path).unwrap()),
        Ok(upload)
    );
    assert_eq!(*renewals.lock().unwrap(), 3);
    assert_eq!(online.requests_to(&cdn).await.len(), 2);
}

// Discord won't sign the link again before the stream: the heavy GIF is gone, the still isn't.
#[tokio::test]
async fn a_refused_renewal_before_a_stream_marks_nothing_missing() {
    let online = connected().await;
    let past = now_seconds() - 600;
    let upload = delta_gif(3, crate::media::MAX_BODY + 1);
    let (cdn, proxy) = load_gif(&online, upload.len(), past).await;
    let renewals = Arc::new(Mutex::new(0));
    let counted = renewals.clone();
    let uri = online.uri();
    let renewed_path = cdn.clone();
    Mock::given(method("POST"))
        .and(path(REFRESH))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let asked = body["attachment_urls"][0].as_str().unwrap().to_owned();
            let mut renewals = counted.lock().unwrap();
            *renewals += 1;
            let refreshed = match *renewals {
                1 => format!("{uri}{renewed_path}?{}&", signature(past + 1)),
                2 => {
                    return ResponseTemplate::new(200).set_body_json(json!({"refreshed_urls": []}));
                }
                _ => format!("{uri}{renewed_path}?{}&", signature(now_seconds() + 86_400)),
            };
            ResponseTemplate::new(200).set_body_json(
                json!({"refreshed_urls": [{"original": asked, "refreshed": refreshed}]}),
            )
        })
        .mount(&online.server)
        .await;
    Mock::given(method("GET"))
        .and(path(proxy.clone()))
        .and(query_param("format", "webp"))
        .respond_with(png(4, 4))
        .mount(&online.server)
        .await;
    serve(&online.server, &proxy, gif_answer(upload)).await;

    let playing_file = online.account.image(playing(attachment_key())).await;
    let still = online
        .account
        .image(ImageRequest {
            animated: None,
            ..playing(attachment_key())
        })
        .await;

    assert_eq!(playing_file, Err(ImageError::NotFound));
    assert!(still.is_ok(), "{still:?}");
    assert!(online.requests_to(&cdn).await.is_empty());
}

// Notes when each request arrived; avatars take two seconds, the GIF's display answer (too
// heavy) a moment, its stream none.
#[derive(Clone, Default)]
struct SlowAvatars(Arc<Mutex<Vec<(String, std::time::Instant)>>>);

impl Respond for SlowAvatars {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let at = request.url.path().to_owned();
        let mut arrivals = self.0.lock().unwrap();
        let gifs = arrivals
            .iter()
            .filter(|(path, _)| path.ends_with(".gif"))
            .count();
        arrivals.push((at.clone(), std::time::Instant::now()));
        if !at.ends_with(".gif") {
            webp(80).set_delay(Duration::from_secs(2))
        } else if gifs == 0 {
            gif_answer(delta_gif(3, crate::media::MAX_BODY + 1))
                .set_delay(Duration::from_millis(400))
        } else {
            gif_answer(delta_gif(3, crate::media::MAX_BODY + 1))
        }
    }
}

// Every image slot is taken while the GIF's display answer is on its way: its stream goes out
// anyway, on a slot of its own.
#[tokio::test]
async fn a_stream_isnt_held_back_by_the_image_downloads() {
    let online = connected().await;
    load_external_gif(&online, &online.uri()).await;
    let arrivals = SlowAvatars::default();
    Mock::given(method("GET"))
        .respond_with(arrivals.clone())
        .mount(&online.server)
        .await;
    let account = Arc::new(online.account);
    let gif = {
        let account = account.clone();
        tokio::spawn(async move { account.image(playing(thumbnail_key())).await })
    };
    while arrivals.0.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let avatars = {
        let account = account.clone();
        tokio::spawn(async move {
            futures_util::future::join_all((0..8).map(|n| {
                account.image(request(
                    ImageKey::Avatar {
                        user: Snowflake::new(AUTHOR + n),
                        hash: ImageHash::parse(HASH),
                    },
                    80,
                ))
            }))
            .await
        })
    };

    let file = gif.await.unwrap();

    assert!(file.is_ok(), "{file:?}");
    let (first_avatar, stream) = {
        let arrivals = arrivals.0.lock().unwrap();
        let first_avatar = arrivals
            .iter()
            .filter(|(path, _)| !path.ends_with(".gif"))
            .map(|(_, at)| *at)
            .min()
            .unwrap();
        let stream = arrivals
            .iter()
            .filter(|(path, _)| path.ends_with(".gif"))
            .map(|(_, at)| *at)
            .max()
            .unwrap();
        (first_avatar, stream)
    };
    // No image slot frees before the first avatar's two seconds are over.
    assert!(
        stream < first_avatar + Duration::from_secs(2),
        "the stream waited {:?} for an image slot",
        stream - first_avatar
    );
    assert!(avatars.await.unwrap().iter().all(Result::is_ok));
}

// Answers every request with a GIF that never ends, 16 KB every 20 ms, and counts them.
async fn endless_cdn() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let counted = counted.clone();
            tokio::spawn(async move {
                let mut request = [0; 4096];
                let _ = stream.read(&mut request).await;
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let head = b"HTTP/1.1 200 OK\r\ncontent-type: image/gif\r\ntransfer-encoding: chunked\r\n\r\n";
                let mut chunk = b"4000\r\n".to_vec();
                chunk.extend([b'.'; 0x4000]);
                chunk.extend(b"\r\n");
                if stream.write_all(head).await.is_err() {
                    return;
                }
                while stream.write_all(&chunk).await.is_ok() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
        }
    });
    (format!("http://{address}/"), asked)
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !holds() {
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_last_waiter_gone_cancels_the_stream() {
    use std::sync::atomic::Ordering;

    let (cdn, asked) = endless_cdn().await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    load_external_gif(&online, &cdn).await;
    let account = Arc::new(online.account);
    let ask = || {
        let account = account.clone();
        tokio::spawn(async move { account.image(playing(thumbnail_key())).await })
    };
    let parts = || {
        std::fs::read_dir(online.dir.path().join(ME.to_string()).join("tmp")).map_or(0, |runs| {
            runs.flatten()
                .map(|run| std::fs::read_dir(run.path()).map_or(0, Iterator::count))
                .sum()
        })
    };
    let first = ask();
    until("the stream writes its file", || parts() == 1).await;

    first.abort();
    let _ = first.await;

    until("the part file goes", || parts() == 0).await;
    let streams = asked.load(Ordering::SeqCst);
    let second = ask();
    until("a new stream, not the cancelled one", || {
        asked.load(Ordering::SeqCst) >= streams + 2
    })
    .await;
    second.abort();
}

#[tokio::test]
async fn forgetting_the_account_mid_stream_leaves_nothing_behind() {
    let (cdn, _asked) = endless_cdn().await;
    let online = connected_with(Some(cdn.clone()), TempDir::new()).await;
    load_external_gif(&online, &cdn).await;
    let directory = online.image_directory();
    let account = Arc::new(online.account);
    let streaming = {
        let account = account.clone();
        tokio::spawn(async move { account.image(playing(thumbnail_key())).await })
    };
    until("the stream writes its file", || {
        std::fs::read_dir(directory.join("tmp")).is_ok_and(|runs| {
            runs.flatten()
                .any(|run| std::fs::read_dir(run.path()).is_ok_and(|parts| parts.count() > 0))
        })
    })
    .await;
    let client = account.shared.rest.client().clone();

    client.forget_account(Snowflake::new(ME)).await.unwrap();
    let late = streaming.await.unwrap();

    assert!(late.is_err(), "{late:?}");
    assert!(!directory.exists());
}

#[tokio::test]
async fn a_pinned_message_outside_the_window_loads_its_attachment_and_embed_media() {
    let online = connected().await;
    let ex = now_seconds() + 3_600;
    let mut pinned = message(0, MESSAGE)["d"].clone();
    pinned.as_object_mut().unwrap().remove("nonce");
    pinned["pinned"] = true.into();
    pinned["attachments"] = json!([attachment_json(&online, ex)]);
    let embed_url = format!("{}/external/abc/https/example.com/card.png", online.uri());
    pinned["embeds"] = json!([{
        "type": "rich",
        "image": {
            "url": "https://example.com/card.png",
            "proxy_url": embed_url,
            "width": 1024,
            "height": 538,
        },
    }]);
    let pins_path = format!("/api/v9/channels/{GENERAL}/messages/pins");
    Mock::given(method("GET"))
        .and(path(pins_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{
                "pinned_at": "2026-10-02T09:30:00.250000+00:00",
                "message": pinned,
            }],
            "has_more": false,
        })))
        .mount(&online.server)
        .await;
    serve(&online.server, &attachment_path(), png(200, 200)).await;
    serve(
        &online.server,
        "/external/abc/https/example.com/card.png",
        png(1024, 538),
    )
    .await;

    online.account.load_pins(general()).await.unwrap();

    let attachment = online.account.image(request(attachment_key(), 200)).await;
    assert!(attachment.is_ok(), "attachment failed: {attachment:?}");

    let embed = online
        .account
        .image(request(
            ImageKey::EmbedMedia {
                channel: general(),
                message: Snowflake::new(MESSAGE),
                embed: 0,
                slot: EmbedSlot::Image,
            },
            400,
        ))
        .await;
    assert!(embed.is_ok(), "embed failed: {embed:?}");
}
