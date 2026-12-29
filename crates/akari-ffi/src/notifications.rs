use akari_core::gateway;
use akari_core::model::{ChannelId, GuildId, MessageId};
use akari_core::state;

use crate::embeds::RichText;
use crate::records::{Message, User};

/// A notification the core keeps for a message until its channel is opened or read, with the
/// official client's title and body: `Store::notification` reads it by the IDs
/// `NotificationAdded` carries.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NotificationRecord {
    /// A new post's is the post, whose first message has the post's ID.
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub guild_id: Option<GuildId>,
    pub kind: NotificationKind,
    /// Each of its parts is in Unicode isolates (U+2068 … U+2069), as the official client's.
    pub title: String,
    pub body: NotificationBody,
    /// The sender: `author.avatar` is the notification's icon.
    pub author: User,
    /// The message as a list's row has it: a system message's line is worded from it.
    pub message: Message,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NotificationKind {
    Message,
    /// A new forum or media post, named by its first message.
    ForumPost,
}

/// Which of the official client's body rules a notification follows; the host words it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NotificationBody {
    /// "Forwarded a message".
    Forwarded,
    /// "Sent a sticker: {name}".
    Sticker { name: String },
    /// "[poll] {question}".
    Poll { question: String },
    /// "The poll {question} has closed".
    PollResult { question: String },
    /// A system message: the host words it as the official client's notification does.
    System,
    /// The content by Discord's notification rules, its offsets into `text.text`: the host joins
    /// the spans as the official client writes them (see the README).
    Content { text: RichText },
    /// The first embed's text.
    Embed { text: String },
    /// "Sent a voice message".
    VoiceMessage,
    /// "Uploaded {file_name}".
    Upload { file_name: String },
    /// No body.
    Empty,
    /// "{post_name} - Posted by {author_name}", as the client's en-US string has it.
    ForumPost {
        post_name: String,
        author_name: String,
    },
}

/// The app icon's badge, Discord's Dock number: `count` when above 0, else a dot when `dot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct AppBadge {
    /// The rail's mentions, muted ones included, but not those that count only because every
    /// message does, the DMs' unread messages and pending friend requests.
    pub count: u32,
    /// No count, and an unmuted server is unread.
    pub dot: bool,
}

/// A status the user can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PresenceStatus {
    Online,
    Idle,
    DoNotDisturb,
    /// Shown to others as offline.
    Invisible,
}

impl NotificationRecord {
    pub(crate) fn new(
        record: &state::NotificationRecord,
        message: Message,
        content: impl FnOnce() -> RichText,
    ) -> Self {
        Self {
            channel_id: record.channel_id,
            message_id: record.message_id,
            guild_id: record.guild_id,
            kind: record.kind.into(),
            title: record.title.to_string(),
            body: NotificationBody::new(&record.body, content),
            author: User::from(&*record.author),
            message,
        }
    }
}

impl NotificationBody {
    pub(crate) fn new(body: &state::NotificationBody, content: impl FnOnce() -> RichText) -> Self {
        use state::NotificationBody as B;
        match body {
            B::Forwarded => Self::Forwarded,
            B::Sticker { name } => Self::Sticker {
                name: name.to_string(),
            },
            B::Poll { question } => Self::Poll {
                question: question.to_string(),
            },
            B::PollResult { question } => Self::PollResult {
                question: question.to_string(),
            },
            B::System => Self::System,
            B::Content => Self::Content { text: content() },
            B::Embed { text } => Self::Embed {
                text: text.to_string(),
            },
            B::VoiceMessage => Self::VoiceMessage,
            B::Upload { file_name } => Self::Upload {
                file_name: file_name.to_string(),
            },
            B::ForumPost {
                post_name,
                author_name,
            } => Self::ForumPost {
                post_name: post_name.to_string(),
                author_name: author_name.to_string(),
            },
            _ => Self::Empty,
        }
    }
}

impl From<state::NotificationKind> for NotificationKind {
    fn from(kind: state::NotificationKind) -> Self {
        match kind {
            state::NotificationKind::ForumPost => Self::ForumPost,
            _ => Self::Message,
        }
    }
}

impl From<state::AppBadge> for AppBadge {
    fn from(badge: state::AppBadge) -> Self {
        Self {
            count: badge.count,
            dot: badge.dot,
        }
    }
}

impl From<gateway::PresenceStatus> for PresenceStatus {
    fn from(status: gateway::PresenceStatus) -> Self {
        match status {
            gateway::PresenceStatus::Online => Self::Online,
            gateway::PresenceStatus::Idle => Self::Idle,
            gateway::PresenceStatus::DoNotDisturb => Self::DoNotDisturb,
            gateway::PresenceStatus::Invisible => Self::Invisible,
        }
    }
}
