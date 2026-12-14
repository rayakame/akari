use std::borrow::Cow;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use akari_core::gateway::PresenceStatus;
use akari_core::model::{ChannelId, ChannelType, GuildId, MessageType, RoleId, Snowflake, UserId};
use akari_core::state::{
    AppBadge, ConnectionState, Message, NotificationBody, NotificationRecord, Store, StoreEvent,
};
use akari_core::{Account, DiscordClient};
use akari_markdown::{Inline, InlineKind};
use clap::Args;
use tokio::signal::unix::{SignalKind, signal};

use crate::keychain::Accounts;
use crate::messages::utc_minute;
use crate::printable;
use crate::session::{self, Session, closed_message};

#[derive(Args)]
pub struct NotificationsArgs {
    /// The window has focus, so the open channels don't notify. Without it the window is in the
    /// background and every channel may notify.
    #[arg(long)]
    pub focused: bool,
    /// A channel open in the window; repeat it for the thread beside it.
    #[arg(long = "open", value_name = "CHANNEL_ID")]
    pub open: Vec<u64>,
}

pub async fn run<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
    args: NotificationsArgs,
) -> ExitCode {
    let mut interrupts = match signal(SignalKind::interrupt()) {
        Ok(interrupts) => interrupts,
        Err(err) => {
            eprintln!("Couldn't watch for Ctrl+C: {err}");
            return ExitCode::FAILURE;
        }
    };
    let connecting = async {
        interrupts.recv().await;
    };
    let session = match open(client, store, &args, connecting).await {
        Ok(session) => session,
        Err(code) => return code,
    };
    let stop = async {
        interrupts.recv().await;
    };
    let code = watch(&session, stop, &mut io::stdout(), &mut io::stderr()).await;
    session.close(Some(&mut interrupts)).await;
    code
}

// The window's state is set before connecting, so Identify already says whether it has focus.
async fn open<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
    args: &NotificationsArgs,
    stop: impl Future<Output = ()>,
) -> Result<Session, ExitCode> {
    let prepare = |account: &Account| {
        account.set_window_focused(args.focused);
        let open: Vec<ChannelId> = args.open.iter().map(|&id| Snowflake::new(id)).collect();
        account.set_open_channels(&open);
    };
    session::open_with(client, store, prepare, stop).await
}

async fn watch(
    session: &Session,
    stop: impl Future<Output = ()>,
    out: &mut impl Write,
    errors: &mut impl Write,
) -> ExitCode {
    let mut stop = std::pin::pin!(stop);
    let store = session.account.store();
    let mut print = |lines: Vec<String>| lines.iter().try_for_each(|line| writeln!(out, "{line}"));
    let first = print(vec![
        status_line(store.status(), store.quiet_mode()),
        dock_line(store.app_badge()),
        "-- notifications, Ctrl+C to stop --".to_owned(),
    ]);
    if let Some(code) = failed_write(first, errors) {
        return code;
    }
    loop {
        let event = tokio::select! {
            () = &mut stop => return ExitCode::SUCCESS,
            event = session.events.next() => event,
        };
        match event {
            Some(StoreEvent::Connection(ConnectionState::Closed { error })) => {
                let _ = writeln!(errors, "{}", closed_message(error.as_deref()));
                return ExitCode::FAILURE;
            }
            Some(event) => {
                if let Some(code) = failed_write(print(event_lines(store, &event)), errors) {
                    return code;
                }
            }
            None => return ExitCode::SUCCESS,
        }
    }
}

fn failed_write(written: io::Result<()>, errors: &mut impl Write) -> Option<ExitCode> {
    let err = written.err()?;
    // Rust ignores SIGPIPE, so a reader that went (`| head`) shows only as a failed write.
    if err.kind() == io::ErrorKind::BrokenPipe {
        return Some(ExitCode::SUCCESS);
    }
    let _ = writeln!(errors, "Couldn't write the notifications: {err}");
    Some(ExitCode::FAILURE)
}

fn event_lines(store: &Store, event: &StoreEvent) -> Vec<String> {
    match event {
        StoreEvent::Ready => vec![status_line(store.status(), store.quiet_mode())],
        StoreEvent::NotificationAdded {
            channel_id,
            message_id,
        } => store
            .notification(*channel_id, *message_id)
            .map(|record| record_line(store, &record))
            .into_iter()
            .collect(),
        StoreEvent::NotificationsCleared { channel_id } => {
            vec![format!("- {} cleared", channel_id.get())]
        }
        StoreEvent::AppBadgeChanged => vec![dock_line(store.app_badge())],
        StoreEvent::Connection(ConnectionState::Connecting) => vec!["(reconnecting)".to_owned()],
        StoreEvent::Connection(ConnectionState::Online) => vec!["(connected)".to_owned()],
        _ => Vec::new(),
    }
}

fn record_line(store: &Store, record: &NotificationRecord) -> String {
    let message = &record.message;
    let body = body_text(&record.body, message.kind, || {
        let names = StoreNames {
            store,
            message,
            guild: record.guild_id,
        };
        content_text(&message.content, &names)
    });
    notification_line(
        record.channel_id.get(),
        record.message_id.get(),
        &record.title,
        &body,
    )
}

fn status_line(status: PresenceStatus, quiet: bool) -> String {
    let status = match status {
        PresenceStatus::Online => "online",
        PresenceStatus::Idle => "idle",
        PresenceStatus::DoNotDisturb => "dnd",
        PresenceStatus::Invisible => "invisible",
    };
    let quiet = if quiet { "on" } else { "off" };
    format!("status: {status}, quiet mode: {quiet}")
}

fn dock_line(badge: AppBadge) -> String {
    match (badge.count, badge.dot) {
        (0, true) => "dock: •".to_owned(),
        (0, false) => "dock: none".to_owned(),
        (count, _) => format!("dock: {count}"),
    }
}

// Terminals may draw the title's isolates, and a body's line breaks would end its line.
fn notification_line(channel: u64, message: u64, title: &str, body: &str) -> String {
    let title = title.replace(['\u{2068}', '\u{2069}'], "");
    let line = if body.is_empty() {
        format!("+ {channel}/{message}  {title} (no body)")
    } else {
        format!("+ {channel}/{message}  {title}: {body}")
    };
    printable(&line).replace('\n', "\\n")
}

fn body_text(
    body: &NotificationBody,
    kind: MessageType,
    content: impl FnOnce() -> String,
) -> String {
    match body {
        NotificationBody::Forwarded => "Forwarded a message".to_owned(),
        NotificationBody::Sticker { name } => format!("Sent a sticker: {name}"),
        NotificationBody::Poll { question } => format!("[poll] {question}"),
        NotificationBody::PollResult { question } => format!("The poll {question} has closed"),
        // The CLI words no system lines.
        NotificationBody::System => format!("(a system message of type {})", u16::from(kind)),
        NotificationBody::Content => content(),
        NotificationBody::Embed { text } => text.to_string(),
        NotificationBody::VoiceMessage => "Sent a voice message".to_owned(),
        NotificationBody::Upload { file_name } => format!("Uploaded {file_name}"),
        NotificationBody::ForumPost {
            post_name,
            author_name,
        } => format!("{post_name} \u{2013} Posted by {author_name}"),
        _ => String::new(),
    }
}

// What a notification's content calls the users, roles and channels it mentions.
trait Names {
    fn user(&self, id: UserId) -> Option<String>;
    fn role(&self, id: RoleId) -> Option<String>;
    // As a body writes it: `#name` and the like, "No Access" for an obfuscated channel.
    fn channel(&self, id: ChannelId) -> Option<String>;
}

struct StoreNames<'a> {
    store: &'a Store,
    message: &'a Message,
    guild: Option<GuildId>,
}

impl Names for StoreNames<'_> {
    fn user(&self, id: UserId) -> Option<String> {
        let mentioned = self.message.mentions.iter().find(|user| user.id == id);
        let user = mentioned.cloned().or_else(|| self.store.user(id))?;
        Some(user.display_name().to_owned())
    }

    fn role(&self, id: RoleId) -> Option<String> {
        let guild = self.store.guild(self.guild?)?;
        let role = guild.roles.iter().find(|role| role.id == id)?;
        Some(role.name.to_string())
    }

    fn channel(&self, id: ChannelId) -> Option<String> {
        let channel = self.store.channel(id)?;
        if channel.is_obfuscated() {
            return Some("No Access".to_owned());
        }
        if let Some(name) = channel.name.as_deref() {
            return Some(channel_text(channel.kind, name));
        }
        // A DM, or a group without a name, goes by its recipients (module 47167).
        let recipients: Vec<String> = channel
            .recipients
            .iter()
            .filter_map(|&user| self.store.user(user))
            .map(|user| user.display_name().to_owned())
            .collect();
        (!recipients.is_empty()).then(|| channel_text(channel.kind, &recipients.join(", ")))
    }
}

// The official client's notification text (module 451909).
fn content_text(content: &str, names: &impl Names) -> String {
    let document = akari_markdown::parse_notification(content);
    let mut text = String::new();
    let mut spoiler = None;
    for inline in document
        .blocks()
        .iter()
        .flat_map(|block| block.inlines.iter())
    {
        match inline.spoiler {
            Some(_) if inline.spoiler == spoiler => {}
            Some(_) => text.push_str("<spoiler>"),
            None => text.push_str(&inline_text(content, inline, names)),
        }
        spoiler = inline.spoiler;
    }
    text
}

fn inline_text<'a>(content: &'a str, inline: &Inline, names: &impl Names) -> Cow<'a, str> {
    let source = content.get(inline.source.range()).unwrap_or_default();
    let named = |name: Option<String>| name.map_or(Cow::Borrowed(source), Cow::Owned);
    match inline.kind {
        InlineKind::UserMention(id) => {
            named(names.user(UserId::new(id)).map(|name| format!("@{name}")))
        }
        InlineKind::RoleMention(id) => {
            named(names.role(RoleId::new(id)).map(|name| format!("@{name}")))
        }
        InlineKind::ChannelMention(id) => named(names.channel(ChannelId::new(id))),
        InlineKind::CustomEmoji { name, .. } => Cow::Owned(format!(
            ":{}:",
            content.get(name.range()).unwrap_or_default()
        )),
        InlineKind::Timestamp { seconds, .. } => {
            Cow::Owned(utc_minute(seconds.saturating_mul(1000)))
        }
        // The client keeps `<id:…>` by its name: a linked role's ID goes.
        InlineKind::Navigation(_) => {
            let name = source.trim_start_matches("<id:");
            let name = name.split([':', '>']).next().unwrap_or(name);
            Cow::Owned(format!("<id:{name}>"))
        }
        // The client keeps the rest as typed, code with its backticks (module 451909).
        _ => Cow::Borrowed(source),
    }
}

// Module 47167's channel names as a mention writes them.
fn channel_text(kind: ChannelType, name: &str) -> String {
    match kind {
        ChannelType::GuildText
        | ChannelType::GuildNews
        | ChannelType::GuildForum
        | ChannelType::GuildMedia => format!("#{name}"),
        ChannelType::GuildCategory
        | ChannelType::GuildVoice
        | ChannelType::GuildStageVoice
        | ChannelType::NewsThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread => {
            format!("#\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
        }
        ChannelType::Dm => format!("@{name}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::StreamExt as _;
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;
    use tokio::time::{sleep, timeout};

    use super::*;
    use crate::tests::OneAccount;

    // akari-core's fake gateway helpers, shared instead of copied.
    #[allow(dead_code)]
    mod gateway {
        include!("../../akari-core/tests/support/gateway.rs");
    }

    const GENERAL: u64 = 300_000_000_000_000_002;
    // A channel Discord sends obfuscated.
    const HIDDEN: u64 = 300_000_000_000_000_005;
    const GROUP: u64 = 300_000_000_000_000_011;
    const FIRST: u64 = 1_580_000_000_000_000_001;
    const SECOND: u64 = 1_580_000_000_000_000_002;

    fn badge(count: u32, dot: bool) -> AppBadge {
        let mut badge = AppBadge::default();
        badge.count = count;
        badge.dot = dot;
        badge
    }

    #[test]
    fn the_dock_line_shows_the_count_else_the_dot_else_nothing() {
        assert_eq!(dock_line(badge(3, false)), "dock: 3");
        assert_eq!(dock_line(badge(0, true)), "dock: •");
        assert_eq!(dock_line(badge(0, false)), "dock: none");
    }

    #[test]
    fn the_status_line_names_the_status_and_quiet_mode() {
        assert_eq!(
            status_line(PresenceStatus::Online, false),
            "status: online, quiet mode: off"
        );
        assert_eq!(
            status_line(PresenceStatus::Idle, true),
            "status: idle, quiet mode: on"
        );
        assert_eq!(
            status_line(PresenceStatus::DoNotDisturb, false),
            "status: dnd, quiet mode: off"
        );
        assert_eq!(
            status_line(PresenceStatus::Invisible, false),
            "status: invisible, quiet mode: off"
        );
    }

    #[test]
    fn each_body_is_worded_as_the_official_client_words_it() {
        let words = |body: NotificationBody| {
            body_text(&body, MessageType::ChannelPinnedMessage, || {
                "the content".to_owned()
            })
        };

        assert_eq!(words(NotificationBody::Forwarded), "Forwarded a message");
        assert_eq!(
            words(NotificationBody::Sticker {
                name: "wave".into()
            }),
            "Sent a sticker: wave"
        );
        assert_eq!(
            words(NotificationBody::Poll {
                question: "Lunch?".into()
            }),
            "[poll] Lunch?"
        );
        assert_eq!(
            words(NotificationBody::PollResult {
                question: "Lunch?".into()
            }),
            "The poll Lunch? has closed"
        );
        assert_eq!(
            words(NotificationBody::System),
            "(a system message of type 6)"
        );
        assert_eq!(words(NotificationBody::Content), "the content");
        assert_eq!(
            words(NotificationBody::Embed {
                text: "Title text".into()
            }),
            "Title text"
        );
        assert_eq!(
            words(NotificationBody::VoiceMessage),
            "Sent a voice message"
        );
        assert_eq!(
            words(NotificationBody::Upload {
                file_name: "photo.png".into()
            }),
            "Uploaded photo.png"
        );
        assert_eq!(words(NotificationBody::Empty), "");
        assert_eq!(
            words(NotificationBody::ForumPost {
                post_name: "Ideas".into(),
                author_name: "mira".into()
            }),
            "Ideas \u{2013} Posted by mira"
        );
    }

    struct FakeNames;

    impl Names for FakeNames {
        fn user(&self, id: UserId) -> Option<String> {
            (id.get() == 1).then(|| "Mira".to_owned())
        }

        fn role(&self, id: RoleId) -> Option<String> {
            (id.get() == 3).then(|| "Moderators".to_owned())
        }

        fn channel(&self, id: ChannelId) -> Option<String> {
            match id.get() {
                4 => Some(channel_text(ChannelType::GuildText, "general")),
                5 => Some(channel_text(ChannelType::PublicThread, "plans")),
                _ => None,
            }
        }
    }

    #[test]
    fn content_shows_names_code_emoji_times_and_spoilers_as_the_client_writes_them() {
        let text = |content: &str| content_text(content, &FakeNames);

        assert_eq!(
            text("**hey** <@1>, <@2>, <@&3> and <@&9>"),
            "**hey** @Mira, <@2>, @Moderators and <@&9>"
        );
        assert_eq!(
            text("`<@1>` in <#4>, <#5> and <#6>"),
            "`<@1>` in #general, #\"plans\" and <#6>"
        );
        assert_eq!(text("```rs\nlet x;\n```"), "```rs\nlet x;\n```");
        assert_eq!(text("<:wave:7> <a:dance:8>"), ":wave: :dance:");
        assert_eq!(text("at <t:1700000000:R>"), "at 2023-11-14 22:13");
        assert_eq!(text("||a <@1>|| b ||c||"), "<spoiler> b <spoiler>");
        assert_eq!(
            text("x||\n||"),
            "x<spoiler>",
            "a spoiler of the final line break"
        );
        assert_eq!(
            text("<id:customize> <id:home> <id:linked-roles:9>"),
            "<id:customize> <id:home> <id:linked-roles>"
        );
        assert_eq!(
            text("> quoted\n# heading\n- [a](https://a.example)"),
            "> quoted\n# heading\n- [a](https://a.example)"
        );
    }

    #[test]
    fn channel_mentions_quote_threads_voice_channels_and_categories() {
        for kind in [
            ChannelType::GuildText,
            ChannelType::GuildNews,
            ChannelType::GuildForum,
            ChannelType::GuildMedia,
        ] {
            assert_eq!(channel_text(kind, "room"), "#room", "{kind:?}");
        }
        for kind in [
            ChannelType::GuildCategory,
            ChannelType::GuildVoice,
            ChannelType::GuildStageVoice,
            ChannelType::NewsThread,
            ChannelType::PublicThread,
            ChannelType::PrivateThread,
        ] {
            assert_eq!(channel_text(kind, "room"), "#\"room\"", "{kind:?}");
        }
        assert_eq!(
            channel_text(ChannelType::PublicThread, "say \"hi\" \\o/"),
            "#\"say \\\"hi\\\" \\\\o/\""
        );
        assert_eq!(channel_text(ChannelType::GroupDm, "Weekend"), "Weekend");
    }

    #[test]
    fn a_dm_mention_is_its_name_after_an_at() {
        assert_eq!(channel_text(ChannelType::Dm, "Mira"), "@Mira");
    }

    #[test]
    fn a_notification_line_has_its_ids_and_the_title_without_isolates_on_one_line() {
        assert_eq!(
            notification_line(
                1,
                2,
                "\u{2068}Mira\u{2069} (\u{2068}#general\u{2069})",
                "a\nb\u{1b}"
            ),
            "+ 1/2  Mira (#general): a\\nb\\u{1b}"
        );
        assert_eq!(notification_line(1, 2, "Mira", ""), "+ 1/2  Mira (no body)");
    }

    #[derive(Clone, Default)]
    struct Output {
        bytes: Arc<std::sync::Mutex<Vec<u8>>>,
        written: Arc<Notify>,
    }

    impl Output {
        fn text(&self) -> String {
            String::from_utf8(self.bytes.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes.lock().unwrap().extend_from_slice(bytes);
            self.written.notify_one();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn message(id: u64, channel: u64, content: &str) -> Value {
        let mut message: Value = serde_json::from_str(include_str!(
            "../../akari-core/tests/fixtures/message_create.json"
        ))
        .unwrap();
        message["id"] = id.to_string().into();
        message["channel_id"] = channel.to_string().into();
        message["content"] = content.into();
        if channel == GROUP {
            let fields = message.as_object_mut().unwrap();
            fields.remove("guild_id");
            fields.remove("member");
        }
        json!({"op": 0, "t": "MESSAGE_CREATE", "d": message})
    }

    // A gateway that answers one login with the READY fixture, where #general's timed mute has
    // ended and its level is the guild's (mentions), then sends `then` once the gate opens.
    async fn sending(then: Vec<Value>) -> (DiscordClient, Arc<Notify>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let gate = Arc::new(Notify::new());
        let opened = gate.clone();
        tokio::spawn(async move {
            let mut ws = gateway::accept(&listener).await;
            assert_eq!(gateway::handshake(&mut ws).await["op"], 2);
            let mut ready: Value =
                serde_json::from_str(include_str!("../../akari-core/tests/fixtures/ready.json"))
                    .unwrap();
            let general =
                &mut ready["d"]["user_guild_settings"]["entries"][0]["channel_overrides"][1];
            general["message_notifications"] = 3.into();
            let mut hidden = ready["d"]["guilds"][0]["channels"][1].clone();
            hidden["id"] = HIDDEN.to_string().into();
            hidden["name"] = "hidden".into();
            hidden["flags"] = (1 << 17).into();
            let channels = ready["d"]["guilds"][0]["channels"].as_array_mut().unwrap();
            channels.push(hidden);
            gateway::send(&mut ws, ready).await;
            if !then.is_empty() {
                opened.notified().await;
            }
            for (sequence, mut frame) in then.into_iter().enumerate() {
                frame["s"] = (sequence + 2).into();
                gateway::send(&mut ws, frame).await;
            }
            while let Some(Ok(_)) = ws.next().await {}
        });
        let client = crate::tests::client(
            "http://127.0.0.1:9",
            Some(format!("ws://{address}/")),
            Arc::new(OneAccount),
        );
        (client, gate)
    }

    async fn printed_line(output: &Output, text: &str) {
        while !output.text().contains(text) {
            output.written.notified().await;
        }
    }

    // What `notifications` prints until `last` shows, when it stops as on Ctrl+C; the gateway
    // sends its messages once the command's first lines are out.
    async fn printed(
        (client, gate): (DiscordClient, Arc<Notify>),
        args: NotificationsArgs,
        last: &str,
    ) -> Vec<String> {
        let Ok(session) = open(
            &client,
            &Arc::new(OneAccount),
            &args,
            std::future::pending(),
        )
        .await
        else {
            panic!("the session didn't open");
        };
        let output = Output::default();
        let mut writer = output.clone();
        let shown = async {
            printed_line(&output, "-- notifications").await;
            gate.notify_one();
            printed_line(&output, last).await;
        };

        let code = timeout(
            Duration::from_secs(5),
            watch(&session, shown, &mut writer, &mut io::sink()),
        )
        .await;

        session.account.close();
        assert!(code.is_ok(), "{last:?} never showed in:\n{}", output.text());
        assert_eq!(code.ok(), Some(ExitCode::SUCCESS));
        output.text().lines().map(str::to_owned).collect()
    }

    #[tokio::test]
    async fn the_open_channel_stays_quiet_while_the_window_has_focus() {
        let gateway = sending(vec![
            message(FIRST, GENERAL, "hey <@100000000000000001>"),
            message(SECOND, GROUP, "hi everyone"),
        ])
        .await;
        let args = NotificationsArgs {
            focused: true,
            open: vec![GENERAL],
        };

        let lines = printed(gateway, args, "+ ").await;

        let notified: Vec<&String> = lines.iter().filter(|line| line.starts_with('+')).collect();
        assert_eq!(
            notified,
            [&format!(
                "+ {GROUP}/{SECOND}  Mira (Weekend plans): hi everyone"
            )]
        );
    }

    #[tokio::test]
    async fn a_window_in_the_background_lets_the_open_channel_notify() {
        let content = "hey <@100000000000000001> and <@100000000000000002>, \
            <@&500000000000000002> in <#300000000000000003> ||now|| <#300000000000000005> \
            <#300000000000000010>";
        let gateway = sending(vec![message(FIRST, GENERAL, content)]).await;
        let args = NotificationsArgs {
            focused: false,
            open: vec![GENERAL],
        };

        let lines = printed(gateway, args, "dock: 3").await;

        assert_eq!(
            lines,
            [
                "status: online, quiet mode: off",
                "dock: 2",
                "-- notifications, Ctrl+C to stop --",
                &format!(
                    "+ {GENERAL}/{FIRST}  Mira (#general, Text Channels): hey @Akari Tester \
                     and @Mira, @Moderators in #\"Voice\" <spoiler> No Access @Mira"
                ),
                "dock: 3",
            ]
        );
    }

    #[tokio::test]
    async fn each_event_the_command_follows_has_its_line() {
        let (client, _) = sending(Vec::new()).await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("the session didn't open");
        };
        let store = session.account.store();
        let lines = |event: StoreEvent| event_lines(store, &event);

        assert_eq!(
            lines(StoreEvent::Ready),
            ["status: online, quiet mode: off"]
        );
        assert_eq!(
            lines(StoreEvent::NotificationsCleared {
                channel_id: Snowflake::new(GROUP)
            }),
            [format!("- {GROUP} cleared")]
        );
        assert_eq!(lines(StoreEvent::AppBadgeChanged), ["dock: 2"]);
        assert_eq!(
            lines(StoreEvent::Connection(ConnectionState::Connecting)),
            ["(reconnecting)"]
        );
        assert_eq!(
            lines(StoreEvent::Connection(ConnectionState::Online)),
            ["(connected)"]
        );
        let gone = StoreEvent::NotificationAdded {
            channel_id: Snowflake::new(GROUP),
            message_id: Snowflake::new(SECOND),
        };
        assert!(
            lines(gone).is_empty(),
            "a cleared notification prints nothing"
        );
        assert!(lines(StoreEvent::ServerListChanged).is_empty());
        session.close(None).await;
    }

    #[tokio::test]
    async fn a_closed_connection_ends_the_watch_and_says_so() {
        let (client, _) = sending(Vec::new()).await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("the session didn't open");
        };
        let mut output = Output::default();
        let mut errors = Output::default();
        session.account.close();

        let closed = watch(&session, std::future::pending(), &mut output, &mut errors).await;
        let said = errors.text();
        let ended = watch(&session, std::future::pending(), &mut output, &mut errors).await;

        assert_eq!(closed, ExitCode::FAILURE);
        assert_eq!(said, "The connection closed.\n");
        assert_eq!(ended, ExitCode::SUCCESS);
        assert_eq!(errors.text(), said, "an ended subscription says nothing");
    }

    #[tokio::test]
    async fn ctrl_c_ends_the_command_before_the_session_opens() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        // Takes every connection and never answers.
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                held.push(stream);
            }
        });
        let client = crate::tests::client(
            "http://127.0.0.1:9",
            Some(format!("ws://{address}/")),
            Arc::new(OneAccount),
        );
        let args = NotificationsArgs {
            focused: false,
            open: Vec::new(),
        };
        let ctrl_c = sleep(Duration::from_millis(50));

        let opened = timeout(
            Duration::from_secs(5),
            open(&client, &Arc::new(OneAccount), &args, ctrl_c),
        )
        .await;

        match opened {
            Ok(Err(code)) => assert_eq!(code, ExitCode::SUCCESS),
            Ok(Ok(_)) => panic!("a session opened"),
            Err(_) => panic!("Ctrl+C didn't end the wait for the session"),
        }
    }

    // Output that fails after `lines` lines: a reader that went, as `| head` does, or a full
    // disk.
    struct Failing {
        lines: usize,
        error: io::ErrorKind,
    }

    impl io::Write for Failing {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.lines == 0 {
                return Err(self.error.into());
            }
            let ends = bytes.iter().filter(|&&byte| byte == b'\n').count();
            self.lines = self.lines.saturating_sub(ends);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    // How the watch ends when its output fails with `error` after `lines` lines, and what it
    // says.
    async fn failing_after(lines: usize, error: io::ErrorKind) -> (Option<ExitCode>, String) {
        let (client, gate) = sending(vec![message(FIRST, GROUP, "hi")]).await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("the session didn't open");
        };
        gate.notify_one();
        let mut errors = Output::default();

        let ended = timeout(
            Duration::from_secs(5),
            watch(
                &session,
                std::future::pending(),
                &mut Failing { lines, error },
                &mut errors,
            ),
        )
        .await;

        session.account.close();
        (ended.ok(), errors.text())
    }

    #[tokio::test]
    async fn a_closed_pipe_ends_the_watch() {
        for lines in [0, 3] {
            let (ended, said) = failing_after(lines, io::ErrorKind::BrokenPipe).await;

            assert_eq!(ended, Some(ExitCode::SUCCESS), "after {lines} lines");
            assert_eq!(said, "", "after {lines} lines");
        }
    }

    #[tokio::test]
    async fn a_failed_write_ends_the_watch_and_says_why() {
        for lines in [0, 3] {
            let (ended, said) = failing_after(lines, io::ErrorKind::StorageFull).await;

            assert_eq!(ended, Some(ExitCode::FAILURE), "after {lines} lines");
            assert!(
                said.starts_with("Couldn't write the notifications: "),
                "after {lines} lines: {said:?}"
            );
        }
    }

    // A gateway that ends the session with Discord's "authentication failed", after READY or
    // before it.
    async fn refusing(after_ready: bool) -> DiscordClient {
        use tokio_tungstenite::tungstenite::protocol::CloseFrame;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut ws = gateway::accept(&listener).await;
            gateway::handshake(&mut ws).await;
            if after_ready {
                let ready: Value = serde_json::from_str(include_str!(
                    "../../akari-core/tests/fixtures/ready.json"
                ))
                .unwrap();
                gateway::send(&mut ws, ready).await;
            }
            let refused = CloseFrame {
                code: 4004.into(),
                reason: "Authentication failed.".into(),
            };
            let _ = ws.close(Some(refused)).await;
            while let Some(Ok(_)) = ws.next().await {}
        });
        crate::tests::client(
            "http://127.0.0.1:9",
            Some(format!("ws://{address}/")),
            Arc::new(OneAccount),
        )
    }

    #[tokio::test]
    async fn the_command_fails_when_discord_ends_the_session() {
        for after_ready in [true, false] {
            let client = refusing(after_ready).await;
            let args = NotificationsArgs {
                focused: false,
                open: Vec::new(),
            };

            let code = run(&client, &Arc::new(OneAccount), args).await;

            assert_eq!(code, ExitCode::FAILURE, "after READY: {after_ready}");
        }
    }
}
