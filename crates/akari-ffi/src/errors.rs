use std::time::Duration;

use akari_core::TransportErrorKind;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum ClientError {
    #[error("couldn't set up TLS")]
    Tls,
    #[error("couldn't set up the HTTP client")]
    Http,
    #[error("invalid {name} endpoint")]
    InvalidEndpoint { name: String },
    #[error("a client property can't be sent as the {header} header")]
    InvalidProperties { header: String },
    #[error("Discord has no desktop client for this platform")]
    UnsupportedPlatform,
    #[error("couldn't start Akari's background runtime")]
    Runtime,
    #[error("invalid log filter")]
    InvalidLogFilter,
}

impl From<akari_core::ClientError> for ClientError {
    fn from(err: akari_core::ClientError) -> Self {
        use akari_core::ClientError as E;

        tracing::error!(error = %err, "couldn't set up the client");
        match err {
            E::Tls(_) => Self::Tls,
            E::Http(_) => Self::Http,
            E::InvalidEndpoint(name) => Self::InvalidEndpoint {
                name: name.to_owned(),
            },
            E::InvalidProperties(header) => Self::InvalidProperties {
                header: header.to_owned(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum TokenStoreError {
    /// The platform store reported an error. The message must not contain the token.
    #[error("token storage failed: {message}")]
    Backend { message: String },
    /// The store can't be used right now, for example a locked keychain.
    #[error("token storage is unavailable")]
    Unavailable,
}

// A host error of another type; without this conversion UniFFI would panic.
impl From<uniffi::UnexpectedUniFFICallbackError> for TokenStoreError {
    fn from(err: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Backend {
            message: err.reason,
        }
    }
}

impl From<TokenStoreError> for akari_core::TokenStoreError {
    fn from(err: TokenStoreError) -> Self {
        match err {
            TokenStoreError::Backend { message } => Self::Backend(message),
            TokenStoreError::Unavailable => Self::Unavailable,
        }
    }
}

impl From<akari_core::TokenStoreError> for TokenStoreError {
    fn from(err: akari_core::TokenStoreError) -> Self {
        match err {
            akari_core::TokenStoreError::Backend(message) => Self::Backend { message },
            akari_core::TokenStoreError::Unavailable => Self::Unavailable,
        }
    }
}

/// What kind of network failure happened, without the underlying error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NetworkErrorKind {
    Connect,
    Timeout,
    Tls,
    /// The other side broke the HTTP or WebSocket protocol.
    Protocol,
    Other,
}

impl From<TransportErrorKind> for NetworkErrorKind {
    fn from(kind: TransportErrorKind) -> Self {
        match kind {
            TransportErrorKind::Connect => Self::Connect,
            TransportErrorKind::Timeout => Self::Timeout,
            TransportErrorKind::Tls => Self::Tls,
            TransportErrorKind::Protocol => Self::Protocol,
            TransportErrorKind::Other => Self::Other,
        }
    }
}

/// Why logging out failed. The stored token is deleted even when Discord can't be reached,
/// so only `Storage` means it is still there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum LogoutError {
    #[error("not logged in")]
    NotLoggedIn,
    #[error("couldn't remove the stored token")]
    Storage,
    #[error("network error")]
    Network { kind: NetworkErrorKind },
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    #[error("Discord error {code}: {message}")]
    Discord { code: u32, message: String },
    #[error("unexpected response from Discord")]
    UnexpectedResponse,
}

impl From<akari_core::auth::LogoutError> for LogoutError {
    fn from(err: akari_core::auth::LogoutError) -> Self {
        use akari_core::auth::LogoutError as E;

        match err {
            E::NotLoggedIn => Self::NotLoggedIn,
            E::Storage(err) => {
                tracing::warn!(error = %err, "couldn't remove the stored token");
                Self::Storage
            }
            E::Network(err) => Self::Network {
                kind: err.kind().into(),
            },
            E::RateLimited { retry_after } => Self::RateLimited { retry_after },
            E::Discord { code, message } => Self::Discord { code, message },
            E::UnexpectedResponse => Self::UnexpectedResponse,
        }
    }
}

/// Why a login step failed. Messages are safe to show and never contain secrets.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum LoginError {
    /// Wrong login or password; `message` is Discord's, for display.
    #[error("{message}")]
    InvalidCredentials { message: String },
    /// The step stays pending, so the user can try another code.
    #[error("invalid two-factor code")]
    InvalidMfaCode,
    /// The MFA ticket ran out; start the login again.
    #[error("the login attempt expired, start again")]
    Expired,
    #[error("this account is disabled")]
    AccountDisabled,
    #[error("this account is scheduled for deletion")]
    AccountScheduledForDeletion,
    #[error("this account is suspended")]
    AccountSuspended,
    /// `retry_after` is `None` when Discord didn't say how long to wait.
    #[error("rate limited by Discord")]
    RateLimited {
        retry_after: Option<Duration>,
        global: bool,
    },
    #[error("blocked by Discord's anti-abuse systems")]
    Blocked,
    #[error("Discord couldn't send an SMS for this account")]
    SmsUnavailable,
    #[error("not a login verification link or token")]
    InvalidVerificationLink,
    #[error("Discord error {code}: {message}")]
    Discord { code: u32, message: String },
    #[error("network error")]
    Network { kind: NetworkErrorKind },
    #[error("QR code login failed: {message}")]
    RemoteAuth { message: String },
    #[error("unexpected response from Discord")]
    UnexpectedResponse,
    #[error("the login was cancelled")]
    Cancelled,
    #[error("no login step is waiting for this")]
    NoPendingStep,
    #[error("another login step is still running")]
    Busy,
}

impl From<akari_core::auth::LoginError> for LoginError {
    fn from(err: akari_core::auth::LoginError) -> Self {
        use akari_core::auth::LoginError as E;

        match err {
            E::InvalidCredentials { message } => Self::InvalidCredentials { message },
            E::InvalidMfaCode => Self::InvalidMfaCode,
            E::Expired => Self::Expired,
            E::AccountDisabled => Self::AccountDisabled,
            E::AccountScheduledForDeletion => Self::AccountScheduledForDeletion,
            E::AccountSuspended => Self::AccountSuspended,
            E::RateLimited {
                retry_after,
                global,
            } => Self::RateLimited {
                retry_after,
                global,
            },
            E::Blocked => Self::Blocked,
            E::SmsUnavailable => Self::SmsUnavailable,
            E::InvalidVerificationLink => Self::InvalidVerificationLink,
            E::Discord { code, message } => Self::Discord { code, message },
            E::Network(err) => Self::Network {
                kind: err.kind().into(),
            },
            E::RemoteAuth(message) => Self::RemoteAuth { message },
            E::UnexpectedResponse => Self::UnexpectedResponse,
            E::Cancelled => Self::Cancelled,
            E::NoPendingStep => Self::NoPendingStep,
            E::Busy => Self::Busy,
            // The bindings always enter their runtime first, so this can't happen. Not
            // Cancelled: a UI ignores that, and the failure would be silent.
            E::NoRuntime => {
                tracing::error!("a login started outside the runtime");
                Self::UnexpectedResponse
            }
        }
    }
}

/// Why a gateway connection can't go on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum GatewayError {
    /// Close code 4004: the token is invalid and the user has to log in again.
    #[error("Discord rejected the token")]
    AuthenticationFailed,
    /// A close code that rules out reconnecting (4010–4014, 4016).
    #[error("Discord refused the connection ({code})")]
    Rejected { code: u16 },
    #[error("a gateway message is larger than {limit} bytes")]
    MessageTooLarge { limit: u64 },
    #[error("READY couldn't be decoded")]
    InvalidReady,
    #[error("the gateway connection is closed")]
    Closed,
    /// A background task stopped before the connection was closed.
    #[error("the connection's background task stopped")]
    Stopped,
}

impl From<&akari_core::gateway::GatewayError> for GatewayError {
    fn from(err: &akari_core::gateway::GatewayError) -> Self {
        use akari_core::gateway::GatewayError as E;

        match err {
            E::AuthenticationFailed => Self::AuthenticationFailed,
            E::Rejected { code } => Self::Rejected { code: *code },
            E::MessageTooLarge { limit } => Self::MessageTooLarge {
                limit: u64::try_from(*limit).unwrap_or(u64::MAX),
            },
            E::InvalidReady(_) => Self::InvalidReady,
            E::Closed => Self::Closed,
            E::Stopped => Self::Stopped,
            // The bindings always enter their runtime first, so this can't happen.
            E::NoRuntime => {
                tracing::error!("a gateway started outside the runtime");
                Self::Stopped
            }
            _ => Self::Stopped,
        }
    }
}

impl From<akari_core::gateway::GatewayError> for GatewayError {
    fn from(err: akari_core::gateway::GatewayError) -> Self {
        Self::from(&err)
    }
}

/// Why `Account::create_thread` or `Account::create_post` created nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum CreateThreadError {
    /// The parent's slowmode for new threads runs; `Store::thread_slowmode` says until when.
    #[error("slowmode: creating threads here has to wait")]
    Slowmode,
    /// The server has as many active threads as it may, or announcement threads.
    #[error("the server has the most active threads it may")]
    TooManyThreads { announcement: bool },
    /// AutoMod refused the name or the thread; `reason` is Discord's message.
    #[error("AutoMod refused the name")]
    NameBlocked { reason: String },
    #[error("Discord wants a name")]
    NameRequired,
    /// AutoMod refused a post's message; `reason` is Discord's message.
    #[error("AutoMod refused the message")]
    MessageBlocked { reason: String },
    /// The forum wants a tag on every post.
    #[error("the forum requires a tag")]
    TagRequired,
    /// The request went out but its answer was lost or didn't read as the thread: it may exist
    /// already. The parent's slowmode for new threads starts as if it did.
    #[error("the thread may have been created")]
    MaybeCreated,
    /// Anything else, also a refusal before asking (`InvalidRequest`) and a captcha.
    #[error("{error}")]
    Request { error: RequestError },
}

impl From<akari_core::CreateThreadError> for CreateThreadError {
    fn from(err: akari_core::CreateThreadError) -> Self {
        use akari_core::CreateThreadError as E;

        match err {
            E::Slowmode => Self::Slowmode,
            E::TooManyThreads { announcement } => Self::TooManyThreads { announcement },
            E::NameBlocked { reason } => Self::NameBlocked { reason },
            E::NameRequired => Self::NameRequired,
            E::MessageBlocked { reason } => Self::MessageBlocked { reason },
            E::TagRequired => Self::TagRequired,
            E::MaybeCreated => Self::MaybeCreated,
            E::Request(error) => Self::Request {
                error: error.into(),
            },
            _ => Self::Request {
                error: RequestError::UnexpectedResponse,
            },
        }
    }
}

/// Why a reaction wasn't added or removed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum ReactionError {
    /// The message has as many different reactions as it may: the official client's "We
    /// appreciate the enthusiasm, but..." alert.
    #[error("the message has too many reactions")]
    TooMany,
    /// The message's author blocked the user; the official client shakes its window.
    #[error("the message's author blocked the user")]
    Blocked,
    /// Discord refused for a missing permission or access, or a timeout.
    #[error("reacting isn't allowed here")]
    Forbidden,
    /// Discord doesn't know the emoji, or the user may not use it.
    #[error("Discord doesn't know the emoji")]
    UnknownEmoji,
    /// Still rate limited after the one retry.
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    /// Anything else, also a refusal before asking (`InvalidRequest`).
    #[error("{error}")]
    Request { error: RequestError },
}

impl From<akari_core::ReactionError> for ReactionError {
    fn from(err: akari_core::ReactionError) -> Self {
        use akari_core::ReactionError as E;

        match err {
            E::TooMany => Self::TooMany,
            E::Blocked => Self::Blocked,
            E::Forbidden => Self::Forbidden,
            E::UnknownEmoji => Self::UnknownEmoji,
            E::RateLimited { retry_after } => Self::RateLimited { retry_after },
            E::Request(error) => Self::Request {
                error: error.into(),
            },
            _ => Self::Request {
                error: RequestError::UnexpectedResponse,
            },
        }
    }
}

/// Why a pin or an unpin didn't happen. The official client has an alert for each when pinning,
/// and one for every failure of an unpin.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum PinError {
    /// The channel has as many pins as it may: "The Pin Broke", with `limit`.
    #[error("the channel has {limit} pins already")]
    TooMany { limit: u32 },
    /// The thread is archived and couldn't be opened first.
    #[error("the thread is archived")]
    Archived,
    #[error("system messages can't be pinned")]
    SystemMessage,
    /// Messages can't be pinned in this channel.
    #[error("messages can't be pinned in this channel")]
    WrongChannel,
    /// A missing permission or access.
    #[error("pinning isn't allowed here")]
    Forbidden,
    /// The message is gone.
    #[error("the message is gone")]
    Gone,
    /// Anything else, also a refusal before asking (`InvalidRequest`); `Discord` has the message
    /// the official client's alert shows.
    #[error("{error}")]
    Request { error: RequestError },
}

impl From<akari_core::PinError> for PinError {
    fn from(err: akari_core::PinError) -> Self {
        use akari_core::PinError as E;

        match err {
            E::TooMany { limit } => Self::TooMany { limit },
            E::Archived => Self::Archived,
            E::SystemMessage => Self::SystemMessage,
            E::WrongChannel => Self::WrongChannel,
            E::Forbidden => Self::Forbidden,
            E::Gone => Self::Gone,
            E::Request(error) => Self::Request {
                error: error.into(),
            },
            _ => Self::Request {
                error: RequestError::UnexpectedResponse,
            },
        }
    }
}

/// Why Discord didn't take an edit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum EditError {
    /// AutoMod refused the new text; `reason` is Discord's message.
    #[error("AutoMod refused the message")]
    MessageBlocked { reason: String },
    /// A published announcement may be edited three times an hour: try again after
    /// `retry_after`.
    #[error("the message was edited as often as Discord allows for now")]
    TooManyEdits { retry_after: Option<Duration> },
    /// Discord refused for a missing permission or access, or for someone else's message.
    #[error("editing this message isn't allowed")]
    Forbidden,
    /// The message was deleted.
    #[error("the message was deleted")]
    Deleted,
    /// Still rate limited after the one retry.
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    /// Anything else, also a refusal before asking (`InvalidRequest`, `TooLong`).
    #[error("{error}")]
    Request { error: RequestError },
}

impl From<akari_core::EditError> for EditError {
    fn from(err: akari_core::EditError) -> Self {
        use akari_core::EditError as E;

        match err {
            E::MessageBlocked { reason } => Self::MessageBlocked { reason },
            E::TooManyEdits { retry_after } => Self::TooManyEdits { retry_after },
            E::Forbidden => Self::Forbidden,
            E::Deleted => Self::Deleted,
            E::RateLimited { retry_after } => Self::RateLimited { retry_after },
            E::Request(error) => Self::Request {
                error: error.into(),
            },
            _ => Self::Request {
                error: RequestError::UnexpectedResponse,
            },
        }
    }
}

/// A request on behalf of an account that Discord didn't fulfil.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum RequestError {
    /// The token is no longer valid; log in again. Later requests fail at once.
    #[error("Discord no longer accepts the token")]
    Unauthorized,
    #[error("rate limited by Discord")]
    RateLimited { retry_after: Option<Duration> },
    /// Discord wants a captcha solved, which Akari doesn't support yet.
    #[error("Discord wants a captcha solved")]
    CaptchaRequired {
        challenge: Box<crate::login::CaptchaChallenge>,
    },
    /// E.g. 50013 Missing Permissions, or 50035 for a message that is too long.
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
    Network { kind: NetworkErrorKind },
    #[error("unexpected response from Discord")]
    UnexpectedResponse,
    /// Longer than `Store::message_length_limit()`, or refused by Discord as too long;
    /// `limit` is Discord's limit then.
    #[error("the message is longer than {limit} characters")]
    TooLong { limit: u32 },
    /// A reply's target is gone: Discord refused the reference. The failed reply stays with
    /// its text, and its target reads as `Deleted`.
    #[error("the message replied to was deleted")]
    ReplyTargetDeleted,
    /// Empty content, a send before the account is online, a retry of a message that isn't
    /// failed, or a reply to a message that may not be answered.
    #[error("invalid request")]
    InvalidRequest,
    /// The account is closed.
    #[error("the account is closed")]
    Closed,
}

impl From<akari_core::RequestError> for RequestError {
    fn from(err: akari_core::RequestError) -> Self {
        use akari_core::RequestError as E;

        match err {
            E::Unauthorized => Self::Unauthorized,
            E::RateLimited { retry_after } => Self::RateLimited { retry_after },
            E::CaptchaRequired(challenge) => Self::CaptchaRequired {
                challenge: Box::new((*challenge).into()),
            },
            E::Discord {
                status,
                code,
                message,
            } => Self::Discord {
                status,
                code,
                message,
            },
            E::ServerError { status } => Self::ServerError { status },
            E::Network(err) => Self::Network {
                kind: err.kind().into(),
            },
            E::TooLong { limit } => Self::TooLong {
                limit: u32::try_from(limit).unwrap_or(u32::MAX),
            },
            E::ReplyTargetDeleted => Self::ReplyTargetDeleted,
            E::UnexpectedResponse => Self::UnexpectedResponse,
            E::InvalidRequest => Self::InvalidRequest,
            E::Closed => Self::Closed,
            _ => Self::UnexpectedResponse,
        }
    }
}

/// Why there is no image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum ImageError {
    /// Discord has no such image; asking again this session fails at once.
    #[error("Discord has no such image")]
    NotFound,
    /// Offline, or the network or Discord failed; asking again later can work, e.g. online.
    #[error("the image can't be loaded now")]
    Unavailable,
    /// More bytes or pixels than Akari shows.
    #[error("the image is too large")]
    TooLarge,
    /// The answer isn't a PNG, GIF, WebP or JPEG image.
    #[error("not an image")]
    NotAnImage,
    /// The store doesn't have the key's message or embed, or the key names nothing.
    #[error("unknown image")]
    UnknownKey,
    /// An image Akari doesn't show yet, such as a Lottie sticker.
    #[error("unsupported image")]
    Unsupported,
    /// The file couldn't be written.
    #[error("the image couldn't be written to disk")]
    Io,
    /// The account is closed.
    #[error("the account is closed")]
    Closed,
    /// `cancel` was called on the pending request before it answered.
    #[error("cancelled")]
    Cancelled,
    /// The request failed inside Akari (a bug: it panicked).
    #[error("the image request failed inside Akari")]
    Failed,
}

impl From<akari_core::media::ImageError> for ImageError {
    fn from(err: akari_core::media::ImageError) -> Self {
        use akari_core::media::ImageError as E;

        match err {
            E::NotFound => Self::NotFound,
            E::Unavailable => Self::Unavailable,
            E::TooLarge => Self::TooLarge,
            E::NotAnImage => Self::NotAnImage,
            E::UnknownKey => Self::UnknownKey,
            E::Unsupported => Self::Unsupported,
            E::Io => Self::Io,
            E::Closed => Self::Closed,
            _ => Self::Unavailable,
        }
    }
}
