use std::sync::Arc;

use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::fake::{FakeGateway, GENERAL, GUILD, MESSAGE, events_until, fixture, online};
use super::gateway::send;
use super::support::{USER, token};
use crate::account::Account;
use crate::records::{MentionsFilter, MentionsState};
use crate::subscription::{StoreEvent, StoreSubscription};

const MENTIONS: &str = "/api/v9/users/@me/mentions";

struct Inbox {
    account: Arc<Account>,
    subscription: Arc<StoreSubscription>,
    server: MockServer,
    ws: WebSocketStream<TcpStream>,
}

fn mention(id: u64, content: &str) -> Value {
    let mut message = fixture(include_str!(
        "../../../akari-core/tests/fixtures/message_create.json"
    ));
    message.as_object_mut().unwrap().remove("nonce");
    message["id"] = id.to_string().into();
    message["content"] = content.into();
    message
}

async fn inbox() -> Inbox {
    let server = super::support::mock_server().await;
    let gateway = FakeGateway::start().await;
    let account = gateway
        .client_with_api(&format!("{}/api/v9/", server.uri()))
        .account(token("t"), USER)
        .unwrap();
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let ws = gateway.serve_ready().await;
    events_until(&subscription, online).await;
    Inbox {
        account,
        subscription,
        server,
        ws,
    }
}

impl Inbox {
    async fn answer(&self, page: Value) {
        Mock::given(method("GET"))
            .and(path(MENTIONS))
            .respond_with(ResponseTemplate::new(200).set_body_json(page))
            .mount(&self.server)
            .await;
    }

    // Every event before this one has been read.
    async fn sync(&mut self, seq: u64) {
        send(
            &mut self.ws,
            json!({"op": 0, "s": seq, "t": "CHANNEL_UPDATE",
                   "d": {"id": GENERAL.get().to_string(), "name": format!("sync {seq}")}}),
        )
        .await;
        events_until(&self.subscription, |event| {
            matches!(event, StoreEvent::ChannelUpdated { channel_id, .. } if *channel_id == GENERAL)
        })
        .await;
    }

    async fn changed(&self) {
        events_until(&self.subscription, |event| {
            *event == StoreEvent::MentionsChanged
        })
        .await;
    }
}

#[tokio::test]
async fn the_mentions_page_crosses_with_its_state_and_filter() {
    let inbox = inbox().await;
    let store = inbox.account.store();
    assert_eq!(store.mentions().state, MentionsState::NotLoaded);
    assert_eq!(
        store.mentions().filter,
        MentionsFilter {
            everyone: true,
            roles: true,
            guild_id: None
        }
    );
    let this_server = MentionsFilter {
        everyone: false,
        roles: true,
        guild_id: Some(GUILD),
    };
    inbox.account.set_mentions_filter(this_server);
    inbox
        .answer(json!([mention(
            MESSAGE.get(),
            "**hey** <@100000000000000001>"
        )]))
        .await;

    inbox.account.load_mentions().await.unwrap();

    let page = store.mentions();
    assert_eq!(page.state, MentionsState::Loaded);
    assert_eq!(page.filter, this_server);
    assert!(!page.has_more);
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!((row.channel_id, row.id), (GENERAL, MESSAGE));
    assert_eq!(row.formatted.blocks.len(), 1);
    let asked: Vec<String> = inbox
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == MENTIONS)
        .map(|request| request.url.query().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        asked,
        [format!(
            "limit=25&guild_id={}&roles=true&everyone=false",
            GUILD.get()
        )]
    );

    Mock::given(method("DELETE"))
        .and(path(format!("{MENTIONS}/{}", MESSAGE.get())))
        .respond_with(ResponseTemplate::new(204))
        .mount(&inbox.server)
        .await;
    inbox.account.remove_mention(MESSAGE).await.unwrap();
    assert!(store.mentions().items.is_empty());
    inbox.account.close();
}

#[tokio::test]
async fn a_live_mention_crosses_as_mentions_changed_and_joins_the_page() {
    let mut inbox = inbox().await;
    inbox.answer(json!([])).await;
    inbox.account.load_mentions().await.unwrap();
    inbox.sync(2).await;

    send(
        &mut inbox.ws,
        json!({"op": 0, "s": 3, "t": "MESSAGE_CREATE", "d": mention(MESSAGE.get(), "hi")}),
    )
    .await;
    inbox.changed().await;

    assert_eq!(inbox.account.store().mentions().items[0].id, MESSAGE);
    inbox.account.close();
}

#[tokio::test]
async fn the_next_page_a_failure_and_closing_the_inbox_cross() {
    let mut inbox = inbox().await;
    let page: Vec<Value> = (0..25)
        .map(|n| mention(MESSAGE.get() + 100 - n, "hi"))
        .collect();
    inbox.answer(json!(page)).await;
    inbox.account.set_inbox_open(true);
    inbox.account.load_mentions().await.unwrap();
    let store = inbox.account.store();
    assert!(store.mentions().has_more);

    inbox.account.load_more_mentions().await.unwrap();

    assert_eq!(
        store.mentions().items.len(),
        25,
        "the same rows again, once"
    );
    assert!(!store.mentions().has_more);
    send(
        &mut inbox.ws,
        json!({"op": 0, "s": 2, "t": "MESSAGE_CREATE", "d": mention(MESSAGE.get() + 200, "hi")}),
    )
    .await;
    inbox.sync(3).await;
    assert_eq!(store.mentions().items.len(), 26);
    inbox.account.set_inbox_open(false);
    assert_eq!(store.mentions().items.len(), 25, "closed, a page's worth");
    assert!(store.mentions().has_more);

    inbox.server.reset().await;
    Mock::given(method("GET"))
        .and(path(MENTIONS))
        .respond_with(ResponseTemplate::new(500))
        .mount(&inbox.server)
        .await;
    inbox.account.set_mentions_filter(MentionsFilter {
        everyone: true,
        roles: false,
        guild_id: None,
    });
    let failed = inbox.account.load_mentions().await;
    assert_eq!(
        failed,
        Err(crate::errors::RequestError::ServerError { status: 500 })
    );
    assert_eq!(store.mentions().state, MentionsState::Failed);
    inbox.account.close();
}

#[test]
fn every_mentions_state_crosses() {
    use akari_core::state::MentionsState as Core;

    assert_eq!(
        MentionsState::from(Core::NotLoaded),
        MentionsState::NotLoaded
    );
    assert_eq!(MentionsState::from(Core::Loading), MentionsState::Loading);
    assert_eq!(MentionsState::from(Core::Loaded), MentionsState::Loaded);
    assert_eq!(MentionsState::from(Core::Failed), MentionsState::Failed);
}
