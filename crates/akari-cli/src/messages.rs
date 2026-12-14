use std::collections::HashSet;
use std::fmt;
use std::process::ExitCode;
use std::sync::Arc;

use akari_core::model::{ChannelId, ChannelType, GuildId, MessageId, Permissions, Snowflake};
use akari_core::state::{
    Channel, ConnectionState, Delivery, Message, Reaction, ReplyTarget, Store, StoreEvent,
    display_order,
};
use akari_core::{DiscordClient, MessageLoad, ReplyTo, RequestError};
use clap::Subcommand;
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::keychain::Accounts;
use crate::reactions;
use crate::session::{self, Session, closed_message};
use crate::{printable, report};

const TAIL_BACKLOG: u8 = 20;
const TARGET_START: usize = 60;

/// Commands that need a session.
#[derive(Subcommand)]
pub enum SessionCommand {
    /// List the guilds you're in.
    Guilds,
    /// List a guild's channels you can see, in Discord's order.
    Channels { guild_id: u64 },
    /// Print a channel's latest messages, oldest first, each with what it replies to and its
    /// reactions (`*` marks yours).
    Read {
        channel_id: u64,
        /// How many messages, 1 to 100.
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u8).range(1..=100))]
        limit: u8,
    },
    /// Send a message, as a reply with `--reply`.
    Send {
        // Checks that Discord ignores a repeated nonce, which retrying after a 502 relies on.
        #[arg(long, hide = true, conflicts_with = "reply")]
        repeat_nonce: bool,
        /// Answer this message of the channel; its author is pinged.
        #[arg(long, value_name = "MESSAGE_ID")]
        reply: Option<u64>,
        /// With `--reply`: don't ping the author.
        #[arg(long, requires = "reply")]
        no_mention: bool,
        channel_id: u64,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Edit your message: the text it says from now on.
    Edit {
        channel_id: u64,
        message_id: u64,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Delete a message: yours, or anyone's with Manage Messages.
    Delete { channel_id: u64, message_id: u64 },
    /// React to a message. The emoji is the Unicode emoji itself or a custom one as `name:id`.
    React {
        channel_id: u64,
        message_id: u64,
        emoji: String,
    },
    /// Take your reaction back.
    Unreact {
        channel_id: u64,
        message_id: u64,
        emoji: String,
    },
    /// List the users who reacted to a message with an emoji.
    Reactors {
        channel_id: u64,
        message_id: u64,
        emoji: String,
        /// The super reactions' users.
        #[arg(long)]
        burst: bool,
        /// Go on after this user (the last one of the page before).
        #[arg(long, value_name = "USER_ID")]
        after: Option<u64>,
        /// How many users, 1 to 100.
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u8).range(1..=100))]
        limit: u8,
    },
    /// List a channel's pinned messages, the newest pin first, each after when it was pinned.
    Pins { channel_id: u64 },
    /// Pin a message.
    Pin { channel_id: u64, message_id: u64 },
    /// Unpin a message.
    Unpin { channel_id: u64, message_id: u64 },
    /// What the emoji picker lists for reacting in a channel: the quick reactions, Frequently
    /// Used and each server's emoji with whether you may use them there. With a query, what its
    /// search finds.
    Emoji {
        channel_id: u64,
        /// Search for this name.
        query: Option<String>,
        /// Leave out Unicode emoji newer than this version, as an app does for its font.
        #[arg(long, value_name = "VERSION", value_parser = crate::emoji::parse_version)]
        newest: Option<akari_core::emoji::EmojiVersion>,
        /// How many search results, 1 to 500.
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=500))]
        limit: u16,
    },
    /// Your recent mentions, as the inbox lists them.
    Mentions {
        #[command(subcommand)]
        command: crate::mentions::MentionsCommand,
    },
    /// Print a channel's latest messages, then new, edited and deleted ones, reaction changes
    /// and changes to messages that replies answer, until Ctrl+C.
    Tail {
        // Sends op 37 without member lists, to test whether very large guilds need them.
        #[arg(long, hide = true)]
        flags_only: bool,
        channel_id: u64,
    },
}

pub async fn run<S: Accounts>(
    client: &DiscordClient,
    store: &Arc<S>,
    command: SessionCommand,
) -> ExitCode {
    let flags_only = matches!(
        command,
        SessionCommand::Tail {
            flags_only: true,
            ..
        }
    );
    let session = match session::open(client, store, flags_only).await {
        Ok(session) => session,
        Err(code) => return code,
    };
    let mut interrupts = None;
    let code = match command {
        SessionCommand::Guilds => guilds(&session),
        SessionCommand::Channels { guild_id } => channels(&session, Snowflake::new(guild_id)),
        SessionCommand::Read { channel_id, limit } => {
            read(&session, Snowflake::new(channel_id), limit).await
        }
        SessionCommand::Send {
            repeat_nonce,
            reply,
            no_mention,
            channel_id,
            text,
        } => {
            let channel = Snowflake::new(channel_id);
            if repeat_nonce {
                send_twice(&session, channel, text.join(" ")).await
            } else {
                let reply = reply_to(reply, no_mention);
                send(&session, channel, text.join(" "), reply).await
            }
        }
        SessionCommand::Edit {
            channel_id,
            message_id,
            text,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            crate::edits::edit(&session.account, channel, message, &text.join(" ")).await
        }
        SessionCommand::Delete {
            channel_id,
            message_id,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            crate::edits::delete(&session.account, channel, message).await
        }
        SessionCommand::React {
            channel_id,
            message_id,
            emoji,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            reactions::toggle(&session.account, channel, message, &emoji, true).await
        }
        SessionCommand::Unreact {
            channel_id,
            message_id,
            emoji,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            reactions::toggle(&session.account, channel, message, &emoji, false).await
        }
        SessionCommand::Reactors {
            channel_id,
            message_id,
            emoji,
            burst,
            after,
            limit,
        } => {
            let args = reactions::ReactorsArgs {
                emoji,
                burst,
                after,
                limit,
            };
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            reactions::reactors(&session.account, channel, message, args).await
        }
        SessionCommand::Pins { channel_id } => {
            crate::pins::list(&session.account, Snowflake::new(channel_id)).await
        }
        SessionCommand::Pin {
            channel_id,
            message_id,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            crate::pins::change(&session.account, channel, message, true).await
        }
        SessionCommand::Unpin {
            channel_id,
            message_id,
        } => {
            let (channel, message) = (Snowflake::new(channel_id), Snowflake::new(message_id));
            crate::pins::change(&session.account, channel, message, false).await
        }
        SessionCommand::Emoji {
            channel_id,
            query,
            newest,
            limit,
        } => {
            let args = crate::emoji::EmojiArgs {
                query,
                newest,
                limit: usize::from(limit),
            };
            crate::emoji::run(&session, Snowflake::new(channel_id), &args)
        }
        SessionCommand::Mentions { command } => {
            crate::mentions::run(&session.account, command).await
        }
        SessionCommand::Tail {
            flags_only,
            channel_id,
        } => match signal(SignalKind::interrupt()) {
            Ok(stream) => {
                let interrupts = interrupts.insert(stream);
                tail(&session, Snowflake::new(channel_id), flags_only, interrupts).await
            }
            Err(err) => {
                eprintln!("Couldn't watch for Ctrl+C: {err}");
                ExitCode::FAILURE
            }
        },
    };
    session.close(interrupts.as_mut()).await;
    code
}

fn guilds(session: &Session) -> ExitCode {
    let store = session.account.store();
    let mut guilds = store.guilds();
    guilds.sort_by_cached_key(|guild| guild.name.to_lowercase());
    for guild in guilds {
        println!("{}  {}", printable(&guild.name), guild.id.get());
    }
    for id in store.unavailable_guilds() {
        println!("(unavailable)  {}", id.get());
    }
    ExitCode::SUCCESS
}

fn channels(session: &Session, guild: GuildId) -> ExitCode {
    let store = session.account.store();
    if store.guild(guild).is_none() {
        eprintln!("You're in no available guild with that ID; `akari-cli guilds` lists them.");
        return ExitCode::FAILURE;
    }
    let visible = |channel: &Channel| {
        store
            .permissions(channel.id)
            .is_some_and(|permissions| permissions.contains(Permissions::VIEW_CHANNEL))
    };
    let ordered = display_order(&store.guild_channels(guild));
    let mut category = None;
    for (index, channel) in ordered.iter().enumerate() {
        let kind = kind(channel);
        if kind == ChannelKind::Category {
            category = Some(channel.id);
            let has_visible = ordered[index + 1..]
                .iter()
                .take_while(|next| next.kind != ChannelType::GuildCategory)
                .any(|next| visible(next));
            if !has_visible {
                continue;
            }
        } else if !visible(channel) {
            continue;
        }
        let nested = kind != ChannelKind::Category && channel.parent_id == category;
        let name = channel.name.as_deref().unwrap_or("");
        println!("{}", channel_line(kind, name, channel.id.get(), nested));
    }
    ExitCode::SUCCESS
}

async fn read(session: &Session, channel: ChannelId, limit: u8) -> ExitCode {
    let account = &session.account;
    if let Err(err) = account
        .load_messages(channel, MessageLoad::Latest { limit })
        .await
    {
        eprintln!("Couldn't load the messages: {}", report(&err));
        return ExitCode::FAILURE;
    }
    let store = account.store();
    let messages = store
        .messages(channel)
        .map(|window| window.messages)
        .unwrap_or_default();
    if messages.is_empty() {
        println!("(no messages)");
    }
    for message in messages {
        println!("{}", line(store, &message));
    }
    ExitCode::SUCCESS
}

fn reply_to(message: Option<u64>, no_mention: bool) -> Option<ReplyTo> {
    message.map(|message| ReplyTo {
        message: Snowflake::new(message),
        mention: !no_mention,
    })
}

fn send_error(err: &RequestError, reply: bool) -> String {
    match err {
        RequestError::InvalidRequest if reply => "Couldn't send: Akari refused the reply: the \
            message isn't in this channel, or may not be answered (a system line, or missing \
            Send Messages or Read Message History)."
            .to_owned(),
        err => format!("Couldn't send: {}", report(err)),
    }
}

async fn send(
    session: &Session,
    channel: ChannelId,
    text: String,
    reply: Option<ReplyTo>,
) -> ExitCode {
    let account = &session.account;
    if let Some(reply) = reply {
        // The core answers only a message it holds.
        let around = MessageLoad::Around {
            id: reply.message,
            limit: 1,
        };
        if let Err(err) = account.load_messages(channel, around).await {
            eprintln!("Couldn't load the message to answer: {}", report(&err));
            return ExitCode::FAILURE;
        }
    }
    println!("Sending…");
    match account.send_message(channel, text, reply).await {
        Ok(id) => {
            println!("Sent: {}", id.get());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", send_error(&err, reply.is_some()));
            ExitCode::FAILURE
        }
    }
}

async fn send_twice(session: &Session, channel: ChannelId, text: String) -> ExitCode {
    println!("Sending, then sending again with the same nonce…");
    match session.account.send_message_twice(channel, text).await {
        Ok((first, repeat)) => {
            println!("Sent: {}", first.get());
            println!("{}", repeat_line(first, &repeat));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Couldn't send: {}", report(&err));
            ExitCode::FAILURE
        }
    }
}

fn repeat_line(first: MessageId, repeat: &Result<MessageId, RequestError>) -> String {
    match repeat {
        Ok(id) if *id == first => format!(
            "The repeat got {} back, the same message: Discord ignored the repeated nonce.",
            id.get()
        ),
        Ok(id) => format!(
            "The repeat got {} back, a second message: Discord did NOT ignore the repeated nonce.",
            id.get()
        ),
        Err(err) => format!("The repeat failed: {}", report(err)),
    }
}

async fn tail(
    session: &Session,
    channel: ChannelId,
    flags_only: bool,
    interrupts: &mut Signal,
) -> ExitCode {
    let account = &session.account;
    let store = account.store();
    let known = store.channel(channel);
    let guild = known
        .as_ref()
        .and_then(|channel| channel.guild_id)
        .and_then(|guild| store.guild(guild));
    let note = guild_note(
        known.is_some(),
        guild.as_ref().is_some_and(|guild| guild.large),
        guild.as_ref().and_then(|guild| guild.member_count),
        flags_only,
    );
    if let Some(note) = note {
        eprintln!("{note}");
    }
    let mut shown = HashSet::new();
    if let Err(code) = jump_to_present(session, channel, &mut shown, Change::Loaded).await {
        return code;
    }
    println!("-- live, Ctrl+C to stop --");
    loop {
        let event = tokio::select! {
            _ = interrupts.recv() => return ExitCode::SUCCESS,
            event = session.events.next() => event,
        };
        let Some(event) = event else {
            return ExitCode::SUCCESS;
        };
        match event {
            StoreEvent::MessageInserted(message) | StoreEvent::MessageReplaced { message, .. }
                if message.channel_id == channel =>
            {
                if shown.insert(message.id) {
                    println!("{}", marked(Change::New, &line(store, &message)));
                }
            }
            StoreEvent::MessageUpdated(message) if message.channel_id == channel => {
                println!("{}", marked(Change::Edited, &line(store, &message)));
            }
            StoreEvent::MessageReactionsChanged {
                channel_id,
                message_id,
            } if channel_id == channel => {
                let reactions = store.reactions(channel, message_id);
                println!(
                    "{}",
                    reactions_changed_line(message_id.get(), &marks(&reactions))
                );
            }
            StoreEvent::ReplyTargetChanged {
                channel_id,
                target_id,
            } if channel_id == channel => {
                println!("{}", target_change(store, channel, target_id));
            }
            StoreEvent::MessageDeleted {
                channel_id,
                message_id,
            } if channel_id == channel => {
                println!("{}", marked(Change::Deleted, &message_id.get().to_string()));
            }
            StoreEvent::MessagesLoaded {
                channel_id,
                first,
                last,
            } if channel_id == channel => {
                let messages = store
                    .messages(channel)
                    .map(|window| window.messages)
                    .unwrap_or_default();
                for message in messages
                    .iter()
                    .filter(|message| (first..=last).contains(&message.id))
                {
                    if shown.insert(message.id) {
                        println!("{}", marked(Change::New, &line(store, message)));
                    }
                }
            }
            StoreEvent::MessagesStale { channel_id } if channel_id == channel => {
                let detached = store
                    .messages(channel)
                    .is_some_and(|window| window.stale && !window.latest);
                if detached {
                    println!("(missed too much while away, showing the latest messages)");
                    if let Err(code) =
                        jump_to_present(session, channel, &mut shown, Change::New).await
                    {
                        return code;
                    }
                } else {
                    println!("(new session, catching up)");
                }
            }
            StoreEvent::MessagesRefreshed { channel_id } if channel_id == channel => {
                println!("(caught up)");
            }
            StoreEvent::Connection(ConnectionState::Connecting) => println!("(reconnecting)"),
            StoreEvent::Connection(ConnectionState::Online) => println!("(connected)"),
            StoreEvent::Connection(ConnectionState::Closed { error }) => {
                eprintln!("{}", closed_message(error.as_deref()));
                return ExitCode::FAILURE;
            }
            _ => {}
        }
    }
}

async fn jump_to_present(
    session: &Session,
    channel: ChannelId,
    shown: &mut HashSet<MessageId>,
    change: Change,
) -> Result<(), ExitCode> {
    let load = MessageLoad::Latest {
        limit: TAIL_BACKLOG,
    };
    if let Err(err) = session.account.load_messages(channel, load).await {
        eprintln!("Couldn't load the messages: {}", report(&err));
        return Err(ExitCode::FAILURE);
    }
    let store = session.account.store();
    let messages = store
        .messages(channel)
        .map(|window| window.messages)
        .unwrap_or_default();
    for message in messages {
        if shown.insert(message.id) {
            println!("{}", marked(change, &line(store, &message)));
        }
    }
    Ok(())
}

fn guild_note(
    known: bool,
    large: bool,
    member_count: Option<u32>,
    flags_only: bool,
) -> Option<String> {
    if !known {
        return Some(
            "(this channel isn't in Akari's state, so its guild can't be subscribed: \
             live messages may not arrive)"
                .to_owned(),
        );
    }
    if !large {
        return None;
    }
    let size = member_count.map_or_else(String::new, |count| format!(", {count} members"));
    let subscription = if flags_only {
        "op 37 sends the guild flags only, no member list"
    } else {
        "Akari subscribes this channel's member list"
    };
    Some(format!("(a large server{size}: {subscription})"))
}

pub(crate) fn line(store: &Store, message: &Message) -> String {
    let text = MessageLine {
        time: utc_minute(message.timestamp.unix_millis()),
        author: message.author.display_name(),
        content: &message.content,
        edited: message.edited_timestamp.is_some(),
        attachments: message.attachments.len(),
        embeds: message.embeds.len(),
    };
    let line = match message.delivery {
        Delivery::Pending => format!("{text} (sending)"),
        Delivery::Failed => format!("{text} (failed)"),
        _ => text.to_string(),
    };
    let target = message
        .replied_to()
        .map(|(channel, target)| store.reply_target(channel, target));
    let target = target
        .as_ref()
        .map(|target| shown_target(target, Some(message)));
    with_extras(line, target.as_ref(), &marks(message.reactions()))
}

fn with_extras(
    mut line: String,
    target: Option<&Target<'_>>,
    reactions: &[ReactionMark],
) -> String {
    if let Some(target) = target {
        line.push('\n');
        line.push_str(&target_line(target));
    }
    if !reactions.is_empty() {
        line.push_str("\n    reactions: ");
        line.push_str(&reactions_text(reactions));
    }
    line
}

struct ReactionMark {
    emoji: String,
    count: u32,
    burst: u32,
    mine: bool,
}

fn marks(reactions: &[Reaction]) -> Vec<ReactionMark> {
    reactions
        .iter()
        .map(|reaction| ReactionMark {
            emoji: emoji_text(
                reaction.emoji.id.map(Snowflake::get),
                reaction.emoji.name.as_deref(),
            ),
            count: reaction.normal.saturating_add(reaction.burst),
            burst: reaction.burst,
            mine: reaction.me || reaction.me_burst,
        })
        .collect()
}

fn emoji_text(id: Option<u64>, name: Option<&str>) -> String {
    match (id, name) {
        (Some(_), Some(name)) => format!(":{}:", printable(name)),
        (Some(id), None) => format!(":{id}:"),
        (None, name) => printable(name.unwrap_or("?")).into_owned(),
    }
}

fn reactions_text(reactions: &[ReactionMark]) -> String {
    if reactions.is_empty() {
        return "none".to_owned();
    }
    let shown: Vec<String> = reactions
        .iter()
        .map(|reaction| {
            let mine = if reaction.mine { "*" } else { "" };
            let burst = match reaction.burst {
                0 => String::new(),
                burst => format!(" ({burst} super)"),
            };
            format!("{} {}{mine}{burst}", reaction.emoji, reaction.count)
        })
        .collect();
    shown.join("  ")
}

fn reactions_changed_line(message: u64, reactions: &[ReactionMark]) -> String {
    format!("* {message} reactions: {}", reactions_text(reactions))
}

enum Target<'a> {
    Loaded {
        author: &'a str,
        content: &'a str,
        pinged: bool,
        attachments: bool,
        sticker: bool,
        embeds: bool,
    },
    Deleted,
    NotLoaded,
}

fn shown_target<'a>(target: &'a ReplyTarget, reply: Option<&Message>) -> Target<'a> {
    match target {
        ReplyTarget::Loaded(preview) => Target::Loaded {
            author: preview.author.display_name(),
            content: &preview.content,
            pinged: reply.is_some_and(|reply| reply.mentions_user(preview.author.id)),
            attachments: preview.has_attachments,
            sticker: preview.has_sticker,
            embeds: preview.has_embeds,
        },
        ReplyTarget::Deleted => Target::Deleted,
        ReplyTarget::NotLoaded => Target::NotLoaded,
    }
}

fn target_text(target: &Target<'_>) -> String {
    let Target::Loaded {
        author,
        content,
        attachments,
        sticker,
        embeds,
        ..
    } = target
    else {
        return String::new();
    };
    let start: String = content
        .chars()
        .take(TARGET_START)
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    let more = if content.chars().nth(TARGET_START).is_some() {
        "…"
    } else {
        ""
    };
    let start = match (start.is_empty(), attachments, sticker, embeds) {
        (false, ..) => printable(&start).into_owned(),
        (true, true, ..) => "[attachment]".to_owned(),
        (true, false, true, _) => "[sticker]".to_owned(),
        (true, false, false, true) => "[embed]".to_owned(),
        (true, false, false, false) => "[no text]".to_owned(),
    };
    format!("{}: {start}{more}", printable(author))
}

fn target_line(target: &Target<'_>) -> String {
    match target {
        Target::Loaded { pinged, .. } => {
            let at = if *pinged { "@" } else { "" };
            format!("    ↳ replying to {at}{}", target_text(target))
        }
        Target::Deleted => "    ↳ replying to a deleted message".to_owned(),
        Target::NotLoaded => "    ↳ replying to a message that is not loaded".to_owned(),
    }
}

fn target_change(store: &Store, channel: ChannelId, target: MessageId) -> String {
    let now = store.reply_target(channel, target);
    target_changed_line(target.get(), &shown_target(&now, None))
}

fn target_changed_line(id: u64, target: &Target<'_>) -> String {
    let now = match target {
        Target::Loaded { .. } => target_text(target),
        Target::Deleted => "deleted".to_owned(),
        Target::NotLoaded => "not loaded".to_owned(),
    };
    format!("* {id} answered by a reply here: {now}")
}

struct MessageLine<'a> {
    time: String,
    author: &'a str,
    content: &'a str,
    edited: bool,
    attachments: usize,
    embeds: usize,
}

impl fmt::Display for MessageLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}  {}: {}",
            self.time,
            printable(self.author),
            printable(self.content)
        )?;
        if self.edited {
            f.write_str(" (edited)")?;
        }
        for (count, noun) in [(self.attachments, "attachment"), (self.embeds, "embed")] {
            match count {
                0 => {}
                1 => write!(f, " [1 {noun}]")?,
                count => write!(f, " [{count} {noun}s]")?,
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Loaded,
    New,
    Edited,
    Deleted,
}

fn marked(change: Change, line: &str) -> String {
    let mark = match change {
        Change::Loaded => return line.to_owned(),
        Change::New => '+',
        Change::Edited => '~',
        Change::Deleted => '-',
    };
    format!("{mark} {line}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChannelKind {
    Category,
    Text,
    Voice,
}

fn kind(channel: &Channel) -> ChannelKind {
    match channel.kind {
        ChannelType::GuildCategory => ChannelKind::Category,
        ChannelType::GuildVoice | ChannelType::GuildStageVoice => ChannelKind::Voice,
        _ => ChannelKind::Text,
    }
}

fn channel_line(kind: ChannelKind, name: &str, id: u64, nested: bool) -> String {
    let indent = if nested { "  " } else { "" };
    let name = printable(name);
    match kind {
        ChannelKind::Category => format!("{}  {id}", name.to_uppercase()),
        ChannelKind::Text => format!("{indent}#{name}  {id}"),
        ChannelKind::Voice => format!("{indent}(voice) {name}  {id}"),
    }
}

// Howard Hinnant's days-to-civil-date algorithm, so the CLI needs no date crate.
pub(crate) fn utc_minute(unix_millis: i64) -> String {
    let seconds = unix_millis.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let minute = seconds.rem_euclid(86_400) / 60;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minute / 60,
        minute % 60
    )
}

#[cfg(test)]
mod tests {
    use akari_core::emoji::EmojiVersion;
    use akari_core::model::UserId;
    use akari_core::{Account, Token};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicU64, Ordering};

    use wiremock::matchers::{method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

    use super::*;
    use crate::tests::{ME, OneAccount};

    const GENERAL: u64 = 300_000_000_000_000_002;
    // message_reply.json: the user's reply and the message of Mira's it answers.
    const REPLY: u64 = 400_000_000_000_000_002;
    const TARGET: u64 = 400_000_000_000_000_001;

    // akari-core's fake gateway helpers, shared instead of copied.
    #[allow(dead_code)]
    mod gateway {
        include!("../../akari-core/tests/support/gateway.rs");
    }

    fn reply() -> Value {
        static REPLY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        REPLY
            .get_or_init(|| {
                serde_json::from_str(include_str!(
                    "../../akari-core/tests/fixtures/message_reply.json"
                ))
                .unwrap()
            })
            .clone()
    }

    // A reply like the fixture's, to another message.
    fn reply_to(id: u64, target: u64, sent_along: Option<Value>) -> Value {
        let mut message = reply();
        message["id"] = id.to_string().into();
        message["message_reference"]["message_id"] = target.to_string().into();
        match sent_along {
            Some(target) => message["referenced_message"] = target,
            None => {
                message
                    .as_object_mut()
                    .unwrap()
                    .remove("referenced_message");
            }
        }
        message
    }

    // An account that never connects, with `page` loaded into #general from a local server, as
    // `read` loads it.
    async fn loaded(page: Vec<Value>) -> (MockServer, Account) {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path(format!("/api/v9/channels/{GENERAL}/messages")))
            .respond_with(ResponseTemplate::new(200).set_body_json(Value::Array(page)))
            .mount(&server)
            .await;
        let client = crate::tests::client(&server.uri(), None, Arc::new(OneAccount));
        let account = client
            .account(Token::new("t".to_owned()), UserId::new(1))
            .unwrap();
        account
            .load_messages(Snowflake::new(GENERAL), MessageLoad::Latest { limit: 50 })
            .await
            .unwrap();
        (server, account)
    }

    fn row(account: &Account, id: u64) -> Arc<Message> {
        let window = account.store().messages(Snowflake::new(GENERAL)).unwrap();
        window
            .messages
            .iter()
            .find(|message| message.id.get() == id)
            .cloned()
            .unwrap()
    }

    #[tokio::test]
    async fn marks_add_bursts_and_mark_a_super_reaction_as_mine() {
        let mut message = reply();
        message["reactions"] = json!([
            {"emoji": {"id": null, "name": "👍"}, "count": 3,
             "count_details": {"normal": 2, "burst": 1}, "me": false, "me_burst": true},
            {"emoji": {"id": "800000000000000001", "name": "party"}, "count": 1,
             "count_details": {"normal": 1, "burst": 0}, "me": false, "me_burst": false},
            {"emoji": {"id": null, "name": "🔥"}, "count": 2,
             "count_details": {"normal": 2, "burst": 0}, "me": true, "me_burst": false},
        ]);
        let (_server, account) = loaded(vec![message]).await;

        let marks = marks(row(&account, REPLY).reactions());

        assert_eq!(reactions_text(&marks), "👍 3* (1 super)  :party: 1  🔥 2*");
        account.close();
    }

    #[tokio::test]
    async fn reactors_are_listed_with_where_to_go_on() {
        let (server, account) = loaded(vec![reply()]).await;
        let users = json!([
            {"id": "100000000000000002", "username": "mira", "global_name": "Mira",
             "discriminator": "0", "avatar": null},
            {"id": "100000000000000003", "username": "to\u{7}m", "discriminator": "0",
             "avatar": null},
        ]);
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex("/reactions/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(users))
            .mount(&server)
            .await;
        let emoji = crate::reactions::parse_emoji("wave:7").unwrap();
        let ask = |limit| {
            account.reactors(
                Snowflake::new(GENERAL),
                Snowflake::new(REPLY),
                &emoji,
                akari_core::ReactionKind::Normal,
                None,
                limit,
            )
        };

        let full = ask(2).await.unwrap();
        let short = ask(100).await.unwrap();

        assert_eq!(
            crate::reactions::reactor_lines(&full),
            [
                "Mira (mira)  100000000000000002",
                "to\\u{7}m (to\\u{7}m)  100000000000000003",
                "(more: --after 100000000000000003)",
            ]
        );
        assert_eq!(crate::reactions::reactor_lines(&short).len(), 2);
        let asked = server.received_requests().await.unwrap();
        let last = asked.last().unwrap();
        assert_eq!(
            last.url.path(),
            format!("/api/v9/channels/{GENERAL}/messages/{REPLY}/reactions/wave:7")
        );
        assert_eq!(last.url.query(), Some("limit=100&type=0"));
        account.close();
    }

    #[tokio::test]
    async fn shown_target_maps_each_state_and_the_ping() {
        let mut sticker = reply()["referenced_message"].clone();
        sticker["id"] = "400000000000000011".into();
        sticker["content"] = "".into();
        sticker["sticker_items"] =
            json!([{"id": "700000000000000001", "name": "wave", "format_type": 1}]);
        let mut file = sticker.clone();
        file["id"] = "400000000000000012".into();
        file["sticker_items"] = json!([]);
        file["attachments"] = json!([
            {"id": "600000000000000001", "filename": "notes.txt", "size": 12,
             "url": "https://cdn.discordapp.com/attachments/1/2/notes.txt",
             "proxy_url": "https://media.discordapp.net/attachments/1/2/notes.txt"},
        ]);
        let mut silent = reply_to(400_000_000_000_000_025, TARGET, None);
        silent["mentions"] = json!([]);
        let (_server, account) = loaded(vec![
            silent,
            reply_to(400_000_000_000_000_024, 400_000_000_000_000_012, Some(file)),
            reply_to(
                400_000_000_000_000_023,
                400_000_000_000_000_011,
                Some(sticker),
            ),
            reply_to(400_000_000_000_000_022, 400_000_000_000_000_009, None),
            reply_to(
                400_000_000_000_000_021,
                400_000_000_000_000_008,
                Some(Value::Null),
            ),
            reply(),
        ])
        .await;
        let store = account.store();
        let shown = |id: u64| {
            let reply = row(&account, id);
            let (channel, target) = reply.replied_to().unwrap();
            target_line(&shown_target(
                &store.reply_target(channel, target),
                Some(&reply),
            ))
        };

        assert_eq!(
            shown(REPLY),
            "    ↳ replying to @Mira: Release notes are up"
        );
        assert_eq!(
            shown(400_000_000_000_000_025),
            "    ↳ replying to Mira: Release notes are up",
            "the reply didn't ping"
        );
        assert_eq!(
            shown(400_000_000_000_000_021),
            "    ↳ replying to a deleted message"
        );
        assert_eq!(
            shown(400_000_000_000_000_022),
            "    ↳ replying to a message that is not loaded"
        );
        assert_eq!(
            shown(400_000_000_000_000_023),
            "    ↳ replying to @Mira: [sticker]"
        );
        assert_eq!(
            shown(400_000_000_000_000_024),
            "    ↳ replying to @Mira: [attachment]"
        );
        account.close();
    }

    #[tokio::test]
    async fn a_reply_with_reactions_prints_all_three_lines() {
        let mut message = reply();
        message["reactions"] = json!([
            {"emoji": {"id": null, "name": "👍"}, "count": 1,
             "count_details": {"normal": 1, "burst": 0}, "me": false, "me_burst": false},
        ]);
        let (_server, account) = loaded(vec![message]).await;

        let printed = line(account.store(), &row(&account, REPLY));

        assert_eq!(
            printed,
            "2024-03-01 08:31  Akari Tester: Looks good! (edited)\n    \
             ↳ replying to @Mira: Release notes are up\n    \
             reactions: 👍 1"
        );
        account.close();
    }

    #[tokio::test]
    async fn tail_names_a_changed_target_by_its_own_id() {
        let (_server, account) = loaded(vec![reply()]).await;

        let printed = target_change(
            account.store(),
            Snowflake::new(GENERAL),
            Snowflake::new(TARGET),
        );

        assert_eq!(
            printed,
            format!("* {TARGET} answered by a reply here: Mira: Release notes are up")
        );
        account.close();
    }

    #[test]
    fn times_are_shown_in_utc_to_the_minute() {
        assert_eq!(utc_minute(0), "1970-01-01 00:00");
        assert_eq!(utc_minute(1_700_000_000_000), "2023-11-14 22:13");
        assert_eq!(utc_minute(951_782_400_000), "2000-02-29 00:00");
    }

    #[test]
    fn a_reply_pings_unless_told_not_to() {
        assert_eq!(super::reply_to(None, false), None);
        assert_eq!(
            super::reply_to(Some(7), false),
            Some(ReplyTo {
                message: Snowflake::new(7),
                mention: true
            })
        );
        assert_eq!(
            super::reply_to(Some(7), true),
            Some(ReplyTo {
                message: Snowflake::new(7),
                mention: false
            })
        );
    }

    // A gateway that answers one login with the READY fixture, and a client for it and `api`.
    async fn online_at(api: &str) -> DiscordClient {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut ws = gateway::accept(&listener).await;
            assert_eq!(gateway::handshake(&mut ws).await["op"], 2);
            static READY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
            let ready = READY
                .get_or_init(|| {
                    serde_json::from_str(include_str!("../../akari-core/tests/fixtures/ready.json"))
                        .unwrap()
                })
                .clone();
            gateway::send(&mut ws, ready).await;
            while let Some(Ok(_)) = futures_util::StreamExt::next(&mut ws).await {}
        });
        crate::tests::client(api, Some(format!("ws://{address}/")), Arc::new(OneAccount))
    }

    async fn online(api: &MockServer) -> DiscordClient {
        online_at(&api.uri()).await
    }

    fn answered(id: u64, kind: u8) -> Value {
        static MESSAGE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let mut message = MESSAGE
            .get_or_init(|| {
                let mut value: Value = serde_json::from_str(include_str!(
                    "../../akari-core/tests/fixtures/message_create.json"
                ))
                .unwrap();
                value.as_object_mut().unwrap().remove("nonce");
                value
            })
            .clone();
        message["id"] = id.to_string().into();
        message["type"] = kind.into();
        message
    }

    // #general's pages: the one around message 7 holds it alone, as `kind`.
    async fn pages(server: &MockServer, kind: u8) {
        let messages = format!("/api/v9/channels/{GENERAL}/messages");
        Mock::given(method("GET"))
            .and(path(messages.clone()))
            .and(query_param("around", "7"))
            .and(query_param("limit", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([answered(7, kind)])))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(messages.clone()))
            .and(query_param_is_missing("around"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([answered(7, kind)])))
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path(messages))
            .respond_with(|request: &wiremock::Request| {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let mut created = answered(50, 19);
                created["author"]["id"] = ME.to_string().into();
                created["content"] = body["content"].clone();
                created["nonce"] = body["nonce"].clone();
                created["message_reference"] = body["message_reference"].clone();
                ResponseTemplate::new(200).set_body_json(created)
            })
            .mount(server)
            .await;
    }

    fn reply_command(no_mention: bool) -> SessionCommand {
        SessionCommand::Send {
            repeat_nonce: false,
            reply: Some(7),
            no_mention,
            channel_id: GENERAL,
            text: vec!["hi".to_owned(), "there".to_owned()],
        }
    }

    fn succeeded(code: ExitCode) -> bool {
        code == ExitCode::SUCCESS
    }

    // Each request to #general's messages, in the order they arrived: its method, query and body.
    async fn requests(server: &MockServer) -> Vec<(String, String, Value)> {
        let received = server.received_requests().await.unwrap();
        received
            .iter()
            .filter(|request| request.url.path().ends_with("/messages"))
            .map(|request| {
                (
                    request.method.to_string(),
                    request.url.query().unwrap_or_default().to_owned(),
                    serde_json::from_slice(&request.body).unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn send_loads_around_the_target_then_sends_the_reply() {
        let server = MockServer::builder().start().await;
        for no_mention in [false, true] {
            server.reset().await;
            pages(&server, 0).await;
            let client = online(&server).await;

            let code = run(&client, &Arc::new(OneAccount), reply_command(no_mention)).await;

            assert!(succeeded(code));
            let requests = requests(&server).await;
            let (first, query, _) = &requests[0];
            assert_eq!(
                (first.as_str(), query.as_str()),
                ("GET", "limit=1&around=7")
            );
            let posts: Vec<&Value> = requests
                .iter()
                .skip(1)
                .filter(|(method, ..)| method == "POST")
                .map(|(.., body)| body)
                .collect();
            assert_eq!(posts.len(), 1, "{requests:?}");
            assert_eq!(posts[0]["content"], "hi there");
            assert_eq!(posts[0]["message_reference"]["message_id"], "7");
            let quiet = json!({"parse": ["users", "roles", "everyone"], "replied_user": false});
            assert_eq!(
                posts[0].get("allowed_mentions"),
                no_mention.then_some(&quiet)
            );
        }
    }

    // #general's page around the user's own message 7, and Discord taking its edit and delete.
    async fn own_seven(server: &MockServer) {
        let mut seven = answered(7, 0);
        seven["author"]["id"] = ME.to_string().into();
        Mock::given(method("GET"))
            .and(path(format!("/api/v9/channels/{GENERAL}/messages")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([seven.clone()])))
            .mount(server)
            .await;
        let at = format!("/api/v9/channels/{GENERAL}/messages/7");
        Mock::given(method("PATCH"))
            .and(path(at.clone()))
            .respond_with(move |request: &wiremock::Request| {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let mut edited = seven.clone();
                edited["content"] = body["content"].clone();
                ResponseTemplate::new(200).set_body_json(edited)
            })
            .mount(server)
            .await;
        Mock::given(method("DELETE"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(204))
            .mount(server)
            .await;
    }

    async fn methods(server: &MockServer) -> Vec<(String, Value)> {
        let received = server.received_requests().await.unwrap();
        received
            .iter()
            .filter(|request| request.url.path().contains("/messages"))
            .map(|request| {
                (
                    request.method.to_string(),
                    serde_json::from_slice(&request.body).unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn edit_loads_the_message_then_saves_the_words_joined() {
        let server = MockServer::builder().start().await;
        own_seven(&server).await;
        let client = online(&server).await;
        let edit = SessionCommand::Edit {
            channel_id: GENERAL,
            message_id: 7,
            text: vec!["new".to_owned(), "words".to_owned()],
        };

        let code = run(&client, &Arc::new(OneAccount), edit).await;

        assert!(succeeded(code));
        let requests = methods(&server).await;
        let verbs: Vec<&str> = requests.iter().map(|(verb, _)| verb.as_str()).collect();
        assert_eq!(verbs, ["GET", "PATCH"]);
        assert_eq!(requests[1].1["content"], "new words");
    }

    #[tokio::test]
    async fn delete_loads_the_message_then_deletes_it() {
        let server = MockServer::builder().start().await;
        own_seven(&server).await;
        let client = online(&server).await;
        let delete = SessionCommand::Delete {
            channel_id: GENERAL,
            message_id: 7,
        };

        let code = run(&client, &Arc::new(OneAccount), delete).await;

        assert!(succeeded(code));
        let verbs: Vec<String> = methods(&server)
            .await
            .into_iter()
            .map(|(verb, _)| verb)
            .collect();
        assert_eq!(verbs, ["GET", "DELETE"]);
    }

    #[tokio::test]
    async fn a_reply_whose_message_cant_be_loaded_sends_nothing() {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path(format!("/api/v9/channels/{GENERAL}/messages")))
            .and(query_param("around", "7"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({"message": "Missing Access", "code": 50001})),
            )
            .mount(&server)
            .await;
        pages(&server, 0).await;
        let client = online(&server).await;

        let code = run(&client, &Arc::new(OneAccount), reply_command(false)).await;

        assert!(!succeeded(code));
        let requests = requests(&server).await;
        assert_eq!(requests.len(), 1, "{requests:?}");
        assert_eq!(requests[0].0, "GET");
    }

    #[tokio::test]
    async fn a_reply_the_core_refuses_fails_without_a_request() {
        let server = MockServer::builder().start().await;
        pages(&server, 6).await;
        let client = online(&server).await;

        let code = run(&client, &Arc::new(OneAccount), reply_command(false)).await;

        assert!(!succeeded(code));
        let requests = requests(&server).await;
        assert!(
            requests.iter().all(|(method, ..)| method == "GET"),
            "{requests:?}"
        );
    }

    fn pinned(id: u64, at: &str) -> Value {
        let mut message = answered(id, 0);
        message["pinned"] = true.into();
        json!({"pinned_at": at, "message": message})
    }

    #[tokio::test]
    async fn pins_lists_every_page_of_the_channels_pins() {
        let server = MockServer::builder().start().await;
        let pins = format!("/api/v9/channels/{GENERAL}/messages/pins");
        Mock::given(method("GET"))
            .and(path(pins.clone()))
            .and(query_param_is_missing("before"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "items": [pinned(8, "2026-10-02T09:30:00+00:00")], "has_more": true,
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(pins.clone()))
            .and(query_param("before", "2026-10-02T09:30:00.000Z"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "items": [pinned(7, "2026-10-01T09:30:00+00:00")], "has_more": false,
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = online(&server).await;

        let command = SessionCommand::Pins {
            channel_id: GENERAL,
        };
        let code = run(&client, &Arc::new(OneAccount), command).await;

        assert!(succeeded(code));
    }

    #[tokio::test]
    async fn pin_and_unpin_load_the_message_then_ask_discord() {
        let server = MockServer::builder().start().await;
        for pin in [true, false] {
            server.reset().await;
            let mut message = answered(7, 0);
            message["pinned"] = (!pin).into();
            Mock::given(method("GET"))
                .and(path(format!("/api/v9/channels/{GENERAL}/messages")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([message])))
                .mount(&server)
                .await;
            Mock::given(method(if pin { "PUT" } else { "DELETE" }))
                .and(path(format!("/api/v9/channels/{GENERAL}/messages/pins/7")))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
                .await;
            let client = online(&server).await;
            let (channel_id, message_id) = (GENERAL, 7);
            let command = if pin {
                SessionCommand::Pin {
                    channel_id,
                    message_id,
                }
            } else {
                SessionCommand::Unpin {
                    channel_id,
                    message_id,
                }
            };

            let code = run(&client, &Arc::new(OneAccount), command).await;

            assert!(succeeded(code), "pin {pin}");
        }
    }

    #[tokio::test]
    async fn a_pin_discord_refuses_fails() {
        let server = MockServer::builder().start().await;
        pages(&server, 0).await;
        Mock::given(method("PUT"))
            .and(path(format!("/api/v9/channels/{GENERAL}/messages/pins/7")))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "message": "Maximum number of pins reached (250)", "code": 30003,
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = online(&server).await;

        let command = SessionCommand::Pin {
            channel_id: GENERAL,
            message_id: 7,
        };
        let code = run(&client, &Arc::new(OneAccount), command).await;

        assert!(!succeeded(code));
    }

    fn mentions_page(newest: u64, count: u64) -> ResponseTemplate {
        let page: Vec<Value> = (0..count)
            .map(|n| {
                let mut message = answered(newest - n, 0);
                message["mentions"] = json!([{"id": "100000000000000001", "username": "me"}]);
                message
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(page)
    }

    async fn mention_lines(
        server: &MockServer,
        filter: akari_core::state::MentionsFilter,
        before: Option<u64>,
    ) -> Result<Vec<String>, String> {
        let client = online(server).await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("no session");
        };
        let result =
            crate::mentions::lines(&session.account, filter, before.map(Snowflake::new)).await;
        session.account.close();
        result
    }

    fn mention_queries(requests: &[wiremock::Request]) -> Vec<String> {
        requests
            .iter()
            .filter(|request| request.url.path() == "/api/v9/users/@me/mentions")
            .map(|request| request.url.query().unwrap_or_default().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn mentions_list_asks_with_the_filter_and_prints_ids_and_counts() {
        let server = MockServer::builder().start().await;
        let mut page: Vec<Value> = [
            (9, GENERAL),
            (8, 300_000_000_000_000_020),
            (7, 300_000_000_000_000_011),
            (6, 300_000_000_000_000_010),
        ]
        .into_iter()
        .map(|(id, channel)| {
            let mut message = answered(id, 0);
            message["channel_id"] = channel.to_string().into();
            message
        })
        .collect();
        page[1]["guild_id"] = "200000000000000001".into();
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(page))
            .mount(&server)
            .await;
        let filter = akari_core::state::MentionsFilter::new(
            false,
            true,
            Some(Snowflake::new(200_000_000_000_000_001)),
        );

        let lines = mention_lines(&server, filter, None).await.unwrap();

        assert_eq!(
            lines,
            [
                format!("9  {GENERAL}  channel in 200000000000000001"),
                "8  300000000000000020  thread in 200000000000000001".to_owned(),
                "7  300000000000000011  group DM".to_owned(),
                "6  300000000000000010  DM".to_owned(),
                "4 mentions, more: no".to_owned(),
            ]
        );
        assert_eq!(
            mention_queries(&server.received_requests().await.unwrap()),
            ["limit=25&guild_id=200000000000000001&roles=true&everyone=false"]
        );
    }

    #[tokio::test]
    async fn mentions_before_walks_the_pages_up_to_it() {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .and(query_param_is_missing("before"))
            .respond_with(mentions_page(299, 25))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .and(query_param("before", "275"))
            .respond_with(mentions_page(274, 25))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .and(query_param("before", "250"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;

        let lines = mention_lines(
            &server,
            akari_core::state::MentionsFilter::default(),
            Some(270),
        )
        .await
        .unwrap();

        assert_eq!(lines.len(), 21);
        assert_eq!(
            lines[0],
            format!("269  {GENERAL}  channel in 200000000000000001")
        );
        assert_eq!(lines[20], "20 mentions, more: no");
        assert_eq!(
            mention_queries(&server.received_requests().await.unwrap()).len(),
            3
        );
    }

    #[tokio::test]
    async fn mentions_before_print_one_page_and_say_more_come() {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .and(query_param_is_missing("before"))
            .respond_with(mentions_page(299, 25))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .and(query_param("before", "275"))
            .respond_with(mentions_page(274, 24))
            .mount(&server)
            .await;

        let lines = mention_lines(
            &server,
            akari_core::state::MentionsFilter::default(),
            Some(280),
        )
        .await
        .unwrap();

        assert_eq!(lines.len(), 26);
        assert_eq!(
            lines[0],
            format!("279  {GENERAL}  channel in 200000000000000001")
        );
        assert_eq!(lines[25], "25 mentions, more: yes");
    }

    #[tokio::test]
    async fn mentions_that_fail_to_load_say_so() {
        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path("/api/v9/users/@me/mentions"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let failed =
            mention_lines(&server, akari_core::state::MentionsFilter::default(), None).await;

        assert!(
            failed
                .as_ref()
                .is_err_and(|message| message.starts_with("Couldn't load the mentions")),
            "{failed:?}"
        );
    }

    #[tokio::test]
    async fn mentions_remove_deletes_the_mention_and_says_whether_discord_took_it() {
        let server = MockServer::builder().start().await;
        for (status, took) in [(204, true), (403, false)] {
            server.reset().await;
            Mock::given(method("DELETE"))
                .and(path("/api/v9/users/@me/mentions/7"))
                .respond_with(ResponseTemplate::new(status))
                .expect(1)
                .mount(&server)
                .await;
            let client = online(&server).await;
            let command = SessionCommand::Mentions {
                command: crate::mentions::MentionsCommand::Remove { message_id: 7 },
            };

            let code = run(&client, &Arc::new(OneAccount), command).await;

            assert_eq!(succeeded(code), took, "{status}");
        }
    }

    async fn pins_answered(
        server: &MockServer,
        channel: u64,
        answer: impl Respond + 'static,
    ) -> Result<Vec<String>, String> {
        Mock::given(method("GET"))
            .and(path(format!("/api/v9/channels/{GENERAL}/messages/pins")))
            .respond_with(answer)
            .mount(server)
            .await;
        let client = online(server).await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("no session");
        };
        let result = crate::pins::lines(&session.account, Snowflake::new(channel)).await;
        session.account.close();
        result
    }

    #[tokio::test]
    async fn each_pin_is_listed_after_its_pin_time() {
        let server = MockServer::builder().start().await;
        let answer = ResponseTemplate::new(200).set_body_json(json!({
            "items": [pinned(8, "2026-10-02T09:30:00+00:00")], "has_more": false,
        }));

        let lines = pins_answered(&server, GENERAL, answer).await.unwrap();

        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with("pinned 2026-10-02 09:30  "),
            "{lines:?}"
        );
    }

    // One pin a page, as when Discord lists pins Akari can't read: `brings(page)` is the message
    // page `page` lists and whether Discord has more after it.
    fn one_a_page(brings: impl Fn(u64) -> (u64, bool) + Send + Sync + 'static) -> impl Respond {
        let asked = AtomicU64::new(0);
        move |_: &wiremock::Request| {
            let page = asked.fetch_add(1, Ordering::SeqCst);
            let (id, more) = brings(page);
            let at = format!("2026-10-02T09:{:02}:00+00:00", 59 - page.min(59));
            ResponseTemplate::new(200)
                .set_body_json(json!({"items": [pinned(id, &at)], "has_more": more}))
        }
    }

    #[tokio::test]
    async fn every_page_is_listed_while_discord_has_more() {
        let server = MockServer::builder().start().await;

        let lines = pins_answered(&server, GENERAL, one_a_page(|page| (100 + page, page < 11)))
            .await
            .unwrap();

        assert_eq!(lines.len(), 12, "{lines:?}");
    }

    async fn pages_asked(server: &MockServer) -> usize {
        let received = server.received_requests().await.unwrap();
        received
            .iter()
            .filter(|request| request.url.path().ends_with("/pins"))
            .count()
    }

    // As when the pins a page brought went while it loaded: no new row, but Discord's boundary moved.
    #[tokio::test]
    async fn a_page_that_adds_no_row_goes_on_while_discord_has_more() {
        let server = MockServer::builder().start().await;

        let lines = pins_answered(&server, GENERAL, one_a_page(|page| (100, page < 3)))
            .await
            .unwrap();

        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(pages_asked(&server).await, 4);
    }

    #[tokio::test]
    async fn a_page_that_doesnt_move_back_from_where_it_was_asked_ends_the_listing() {
        let server = MockServer::builder().start().await;
        let answer = ResponseTemplate::new(200).set_body_json(json!({
            "items": [pinned(100, "2026-10-02T09:30:00+00:00")], "has_more": true,
        }));

        let lines = pins_answered(&server, GENERAL, answer).await.unwrap();

        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(pages_asked(&server).await, 2);
    }

    #[tokio::test]
    async fn a_channel_without_pins_says_so() {
        let server = MockServer::builder().start().await;
        let answer =
            ResponseTemplate::new(200).set_body_json(json!({"items": [], "has_more": false}));

        let lines = pins_answered(&server, GENERAL, answer).await;

        assert_eq!(lines, Ok(vec!["(no pins)".to_owned()]));
    }

    #[tokio::test]
    async fn the_pins_of_a_channel_the_account_doesnt_know_arent_listed() {
        let client = online_at("http://127.0.0.1:9").await;
        let Ok(session) = session::open(&client, &Arc::new(OneAccount), false).await else {
            panic!("no session");
        };
        let lines = crate::pins::lines(&session.account, Snowflake::new(999)).await;
        session.account.close();

        assert_eq!(
            lines,
            Err("Couldn't load the pins: the channel isn't known.".to_owned())
        );
    }

    #[tokio::test]
    async fn a_pins_listing_discord_failed_says_why_and_fails() {
        let server = MockServer::builder().start().await;

        let lines = pins_answered(&server, GENERAL, ResponseTemplate::new(500)).await;
        let client = online(&server).await;
        let command = SessionCommand::Pins {
            channel_id: GENERAL,
        };
        let code = run(&client, &Arc::new(OneAccount), command).await;

        assert_eq!(
            lines,
            Err(format!(
                "Couldn't load the pins: {}",
                report(&RequestError::ServerError { status: 500 })
            ))
        );
        assert!(!succeeded(code));
    }

    // #general's message 7 with the user's own reaction with :wave:, and the reactions' routes.
    async fn reacted(server: &MockServer) {
        let mut message = answered(7, 0);
        message["reactions"] = json!([
            {"emoji": {"id": "7", "name": "wave"}, "count": 1,
             "count_details": {"normal": 1, "burst": 0}, "me": true, "me_burst": false},
        ]);
        let messages = format!("/api/v9/channels/{GENERAL}/messages");
        Mock::given(method("GET"))
            .and(path(messages.clone()))
            .and(query_param("around", "7"))
            .and(query_param("limit", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([message.clone()])))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(messages))
            .and(query_param_is_missing("around"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([message])))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex("/reactions/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(server)
            .await;
        Mock::given(wiremock::matchers::path_regex("/reactions/"))
            .respond_with(ResponseTemplate::new(204))
            .mount(server)
            .await;
    }

    // Method, path and query of each request for message 7 or the reactions, in order.
    async fn reaction_requests(server: &MockServer) -> Vec<String> {
        let received = server.received_requests().await.unwrap();
        received
            .iter()
            .filter(|request| {
                let path = request.url.path();
                path.contains("/reactions")
                    || request.url.query().is_some_and(|q| q.contains("around"))
            })
            .map(|request| {
                let query = request
                    .url
                    .query()
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default();
                format!("{} {}{query}", request.method, request.url.path())
            })
            .collect()
    }

    #[tokio::test]
    async fn react_unreact_and_reactors_reach_the_message_as_typed() {
        let server = MockServer::builder().start().await;
        reacted(&server).await;
        let commands = [
            SessionCommand::React {
                channel_id: GENERAL,
                message_id: 7,
                emoji: "👍".to_owned(),
            },
            SessionCommand::Unreact {
                channel_id: GENERAL,
                message_id: 7,
                emoji: "wave:7".to_owned(),
            },
            SessionCommand::Reactors {
                channel_id: GENERAL,
                message_id: 7,
                emoji: "wave:7".to_owned(),
                burst: true,
                after: Some(100_000_000_000_000_003),
                limit: 2,
            },
        ];

        for command in commands {
            let client = online(&server).await;
            let code = run(&client, &Arc::new(OneAccount), command).await;
            assert!(succeeded(code));
        }

        let at = format!("/api/v9/channels/{GENERAL}/messages");
        assert_eq!(
            reaction_requests(&server).await,
            [
                format!("GET {at}?limit=1&around=7"),
                format!("PUT {at}/7/reactions/%F0%9F%91%8D/@me?location=Message&type=0"),
                format!("GET {at}?limit=1&around=7"),
                format!("DELETE {at}/7/reactions/wave:7/0/@me?location=Message&burst=false"),
                format!("GET {at}/7/reactions/wave:7?limit=2&after=100000000000000003&type=1"),
            ]
        );
    }

    #[tokio::test]
    async fn no_reactor_says_so() {
        let (server, account) = loaded(vec![reply()]).await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex("/reactions/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        let emoji = crate::reactions::parse_emoji("wave:7").unwrap();

        let page = account
            .reactors(
                Snowflake::new(GENERAL),
                Snowflake::new(REPLY),
                &emoji,
                akari_core::ReactionKind::Normal,
                None,
                100,
            )
            .await
            .unwrap();

        assert_eq!(crate::reactions::reactor_lines(&page), ["(nobody)"]);
        account.close();
    }

    fn emoji_command(channel_id: u64) -> SessionCommand {
        SessionCommand::Emoji {
            channel_id,
            query: None,
            newest: None,
            limit: 50,
        }
    }

    #[tokio::test]
    async fn emoji_refuses_a_channel_the_user_doesnt_have() {
        for (channel, known) in [(9, false), (GENERAL, true)] {
            let client = online_at("http://127.0.0.1:9").await;

            let code = run(&client, &Arc::new(OneAccount), emoji_command(channel)).await;

            assert_eq!(succeeded(code), known, "{channel}");
        }
    }

    fn emoji_lines(
        session: &Session,
        query: Option<&str>,
        newest: Option<EmojiVersion>,
        limit: usize,
    ) -> Vec<String> {
        let args = crate::emoji::EmojiArgs {
            query: query.map(str::to_owned),
            newest,
            limit,
        };
        crate::emoji::lines(session.account.store(), Snowflake::new(GENERAL), &args)
    }

    #[tokio::test]
    async fn emoji_lists_the_quick_reactions_apart_from_the_recent_ones() {
        let client = online_at("http://127.0.0.1:9").await;
        let session = session::open(&client, &Arc::new(OneAccount), false)
            .await
            .unwrap();

        let listed = emoji_lines(&session, None, None, 50);

        assert_eq!(
            listed[..9],
            [
                "Quick reactions:",
                "  💯  :100:",
                "  👍  :thumbsup:",
                "  👎  :thumbsdown:",
                "Frequently used:",
                "  💯  :100:",
                "  👍  :thumbsup:",
                "  👎  :thumbsdown:",
                "  ❤️  :heart:",
            ]
        );
        assert_eq!(listed[14], "  ❌  :x:");
        session.close(None).await;
    }

    #[tokio::test]
    async fn an_emoji_search_keeps_to_the_limit_and_the_version() {
        let client = online_at("http://127.0.0.1:9").await;
        let session = session::open(&client, &Arc::new(OneAccount), false)
            .await
            .unwrap();
        let bags = "face_with_bags_under_eyes";

        assert_eq!(emoji_lines(&session, Some("a"), None, 3).len(), 3);
        assert_eq!(
            emoji_lines(&session, Some(bags), None, 50),
            [format!("🫩  :{bags}:")],
            "without --newest, every emoji"
        );
        assert_eq!(
            emoji_lines(&session, Some(bags), Some(EmojiVersion::new(15, 1)), 50),
            ["(nothing)"]
        );
        assert_eq!(emoji_lines(&session, Some("zqxj"), None, 50), ["(nothing)"]);
        session.close(None).await;
    }

    #[test]
    fn a_refused_reply_says_what_to_check() {
        assert_eq!(
            send_error(&RequestError::InvalidRequest, true),
            "Couldn't send: Akari refused the reply: the message isn't in this channel, or may \
             not be answered (a system line, or missing Send Messages or Read Message History)."
        );
        assert_eq!(
            send_error(&RequestError::ReplyTargetDeleted, true),
            "Couldn't send: the message replied to was deleted"
        );
        assert_eq!(
            send_error(&RequestError::InvalidRequest, false),
            "Couldn't send: invalid request"
        );
    }

    #[test]
    fn a_message_line_shows_time_author_and_content() {
        let line = MessageLine {
            time: "2026-10-08 12:00".to_owned(),
            author: "Mira",
            content: "hello",
            edited: false,
            attachments: 0,
            embeds: 0,
        };

        assert_eq!(line.to_string(), "2026-10-08 12:00  Mira: hello");
    }

    #[test]
    fn edits_attachments_and_embeds_are_marked() {
        let line = MessageLine {
            time: "2026-10-08 12:00".to_owned(),
            author: "Mira",
            content: "look",
            edited: true,
            attachments: 2,
            embeds: 1,
        };

        assert_eq!(
            line.to_string(),
            "2026-10-08 12:00  Mira: look (edited) [2 attachments] [1 embed]"
        );
    }

    #[test]
    fn message_lines_escape_control_characters() {
        let line = MessageLine {
            time: "2026-10-08 12:00".to_owned(),
            author: "Mi\u{1b}[31mra",
            content: "first\rsecond\u{1b}[2K\nthird\tfourth",
            edited: false,
            attachments: 0,
            embeds: 0,
        };

        assert_eq!(
            line.to_string(),
            "2026-10-08 12:00  Mi\\u{1b}[31mra: first\\rsecond\\u{1b}[2K\nthird\tfourth"
        );
        assert_eq!(
            channel_line(ChannelKind::Text, "gen\u{7}eral", 2, false),
            "#gen\\u{7}eral  2"
        );
    }

    fn mark(emoji: &str, count: u32, burst: u32, mine: bool) -> ReactionMark {
        ReactionMark {
            emoji: emoji.to_owned(),
            count,
            burst,
            mine,
        }
    }

    #[test]
    fn reactions_show_emoji_count_and_a_mark_for_mine() {
        let marks = [
            mark("👍", 3, 0, true),
            mark(":wave:", 1, 0, false),
            mark("🔥", 4, 2, true),
        ];

        assert_eq!(reactions_text(&marks), "👍 3*  :wave: 1  🔥 4* (2 super)");
        assert_eq!(reactions_text(&[]), "none");
    }

    #[test]
    fn a_custom_emoji_shows_by_name_and_a_deleted_one_by_id() {
        assert_eq!(emoji_text(None, Some("👍")), "👍");
        assert_eq!(emoji_text(Some(7), Some("wave")), ":wave:");
        assert_eq!(emoji_text(Some(7), None), ":7:");
        assert_eq!(emoji_text(Some(7), Some("wa\u{1b}ve")), ":wa\\u{1b}ve:");
    }

    #[test]
    fn a_replys_target_line_shows_the_author_and_the_start_of_the_content() {
        let loaded = |content: &'static str, pinged| Target::Loaded {
            author: "Mira",
            content,
            pinged,
            attachments: false,
            sticker: false,
            embeds: false,
        };

        assert_eq!(
            target_line(&loaded("Release notes are up", false)),
            "    ↳ replying to Mira: Release notes are up"
        );
        assert_eq!(
            target_line(&loaded("first\nsecond\u{1b}[2K", true)),
            "    ↳ replying to @Mira: first second\\u{1b}[2K"
        );
        let long = "a".repeat(80);
        assert_eq!(
            target_text(&Target::Loaded {
                author: "Mira",
                content: &long,
                pinged: false,
                attachments: false,
                sticker: false,
                embeds: false,
            }),
            format!("Mira: {}…", "a".repeat(60))
        );
        assert_eq!(
            target_line(&Target::Deleted),
            "    ↳ replying to a deleted message"
        );
        assert_eq!(
            target_line(&Target::NotLoaded),
            "    ↳ replying to a message that is not loaded"
        );
    }

    #[test]
    fn a_target_without_text_says_what_it_carries() {
        let carrying = |attachments, sticker, embeds| Target::Loaded {
            author: "Mira",
            content: "",
            pinged: false,
            attachments,
            sticker,
            embeds,
        };

        assert_eq!(
            target_text(&carrying(true, true, true)),
            "Mira: [attachment]"
        );
        assert_eq!(target_text(&carrying(false, true, true)), "Mira: [sticker]");
        assert_eq!(target_text(&carrying(false, false, true)), "Mira: [embed]");
        assert_eq!(
            target_text(&carrying(false, false, false)),
            "Mira: [no text]"
        );
    }

    #[test]
    fn tail_says_which_messages_reactions_or_target_changed() {
        assert_eq!(
            reactions_changed_line(42, &[mark("👍", 1, 0, true)]),
            "* 42 reactions: 👍 1*"
        );
        assert_eq!(reactions_changed_line(42, &[]), "* 42 reactions: none");
        assert_eq!(
            target_changed_line(41, &Target::Deleted),
            "* 41 answered by a reply here: deleted"
        );
        assert_eq!(
            target_changed_line(41, &Target::NotLoaded),
            "* 41 answered by a reply here: not loaded"
        );
        assert_eq!(
            target_changed_line(
                41,
                &Target::Loaded {
                    author: "Mira",
                    content: "edited text",
                    pinged: true,
                    attachments: false,
                    sticker: false,
                    embeds: false,
                }
            ),
            "* 41 answered by a reply here: Mira: edited text"
        );
    }

    #[test]
    fn a_messages_extra_lines_follow_it() {
        assert_eq!(with_extras("a line".to_owned(), None, &[]), "a line");
        assert_eq!(
            with_extras(
                "a line".to_owned(),
                Some(&Target::Deleted),
                &[mark("👍", 2, 0, false)]
            ),
            "a line\n    ↳ replying to a deleted message\n    reactions: 👍 2"
        );
    }

    #[test]
    fn tail_lines_mark_insert_edit_and_delete() {
        assert_eq!(marked(Change::Loaded, "a line"), "a line");
        assert_eq!(marked(Change::New, "a line"), "+ a line");
        assert_eq!(marked(Change::Edited, "a line"), "~ a line");
        assert_eq!(
            marked(Change::Deleted, "400000000000000001"),
            "- 400000000000000001"
        );
    }

    #[test]
    fn the_repeat_line_says_whether_discord_ignored_the_nonce() {
        let first = Snowflake::new(42);

        assert_eq!(
            repeat_line(first, &Ok(Snowflake::new(42))),
            "The repeat got 42 back, the same message: Discord ignored the repeated nonce."
        );
        assert_eq!(
            repeat_line(first, &Ok(Snowflake::new(43))),
            "The repeat got 43 back, a second message: Discord did NOT ignore the repeated nonce."
        );
        assert_eq!(
            repeat_line(first, &Err(RequestError::UnexpectedResponse)),
            "The repeat failed: unexpected response from Discord"
        );
    }

    #[test]
    fn tail_says_how_live_messages_will_arrive() {
        assert_eq!(
            guild_note(false, false, None, false).as_deref(),
            Some(
                "(this channel isn't in Akari's state, so its guild can't be subscribed: \
                 live messages may not arrive)"
            )
        );
        assert_eq!(
            guild_note(true, true, Some(3_000_000), false).as_deref(),
            Some("(a large server, 3000000 members: Akari subscribes this channel's member list)")
        );
        assert_eq!(
            guild_note(true, true, None, false).as_deref(),
            Some("(a large server: Akari subscribes this channel's member list)")
        );
        assert_eq!(
            guild_note(true, true, Some(3_000_000), true).as_deref(),
            Some(
                "(a large server, 3000000 members: op 37 sends the guild flags only, no member list)"
            )
        );
        assert_eq!(guild_note(true, false, Some(12), false), None);
    }

    #[test]
    fn channel_lines_show_kind_and_nesting() {
        assert_eq!(
            channel_line(ChannelKind::Category, "Text Channels", 1, false),
            "TEXT CHANNELS  1"
        );
        assert_eq!(
            channel_line(ChannelKind::Text, "general", 2, true),
            "  #general  2"
        );
        assert_eq!(
            channel_line(ChannelKind::Voice, "Lounge", 3, false),
            "(voice) Lounge  3"
        );
    }
}
