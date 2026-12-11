use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request as Received, Respond, ResponseTemplate};

use super::*;
use crate::emoji::SkinTone;
use crate::gateway::settings_proto::encode::{Wire, field};
use crate::gateway::settings_proto::{decode_preloaded, skin_tone_settings};

const SETTINGS: &str = "/api/v9/users/@me/settings-proto/1";
const MEDIUM: &str = "\u{1f3fd}";

// READY's text_and_images: the tone, a setting and a field Akari doesn't know.
fn text_and_images() -> Vec<u8> {
    [
        field(
            1,
            Wire::Bytes(field(1, Wire::Bytes(MEDIUM.as_bytes().to_vec()))),
        ),
        field(11, Wire::Bytes(field(1, Wire::Varint(0)))),
        field(41, Wire::Bytes(b"kept".to_vec())),
    ]
    .concat()
}

fn ready_proto() -> String {
    STANDARD.encode(field(6, Wire::Bytes(text_and_images())))
}

async fn toned(fake: &mut FakeGateway, account: &Account) -> FakeConnection {
    account.connect().unwrap();
    let mut connection = fake.accept().await;
    assert_eq!(connection.handshake(60_000).await["op"], 2);
    let proto = ready_proto();
    connection
        .send(ready_payload(1, fake, |data| {
            data["user_settings_proto"] = proto.into();
        }))
        .await;
    connection
}

async fn answering(server: &MockServer, answer: impl Respond + 'static) {
    Mock::given(method("PATCH"))
        .and(path(SETTINGS))
        .respond_with(answer)
        .mount(server)
        .await;
}

fn saved() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"settings": ""}))
}

async fn writes(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == SETTINGS)
        .map(|request| request.body_json().unwrap())
        .collect()
}

async fn writes_reach(server: &MockServer, count: usize) -> Vec<Value> {
    timeout(WAIT, async {
        loop {
            let sent = writes(server).await;
            if sent.len() >= count {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the settings write never arrived")
}

fn tone_of(body: &Value) -> Option<String> {
    let settings = body["settings"].as_str().unwrap();
    decode_preloaded(settings)
        .unwrap()
        .text_and_images?
        .diversity_surrogate
}

struct Held {
    arrived: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Respond for Held {
    fn respond(&self, _: &Received) -> ResponseTemplate {
        let _ = self.arrived.send(());
        let _ = self.release.lock().unwrap().recv_timeout(WAIT);
        saved()
    }
}

async fn online_toned(
    fake: &mut FakeGateway,
    server: &MockServer,
) -> (Account, Subscription, FakeConnection) {
    let account = start_with(fake, server);
    let subscription = account.store().subscribe();
    let connection = toned(fake, &account).await;
    events_until(&subscription, "Online").await;
    (account, subscription, connection)
}

#[tokio::test]
async fn a_pick_shows_at_once_and_is_saved_with_the_rest_of_text_and_images() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    answering(&server, saved()).await;
    let (account, subscription, mut connection) = online_toned(&mut fake, &server).await;
    assert_eq!(account.store().skin_tone(), SkinTone::Medium);

    account.set_skin_tone(SkinTone::Dark);

    assert_eq!(account.store().skin_tone(), SkinTone::Dark);
    events_until(&subscription, "SkinToneChanged").await;
    let sent = writes_reach(&server, 1).await;
    assert_eq!(
        sent,
        [json!({"settings": skin_tone_settings(&text_and_images(), "\u{1f3ff}").unwrap()})]
    );
    let events = sync(&mut connection, &subscription, 2).await;
    assert!(
        !events.contains(&"SkinToneChanged".to_owned()),
        "{events:?}"
    );
    assert_eq!(account.store().skin_tone(), SkinTone::Dark);
}

#[tokio::test]
async fn a_refused_write_shows_discords_tone_again() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    answering(
        &server,
        ResponseTemplate::new(400).set_body_json(json!({"message": "No", "code": 50105})),
    )
    .await;
    let (account, subscription, _connection) = online_toned(&mut fake, &server).await;

    account.set_skin_tone(SkinTone::Dark);

    events_until(&subscription, "SkinToneChanged").await;
    events_until(&subscription, "SkinToneChanged").await;
    assert_eq!(account.store().skin_tone(), SkinTone::Medium);
    assert_eq!(writes(&server).await.len(), 1);
}

#[tokio::test]
async fn picks_go_out_one_at_a_time_the_newest_last() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    let (arrived, on_arrival) = std::sync::mpsc::channel();
    let (release, on_release) = std::sync::mpsc::channel();
    Mock::given(path(SETTINGS))
        .respond_with(Held {
            arrived,
            release: std::sync::Mutex::new(on_release),
        })
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    answering(&server, saved()).await;
    let (account, _subscription, _connection) = online_toned(&mut fake, &server).await;

    account.set_skin_tone(SkinTone::Light);
    timeout(WAIT, async {
        while on_arrival.try_recv().is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("the first write never arrived");
    account.set_skin_tone(SkinTone::MediumDark);
    account.set_skin_tone(SkinTone::Dark);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        writes(&server).await.len(),
        1,
        "a second write while one runs"
    );
    release.send(()).unwrap();

    let sent = writes_reach(&server, 2).await;
    assert_eq!(
        sent.iter().map(tone_of).collect::<Vec<_>>(),
        [Some("\u{1f3fb}".to_owned()), Some("\u{1f3ff}".to_owned())]
    );
    assert_eq!(account.store().skin_tone(), SkinTone::Dark);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(writes(&server).await.len(), 2);
}

#[tokio::test]
async fn picking_discords_tone_writes_nothing() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    answering(&server, saved()).await;
    let (account, _subscription, mut connection) = online_toned(&mut fake, &server).await;
    let subscription = account.store().subscribe();

    account.set_skin_tone(SkinTone::Medium);

    let events = sync(&mut connection, &subscription, 2).await;
    assert_eq!(events, Vec::<String>::new());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(writes(&server).await.len(), 0);
}

// Akari doesn't write over settings it hasn't read in this session.
#[tokio::test]
async fn a_pick_before_ready_is_saved_once_ready_came() {
    let mut fake = FakeGateway::start().await;
    let server = MockServer::start().await;
    answering(&server, saved()).await;
    let account = start_with(&fake, &server);
    let subscription = account.store().subscribe();

    account.set_skin_tone(SkinTone::Dark);
    assert_eq!(account.store().skin_tone(), SkinTone::Dark);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(writes(&server).await.len(), 0);

    let _connection = toned(&mut fake, &account).await;
    events_until(&subscription, "Online").await;

    let sent = writes_reach(&server, 1).await;
    assert_eq!(
        sent,
        [json!({"settings": skin_tone_settings(&text_and_images(), "\u{1f3ff}").unwrap()})]
    );
    assert_eq!(account.store().skin_tone(), SkinTone::Dark);
}
