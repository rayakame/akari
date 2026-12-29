use std::sync::Arc;

use akari_core::gateway::PresenceStatus as CorePresence;
use akari_core::model::{ChannelId, MessageId, UserId};
use akari_core::state;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::fake::{FakeGateway, GENERAL, GUILD, events_until, fixture, online};
use super::gateway::send;
use super::settings::{bytes_field, varint_field};
use super::support::{USER, token};
use crate::account::{Account, MessageLoad};
use crate::embeds::RichText;
use crate::formatted::{FormattedText, MentionName, SpanKind, TimestampStyle};
use crate::notifications::{AppBadge, NotificationBody, NotificationKind, PresenceStatus};
use crate::subscription::{StoreEvent, StoreSubscription};

const MENTION: MessageId = MessageId::new(1_580_000_000_000_000_001);
const LATER: MessageId = MessageId::new(1_580_000_000_000_000_002);
const MIRA: UserId = UserId::new(100_000_000_000_000_002);
const KAI: UserId = UserId::new(100_000_000_000_000_077);

struct Online {
    account: Arc<Account>,
    subscription: Arc<StoreSubscription>,
    ws: WebSocketStream<TcpStream>,
}

// #general notifies every mention: its timed mute ended, and its level is the guild's.
async fn online_with(api: Option<&MockServer>, edit: impl FnOnce(&mut Value)) -> Online {
    let gateway = FakeGateway::start().await;
    let client = match api {
        Some(server) => gateway.client_with_api(&format!("{}/api/v9/", server.uri())),
        None => gateway.client(),
    };
    let account = client.account(token("t"), USER).unwrap();
    let subscription = account.store().subscribe();
    account.connect().unwrap();
    let ws = gateway
        .serve_ready_with(|ready| {
            ready["user_guild_settings"]["entries"][0]["channel_overrides"][1]
                ["message_notifications"] = 3.into();
            edit(ready);
        })
        .await;
    events_until(&subscription, online).await;
    Online {
        account,
        subscription,
        ws,
    }
}

// The fixture's mention of the user in #general, by Mira.
fn mention(id: MessageId, content: &str) -> Value {
    let mut message = fixture(include_str!(
        "../../../akari-core/tests/fixtures/message_create.json"
    ));
    message["id"] = id.get().to_string().into();
    message["content"] = content.into();
    json!({"op": 0, "s": 2, "t": "MESSAGE_CREATE", "d": message})
}

fn added(message_id: MessageId) -> StoreEvent {
    StoreEvent::NotificationAdded {
        channel_id: GENERAL,
        message_id,
    }
}

fn isolated(text: &str) -> String {
    format!("\u{2068}{text}\u{2069}")
}

#[tokio::test]
async fn notification_events_carry_ids_only() {
    let mut online = online_with(None, |_| {}).await;

    send(&mut online.ws, mention(MENTION, "hi")).await;
    events_until(&online.subscription, |event| *event == added(MENTION)).await;
    online.account.set_open_channels(vec![GENERAL]);

    let cleared = StoreEvent::NotificationsCleared {
        channel_id: GENERAL,
    };
    events_until(&online.subscription, |event| *event == cleared).await;
    online.account.close();
}

// The channels a body names, as the content's spans give them.
fn channel_names(formatted: &FormattedText) -> Vec<MentionName> {
    span_kinds(formatted)
        .into_iter()
        .filter_map(|(kind, _)| match kind {
            SpanKind::Channel { name, .. } => Some(name),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_body_names_a_channel_the_user_cant_view_and_an_obfuscated_one_has_no_access() {
    const OBFUSCATED: ChannelId = ChannelId::new(300_000_000_000_000_005);
    let mut online = online_with(None, |ready| {
        super::formatted::with_a_secret_channel(ready);
        let mut obfuscated = ready["guilds"][0]["channels"][1].clone();
        obfuscated["id"] = OBFUSCATED.get().to_string().into();
        obfuscated["flags"] = (1 << 17).into();
        let channels = ready["guilds"][0]["channels"].as_array_mut().unwrap();
        channels.push(obfuscated);
    })
    .await;
    let content = format!(
        "see <#{}> and <#{}>",
        super::formatted::SECRET.get(),
        OBFUSCATED.get()
    );

    send(&mut online.ws, mention(MENTION, &content)).await;
    events_until(&online.subscription, |event| *event == added(MENTION)).await;
    let record = online
        .account
        .store()
        .notification(GENERAL, MENTION)
        .unwrap();

    let NotificationBody::Content { text } = &record.body else {
        panic!("expected the content, got {:?}", record.body);
    };
    assert_eq!(
        channel_names(&text.formatted),
        [
            MentionName::Known {
                name: "secret".to_owned()
            },
            MentionName::NoAccess
        ],
        "as the official client names them"
    );
    assert_eq!(
        channel_names(&record.message.formatted)[0],
        MentionName::NoAccess,
        "the message's own row keeps the list's rule"
    );
    online.account.close();
}

fn span_kinds(formatted: &FormattedText) -> Vec<(SpanKind, Option<u16>)> {
    formatted
        .blocks
        .iter()
        .flat_map(|block| &block.spans)
        .map(|span| (span.kind.clone(), span.spoiler))
        .collect()
}

#[tokio::test]
async fn a_notification_crosses_as_a_record_read_by_its_ids() {
    let mut online = online_with(None, |_| {}).await;
    // Offsets past an emoji outside the BMP differ in bytes and in UTF-16; Kai is named only by
    // the message.
    let content = "\u{1f389} **hey** <@100000000000000077>, `<@1>` in <#300000000000000002> \
        ||now|| <t:1700000000:R> <:wave:5>";
    let mut created = mention(MENTION, content);
    created["d"]["mentions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": KAI.get().to_string(), "username": "kai", "global_name": "Kai",
            "avatar": null, "discriminator": "0",
        }));

    send(&mut online.ws, created).await;
    events_until(&online.subscription, |event| *event == added(MENTION)).await;
    let store = online.account.store();
    let record = store.notification(GENERAL, MENTION).unwrap();

    assert_eq!((record.channel_id, record.message_id), (GENERAL, MENTION));
    assert_eq!(record.guild_id, Some(GUILD));
    assert_eq!(record.kind, NotificationKind::Message);
    assert_eq!(
        record.title,
        format!(
            "{} ({}, {})",
            isolated("Mira"),
            isolated("#general"),
            isolated("Text Channels")
        )
    );
    assert_eq!(
        (record.author.id, record.author.display_name.as_str()),
        (MIRA, "Mira")
    );
    assert_eq!(record.message.author, record.author);
    assert_eq!(
        (record.message.id, record.message.content.as_str()),
        (MENTION, content)
    );
    let NotificationBody::Content { text } = &record.body else {
        panic!("expected the content, got {:?}", record.body);
    };
    assert_eq!(text.text, content);
    let text_at = |start: u32, end: u32| (SpanKind::Text { start, end }, None);
    assert_eq!(
        span_kinds(&text.formatted),
        [
            text_at(0, 11),
            (
                SpanKind::User {
                    id: KAI,
                    name: MentionName::Known {
                        name: "Kai".to_owned()
                    }
                },
                None
            ),
            text_at(32, 34),
            (SpanKind::Code { start: 35, end: 39 }, None),
            text_at(40, 44),
            (
                SpanKind::Channel {
                    id: GENERAL,
                    name: MentionName::Known {
                        name: "general".to_owned()
                    },
                    kind: Some(akari_core::model::ChannelType::GuildText),
                },
                None
            ),
            text_at(65, 66),
            (SpanKind::Text { start: 68, end: 71 }, Some(0)),
            text_at(73, 74),
            (
                SpanKind::Timestamp {
                    seconds: 1_700_000_000,
                    style: TimestampStyle::Relative
                },
                None
            ),
            text_at(90, 91),
            (
                SpanKind::Emoji {
                    name: "wave".to_owned(),
                    id: 5,
                    animated: false,
                    key: crate::images::ImageKey::Emoji {
                        emoji_id: akari_core::model::EmojiId::new(5),
                        animated: false
                    }
                },
                None
            ),
        ]
    );
    let code = text.formatted.blocks[0].spans[3].clone();
    assert_eq!(
        (code.start, code.end),
        (34, 40),
        "the source keeps its backticks"
    );
    assert_eq!(store.notification_ids(GENERAL), [MENTION]);
    assert_eq!(store.notification(GENERAL, LATER), None);
    assert_eq!(store.notification(ChannelId::new(1), MENTION), None);

    online.account.set_open_channels(vec![GENERAL]);
    events_until(&online.subscription, |event| {
        matches!(event, StoreEvent::NotificationsCleared { .. })
    })
    .await;
    assert_eq!(store.notification(GENERAL, MENTION), None);
    assert!(store.notification_ids(GENERAL).is_empty());
    online.account.close();
}

#[test]
fn each_body_crosses_with_what_the_host_words() {
    use state::NotificationBody as Core;
    let rich = RichText {
        text: "hi".to_owned(),
        formatted: crate::formatted::formatted_text("hi".to_owned()),
    };
    let cross = |body: Core| NotificationBody::new(&body, || rich.clone());

    assert_eq!(cross(Core::Forwarded), NotificationBody::Forwarded);
    assert_eq!(
        cross(Core::Sticker {
            name: "wave".into()
        }),
        NotificationBody::Sticker {
            name: "wave".to_owned()
        }
    );
    assert_eq!(
        cross(Core::Poll {
            question: "Lunch?".into()
        }),
        NotificationBody::Poll {
            question: "Lunch?".to_owned()
        }
    );
    assert_eq!(
        cross(Core::PollResult {
            question: "Lunch?".into()
        }),
        NotificationBody::PollResult {
            question: "Lunch?".to_owned()
        }
    );
    assert_eq!(cross(Core::System), NotificationBody::System);
    assert_eq!(
        cross(Core::Content),
        NotificationBody::Content { text: rich.clone() }
    );
    assert_eq!(
        cross(Core::Embed {
            text: "Title text".into()
        }),
        NotificationBody::Embed {
            text: "Title text".to_owned()
        }
    );
    assert_eq!(cross(Core::VoiceMessage), NotificationBody::VoiceMessage);
    assert_eq!(
        cross(Core::Upload {
            file_name: "photo.png".into()
        }),
        NotificationBody::Upload {
            file_name: "photo.png".to_owned()
        }
    );
    assert_eq!(cross(Core::Empty), NotificationBody::Empty);
    assert_eq!(
        cross(Core::ForumPost {
            post_name: "Ideas".into(),
            author_name: "mira".into()
        }),
        NotificationBody::ForumPost {
            post_name: "Ideas".to_owned(),
            author_name: "mira".to_owned()
        }
    );
}

#[test]
fn kinds_and_statuses_cross_one_to_one() {
    assert_eq!(
        NotificationKind::from(state::NotificationKind::Message),
        NotificationKind::Message
    );
    assert_eq!(
        NotificationKind::from(state::NotificationKind::ForumPost),
        NotificationKind::ForumPost
    );
    for (core, ffi) in [
        (CorePresence::Online, PresenceStatus::Online),
        (CorePresence::Idle, PresenceStatus::Idle),
        (CorePresence::DoNotDisturb, PresenceStatus::DoNotDisturb),
        (CorePresence::Invisible, PresenceStatus::Invisible),
    ] {
        assert_eq!(PresenceStatus::from(core), ffi);
    }
    let mut dot = state::AppBadge::default();
    dot.dot = true;
    assert_eq!(
        AppBadge::from(dot),
        AppBadge {
            count: 0,
            dot: true
        }
    );
}

// The settings proto with a status (field 11.1) and quiet mode (field 7.5), neither ending.
fn dnd_and_quiet() -> String {
    let status = bytes_field(11, &bytes_field(1, &bytes_field(1, b"dnd")));
    let quiet = bytes_field(7, &bytes_field(5, &varint_field(1, 1)));
    STANDARD.encode([status, quiet].concat())
}

#[tokio::test]
async fn the_app_badge_status_and_quiet_mode_cross() {
    let online = online_with(None, |ready| {
        ready["user_settings_proto"] = dnd_and_quiet().into();
    })
    .await;
    let store = online.account.store();

    assert_eq!(store.status(), PresenceStatus::DoNotDisturb);
    assert!(store.quiet_mode());
    let core = store.core().app_badge();
    assert!(core.count > 0, "{core:?}");
    assert_eq!(
        store.app_badge(),
        AppBadge {
            count: core.count,
            dot: false
        }
    );
    online.account.close();

    let plain = online_with(None, |_| {}).await;
    assert_eq!(plain.account.store().status(), PresenceStatus::Online);
    assert!(!plain.account.store().quiet_mode());
    plain.account.close();
}

// The app state Discord heard in the newest request to `server`.
async fn app_state(server: &MockServer) -> String {
    let requests = server.received_requests().await.unwrap();
    let header = requests.last().unwrap().headers["x-super-properties"]
        .to_str()
        .unwrap()
        .to_owned();
    let properties: Value = serde_json::from_slice(&STANDARD.decode(header).unwrap()).unwrap();
    properties["client_app_state"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn set_window_focused_reaches_the_rule_and_the_headers() {
    let server = super::support::mock_server().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let mut online = online_with(Some(&server), |_| {}).await;
    let load = || {
        online
            .account
            .load_messages(GENERAL, MessageLoad::Latest { limit: 1 }, None)
    };
    online.account.set_open_channels(vec![GENERAL]);
    load().await.unwrap();
    assert_eq!(app_state(&server).await, "focused");

    send(&mut online.ws, mention(MENTION, "while focused")).await;
    let inserted = StoreEvent::MessageInserted {
        channel_id: GENERAL,
        message_id: MENTION,
    };
    let focused = events_until(&online.subscription, |event| *event == inserted).await;
    online.account.set_window_focused(false);
    send(&mut online.ws, mention(LATER, "while away")).await;
    events_until(&online.subscription, |event| *event == added(LATER)).await;

    assert!(!focused.contains(&added(MENTION)), "{focused:?}");
    load().await.unwrap();
    assert_eq!(app_state(&server).await, "unfocused");
    online.account.set_window_focused(true);
    events_until(&online.subscription, |event| {
        *event
            == StoreEvent::NotificationsCleared {
                channel_id: GENERAL,
            }
    })
    .await;
    online.account.close();
}

#[tokio::test]
async fn a_deleted_channels_notification_still_names_its_roles() {
    let mut online = online_with(None, |_| {}).await;
    send(
        &mut online.ws,
        mention(MENTION, "hi <@&500000000000000002>"),
    )
    .await;
    events_until(&online.subscription, |event| *event == added(MENTION)).await;

    send(
        &mut online.ws,
        json!({
            "op": 0,
            "s": 3,
            "t": "CHANNEL_DELETE",
            "d": {"id": GENERAL.get().to_string(), "guild_id": GUILD.get().to_string(), "type": 0}
        }),
    )
    .await;
    events_until(&online.subscription, |event| {
        matches!(
            event,
            StoreEvent::ChannelRemoved { channel_id, .. } if *channel_id == GENERAL
        )
    })
    .await;

    let record = online
        .account
        .store()
        .notification(GENERAL, MENTION)
        .unwrap();
    let NotificationBody::Content { text } = record.body else {
        panic!("expected content body: {:?}", record.body);
    };
    let role_names = |formatted: &FormattedText| -> Vec<MentionName> {
        span_kinds(formatted)
            .into_iter()
            .filter_map(|(kind, _)| match kind {
                SpanKind::Role { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    };
    let expected = vec![MentionName::Known {
        name: "Moderators".to_owned(),
    }];
    assert_eq!(role_names(&text.formatted), expected);
    assert_eq!(role_names(&record.message.formatted), expected);
    online.account.close();
}
