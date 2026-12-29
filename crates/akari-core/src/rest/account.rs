use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reqwest::Method as HttpMethod;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::clock::ServerClock;
use super::error::{ApiError, RestError};
use super::ratelimit::{Method, Permit, RateLimiter, ResponseLimits, RouteKey};
use super::{RawResponse, RequestExtras};
use crate::auth::CaptchaChallenge;
use crate::error::TransportError;
use crate::lenient::parse_list;
use crate::model::{
    self, ChannelId, ChannelType, DISCORD_EPOCH, GuildId, MessageId, Timestamp, UserId,
};
use crate::state::{AckBody, MentionsFilter, ReactionEmoji, limit_in};
use crate::{DiscordClient, LoadReport, Token};

const CHANNEL: &str = "channels/{}";
const MESSAGES: &str = "channels/{}/messages";
const MESSAGE: &str = "channels/{}/messages/{}";
const ACK: &str = "channels/{}/messages/{}/ack";
const ACK_BULK: &str = "read-states/ack-bulk";
const THREAD_MEMBER: &str = "channels/{}/thread-members/@me";
const THREAD_SEARCH: &str = "channels/{}/threads/search";
const POST_DATA: &str = "channels/{}/post-data";
const THREADS: &str = "channels/{}/threads";
const MESSAGE_THREADS: &str = "channels/{}/messages/{}/threads";
const REFRESH_URLS: &str = "attachments/refresh-urls";
const EXPLICIT_MEDIA: &str = "channels/{}/explicit-media";
const SETTINGS_PROTO: &str = "users/@me/settings-proto/{}";
const EMOJI_SOURCE: &str = "emojis/{}/source";
const STICKER: &str = "stickers/{}";
const STICKER_GUILD: &str = "stickers/{}/guild";
const STICKER_PACK: &str = "sticker-packs/{}";
const PINS: &str = "channels/{}/messages/pins";
const PIN: &str = "channels/{}/messages/pins/{}";
const PINS_ACK: &str = "channels/{}/pins/ack";
const MENTIONS: &str = "users/@me/mentions";
const MENTION: &str = "users/@me/mentions/{}";
const REACTIONS: &str = "channels/{}/messages/{}/reactions";
const REACTIONS_EMOJI: &str = "channels/{}/messages/{}/reactions/{}";
const REACTION_OWN: &str = "channels/{}/messages/{}/reactions/{}/@me";
const REACTION_TYPED_OWN: &str = "channels/{}/messages/{}/reactions/{}/{}/@me";
const REACTION_TYPED: &str = "channels/{}/messages/{}/reactions/{}/{}/{}";
const SLOWMODE: u32 = 20016;
pub(crate) const PUBLISHED_EDITS: u32 = 20022;
const DAY_MILLIS: u64 = 86_400_000;
const INVALID_FORM_BODY: u32 = 50035;
// The field error Discord's API answers a reply to a message that is gone with; not observed.
const UNKNOWN_REFERENCE: &str = "REPLIES_UNKNOWN_MESSAGE";
const RATE_LIMIT_RETRIES: u32 = 3;
// Longer waits, such as slowmode, fail so the UI can say so instead of showing a pending message.
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(10);

/// A request on behalf of an account that Discord didn't fulfil.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum RequestError {
    /// The token is no longer valid; log in again. Later requests fail at once.
    #[error("Discord no longer accepts the token")]
    Unauthorized,
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    /// Discord wants a captcha solved, which Akari doesn't support yet.
    #[error("Discord wants a captcha solved")]
    CaptchaRequired(Box<CaptchaChallenge>),
    /// e.g. 50013 Missing Permissions, or 50035 for a message that is too long.
    #[error("Discord error {code}: {message}")]
    Discord {
        status: u16,
        code: u32,
        message: String,
    },
    /// A 5xx: Discord couldn't answer. Trying again later may work.
    #[error("Discord server error {status}")]
    ServerError { status: u16 },
    #[error("network error")]
    Network(#[source] TransportError),
    #[error("unexpected response from Discord")]
    UnexpectedResponse,
    /// Longer than `Store::message_length_limit()`, or refused by Discord as too long;
    /// `limit` is Discord's limit then.
    #[error("the message is longer than {limit} characters")]
    TooLong { limit: usize },
    /// A reply's target is gone: Discord refused the reference. The failed reply stays.
    #[error("the message replied to was deleted")]
    ReplyTargetDeleted,
    /// Empty content, a send before the account is online, a retry of a message that isn't
    /// failed, or a token that isn't a valid header value.
    #[error("invalid request")]
    InvalidRequest,
    /// The account is closed.
    #[error("the account is closed")]
    Closed,
}

impl RequestError {
    pub(crate) fn is_transient(&self) -> bool {
        matches!(self, Self::Network(_) | Self::ServerError { .. })
    }

    // For logs: never Discord's message, which can quote what was sent.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::RateLimited { .. } => "rate_limited",
            Self::CaptchaRequired(_) => "captcha_required",
            Self::Discord { .. } => "discord",
            Self::ServerError { .. } => "server_error",
            Self::Network(_) => "network",
            Self::UnexpectedResponse => "unexpected_response",
            Self::TooLong { .. } => "too_long",
            Self::ReplyTargetDeleted => "reply_target_deleted",
            Self::InvalidRequest => "invalid_request",
            Self::Closed => "closed",
        }
    }
}

// A request that failed, or that the rate limiter held back without asking Discord.
#[derive(Debug)]
pub(crate) enum Failure {
    Held(Duration),
    Request(RequestError),
    // Only for `Waiting::Create`: Discord's slowmode answer, and its other refusals as sent.
    Slowmode(Option<Duration>),
    Api(ApiError),
    EditLimit(Option<Duration>),
}

impl From<RequestError> for Failure {
    fn from(err: RequestError) -> Self {
        Self::Request(err)
    }
}

impl From<RestError> for Failure {
    fn from(err: RestError) -> Self {
        Self::Request(err.into())
    }
}

impl From<Failure> for RequestError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Held(wait) => Self::RateLimited {
                retry_after: Some(wait),
            },
            Failure::Request(err) => err,
            Failure::Slowmode(retry_after) | Failure::EditLimit(retry_after) => {
                Self::RateLimited { retry_after }
            }
            Failure::Api(api) => RestError::Api(api).into(),
        }
    }
}

impl From<RestError> for RequestError {
    fn from(err: RestError) -> Self {
        match err {
            RestError::Transport(err) => Self::Network(err),
            RestError::RateLimited { retry_after, .. } => Self::RateLimited { retry_after },
            RestError::Captcha(challenge) => Self::CaptchaRequired(challenge),
            RestError::UnexpectedStatus { status } if status >= 500 => Self::ServerError { status },
            RestError::Api(api) if api.status >= 500 => Self::ServerError { status: api.status },
            RestError::Api(api)
                if api.code == INVALID_FORM_BODY
                    && api.field_errors.iter().any(|error| {
                        error.path == "message_reference" && error.code == UNKNOWN_REFERENCE
                    }) =>
            {
                Self::ReplyTargetDeleted
            }
            RestError::Api(api) if api.code == INVALID_FORM_BODY => {
                match api
                    .field_errors
                    .iter()
                    .find(|error| error.path == "content" && error.code == "BASE_TYPE_MAX_LENGTH")
                {
                    Some(error) => Self::TooLong {
                        limit: limit_in(&error.message).unwrap_or(0),
                    },
                    None => Self::Discord {
                        status: api.status,
                        code: api.code,
                        message: api.message,
                    },
                }
            }
            RestError::Api(api) => Self::Discord {
                status: api.status,
                code: api.code,
                message: api.message,
            },
            RestError::InvalidRequest => Self::InvalidRequest,
            RestError::Suspended
            | RestError::UnexpectedStatus { .. }
            | RestError::InvalidBody
            | RestError::TooLarge => Self::UnexpectedResponse,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Query {
    Latest,
    Before(MessageId),
    After(MessageId),
    Around(MessageId),
}

// The official client's body, in its order (module 138399, canary 671549).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CreateMessage {
    content: String,
    nonce: String,
    tts: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_reference: Option<Reference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_mentions: Option<AllowedMentions>,
    flags: u64,
}

// A reply's: no `type` and no `fail_if_not_exists`, the guild left out in DMs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Reference {
    #[serde(skip_serializing_if = "Option::is_none")]
    guild_id: Option<String>,
    channel_id: String,
    message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct AllowedMentions {
    parse: [&'static str; 3],
    replied_user: bool,
}

// Mentions typed in the text still ping; only a reply's own doesn't.
const QUIET_REPLY: AllowedMentions = AllowedMentions {
    parse: ["users", "roles", "everyone"],
    replied_user: false,
};

// The official client's body for an edit (module 138399): a user's message has no components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EditMessage {
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_mentions: Option<AllowedMentions>,
}

impl EditMessage {
    // `quiet_reply`: a reply sent without the ping, which an edit mustn't turn on.
    pub(crate) fn new(content: String, quiet_reply: bool) -> Self {
        Self {
            content,
            allowed_mentions: quiet_reply.then_some(QUIET_REPLY),
        }
    }
}

impl CreateMessage {
    pub(crate) fn new(content: String, nonce: String) -> Self {
        Self {
            content,
            nonce,
            tts: false,
            message_reference: None,
            allowed_mentions: None,
            flags: 0,
        }
    }

    pub(crate) fn answering(
        mut self,
        guild: Option<GuildId>,
        channel: ChannelId,
        message: MessageId,
        mention: bool,
    ) -> Self {
        self.message_reference = Some(Reference {
            guild_id: guild.map(|guild| guild.get().to_string()),
            channel_id: channel.get().to_string(),
            message_id: message.get().to_string(),
        });
        self.allowed_mentions = (!mention).then_some(QUIET_REPLY);
        self
    }
}

// The official client's body, in its order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CreateThread {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) kind: u16,
    pub(crate) auto_archive_duration: u32,
    pub(crate) location: &'static str,
}

// The official client's body for a forum post, in its order: no type, location or nonce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CreatePost {
    pub(crate) name: String,
    pub(crate) auto_archive_duration: u32,
    pub(crate) applied_tags: Vec<String>,
    pub(crate) message: PostMessage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PostMessage {
    pub(crate) content: String,
}

// The answer to a created post isn't observed: the post itself, or wrapped as `thread` or
// `channel`, with its first message as `message` beside or inside it.
#[derive(Deserialize)]
struct Wrapped<'a> {
    #[serde(borrow, default)]
    thread: Option<&'a RawValue>,
    #[serde(borrow, default)]
    channel: Option<&'a RawValue>,
    #[serde(borrow, default)]
    message: Option<&'a RawValue>,
}

fn created_post(body: &[u8]) -> Option<(model::Channel, Option<model::Message>)> {
    let body = std::str::from_utf8(body).ok()?;
    let outer: Wrapped<'_> = serde_json::from_str(body).ok()?;
    let inner = [outer.thread, outer.channel]
        .into_iter()
        .flatten()
        .map(RawValue::get);
    let (post, source) = std::iter::once(body)
        .chain(inner)
        .filter_map(|json| Some((serde_json::from_str::<model::Channel>(json).ok()?, json)))
        .find(|(channel, _)| {
            matches!(
                channel.kind,
                ChannelType::NewsThread | ChannelType::PublicThread | ChannelType::PrivateThread
            )
        })?;
    let nested = serde_json::from_str::<Wrapped<'_>>(source)
        .ok()
        .and_then(|post| post.message);
    let first = outer
        .message
        .or(nested)
        .and_then(|message| serde_json::from_str(message.get()).ok());
    Some((post, first))
}

#[derive(Serialize)]
struct Ack {
    // Not the account's token: an old ack token, which the official client sends as null.
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_viewed: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flags: Option<u8>,
}

const IS_THREAD: u8 = 1 << 1;

#[derive(Serialize)]
struct BulkAck {
    read_states: Vec<BulkAckEntry>,
}

#[derive(Serialize)]
struct BulkAckEntry {
    channel_id: String,
    message_id: String,
    read_state_type: u8,
}

// Acks are retried by their sender, which mustn't be held up by one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    // Waits out rate limits up to MAX_RATE_LIMIT_WAIT, and before retrying a 429, 502 or 504.
    Allowed,
    Never,
    // As `Allowed`, but slowmode isn't waited out: the UI shows its countdown instead.
    Create,
    // A call that may be repeated: one more try after a 429's wait, and one after a 502, a 504
    // or a connection that broke.
    Idempotent,
}

#[derive(Debug)]
pub(crate) struct Reactors {
    pub(crate) users: Vec<model::User>,
    // Skipped users count too: a short page means the end is reached.
    pub(crate) received: usize,
}

#[derive(Debug)]
pub(crate) struct MentionPage {
    pub(crate) messages: Vec<model::Message>,
    // Skipped messages count too: a full page means more.
    pub(crate) received: usize,
}

#[derive(Debug)]
pub(crate) struct Page {
    pub(crate) messages: Vec<model::Message>,
    // Skipped messages count too: a short page means the end is reached.
    pub(crate) received: usize,
    pub(crate) report: LoadReport,
}

struct Exchange {
    body: Vec<u8>,
    report: LoadReport,
}

pub(crate) struct AccountRest {
    client: DiscordClient,
    token: Token,
    limiter: RateLimiter,
    clock: ServerClock,
    retry_delay: Duration,
    unauthorized: AtomicBool,
    closed: AtomicBool,
}

impl AccountRest {
    pub(crate) fn new(client: DiscordClient, token: Token, retry_delay: Duration) -> Self {
        Self {
            client,
            token,
            limiter: RateLimiter::new(MAX_RATE_LIMIT_WAIT),
            clock: ServerClock::default(),
            retry_delay,
            unauthorized: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    pub(crate) fn client(&self) -> &DiscordClient {
        &self.client
    }

    pub(crate) fn is_unauthorized(&self) -> bool {
        self.unauthorized.load(Ordering::Acquire)
    }

    pub(crate) fn usable(&self) -> Result<(), RequestError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(RequestError::Closed);
        }
        if self.is_unauthorized() {
            return Err(RequestError::Unauthorized);
        }
        Ok(())
    }

    // Oldest first; a message that doesn't decode is skipped.
    pub(crate) async fn list_messages(
        &self,
        channel: ChannelId,
        query: Query,
        limit: u8,
    ) -> Result<Page, RequestError> {
        let cursor = match query {
            Query::Latest => String::new(),
            Query::Before(id) => format!("&before={}", id.get()),
            Query::After(id) => format!("&after={}", id.get()),
            Query::Around(id) => format!("&around={}", id.get()),
        };
        let path = format!("channels/{}/messages?limit={limit}{cursor}", channel.get());
        let route = RouteKey::new(Method::Get, MESSAGES, channel.get());
        let Exchange { body, mut report } = self
            .send(route, Waiting::Allowed, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        let decoding = Instant::now();
        let (mut messages, received): (Vec<model::Message>, usize) =
            parse_list(&body).map_err(|_| RequestError::UnexpectedResponse)?;
        messages.sort_by_key(|message| message.id);
        report.decode = decoding.elapsed();
        report.bytes = u32::try_from(body.len()).unwrap_or(u32::MAX);
        report.received = u16::try_from(received).unwrap_or(u16::MAX);
        Ok(Page {
            messages,
            received,
            report,
        })
    }

    pub(crate) async fn get_channel(
        &self,
        channel: ChannelId,
    ) -> Result<model::Channel, RequestError> {
        let path = format!("channels/{}", channel.get());
        let route = RouteKey::new(Method::Get, CHANNEL, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    // Retries send the same body, so the nonce stays the same.
    pub(crate) async fn create_message(
        &self,
        channel: ChannelId,
        message: &CreateMessage,
    ) -> Result<model::Message, RequestError> {
        let path = format!("channels/{}/messages", channel.get());
        let route = RouteKey::new(Method::Post, MESSAGES, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                Ok(self.request(HttpMethod::POST, &path)?.json(message))
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    // `None`: Discord took it in an answer that doesn't read as the message.
    pub(crate) async fn edit_message(
        &self,
        channel: ChannelId,
        message: MessageId,
        body: &EditMessage,
    ) -> Result<Option<model::Message>, Failure> {
        let path = format!("channels/{}/messages/{}", channel.get(), message.get());
        let route = RouteKey::new(Method::Patch, MESSAGE, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Idempotent, || {
                Ok(self.request(HttpMethod::PATCH, &path)?.json(body))
            })
            .await?;
        Ok(serde_json::from_slice(&body).ok())
    }

    pub(crate) async fn delete_message(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<(), RequestError> {
        let path = format!("channels/{}/messages/{}", channel.get(), message.get());
        let route = RouteKey::new(Method::Delete, MESSAGE, channel.get());
        self.send(route, Waiting::Idempotent, || {
            self.request(HttpMethod::DELETE, &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    // Joins or leaves; `location` is already a query value. Answered with 204.
    pub(crate) async fn thread_member(
        &self,
        thread: ChannelId,
        join: bool,
        location: &str,
    ) -> Result<(), RequestError> {
        let path = format!(
            "channels/{}/thread-members/@me?location={location}",
            thread.get()
        );
        let (method, verb) = if join {
            (Method::Post, HttpMethod::POST)
        } else {
            (Method::Delete, HttpMethod::DELETE)
        };
        let route = RouteKey::new(method, THREAD_MEMBER, thread.get());
        self.send(route, Waiting::Allowed, || {
            self.request(verb.clone(), &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    pub(crate) async fn unarchive_thread(&self, thread: ChannelId) -> Result<(), RequestError> {
        #[derive(Serialize)]
        struct Body {
            archived: bool,
        }
        let path = format!("channels/{}", thread.get());
        let route = RouteKey::new(Method::Patch, CHANNEL, thread.get());
        self.send(route, Waiting::Allowed, || {
            Ok(self
                .request(HttpMethod::PATCH, &path)?
                .json(&Body { archived: false }))
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    pub(crate) async fn create_thread(
        &self,
        parent: ChannelId,
        message: Option<MessageId>,
        body: &CreateThread,
    ) -> Result<Option<model::Channel>, Failure> {
        let (path, route) = match message {
            Some(message) => (
                format!(
                    "channels/{}/messages/{}/threads",
                    parent.get(),
                    message.get()
                ),
                RouteKey::new(Method::Post, MESSAGE_THREADS, parent.get()),
            ),
            None => (
                format!("channels/{}/threads", parent.get()),
                RouteKey::new(Method::Post, THREADS, parent.get()),
            ),
        };
        let Exchange { body, .. } = self
            .send(route, Waiting::Create, || {
                Ok(self.request(HttpMethod::POST, &path)?.json(body))
            })
            .await?;
        // `None`: Discord said yes in a body that doesn't read as a channel.
        Ok(serde_json::from_slice(&body).ok())
    }

    pub(crate) async fn create_post(
        &self,
        forum: ChannelId,
        body: &CreatePost,
    ) -> Result<Option<(model::Channel, Option<model::Message>)>, Failure> {
        let path = format!("channels/{}/threads?use_nested_fields=true", forum.get());
        let route = RouteKey::new(Method::Post, THREADS, forum.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Create, || {
                Ok(self.request(HttpMethod::POST, &path)?.json(body))
            })
            .await?;
        // `None`: Discord said yes in a body no post can be read from.
        Ok(created_post(&body))
    }

    // A GET whose answer decodes as `T`, on a route with no major parameter.
    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        template: &'static str,
        path: &str,
    ) -> Result<T, RequestError> {
        let route = RouteKey::new(Method::Get, template, 0);
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                self.request(HttpMethod::GET, path)
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    pub(crate) async fn emoji_source(
        &self,
        emoji: model::EmojiId,
    ) -> Result<model::EmojiSource, RequestError> {
        self.get_json(EMOJI_SOURCE, &format!("emojis/{}/source", emoji.get()))
            .await
    }

    pub(crate) async fn sticker(
        &self,
        sticker: model::StickerId,
    ) -> Result<model::Sticker, RequestError> {
        self.get_json(STICKER, &format!("stickers/{}", sticker.get()))
            .await
    }

    pub(crate) async fn sticker_guild(
        &self,
        sticker: model::StickerId,
    ) -> Result<model::StickerGuild, RequestError> {
        self.get_json(STICKER_GUILD, &format!("stickers/{}/guild", sticker.get()))
            .await
    }

    pub(crate) async fn sticker_pack(
        &self,
        pack: model::StickerPackId,
    ) -> Result<model::StickerPack, RequestError> {
        self.get_json(STICKER_PACK, &format!("sticker-packs/{}", pack.get()))
            .await
    }

    // `query` is already encoded. A 202 while Discord indexes the channel decodes without
    // threads.
    pub(crate) async fn search_threads(
        &self,
        channel: ChannelId,
        query: &str,
    ) -> Result<model::ThreadSearchResults, RequestError> {
        let path = format!("channels/{}/threads/search?{query}", channel.get());
        let route = RouteKey::new(Method::Get, THREAD_SEARCH, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    /// Forum posts' first messages and owners (at most 10 a request, as the official client).
    pub(crate) async fn post_data(
        &self,
        forum: ChannelId,
        posts: &[ChannelId],
    ) -> Result<model::PostData, RequestError> {
        #[derive(Serialize)]
        struct Body {
            thread_ids: Vec<String>,
        }
        let path = format!("channels/{}/post-data", forum.get());
        let route = RouteKey::new(Method::Post, POST_DATA, forum.get());
        let body = Body {
            thread_ids: posts.iter().map(|post| post.get().to_string()).collect(),
        };
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                Ok(self.request(HttpMethod::POST, &path)?.json(&body))
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    // `location` is already a query value. Never a super reaction: `type` is 0.
    pub(crate) async fn add_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        location: &str,
    ) -> Result<(), RequestError> {
        let path = format!(
            "{}/@me?location={location}&type=0",
            reactions_of(channel, message, Some(emoji))?
        );
        let route = RouteKey::new(Method::Put, REACTION_OWN, channel.get());
        self.send(route, Waiting::Idempotent, || {
            self.request(HttpMethod::PUT, &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    // The user's own without `user`.
    pub(crate) async fn remove_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        burst: bool,
        user: Option<UserId>,
        location: &str,
    ) -> Result<(), RequestError> {
        let (whose, template) = match user {
            Some(user) => (user.get().to_string(), REACTION_TYPED),
            None => ("@me".to_owned(), REACTION_TYPED_OWN),
        };
        let path = format!(
            "{}/{}/{whose}?location={location}&burst={burst}",
            reactions_of(channel, message, Some(emoji))?,
            u8::from(burst)
        );
        let route = RouteKey::new(Method::Delete, template, channel.get());
        self.send(route, Waiting::Idempotent, || {
            self.request(HttpMethod::DELETE, &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    // Every reaction of the message, or every one with `emoji`.
    pub(crate) async fn remove_reactions(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: Option<&ReactionEmoji>,
    ) -> Result<(), RequestError> {
        let path = reactions_of(channel, message, emoji)?;
        let template = if emoji.is_some() {
            REACTIONS_EMOJI
        } else {
            REACTIONS
        };
        let route = RouteKey::new(Method::Delete, template, channel.get());
        self.send(route, Waiting::Idempotent, || {
            self.request(HttpMethod::DELETE, &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    // In Discord's order; a user that doesn't decode is skipped.
    pub(crate) async fn reactors(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        burst: bool,
        after: Option<UserId>,
        limit: u8,
    ) -> Result<Reactors, RequestError> {
        let after = after.map_or_else(String::new, |user| format!("&after={}", user.get()));
        let path = format!(
            "{}?limit={limit}{after}&type={}",
            reactions_of(channel, message, Some(emoji))?,
            u8::from(burst)
        );
        let route = RouteKey::new(Method::Get, REACTIONS_EMOJI, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Idempotent, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        let (users, received) = parse_list(&body).map_err(|_| RequestError::UnexpectedResponse)?;
        Ok(Reactors { users, received })
    }

    pub(crate) async fn list_pins(
        &self,
        channel: ChannelId,
        before: Option<Timestamp>,
        limit: u8,
    ) -> Result<model::MessagePins, RequestError> {
        let before = match before {
            Some(time) => {
                let cursor = time.iso_millis().ok_or(RequestError::InvalidRequest)?;
                format!("&before={}", uri_component(&cursor))
            }
            None => String::new(),
        };
        let path = format!(
            "channels/{}/messages/pins?limit={limit}{before}",
            channel.get()
        );
        let route = RouteKey::new(Method::Get, PINS, channel.get());
        let Exchange { body, .. } = self
            .send(route, Waiting::Idempotent, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)
    }

    pub(crate) async fn pin_message(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<(), RequestError> {
        self.pin_request(Method::Put, HttpMethod::PUT, channel, message)
            .await
    }

    pub(crate) async fn unpin_message(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<(), RequestError> {
        self.pin_request(Method::Delete, HttpMethod::DELETE, channel, message)
            .await
    }

    async fn pin_request(
        &self,
        method: Method,
        verb: HttpMethod,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<(), RequestError> {
        let path = format!("channels/{}/messages/pins/{}", channel.get(), message.get());
        let route = RouteKey::new(method, PIN, channel.get());
        self.send(route, Waiting::Idempotent, || {
            self.request(verb.clone(), &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    pub(crate) async fn ack_pins(&self, channel: ChannelId) -> Result<(), Failure> {
        let path = format!("channels/{}/pins/ack", channel.get());
        let route = RouteKey::new(Method::Post, PINS_ACK, channel.get());
        self.send(route, Waiting::Never, || {
            self.request(HttpMethod::POST, &path)
        })
        .await?;
        Ok(())
    }

    // The newest first. The official client's query, in its order (module 378939).
    pub(crate) async fn list_mentions(
        &self,
        before: Option<MessageId>,
        limit: u8,
        filter: &MentionsFilter,
    ) -> Result<MentionPage, RequestError> {
        let before = before.map_or_else(String::new, |id| format!("before={}&", id.get()));
        let guild = filter
            .guild
            .map_or_else(String::new, |id| format!("&guild_id={}", id.get()));
        let path = format!(
            "users/@me/mentions?{before}limit={limit}{guild}&roles={}&everyone={}",
            filter.roles, filter.everyone
        );
        let route = RouteKey::new(Method::Get, MENTIONS, 0);
        let Exchange { body, .. } = self
            .send(route, Waiting::Idempotent, || {
                self.request(HttpMethod::GET, &path)
            })
            .await
            .map_err(RequestError::from)?;
        let (messages, received) =
            parse_list(&body).map_err(|_| RequestError::UnexpectedResponse)?;
        Ok(MentionPage { messages, received })
    }

    pub(crate) async fn delete_mention(&self, message: MessageId) -> Result<(), RequestError> {
        let path = format!("users/@me/mentions/{}", message.get());
        let route = RouteKey::new(Method::Delete, MENTION, 0);
        self.send(route, Waiting::Idempotent, || {
            self.request(HttpMethod::DELETE, &path)
        })
        .await
        .map_err(RequestError::from)?;
        Ok(())
    }

    pub(crate) async fn ack(
        &self,
        channel: ChannelId,
        message: MessageId,
        last_viewed: u32,
        kind: AckBody,
    ) -> Result<(), Failure> {
        let path = format!("channels/{}/messages/{}/ack", channel.get(), message.get());
        let route = RouteKey::new(Method::Post, ACK, channel.get());
        let body = match kind {
            AckBody::Channel => Ack {
                token: None,
                last_viewed: Some(last_viewed),
                flags: None,
            },
            AckBody::Thread { joined } => Ack {
                token: None,
                last_viewed: joined.then_some(last_viewed),
                flags: Some(IS_THREAD),
            },
        };
        self.send(route, Waiting::Never, || {
            Ok(self.request(HttpMethod::POST, &path)?.json(&body))
        })
        .await?;
        Ok(())
    }

    // Mark Unread: the position goes back to `message`, with the mentions past it.
    pub(crate) async fn ack_manual(
        &self,
        channel: ChannelId,
        message: MessageId,
        mention_count: u32,
    ) -> Result<(), Failure> {
        #[derive(Serialize)]
        struct Body {
            manual: bool,
            mention_count: u32,
        }
        let body = Body {
            manual: true,
            mention_count,
        };
        let path = format!("channels/{}/messages/{}/ack", channel.get(), message.get());
        let route = RouteKey::new(Method::Post, ACK, channel.get());
        self.send(route, Waiting::Never, || {
            Ok(self.request(HttpMethod::POST, &path)?.json(&body))
        })
        .await?;
        Ok(())
    }

    pub(crate) async fn ack_bulk(&self, entries: &[(ChannelId, MessageId)]) -> Result<(), Failure> {
        let body = BulkAck {
            read_states: entries
                .iter()
                .map(|(channel, message)| BulkAckEntry {
                    channel_id: channel.get().to_string(),
                    message_id: message.get().to_string(),
                    read_state_type: 0,
                })
                .collect(),
        };
        let route = RouteKey::new(Method::Post, ACK_BULK, 0);
        self.send(route, Waiting::Never, || {
            Ok(self.request(HttpMethod::POST, ACK_BULK)?.json(&body))
        })
        .await?;
        Ok(())
    }

    // Answered with 204; the results come as MESSAGE_UPDATEs.
    pub(crate) async fn scan_explicit_media(
        &self,
        channel: ChannelId,
        messages: &[MessageId],
    ) -> Result<(), Failure> {
        #[derive(Serialize)]
        struct Body {
            message_ids: Vec<String>,
        }
        let body = Body {
            message_ids: messages.iter().map(|id| id.get().to_string()).collect(),
        };
        let path = format!("channels/{}/explicit-media", channel.get());
        let route = RouteKey::new(Method::Patch, EXPLICIT_MEDIA, channel.get());
        self.send(route, Waiting::Never, || {
            Ok(self.request(HttpMethod::PATCH, &path)?.json(&body))
        })
        .await?;
        Ok(())
    }

    // Original and refreshed link, in Discord's order; links it didn't refresh are missing.
    pub(crate) async fn refresh_urls(
        &self,
        urls: &[String],
    ) -> Result<Vec<(String, String)>, RequestError> {
        #[derive(Serialize)]
        struct Body<'a> {
            attachment_urls: &'a [String],
        }
        #[derive(serde::Deserialize)]
        struct Answer {
            refreshed_urls: Vec<Refreshed>,
        }
        #[derive(serde::Deserialize)]
        struct Refreshed {
            original: String,
            refreshed: String,
        }
        let body = Body {
            attachment_urls: urls,
        };
        let route = RouteKey::new(Method::Post, REFRESH_URLS, 0);
        let Exchange { body, .. } = self
            .send(route, Waiting::Allowed, || {
                Ok(self.request(HttpMethod::POST, REFRESH_URLS)?.json(&body))
            })
            .await
            .map_err(RequestError::from)?;
        let answer: Answer =
            serde_json::from_slice(&body).map_err(|_| RequestError::UnexpectedResponse)?;
        Ok(answer
            .refreshed_urls
            .into_iter()
            .map(|refreshed| (refreshed.original, refreshed.refreshed))
            .collect())
    }

    // Discord answers with the settings it has now; the gateway brings what others changed.
    pub(crate) async fn patch_settings_proto(
        &self,
        kind: u32,
        settings: &str,
    ) -> Result<(), RequestError> {
        #[derive(Serialize)]
        struct Body<'a> {
            settings: &'a str,
        }
        let body = Body { settings };
        let path = format!("users/@me/settings-proto/{kind}");
        let route = RouteKey::new(Method::Patch, SETTINGS_PROTO, 0);
        self.send(route, Waiting::Allowed, || {
            Ok(self.request(HttpMethod::PATCH, &path)?.json(&body))
        })
        .await?;
        Ok(())
    }

    pub(crate) fn server_now_millis(&self) -> Option<i64> {
        self.clock.now_millis()
    }

    fn request(
        &self,
        method: HttpMethod,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, RequestError> {
        let extras = RequestExtras {
            authorization: Some(&self.token),
            ..RequestExtras::default()
        };
        Ok(self.client.rest().request(method, path, &extras)?)
    }

    async fn send(
        &self,
        route: RouteKey,
        waiting: Waiting,
        build: impl Fn() -> Result<reqwest::RequestBuilder, RequestError>,
    ) -> Result<Exchange, Failure> {
        let waits = waiting != Waiting::Never;
        let creates = waiting == Waiting::Create;
        let idempotent = waiting == Waiting::Idempotent;
        let rate_limit_retries = if idempotent { 1 } else { RATE_LIMIT_RETRIES };
        let mut rate_limited = 0;
        let mut server_errors = 0;
        let mut permit: Option<Permit<'_>> = None;
        let mut report = LoadReport::default();
        let waiting = Instant::now();
        self.client.rest().after_warm_up().await;
        let behind_warm_up = waiting.elapsed();
        loop {
            self.usable()?;
            let request = build()?;
            let permit = match &permit {
                Some(held) => {
                    report.limited += held.renew().await.map_err(Failure::Held)?;
                    held
                }
                None => {
                    let acquired = if waits {
                        self.limiter.acquire(route.clone()).await
                    } else {
                        self.limiter.acquire_now(route.clone()).await
                    }
                    .map_err(Failure::Held)?;
                    report.queued = behind_warm_up + acquired.queued;
                    report.limited = acquired.limited;
                    permit.insert(acquired)
                }
            };
            // The wait for the route can be long; the account may have closed meanwhile.
            self.usable()?;
            let RawResponse {
                status,
                headers,
                body,
                timing,
            } = match self.client.rest().send_raw(request).await {
                Err(RestError::Transport(_)) if idempotent && server_errors == 0 => {
                    server_errors += 1;
                    report.retries += 1;
                    tokio::time::sleep(self.retry_delay).await;
                    continue;
                }
                answer => answer?,
            };
            self.clock.observe(&headers, timing.headers_at);
            let limits = ResponseLimits::from_response(status, &headers, &body);
            permit.finish(&limits, timing.headers_at);
            report.headers += timing.headers;
            report.body += timing.body;
            report.new_connection |= timing.new_connection;
            report.remaining = limits.remaining;
            report.reset_after = limits.reset_after;
            match status {
                200..=299 => return Ok(Exchange { body, report }),
                401 => {
                    // 401s count toward Cloudflare's ban on invalid requests.
                    self.unauthorized.store(true, Ordering::Release);
                    return Err(RequestError::Unauthorized.into());
                }
                429 if creates && limits.code == Some(SLOWMODE) => {
                    return Err(Failure::Slowmode(limits.retry_after));
                }
                429 if limits.code == Some(PUBLISHED_EDITS) => {
                    return Err(Failure::EditLimit(limits.retry_after));
                }
                429 if waits
                    && limits.retry_after.is_some()
                    && rate_limited < rate_limit_retries =>
                {
                    rate_limited += 1;
                    report.retries += 1;
                }
                429 => {
                    return Err(RequestError::RateLimited {
                        retry_after: limits.retry_after,
                    }
                    .into());
                }
                // A create may have happened behind a 502 or 504; asking again could make two.
                502 | 504 if waits && !creates && server_errors == 0 => {
                    server_errors += 1;
                    report.retries += 1;
                    tokio::time::sleep(self.retry_delay).await;
                }
                _ => {
                    return Err(match RestError::from_response(status, &headers, &body) {
                        RestError::Api(api) if creates && api.status < 500 => Failure::Api(api),
                        err => err.into(),
                    });
                }
            }
        }
    }
}

// As JavaScript's encodeURIComponent, which the official client's requests use.
pub(crate) fn uri_component(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn reactions_of(
    channel: ChannelId,
    message: MessageId,
    emoji: Option<&ReactionEmoji>,
) -> Result<String, RequestError> {
    if emoji.is_some_and(|emoji| !emoji.is_valid()) {
        return Err(RequestError::InvalidRequest);
    }
    let all = format!(
        "channels/{}/messages/{}/reactions",
        channel.get(),
        message.get()
    );
    Ok(match emoji {
        Some(emoji) => format!("{all}/{}", reaction_segment(emoji)),
        None => all,
    })
}

// As the official client's request line has it (from the code read, not observed): a Unicode
// emoji percent-encoded, a custom one as `name:id` with the colon as it is, whatever the name.
fn reaction_segment(emoji: &ReactionEmoji) -> String {
    let name = emoji.name.as_deref();
    match emoji.id {
        Some(id) => format!("{}:{}", uri_component(name.unwrap_or("null")), id.get()),
        None => uri_component(name.unwrap_or_default()),
    }
}

// An ack's `last_viewed`: days since the Discord epoch, rounded up like the official client.
pub(crate) fn last_viewed(unix_millis: i64) -> u32 {
    let since_epoch = u64::try_from(unix_millis.saturating_sub(DISCORD_EPOCH)).unwrap_or(0);
    u32::try_from(since_epoch.div_ceil(DAY_MILLIS)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests;
