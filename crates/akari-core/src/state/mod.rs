//! The account's state as a UI reads it, kept current by the gateway.

pub(crate) mod apply;
mod badges;
mod clock;
mod convert;
mod edits;
mod embeds;
mod events;
mod expressions;
mod media;
pub(crate) mod notifications;
mod order;
mod permissions;
mod picker;
mod reactions;
mod read_states;
mod recent;
mod replies;
mod send;
mod settings;
mod store;
mod threads;
mod types;
mod windows;

pub(crate) use apply::{Applied, Learned, OLDER_PAGE, OlderPage, PageKey, Unread, wall_millis};
pub use badges::{AppBadge, Badge, PostCount};
pub(crate) use edits::EditOutcome;
pub use edits::{EditError, MessageEdit};
pub use embeds::{
    EmbedKind, EmbedMediaRef, EmbedTextRules, ShownEmbed, ShownVideo, embed_text_rules,
};
pub use events::{ConnectionState, StoreEvent};
pub use expressions::{
    EmojiSource, SourceEmoji, SourceGuild, StickerDetails, StickerOrigin, StickerPack,
};
pub(crate) use media::AgeAgreements;
pub use media::{AgeGate, AttachmentDisplay, MediaCover, ShownAttachment};
pub use notifications::{NotificationBody, NotificationKind, NotificationRecord};
pub use order::display_order;
pub use picker::{CustomEmoji, EmojiAccess, EmojiSection, PickerEmoji, RECENT_REACTIONS};
pub(crate) use reactions::shared as shared_reactions;
pub use reactions::{Reaction, ReactionEmoji};
pub use read_states::ReadState;
pub(crate) use read_states::{Ack, AckBody, ReadStates};
pub(crate) use recent::{ReactionUse, ReactionUses};
pub use replies::{ReplyPreview, ReplyTarget, ReplyTo};
pub(crate) use send::limit_in;
pub use send::{Slowmode, message_length};
pub use settings::{
    ChannelSettings, DisplaySettings, ExplicitContentFilter, ExplicitContentSettings, Folder,
    GuildSettings, NotificationLevel, Redaction, ServerListItem, SpoilerSetting, StickerAnimation,
    Unreads,
};
pub(crate) use settings::{FolderEntry, UserSettings};
pub use store::{Store, Subscription};
#[cfg(test)]
pub(crate) use store::{deadline_reads, deadline_reads_reset};
pub use types::*;
pub(crate) use windows::{
    CachedMessages, CachedTargets, CachedWindow, Cursor, DEFAULT_LIMITS, LoadKind, LoadTicket,
    MENTIONS_PAGE, MentionsAsk, MentionsLoad, Outgoing, PINS_PAGE, PinsAsk, PinsLoad, StarterFetch,
    WindowLimits,
};
pub use windows::{
    MentionsFilter, MentionsPage, MentionsState, MessageWindow, PinnedMessage, PinsPage, PinsState,
};
