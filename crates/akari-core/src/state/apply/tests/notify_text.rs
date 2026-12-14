use super::*;
use crate::state::NotificationBody;
use crate::state::apply::notify::notification_body;

const NEWS: u64 = 300_000_000_000_000_004;
const STAGE: u64 = 300_000_000_000_000_005;
const FORUM: u64 = 300_000_000_000_000_006;
const STRANGER: u64 = 100_000_000_000_000_009;

fn iso(text: &str) -> String {
    format!("\u{2068}{text}\u{2069}")
}

fn wire(message: &Value) -> model::Message {
    serde_json::from_str(&message.to_string()).unwrap()
}

fn title(state: &State, message: &Value) -> String {
    let message = wire(message);
    let channel = state.channel(message.channel_id).unwrap();
    state
        .notification_title(&channel, &message, "Mira")
        .into_string()
}

fn channel(id: u64, kind: u8, name: &str) -> Value {
    json!({"id": id.to_string(), "type": kind, "name": name, "position": 3, "parent_id": null})
}

#[test]
fn titles_name_the_channel_and_category_the_thread_and_parent_the_group_or_nobody() {
    let state = ready_where(|ready| {
        let channels = ready["guilds"][0]["channels"].as_array_mut().unwrap();
        channels.extend([
            channel(NEWS, 5, "news"),
            channel(STAGE, 13, "Stage"),
            channel(FORUM, 15, "ideas"),
        ]);
    });
    let mira = iso("Mira");

    assert_eq!(
        title(&state, &plain(400_000_000_000_000_200, GENERAL)),
        format!("{mira} ({}, {})", iso("#general"), iso("Text Channels"))
    );
    assert_eq!(
        title(&state, &plain(400_000_000_000_000_201, NEWS)),
        format!("{mira} ({})", iso("#news")),
        "no category"
    );
    assert_eq!(
        title(&state, &plain(400_000_000_000_000_202, VOICE)),
        format!("{mira} ({})", iso("Voice")),
        "a voice channel without #"
    );
    for kind in [10, 11, 12] {
        let state = ready_where(|ready| ready["guilds"][0]["threads"][0]["type"] = kind.into());
        assert_eq!(
            title(&state, &plain(400_000_000_000_000_203, THREAD)),
            format!(
                "{mira} ({}, {})",
                iso("\"Release checklist\""),
                iso("general")
            ),
            "thread type {kind}"
        );
    }
    let mut starter = plain(400_000_000_000_000_204, THREAD);
    starter["type"] = 21.into();
    assert_eq!(
        title(&state, &starter),
        format!("{mira} ({}, {})", iso("#general"), iso("Text Channels")),
        "a thread's starter names its parent"
    );
    let mut joined = plain(400_000_000_000_000_205, GENERAL);
    joined["type"] = 7.into();
    assert_eq!(
        title(&state, &joined),
        format!("{mira} ({}, {})", iso("#general"), iso("Text Channels")),
        "a system message in a known guild"
    );
    assert_eq!(
        title(&state, &dm_plain(400_000_000_000_000_206, GROUP)),
        format!("{mira} ({})", iso("Weekend plans"))
    );
    for (bare, id) in [("DM", DM), ("stage", STAGE), ("forum", FORUM)] {
        let message = if id == DM {
            dm_plain(400_000_000_000_000_207, id)
        } else {
            plain(400_000_000_000_000_207, id)
        };
        assert_eq!(title(&state, &message), "Mira", "{bare}");
    }

    let nameless = ready_where(|ready| ready["guilds"][0]["channels"][0]["name"] = "".into());
    assert_eq!(
        title(&nameless, &plain(400_000_000_000_000_211, GENERAL)),
        format!("{mira} ({}, )", iso("#general")),
        "an empty part isn't isolated"
    );

    let unnamed = ready_where(|ready| ready["private_channels"][1]["name"] = Value::Null);
    assert_eq!(
        title(&unnamed, &dm_plain(400_000_000_000_000_208, GROUP)),
        format!("{mira} ({})", iso("Mira, jun")),
        "the recipients' names"
    );
    let strangers = ready_where(|ready| {
        ready["private_channels"][1]["name"] = Value::Null;
        ready["private_channels"][1]["recipient_ids"] = json!([STRANGER.to_string()]);
    });
    assert_eq!(
        title(&strangers, &dm_plain(400_000_000_000_000_209, GROUP)),
        "Mira",
        "nobody to name"
    );
}

#[test]
fn an_obfuscated_category_or_channel_reads_no_access_in_the_title() {
    let mira = iso("Mira");
    let hidden_category = ready_where(|ready| {
        ready["guilds"][0]["channels"][0]["name"] = "".into();
        ready["guilds"][0]["channels"][0]["flags"] = (1u64 << 17).into();
    });
    assert_eq!(
        title(&hidden_category, &plain(400_000_000_000_000_212, GENERAL)),
        format!("{mira} ({}, {})", iso("#general"), iso("No Access"))
    );

    let hidden_channel = ready_where(|ready| {
        ready["guilds"][0]["channels"][1]["name"] = "".into();
        ready["guilds"][0]["channels"][1]["flags"] = (1u64 << 17).into();
    });
    assert_eq!(
        title(&hidden_channel, &plain(400_000_000_000_000_213, GENERAL)),
        format!("{mira} ({}, {})", iso("No Access"), iso("Text Channels"))
    );
}

fn dm_plain(id: u64, channel: u64) -> Value {
    let mut message = dm_message(id, channel);
    message["mentions"] = json!([]);
    message
}

fn body(edit: impl FnOnce(&mut Value)) -> NotificationBody {
    let mut message = plain(400_000_000_000_000_210, GENERAL);
    edit(&mut message);
    notification_body(&wire(&message))
}

fn emptied(message: &mut Value) {
    message["content"] = "".into();
}

fn embed(fields: Value) -> impl FnOnce(&mut Value) {
    move |message: &mut Value| {
        emptied(message);
        message["embeds"] = json!([fields, {"title": "second"}]);
    }
}

fn upload(title: Option<&str>, filename: &str) -> NotificationBody {
    body(|message| {
        emptied(message);
        message["attachments"] = json!([{
            "id": "700000000000000001",
            "filename": filename,
            "title": title,
            "size": 1,
            "url": "https://cdn.discordapp.com/a",
            "proxy_url": "https://media.discordapp.net/a",
        }]);
    })
}

#[test]
fn bodies_follow_the_clients_order() {
    let sticker = json!([{"id": "800000000000000001", "name": "Wave", "format_type": 1}]);
    let poll = json!({"question": {"text": "Lunch?"}, "answers": []});
    let text = |text: &str| NotificationBody::Embed { text: text.into() };

    assert_eq!(
        body(|message| {
            message["message_reference"] = json!({"type": 1, "message_id": "400000000000000001", "channel_id": DM.to_string()});
            message["sticker_items"] = sticker.clone();
        }),
        NotificationBody::Forwarded
    );
    assert_eq!(
        body(|message| {
            message["sticker_items"] = sticker.clone();
            message["poll"] = poll.clone();
        }),
        NotificationBody::Sticker {
            name: "Wave".into()
        }
    );
    assert_eq!(
        body(|message| message["poll"] = poll.clone()),
        NotificationBody::Poll {
            question: "Lunch?".into()
        }
    );
    assert_eq!(
        body(|message| {
            message["type"] = 46.into();
            message["embeds"] = json!([{"fields": [
                {"name": "poll_result_answer_votes", "value": "3"},
                {"name": "poll_question_text", "value": "Lunch?"},
            ]}]);
        }),
        NotificationBody::PollResult {
            question: "Lunch?".into()
        }
    );
    assert_eq!(
        body(|message| message["type"] = 46.into()),
        NotificationBody::PollResult {
            question: "".into()
        }
    );
    assert_eq!(
        body(|message| message["type"] = 7.into()),
        NotificationBody::System
    );
    assert_eq!(
        body(|message| message["type"] = 19.into()),
        NotificationBody::Content
    );
    assert_eq!(
        body(embed(json!({"title": "T", "description": "D"}))),
        text("T D")
    );
    assert_eq!(body(embed(json!({"description": "D"}))), text("D"));
    assert_eq!(body(embed(json!({"title": "T"}))), text("T"));
    assert_eq!(
        body(embed(
            json!({"fields": [{"name": "N", "value": "V"}, {"name": "M", "value": "W"}]})
        )),
        text("N V")
    );
    assert_eq!(
        body(|message| {
            emptied(message);
            message["embeds"] = json!([{"url": "https://example.com"}]);
            message["flags"] = (1u64 << 13).into();
        }),
        NotificationBody::VoiceMessage,
        "an embed without text says nothing"
    );
    assert_eq!(
        upload(Some("photo"), "IMG_0001.png"),
        NotificationBody::Upload {
            file_name: "photo.png".into()
        }
    );
    assert_eq!(
        upload(None, "IMG_0001.png"),
        NotificationBody::Upload {
            file_name: "IMG_0001.png".into()
        }
    );
    assert_eq!(
        upload(Some("settings"), ".bashrc"),
        NotificationBody::Upload {
            file_name: "settings".into()
        },
        "a leading dot is no extension"
    );
    assert_eq!(body(emptied), NotificationBody::Empty);
}

#[test]
fn system_messages_without_banner_text_keep_no_notification_and_evict_none() {
    use super::notify::{NEW, chat, kept, notified, notifying};

    let mut state = notifying(|_| {});
    assert_eq!(
        notified(&mut state, "MESSAGE_CREATE", chat(1, GROUP)).len(),
        1
    );

    for offset in 2..=22 {
        let mut call = chat(offset, GROUP);
        call["type"] = 3.into();
        call["call"] = json!({"participants": [MIRA.to_string(), ME.to_string()]});
        assert!(
            notified(&mut state, "MESSAGE_CREATE", call).is_empty(),
            "a call the user is in has no banner text"
        );
    }

    let mut empty_add = chat(23, GROUP);
    empty_add["type"] = 1.into();
    assert!(notified(&mut state, "MESSAGE_CREATE", empty_add).is_empty());

    let mut empty_purchase = chat(24, GROUP);
    empty_purchase["type"] = 44.into();
    assert!(notified(&mut state, "MESSAGE_CREATE", empty_purchase).is_empty());

    assert_eq!(kept(&state, GROUP), [NEW + 1]);
}
