use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akari_core::model::{
    AttachmentId, ChannelId, ChannelType, EmojiId, GuildId, MessageId, MessageType, PremiumType,
    StickerFormatType, StickerId, StickerPackId, TagId, Timestamp, UserId,
};
use akari_core::state;

use crate::embeds::{Embed, RichText};
use crate::errors::{EditError, GatewayError};
use crate::formatted::FormattedText;
use crate::images::ImageKey;

/// A user, as the current user, a DM recipient or a message author.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub global_name: Option<String>,
    /// The global name, or the username if there is none.
    pub display_name: String,
    pub bot: bool,
    pub system: bool,
    /// The avatar to show: the user's own, or one of Discord's default avatars (every view
    /// asks for it the same way).
    pub avatar: ImageKey,
}

impl From<&state::User> for User {
    fn from(user: &state::User) -> Self {
        Self {
            id: user.id,
            username: user.username.to_string(),
            global_name: user.global_name.as_deref().map(str::to_owned),
            display_name: user.display_name().to_owned(),
            bot: user.bot,
            system: user.system,
            avatar: user.avatar_key().into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Guild {
    pub id: GuildId,
    pub name: String,
    /// `None` without an icon: the host shows the name's initials.
    #[uniffi(default = None)]
    pub icon: Option<ImageKey>,
}

impl From<&state::Guild> for Guild {
    fn from(guild: &state::Guild) -> Self {
        Self {
            id: guild.id,
            name: guild.name.to_string(),
            icon: guild.icon_key().map(Into::into),
        }
    }
}

/// One entry of the server list, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerListItem {
    Guild { guild_id: GuildId },
    Folder { folder: Folder },
}

impl ServerListItem {
    // `None` for a kind of entry the bindings don't know yet.
    pub(crate) fn new(item: &state::ServerListItem) -> Option<Self> {
        Some(match item {
            state::ServerListItem::Guild(guild_id) => Self::Guild {
                guild_id: *guild_id,
            },
            state::ServerListItem::Folder(folder) => Self::Folder {
                folder: Folder {
                    id: folder.id,
                    name: folder.name.as_deref().map(str::to_owned),
                    color: folder.color,
                    guild_ids: folder.guilds.to_vec(),
                },
            },
            _ => return None,
        })
    }
}

/// A server folder from the user's settings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Folder {
    pub id: i64,
    /// `None` when the user named it nothing: show its servers' names.
    pub name: Option<String>,
    /// 0xRRGGBB; `None` for the default color.
    pub color: Option<u32>,
    pub guild_ids: Vec<GuildId>,
}

/// What a list shows for a channel, a guild or (added up by the host) a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Badge {
    /// Shows as unread: the white dot or pill, a bright row.
    pub unread: bool,
    /// The red count, shown also when muted.
    pub mentions: u32,
    /// A forum's or media channel's count beside its name; `None` shows nothing (as while
    /// muted).
    #[uniffi(default = None)]
    pub posts: Option<PostCount>,
}

/// What a forum's row counts beside its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PostCount {
    /// "N New", in the brand color: posts the user neither joined nor opened since the forum's
    /// ack, when its unread setting is All Messages.
    New { count: u32 },
    /// Posts with unread activity after the forum's ack, in the muted color.
    Unread { count: u32 },
}

impl From<state::Badge> for Badge {
    fn from(badge: state::Badge) -> Self {
        Self {
            unread: badge.unread,
            mentions: badge.mentions,
            posts: match badge.posts {
                state::PostCount::New(count) => Some(PostCount::New { count }),
                state::PostCount::Unread(count) => Some(PostCount::Unread { count }),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ChannelBadge {
    pub channel_id: ChannelId,
    pub badge: Badge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct GuildBadge {
    pub guild_id: GuildId,
    pub badge: Badge,
}

/// Where the user stopped reading a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ReadState {
    /// The last acknowledged message; `None` when nothing is read yet.
    pub acked: Option<MessageId>,
    pub mentions: u32,
    /// Akari started it because Discord sent none: `acked` isn't a message the user read.
    pub estimated: bool,
}

impl From<state::ReadState> for ReadState {
    fn from(state: state::ReadState) -> Self {
        Self {
            acked: state.acked,
            mentions: state.mentions,
            estimated: state.estimated,
        }
    }
}

/// The user's notification settings for a guild, or for DMs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GuildSettings {
    /// Muted when it was read. `GuildSettingsChanged` follows when a timed mute ends.
    pub muted: bool,
    /// When the mute ends; `None` when it lasts until unmuted, or nothing is muted.
    pub mute_ends_at: Option<SystemTime>,
    /// @everyone and @here.
    pub suppress_everyone: bool,
    pub suppress_roles: bool,
    pub hide_muted_channels: bool,
}

impl GuildSettings {
    pub(crate) fn new(settings: &state::GuildSettings, muted: bool) -> Self {
        Self {
            muted,
            mute_ends_at: settings.mute_ends.filter(|_| muted).map(system_time),
            suppress_everyone: settings.suppress_everyone,
            suppress_roles: settings.suppress_roles,
            hide_muted_channels: settings.hide_muted_channels,
        }
    }
}

/// How media shows and animates, from the user's settings (`text_and_images`); Discord's
/// defaults where the user set nothing. `DisplaySettingsChanged` says to read it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct DisplaySettings {
    pub render_spoilers: SpoilerSetting,
    /// Show the ALT button on media with a description.
    pub view_image_descriptions: bool,
    /// Show attachments' media inline.
    pub inline_attachment_media: bool,
    /// Show linked media inline.
    pub inline_embed_media: bool,
    /// Play GIFs while the app is focused.
    pub gif_auto_play: bool,
    pub render_embeds: bool,
    /// Show the reactions under messages and the ways to react to them ("Show emoji reactions");
    /// a forum's cards and a post's bar keep theirs.
    pub render_reactions: bool,
    pub animate_emoji: bool,
    pub animate_stickers: StickerAnimation,
    pub explicit_content_filter: ExplicitContentFilter,
    pub explicit_content: ExplicitContentSettings,
    pub gore: ExplicitContentSettings,
    pub self_harm: ExplicitContentSettings,
}

/// When spoilers are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SpoilerSetting {
    Always,
    /// Discord's default.
    OnClick,
    /// Always for those with Manage Messages.
    IfModerator,
}

/// When stickers animate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StickerAnimation {
    /// Discord's default.
    Always,
    /// While the message is hovered.
    OnInteraction,
    Never,
}

/// The legacy explicit content filter, which decides the per-context defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ExplicitContentFilter {
    Disabled,
    /// Discord's default.
    NonFriends,
    All,
}

/// How flagged media is shown in each context; `Unset` leaves it to the filter's defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ExplicitContentSettings {
    pub guilds: Redaction,
    pub friend_dm: Redaction,
    pub non_friend_dm: Redaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Redaction {
    Unset,
    Show,
    Blur,
    Block,
}

impl From<state::DisplaySettings> for DisplaySettings {
    fn from(display: state::DisplaySettings) -> Self {
        let redactions = |settings: state::ExplicitContentSettings| ExplicitContentSettings {
            guilds: settings.guilds.into(),
            friend_dm: settings.friend_dm.into(),
            non_friend_dm: settings.non_friend_dm.into(),
        };
        Self {
            render_spoilers: match display.render_spoilers {
                state::SpoilerSetting::Always => SpoilerSetting::Always,
                state::SpoilerSetting::IfModerator => SpoilerSetting::IfModerator,
                _ => SpoilerSetting::OnClick,
            },
            view_image_descriptions: display.view_image_descriptions,
            inline_attachment_media: display.inline_attachment_media,
            inline_embed_media: display.inline_embed_media,
            gif_auto_play: display.gif_auto_play,
            render_embeds: display.render_embeds,
            render_reactions: display.render_reactions,
            animate_emoji: display.animate_emoji,
            animate_stickers: match display.animate_stickers {
                state::StickerAnimation::OnInteraction => StickerAnimation::OnInteraction,
                state::StickerAnimation::Never => StickerAnimation::Never,
                _ => StickerAnimation::Always,
            },
            explicit_content_filter: match display.explicit_content_filter {
                state::ExplicitContentFilter::Disabled => ExplicitContentFilter::Disabled,
                state::ExplicitContentFilter::All => ExplicitContentFilter::All,
                _ => ExplicitContentFilter::NonFriends,
            },
            explicit_content: redactions(display.explicit_content),
            gore: redactions(display.gore),
            self_harm: redactions(display.self_harm),
        }
    }
}

impl From<state::Redaction> for Redaction {
    fn from(redaction: state::Redaction) -> Self {
        match redaction {
            state::Redaction::Show => Self::Show,
            state::Redaction::Blur => Self::Blur,
            state::Redaction::Block => Self::Block,
            _ => Self::Unset,
        }
    }
}

/// A guild channel, category, thread, DM or group DM.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Channel {
    pub id: ChannelId,
    pub kind: ChannelType,
    /// `None` for DMs and group DMs.
    pub guild_id: Option<GuildId>,
    /// A guild channel's category, or a thread's parent channel.
    pub parent_id: Option<ChannelId>,
    /// `None` for DMs.
    pub name: Option<String>,
    pub position: i32,
    pub topic: Option<String>,
    pub nsfw: bool,
    /// Slowmode in seconds.
    pub rate_limit_per_user: u32,
    /// DM and group DM recipients without the current user; see `Store::user`.
    pub recipient_ids: Vec<UserId>,
    /// A group DM's icon; `None` without one.
    #[uniffi(default = None)]
    pub icon: Option<ImageKey>,
    /// Set for threads.
    pub thread: Option<ThreadInfo>,
    /// Set for forum and media channels.
    #[uniffi(default = None)]
    pub forum: Option<ForumSettings>,
}

/// What a forum or media channel sets for its posts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForumSettings {
    pub tags: Vec<ForumTag>,
    /// The reaction a post's card offers before it has any; a custom one the user may not use is
    /// left out.
    pub default_reaction: Option<TagEmoji>,
    /// The default reaction's custom emoji, also when `default_reaction` leaves it out: the offer
    /// then follows the user's servers, their emoji and the user's roles.
    #[uniffi(default = None)]
    pub default_reaction_id: Option<EmojiId>,
    /// The post list's order, view and tag matching until the user picks others.
    pub sort: ForumSort,
    pub layout: ForumLayout,
    pub tag_matching: TagMatching,
    /// Slowmode in seconds for the messages of a new post.
    pub post_slowmode: u32,
    /// What a new post's message starts with.
    pub template: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForumTag {
    pub id: TagId,
    pub name: String,
    /// Only members who can manage threads apply it.
    pub moderated: bool,
    pub emoji: Option<TagEmoji>,
}

/// A tag's or a default reaction's emoji.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TagEmoji {
    Custom {
        id: EmojiId,
        name: Option<String>,
        animated: bool,
        key: ImageKey,
    },
    Unicode {
        emoji: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum ForumSort {
    /// The newest message first.
    #[default]
    LatestActivity,
    /// The newest post first.
    CreationDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum ForumLayout {
    #[default]
    List,
    Gallery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum TagMatching {
    /// A post with any of the tags.
    #[default]
    Some,
    /// A post with all of them.
    All,
}

/// How the forum's page shows its posts.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct ForumView {
    pub sort: ForumSort,
    /// Only posts with these tags; none for every post.
    pub tags: Vec<TagId>,
    pub matching: TagMatching,
}

impl From<&ForumView> for state::ForumView {
    fn from(view: &ForumView) -> Self {
        state::ForumView::new(
            match view.sort {
                ForumSort::LatestActivity => state::ForumSort::LatestActivity,
                ForumSort::CreationDate => state::ForumSort::CreationDate,
            },
            view.tags.clone().into(),
            match view.matching {
                TagMatching::Some => state::TagMatching::Some,
                TagMatching::All => state::TagMatching::All,
            },
        )
    }
}

/// A forum's page: see `Store::forum_posts`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForumPosts {
    /// Active posts, pinned first, then by the view's sort; frozen while the forum is open.
    pub active: Vec<ChannelId>,
    /// Archived posts the loaded pages reach, by the view's sort.
    pub archived: Vec<ChannelId>,
    pub older: OlderThreads,
    /// Others' posts created since the list last refreshed: the "N New Posts" pill.
    pub new_posts: u32,
}

impl From<state::ForumPosts> for ForumPosts {
    fn from(posts: state::ForumPosts) -> Self {
        let ids = |posts: Vec<Arc<state::Channel>>| posts.iter().map(|post| post.id).collect();
        Self {
            active: ids(posts.active),
            archived: ids(posts.archived),
            older: older(posts.older),
            new_posts: posts.new_posts,
        }
    }
}

fn tag_emoji(emoji: &state::TagEmoji) -> Option<TagEmoji> {
    match emoji {
        state::TagEmoji::Custom(id) => Some(TagEmoji::Custom {
            id: *id,
            name: None,
            animated: false,
            key: emoji.image_key()?.into(),
        }),
        state::TagEmoji::Unicode(emoji) => Some(TagEmoji::Unicode {
            emoji: emoji.to_string(),
        }),
        _ => None,
    }
}

fn offered_reaction(emoji: state::ReactionEmoji) -> Option<TagEmoji> {
    match emoji.id {
        Some(id) => Some(TagEmoji::Custom {
            id,
            name: emoji.name.map(String::from),
            animated: emoji.animated,
            key: ImageKey::Emoji {
                emoji_id: id,
                animated: emoji.animated,
            },
        }),
        None => emoji.name.map(|emoji| TagEmoji::Unicode {
            emoji: emoji.into(),
        }),
    }
}

fn forum_settings(
    settings: &state::ForumSettings,
    default_reaction: Option<state::ReactionEmoji>,
) -> ForumSettings {
    ForumSettings {
        tags: settings
            .tags
            .iter()
            .map(|tag| ForumTag {
                id: tag.id,
                name: tag.name.to_string(),
                moderated: tag.moderated,
                emoji: tag.emoji.as_ref().and_then(tag_emoji),
            })
            .collect(),
        default_reaction: default_reaction.and_then(offered_reaction),
        default_reaction_id: match settings.default_reaction {
            Some(state::TagEmoji::Custom(id)) => Some(id),
            _ => None,
        },
        sort: match settings.sort {
            state::ForumSort::CreationDate => ForumSort::CreationDate,
            _ => ForumSort::LatestActivity,
        },
        layout: match settings.layout {
            state::ForumLayout::Gallery => ForumLayout::Gallery,
            _ => ForumLayout::List,
        },
        tag_matching: match settings.tag_matching {
            state::TagMatching::All => TagMatching::All,
            _ => TagMatching::Some,
        },
        post_slowmode: settings.post_slowmode,
        template: settings.template.as_deref().map(str::to_owned),
    }
}

/// A thread's state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadInfo {
    /// The user is a member; only joined threads are listed.
    pub joined: bool,
    /// Closed: it can be opened, and sending reopens it.
    pub archived: bool,
    /// Only moderators can send.
    pub locked: bool,
    /// Only its members and moderators see it.
    pub private: bool,
    /// As the store keeps it: moved by every message in the thread and every delete, which
    /// `MessageUpdated` for its box's row reports, not `ChannelUpdated`.
    pub message_count: Option<u32>,
    /// Who started it.
    pub owner_id: Option<UserId>,
    /// Its newest message, moved by every message in it.
    pub last_message_id: Option<MessageId>,
    /// `None` for threads created before 2022-01-09.
    pub created_at: Option<SystemTime>,
    pub member_count: Option<u32>,
    /// Some of its members, as Discord picks them, for a row of faces; empty for a thread
    /// restored from the disk cache until Discord sends it again.
    pub member_ids_preview: Vec<UserId>,
    /// When it was last archived or unarchived.
    pub archived_at: SystemTime,
    /// A forum post's tags.
    #[uniffi(default = [])]
    pub applied_tags: Vec<TagId>,
    /// Every message ever sent in it, deleted ones included.
    #[uniffi(default = None)]
    pub total_message_sent: Option<u32>,
    /// A forum post pinned to the top of its forum.
    #[uniffi(default = false)]
    pub pinned: bool,
}

/// What a channel's Threads browser lists: see `Store::thread_browser`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadBrowser {
    /// Active threads the user joined, the newest message first.
    pub joined: Vec<ChannelId>,
    /// Active threads the user hasn't joined, the newest message first.
    pub others: Vec<ChannelId>,
    /// Archived threads the loaded pages reach, the newest message first.
    pub archived: Vec<ChannelId>,
    pub older: OlderThreads,
}

/// Where loading a channel's archived threads stands in this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OlderThreads {
    NotLoaded,
    Loading,
    /// Discord has more: `Account::load_older_threads` loads the next page.
    More,
    All,
    /// Nothing more until the next connection.
    Failed,
}

impl From<state::ThreadBrowser> for ThreadBrowser {
    fn from(browser: state::ThreadBrowser) -> Self {
        let ids =
            |threads: Vec<Arc<state::Channel>>| threads.iter().map(|thread| thread.id).collect();
        Self {
            joined: ids(browser.joined),
            others: ids(browser.others),
            archived: ids(browser.archived),
            older: older(browser.older),
        }
    }
}

fn older(older: state::OlderThreads) -> OlderThreads {
    match older {
        state::OlderThreads::NotLoaded => OlderThreads::NotLoaded,
        state::OlderThreads::Loading => OlderThreads::Loading,
        state::OlderThreads::More => OlderThreads::More,
        state::OlderThreads::All => OlderThreads::All,
        _ => OlderThreads::Failed,
    }
}

impl Channel {
    pub(crate) fn from_store(channel: &state::Channel, store: &state::Store) -> Self {
        Self {
            id: channel.id,
            kind: channel.kind,
            guild_id: channel.guild_id,
            parent_id: channel.parent_id,
            name: channel.name.as_deref().map(str::to_owned),
            position: channel.position,
            topic: channel.topic.as_deref().map(str::to_owned),
            nsfw: channel.nsfw,
            rate_limit_per_user: channel.rate_limit_per_user,
            recipient_ids: channel.recipients.to_vec(),
            icon: channel.icon_key().map(Into::into),
            thread: channel.thread.as_deref().map(|info| ThreadInfo {
                joined: info.joined(),
                archived: info.archived,
                locked: info.locked,
                private: channel.kind == ChannelType::PrivateThread,
                message_count: info.message_count,
                owner_id: channel.owner_id,
                last_message_id: channel.last_message_id.map(|id| id.cast()),
                created_at: info.create_timestamp.map(system_time),
                member_count: info.member_count,
                member_ids_preview: info.member_ids_preview.to_vec(),
                archived_at: system_time(info.archive_timestamp),
                applied_tags: info.applied_tags.to_vec(),
                total_message_sent: info.total_message_sent,
                pinned: channel.is_pinned(),
            }),
            forum: channel
                .forum
                .as_deref()
                .map(|settings| forum_settings(settings, store.forum_default_reaction(channel.id))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Message {
    pub id: MessageId,
    pub channel_id: ChannelId,
    pub kind: MessageType,
    pub author: User,
    /// Sent by a webhook; the author is then not a real user.
    pub from_webhook: bool,
    pub content: String,
    pub timestamp: SystemTime,
    pub edited_timestamp: Option<SystemTime>,
    pub pinned: bool,
    pub mention_everyone: bool,
    /// In the order they show: the mosaic's images and videos, then the files.
    pub attachments: Vec<Attachment>,
    /// A media post's tile, on its first message: the attachment Discord marks as the
    /// thumbnail, never among `attachments`.
    #[uniffi(default = None)]
    pub thumbnail: Option<Attachment>,
    /// The channel's spoilers show without a click (`render_spoilers`).
    #[uniffi(default = false)]
    pub spoilers_shown: bool,
    /// In the order they show, after Discord's merge and filters.
    pub embeds: Vec<Embed>,
    /// The content is one link that the one embed shows alone as an image or GIF: Discord
    /// hides the text.
    #[uniffi(default = false)]
    pub hides_content: bool,
    pub stickers: Vec<Sticker>,
    /// Laid out with Components V2, which Akari can't show yet; such a message has no content.
    pub components_v2: bool,
    pub delivery: Delivery,
    pub formatted: FormattedText,
    /// Mentions the current user, by ID, @everyone or @here, or a role of theirs.
    pub mentions_me: bool,
    /// What a reply, pin, crosspost, forward or thread notice points at; a "started a thread"
    /// message's `channel_id` is its thread.
    pub reference: Option<MessageReference>,
    /// A thread was started from this message.
    pub has_thread: bool,
    /// The users it mentions, in Discord's order: a system message's other person.
    pub mentions: Vec<User>,
    /// A CALL or VOICE_SESSION message's call.
    pub call: Option<MessageCall>,
    pub role_subscription: Option<RoleSubscription>,
    /// A PURCHASE_NOTIFICATION's product.
    pub purchased_product: Option<String>,
    /// Who added a bot, on the bot's USER_JOIN.
    pub actor: Option<User>,
    /// The app a GUILD_APPLICATION_PREMIUM_SUBSCRIPTION upgraded.
    pub application_name: Option<String>,
    /// A poll result's or an AutoMod alert's first embed's fields, which their lines read.
    pub embed_fields: Vec<EmbedField>,
    /// The first embed's title, which names a thread started from the message.
    #[uniffi(default = None)]
    pub embed_title: Option<String>,
    /// The message a reply or a context-menu command's result answers; `None` for every other
    /// kind.
    #[uniffi(default = None)]
    pub replied_to: Option<RepliedTo>,
    /// The user's own edit while Discord hasn't taken it: `content` and `formatted` are the
    /// saved text while it is `Pending`, Discord's again once it `Failed`.
    #[uniffi(default = None)]
    pub edit: Option<MessageEdit>,
    /// The user's delete waits for Discord's answer: dim the row.
    #[uniffi(default = false)]
    pub deleting: bool,
}

/// The user's own edit of a message while Discord hasn't taken it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MessageEdit {
    /// Every place shows the saved text, which Discord hasn't confirmed yet: dim it like a
    /// message being sent.
    Pending,
    /// Discord refused it and the message shows its text as Discord has it. `content` is the
    /// text the user saved, to open the editor with again (and `Account::dismiss_edit` once
    /// taken) along with what `error` says.
    Failed { content: String, error: EditError },
}

impl From<state::MessageEdit> for MessageEdit {
    fn from(edit: state::MessageEdit) -> Self {
        match edit {
            state::MessageEdit::Failed { content, error } => Self::Failed {
                content: content.into(),
                error: error.into(),
            },
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageCall {
    /// The recipients who joined it.
    pub participants: Vec<UserId>,
    /// `None` while it runs.
    pub ended_timestamp: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoleSubscription {
    pub tier_name: String,
    pub total_months_subscribed: u32,
    pub is_renewal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MessageReference {
    pub message_id: Option<MessageId>,
    pub channel_id: Option<ChannelId>,
    pub guild_id: Option<GuildId>,
}

/// What a reply answers: the IDs `Store::reply_target` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct RepliedTo {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    /// The reply mentions the target's author (it pinged them, or names them in its text): the
    /// preview's name gets its "@". False while the target isn't loaded, so read the reply
    /// again on its target's `ReplyTargetChanged`.
    pub mentions_author: bool,
}

/// The message a reply answers: see `Store::reply_target`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ReplyTarget {
    Loaded {
        preview: Box<ReplyPreview>,
    },
    /// Discord says it is gone, or it was deleted since.
    Deleted,
    /// Discord didn't send it along and no load has brought it.
    NotLoaded,
}

/// What a reply's one-line preview shows of the message it answers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReplyPreview {
    /// System kinds have their own wording; `ChatInputCommand` and `ContextMenuCommand` are a
    /// command's result.
    pub kind: MessageType,
    pub author: User,
    /// Sent by a webhook; the author is then not a real user.
    pub from_webhook: bool,
    pub content: String,
    pub edited: bool,
    pub voice_message: bool,
    /// Laid out with Components V2: such a message has no content.
    #[uniffi(default = false)]
    pub components_v2: bool,
    pub has_attachments: bool,
    pub has_embeds: bool,
    pub has_sticker: bool,
    /// A forward: its content is in a snapshot Akari doesn't read.
    pub forwarded: bool,
    /// The content on one line by Discord's rules for a reply's preview: `text` is `content`
    /// with each line break as a space, `formatted` one paragraph at most, without `Break`s,
    /// quotes or lists, a code block as inline code, emoji never jumbo. `None` without content.
    #[uniffi(default = None)]
    pub formatted: Option<RichText>,
}

impl ReplyTarget {
    pub(crate) fn new(target: &state::ReplyTarget, formatted: Option<RichText>) -> Self {
        match target {
            state::ReplyTarget::Loaded(preview) => Self::Loaded {
                preview: Box::new(ReplyPreview {
                    kind: preview.kind,
                    author: User::from(&*preview.author),
                    from_webhook: preview.webhook,
                    content: preview.content.to_string(),
                    edited: preview.edited,
                    voice_message: preview.flags & state::Message::IS_VOICE_MESSAGE != 0,
                    components_v2: preview.flags & state::Message::IS_COMPONENTS_V2 != 0,
                    has_attachments: preview.has_attachments,
                    has_embeds: preview.has_embeds,
                    has_sticker: preview.has_sticker,
                    forwarded: preview.forwarded,
                    formatted,
                }),
            },
            state::ReplyTarget::Deleted => Self::Deleted,
            state::ReplyTarget::NotLoaded => Self::NotLoaded,
        }
    }
}

/// One emoji's reactions on a message.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Reaction {
    pub emoji: ReactionEmoji,
    /// How many users reacted normally.
    pub normal: u32,
    /// How many users super-reacted.
    pub burst: u32,
    /// The current user is among `normal`.
    pub me: bool,
    /// The current user is among `burst`.
    pub me_burst: bool,
}

/// A reaction's emoji: a custom one by its `id`, else a Unicode one by its `name`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReactionEmoji {
    pub id: Option<EmojiId>,
    /// The Unicode emoji itself, or a custom emoji's name; `None` for a deleted custom emoji.
    pub name: Option<String>,
    pub animated: bool,
    /// A custom emoji's image, animated when `animated` says so.
    pub key: Option<ImageKey>,
}

impl From<ReactionEmoji> for state::ReactionEmoji {
    fn from(emoji: ReactionEmoji) -> Self {
        match emoji.id {
            Some(id) => Self::custom(id, emoji.name.as_deref(), emoji.animated),
            None => Self::unicode(emoji.name.as_deref().unwrap_or_default()),
        }
    }
}

/// A page of the users who reacted with an emoji, in Discord's order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReactorsPage {
    pub users: Vec<User>,
    /// Discord filled the page: ask on with the last user's ID as `after`.
    pub has_more: bool,
}

impl From<akari_core::ReactorsPage> for ReactorsPage {
    fn from(page: akari_core::ReactorsPage) -> Self {
        Self {
            users: page.users.iter().map(|user| User::from(&**user)).collect(),
            has_more: page.has_more,
        }
    }
}

impl From<&state::ReactionEmoji> for ReactionEmoji {
    fn from(emoji: &state::ReactionEmoji) -> Self {
        Self {
            id: emoji.id,
            name: emoji.name.as_deref().map(str::to_owned),
            animated: emoji.animated,
            key: emoji.id.map(|emoji_id| ImageKey::Emoji {
                emoji_id,
                animated: emoji.animated,
            }),
        }
    }
}

impl From<&state::Reaction> for Reaction {
    fn from(reaction: &state::Reaction) -> Self {
        Self {
            emoji: (&reaction.emoji).into(),
            normal: reaction.normal,
            burst: reaction.burst,
            me: reaction.me,
            me_burst: reaction.me_burst,
        }
    }
}

/// A message's reactions, for `Store::message_reactions`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageReactions {
    pub message_id: MessageId,
    pub reactions: Vec<Reaction>,
}

/// What the user may do with a message: see `Store::message_actions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MessageActions {
    pub reply: bool,
    /// The reply pings the message's author unless the user turns that off: never for their own.
    pub reply_pings: bool,
    /// The reply bar has the switch for the ping: not in DMs, not for the user's own message.
    pub mention_toggle: bool,
    pub edit: bool,
    /// Without a request for a failed send.
    pub delete: bool,
    /// The message isn't pinned and the user may pin it.
    pub pin: bool,
    /// The message is pinned and the user may unpin it.
    pub unpin: bool,
    /// With an emoji the message doesn't have yet.
    pub react: bool,
    /// Adding and removing the user's own reaction with an emoji the message already has.
    pub toggle_reaction: bool,
    /// Removing others' reactions: one user's, an emoji's, all of them.
    pub remove_reactions: bool,
    pub mark_unread: bool,
    pub copy_link: bool,
    pub create_thread: bool,
    /// The thread started from the message is known and the user may view it.
    pub view_thread: bool,
}

impl From<state::MessageActions> for MessageActions {
    fn from(actions: state::MessageActions) -> Self {
        Self {
            reply: actions.reply,
            reply_pings: actions.reply_pings,
            mention_toggle: actions.mention_toggle,
            edit: actions.edit,
            delete: actions.delete,
            pin: actions.pin,
            unpin: actions.unpin,
            react: actions.react,
            toggle_reaction: actions.toggle_reaction,
            remove_reactions: actions.remove_reactions,
            mark_unread: actions.mark_unread,
            copy_link: actions.copy_link,
            create_thread: actions.create_thread,
            view_thread: actions.view_thread,
        }
    }
}

/// A channel's pinned messages as loaded: see `Store::pins`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PinsPage {
    /// The newest pin first.
    pub items: Vec<PinnedMessage>,
    /// Discord has pins after `items`, or hasn't said yet in this connection which of the last
    /// ones are still pinned: `Account::load_more_pins` asks.
    pub has_more: bool,
    pub state: PinsState,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PinnedMessage {
    pub message: Message,
    /// When it was pinned; for a pin the gateway just brought, this device's clock until Discord
    /// names the time.
    pub pinned_at: SystemTime,
}

/// Where a channel's pins list stands in this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PinsState {
    /// Not asked for in this connection, or Discord named a pin the list couldn't place:
    /// `Account::load_pins` asks. Items shown are kept until the answer replaces them.
    NotLoaded,
    /// A page is on its way.
    Loading,
    /// As Discord listed them, kept current by the gateway.
    Loaded,
    /// The last page failed. Without items it isn't an empty list: nothing it shows is known.
    Failed,
}

impl From<state::PinsState> for PinsState {
    fn from(state: state::PinsState) -> Self {
        match state {
            state::PinsState::Loading => Self::Loading,
            state::PinsState::Loaded => Self::Loaded,
            state::PinsState::Failed => Self::Failed,
            _ => Self::NotLoaded,
        }
    }
}

/// The user's recent mentions as loaded: see `Store::mentions`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MentionsPage {
    /// The newest first, each formatted like a list's row; only those of channels the store has.
    pub items: Vec<Message>,
    /// Discord has more after `items`: `Account::load_more_mentions` asks.
    pub has_more: bool,
    pub state: MentionsState,
    /// The filter the list was asked or kept with.
    pub filter: MentionsFilter,
}

/// Where the recent mentions list stands in this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MentionsState {
    /// Not asked for in this connection or under this filter: `Account::load_mentions` asks.
    /// Items shown are kept until the answer replaces them.
    NotLoaded,
    /// A page is on its way.
    Loading,
    /// As Discord listed them, kept current by the gateway.
    Loaded,
    /// The last page failed. Without items it isn't an empty list: nothing it shows is known.
    Failed,
}

impl From<state::MentionsState> for MentionsState {
    fn from(state: state::MentionsState) -> Self {
        match state {
            state::MentionsState::Loading => Self::Loading,
            state::MentionsState::Loaded => Self::Loaded,
            state::MentionsState::Failed => Self::Failed,
            _ => Self::NotLoaded,
        }
    }
}

/// The inbox's filter menu, which the host keeps on the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MentionsFilter {
    /// "Include @everyone mentions".
    pub everyone: bool,
    /// "Include @role mentions".
    pub roles: bool,
    /// "Include all servers" off: only this server's mentions; `None` for all.
    pub guild_id: Option<GuildId>,
}

impl From<state::MentionsFilter> for MentionsFilter {
    fn from(filter: state::MentionsFilter) -> Self {
        Self {
            everyone: filter.everyone,
            roles: filter.roles,
            guild_id: filter.guild,
        }
    }
}

impl From<MentionsFilter> for state::MentionsFilter {
    fn from(filter: MentionsFilter) -> Self {
        Self::new(filter.everyone, filter.roles, filter.guild_id)
    }
}

/// A forum post's first message, for its card: see `Store::post_preview`.
// Copied across once per read; UniFFI can't lower a boxed record.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PostPreview {
    Loaded {
        message: Message,
    },
    /// Discord says the first message is gone: "Original message was deleted".
    Deleted,
}

/// A forum post's new messages, for its card's "(N New)": see `Store::post_new_counts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PostNewCount {
    pub post_id: ChannelId,
    /// `None`: not known, or none to count; the card says "1+".
    pub count: Option<u32>,
}

impl From<state::PostNewCount> for PostNewCount {
    fn from(count: state::PostNewCount) -> Self {
        Self {
            post_id: count.post,
            count: count.count,
        }
    }
}

/// A thread's first message when it started from a message in its parent channel.
// Copied across once per read; UniFFI can't lower a boxed record.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum StarterMessage {
    /// The parent channel's message the thread started from.
    Loaded { message: Message },
    /// Akari is fetching it; nothing to show yet. `MessageUpdated` for the thread's first
    /// message says when to read it again.
    Loading,
    /// Deleted, or the user can't read it.
    Unavailable,
    /// Akari's fetch failed; the thread's next page asks again. Shows as `Unavailable`.
    Failed,
}

impl Message {
    pub(crate) fn new(
        message: &state::Message,
        formatted: FormattedText,
        mentions_me: bool,
        (shown, thumbnail): (Vec<state::ShownAttachment>, Option<state::ShownAttachment>),
        spoilers_shown: bool,
        embeds: Vec<Embed>,
        hides_content: bool,
    ) -> Self {
        let system = message.system.as_deref();
        Self {
            id: message.id,
            channel_id: message.channel_id,
            kind: message.kind,
            author: User::from(&*message.author),
            from_webhook: message.webhook_id.is_some(),
            content: message.content.to_string(),
            timestamp: system_time(message.timestamp),
            edited_timestamp: message.edited_timestamp.map(system_time),
            pinned: message.pinned,
            mention_everyone: message.mention_everyone,
            attachments: shown
                .into_iter()
                .filter_map(|shown| Attachment::new(message, shown))
                .collect(),
            thumbnail: thumbnail.and_then(|shown| Attachment::new(message, shown)),
            spoilers_shown,
            embeds,
            hides_content,
            stickers: message.stickers.iter().map(Sticker::from).collect(),
            components_v2: message.uses_components_v2(),
            delivery: message.delivery.into(),
            formatted,
            mentions_me,
            reference: message
                .reference
                .as_deref()
                .map(|reference| MessageReference {
                    message_id: reference.message_id,
                    channel_id: reference.channel_id,
                    guild_id: reference.guild_id,
                }),
            has_thread: message.has_thread(),
            mentions: message
                .mentions
                .iter()
                .map(|user| User::from(&**user))
                .collect(),
            call: system
                .and_then(|system| system.call.as_ref())
                .map(|call| MessageCall {
                    participants: call.participants.to_vec(),
                    ended_timestamp: call.ended_timestamp.map(system_time),
                }),
            role_subscription: system
                .and_then(|system| system.role_subscription.as_ref())
                .map(|data| RoleSubscription {
                    tier_name: data.tier_name.to_string(),
                    total_months_subscribed: data.total_months_subscribed,
                    is_renewal: data.is_renewal,
                }),
            purchased_product: system
                .and_then(|system| system.purchased_product.as_deref())
                .map(str::to_owned),
            actor: system
                .and_then(|system| system.actor.as_deref())
                .map(User::from),
            application_name: system
                .and_then(|system| system.application_name.as_deref())
                .map(str::to_owned),
            embed_fields: message
                .system_embed_fields()
                .iter()
                .map(|field| EmbedField {
                    name: field.name.to_string(),
                    value: field.value.to_string(),
                })
                .collect(),
            embed_title: message
                .embeds
                .first()
                .and_then(|embed| embed.title.as_deref())
                .map(str::to_owned),
            replied_to: None,
            edit: None,
            deleting: false,
        }
    }
}

pub(crate) fn system_time(timestamp: Timestamp) -> SystemTime {
    let millis = timestamp.unix_millis();
    let offset = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + offset
    } else {
        UNIX_EPOCH - offset
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Attachment {
    pub id: AttachmentId,
    pub filename: String,
    /// The name without its extension, when Discord had to change the file's name.
    pub title: Option<String>,
    /// Alt text.
    pub description: Option<String>,
    pub content_type: Option<String>,
    /// Bytes.
    pub size: u64,
    pub kind: AttachmentKind,
    /// Pixels; 0 when Discord doesn't say.
    pub width: u32,
    pub height: u32,
    /// A thumbhash for `placeholder_image` while the image loads.
    pub placeholder: Option<String>,
    /// Marked a spoiler; `cover` says whether it is covered now.
    pub spoiler: bool,
    /// A GIF, or an animated WebP or AVIF: it plays by the motion policy.
    pub animated: bool,
    /// The image, a video's poster.
    pub key: ImageKey,
    pub display: AttachmentDisplay,
    pub cover: Option<MediaCover>,
}

impl Attachment {
    fn new(message: &state::Message, shown: state::ShownAttachment) -> Option<Self> {
        let attachment = message.attachments.get(shown.index)?;
        Some(Self {
            id: attachment.id,
            filename: attachment.filename.to_string(),
            title: attachment.title.as_deref().map(str::to_owned),
            description: attachment.description.as_deref().map(str::to_owned),
            content_type: attachment.content_type.as_deref().map(str::to_owned),
            size: attachment.size,
            kind: attachment.kind().into(),
            width: attachment.width.unwrap_or(0),
            height: attachment.height.unwrap_or(0),
            placeholder: attachment.placeholder.as_deref().map(str::to_owned),
            spoiler: attachment.is_spoiler(),
            animated: attachment.is_animated(),
            key: ImageKey::Attachment {
                channel_id: message.channel_id,
                message_id: message.id,
                attachment_id: attachment.id,
            },
            display: shown.display.into(),
            cover: shown.cover.map(MediaCover::from),
        })
    }
}

/// What an attachment is, by its file name's extension as the official client decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AttachmentKind {
    Image,
    Video,
    Audio,
    File,
}

impl From<state::AttachmentKind> for AttachmentKind {
    fn from(kind: state::AttachmentKind) -> Self {
        match kind {
            state::AttachmentKind::Image => Self::Image,
            state::AttachmentKind::Video => Self::Video,
            state::AttachmentKind::Audio => Self::Audio,
            _ => Self::File,
        }
    }
}

/// Where an attachment shows: in the message's mosaic, or as a file row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AttachmentDisplay {
    Media,
    File,
}

impl From<state::AttachmentDisplay> for AttachmentDisplay {
    fn from(display: state::AttachmentDisplay) -> Self {
        match display {
            state::AttachmentDisplay::Media => Self::Media,
            _ => Self::File,
        }
    }
}

/// Why media is covered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MediaCover {
    /// Flagged by Discord's scan where the user's settings cover it; the user can show it and
    /// hide it again.
    Sensitive,
    /// Waiting for Discord's scan, at most about 3 s: a black box.
    Pending,
    /// A click shows it for the session.
    Spoiler,
}

impl From<state::MediaCover> for MediaCover {
    fn from(cover: state::MediaCover) -> Self {
        match cover {
            state::MediaCover::Sensitive => Self::Sensitive,
            state::MediaCover::Pending => Self::Pending,
            _ => Self::Spoiler,
        }
    }
}

/// Whether a channel's messages wait behind the age gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AgeGate {
    Open,
    /// The user can continue, which opens the server's age-restricted channels; `server`: the
    /// whole server is age-restricted.
    Ask {
        server: bool,
    },
    /// Discord knows the user is under 18.
    TooYoung {
        server: bool,
    },
}

impl From<state::AgeGate> for AgeGate {
    fn from(gate: state::AgeGate) -> Self {
        match gate {
            state::AgeGate::Ask { server } => Self::Ask { server },
            state::AgeGate::TooYoung { server } => Self::TooYoung { server },
            _ => Self::Open,
        }
    }
}

/// A sticker a message carries; `key` is its image in its format (asking for a Lottie
/// sticker's fails with `Unsupported`: no renderer yet).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Sticker {
    pub id: StickerId,
    pub name: String,
    pub format: StickerFormatType,
    pub key: ImageKey,
}

impl From<&state::Sticker> for Sticker {
    fn from(sticker: &state::Sticker) -> Self {
        Self {
            id: sticker.id,
            name: sticker.name.to_string(),
            format: sticker.format,
            key: sticker.image_key().into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Delivery {
    Sent,
    /// Sent, not confirmed yet; the ID is provisional.
    Pending,
    /// Discord didn't take it; retry or discard it.
    Failed,
}

impl From<state::Delivery> for Delivery {
    fn from(delivery: state::Delivery) -> Self {
        match delivery {
            state::Delivery::Pending => Self::Pending,
            state::Delivery::Failed => Self::Failed,
            _ => Self::Sent,
        }
    }
}

/// A channel's slowmode as it applies to the current user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Slowmode {
    pub interval: Duration,
    /// The user's permissions bypass it.
    pub exempt: bool,
    /// When the user may send again; `None` when they may now.
    pub until: Option<SystemTime>,
}

/// What the user may post in a forum or media channel.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct PostCreation {
    pub allowed: bool,
    /// The forum's tags the user may apply, in its order.
    pub tags: Vec<TagId>,
    /// A post needs at least one tag.
    pub requires_tag: bool,
}

impl From<state::PostCreation> for PostCreation {
    fn from(creation: state::PostCreation) -> Self {
        Self {
            allowed: creation.allowed,
            tags: creation.tags,
            requires_tag: creation.requires_tag,
        }
    }
}

/// Which threads the user may create in a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct ThreadCreation {
    pub public: bool,
    /// Only in text channels.
    pub private: bool,
}

impl From<state::ThreadCreation> for ThreadCreation {
    fn from(creation: state::ThreadCreation) -> Self {
        Self {
            public: creation.public,
            private: creation.private,
        }
    }
}

impl From<state::Slowmode> for Slowmode {
    fn from(slowmode: state::Slowmode) -> Self {
        Self {
            interval: slowmode.interval,
            exempt: slowmode.exempt,
            until: slowmode.until,
        }
    }
}

/// The message IDs and state of a viewed channel.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageWindow {
    /// Oldest first, without gaps.
    pub message_ids: Vec<MessageId>,
    /// Our pending and failed messages, in send order, shown after `message_ids`.
    pub pending_ids: Vec<MessageId>,
    /// Ends with the channel's newest message.
    pub latest: bool,
    /// Starts with the channel's first message.
    pub oldest: bool,
    /// A new session may have missed changes; a refresh is under way.
    pub stale: bool,
}

impl From<&state::MessageWindow> for MessageWindow {
    fn from(window: &state::MessageWindow) -> Self {
        let ids =
            |messages: &[Arc<state::Message>]| messages.iter().map(|message| message.id).collect();
        Self {
            message_ids: ids(&window.messages),
            pending_ids: ids(&window.pending),
            latest: window.latest,
            oldest: window.oldest,
            stale: window.stale,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    /// Before `connect()`, or after `disconnect()`.
    Offline,
    /// Connecting, resuming, or waiting to reconnect.
    Connecting,
    /// A session is ready.
    Online,
    /// Closed by `close()`, or by a fatal error; `AuthenticationFailed` means the user has to
    /// log in again.
    Closed { error: Option<GatewayError> },
}

impl From<&state::ConnectionState> for ConnectionState {
    fn from(state: &state::ConnectionState) -> Self {
        match state {
            state::ConnectionState::Offline => Self::Offline,
            state::ConnectionState::Connecting => Self::Connecting,
            state::ConnectionState::Online => Self::Online,
            state::ConnectionState::Closed { error } => Self::Closed {
                error: error.as_deref().map(GatewayError::from),
            },
            _ => Self::Offline,
        }
    }
}

/// The kind of channel, as akari-core decodes it.
#[uniffi::remote(Enum)]
pub enum ChannelType {
    GuildText,
    Dm,
    GuildVoice,
    GroupDm,
    GuildCategory,
    GuildNews,
    GuildStore,
    NewsThread,
    PublicThread,
    PrivateThread,
    GuildStageVoice,
    GuildDirectory,
    GuildForum,
    GuildMedia,
    Lobby,
    EphemeralDm,
    Unknown(u16),
}

/// The kind of message. Everything but `Default` and `Reply` is a system message or a
/// special layout.
#[uniffi::remote(Enum)]
pub enum MessageType {
    Default,
    RecipientAdd,
    RecipientRemove,
    Call,
    ChannelNameChange,
    ChannelIconChange,
    ChannelPinnedMessage,
    UserJoin,
    PremiumGuildSubscription,
    PremiumGuildSubscriptionTier1,
    PremiumGuildSubscriptionTier2,
    PremiumGuildSubscriptionTier3,
    ChannelFollowAdd,
    GuildDiscoveryDisqualified,
    GuildDiscoveryRequalified,
    GuildDiscoveryGracePeriodInitialWarning,
    GuildDiscoveryGracePeriodFinalWarning,
    ThreadCreated,
    Reply,
    ChatInputCommand,
    ThreadStarterMessage,
    GuildInviteReminder,
    ContextMenuCommand,
    AutoModerationAction,
    RoleSubscriptionPurchase,
    InteractionPremiumUpsell,
    StageStart,
    StageEnd,
    StageSpeaker,
    StageRaiseHand,
    StageTopic,
    GuildApplicationPremiumSubscription,
    PremiumReferral,
    GuildIncidentAlertModeEnabled,
    GuildIncidentAlertModeDisabled,
    GuildIncidentReportRaid,
    GuildIncidentReportFalseAlarm,
    GuildDeadchatRevivePrompt,
    CustomGift,
    GuildGamingStatsPrompt,
    PurchaseNotification,
    PollResult,
    Changelog,
    NitroNotification,
    ChannelLinkedToLobby,
    GiftingPrompt,
    InGameMessageNux,
    GuildJoinRequestAcceptNotification,
    GuildJoinRequestRejectNotification,
    GuildJoinRequestWithdrawnNotification,
    HdStreamingUpgraded,
    ReportToModDeletedMessage,
    ReportToModTimeoutUser,
    ReportToModKickUser,
    ReportToModBanUser,
    ReportToModClosedReport,
    PremiumGroupInvite,
    VoiceSession,
    GuildBoostUpsell,
    FriendRequestAccepted,
    MediaMentionMessage,
    Unknown(u16),
}

/// What became of a history load's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PageOutcome {
    /// It went into the window.
    Applied,
    /// Dropped for a later-placed request: an `Around` page for a `Latest`, `Around` or
    /// supersede; a `Latest` page that would replace the window for an `Around`.
    Overtaken,
    /// Dropped: the window was replaced, or the end the page continues from changed, meanwhile.
    Outdated,
}

impl From<akari_core::PageOutcome> for PageOutcome {
    fn from(outcome: akari_core::PageOutcome) -> Self {
        match outcome {
            akari_core::PageOutcome::Applied => Self::Applied,
            akari_core::PageOutcome::Overtaken => Self::Overtaken,
            _ => Self::Outdated,
        }
    }
}

/// How a Mark Unread ended when nothing failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MarkOutcome {
    /// Discord took it, or a READY already has it.
    Marked,
    /// Something later took its place: the user read or marked the channel again or wrote
    /// there, it was marked on another device, or a READY brought another position. The store
    /// shows what replaced it, so the host takes back what it showed for the mark; nothing failed.
    Replaced,
}

impl From<akari_core::MarkOutcome> for MarkOutcome {
    fn from(outcome: akari_core::MarkOutcome) -> Self {
        match outcome {
            akari_core::MarkOutcome::Marked => Self::Marked,
            _ => Self::Replaced,
        }
    }
}

/// Where one history load's time went, and what became of its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LoadReport {
    pub outcome: PageOutcome,
    /// Behind earlier requests on the same channel (they run one at a time) or a warm-up.
    pub queued: Duration,
    /// Waiting for Discord's limits: a bucket reset, a 429 pause or the global limit.
    pub limited: Duration,
    /// From sending until the response headers, over all attempts.
    pub headers: Duration,
    /// A connection was opened for it (DNS, TCP, TLS). Approximate when requests overlap.
    pub new_connection: bool,
    pub body: Duration,
    /// After decompression.
    pub bytes: u32,
    pub decode: Duration,
    /// Into the window, under the store's write lock.
    pub store: Duration,
    /// Messages in the page, including ones that didn't decode.
    pub received: u16,
    /// 429 and 5xx answers that were retried.
    pub retries: u8,
    /// `X-RateLimit-Remaining` and `-Reset-After` of the last answer, when Discord sent them.
    pub remaining: Option<u32>,
    pub reset_after: Option<Duration>,
    /// Parsing the page's new messages on the runtime, and on a first page the disk cache's
    /// messages shown before it.
    pub parse: Duration,
    /// Messages parsed for this load; ones parsed before aren't parsed again.
    pub parsed: u32,
}

impl From<akari_core::LoadReport> for LoadReport {
    fn from(report: akari_core::LoadReport) -> Self {
        Self {
            outcome: report.outcome.into(),
            queued: report.queued,
            limited: report.limited,
            headers: report.headers,
            new_connection: report.new_connection,
            body: report.body,
            bytes: report.bytes,
            decode: report.decode,
            store: report.store,
            received: report.received,
            retries: report.retries,
            remaining: report.remaining,
            reset_after: report.reset_after,
            parse: report.prepare,
            parsed: report.prepared,
        }
    }
}

/// How an account's message contents were parsed. Counts only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ContentStats {
    pub parsed: u64,
    /// Parsed when read though a load had parsed them: the cache dropped them since.
    pub misses: u64,
    /// Parsed when read because no load did: live messages and edits, on the reader's thread.
    pub event_parses: u64,
    /// Documents held now.
    pub cached: u32,
}

/// The current user's Nitro subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Nitro {
    None,
    Classic,
    Nitro,
    Basic,
}

impl From<PremiumType> for Nitro {
    fn from(premium: PremiumType) -> Self {
        match premium {
            PremiumType::Tier1 => Self::Classic,
            PremiumType::Tier2 => Self::Nitro,
            PremiumType::Tier3 => Self::Basic,
            _ => Self::None,
        }
    }
}

/// Where a custom emoji comes from (`Account::emoji_source`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EmojiSource {
    /// A discoverable server: Discord answers no other.
    Guild {
        guild: SourceGuild,
    },
    /// An app's own emoji.
    Application {
        name: String,
    },
    Unknown,
}

/// A server an emoji or a sticker is from, as its popout shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SourceGuild {
    pub id: GuildId,
    pub name: String,
    pub icon: Option<ImageKey>,
    pub discoverable: bool,
    pub verified: bool,
    pub partnered: bool,
    pub presence_count: Option<u32>,
    pub emojis: Vec<SourceEmoji>,
    pub stickers: Vec<Sticker>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SourceEmoji {
    pub id: EmojiId,
    pub name: String,
    pub animated: bool,
    pub key: ImageKey,
}

/// A sticker and where it's from (`Account::sticker`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StickerDetails {
    pub sticker: Sticker,
    pub origin: StickerOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StickerOrigin {
    /// One of Discord's packs.
    Pack {
        pack_id: StickerPackId,
    },
    Guild {
        guild_id: GuildId,
    },
    Unknown,
}

/// One of Discord's sticker packs (`Account::sticker_pack`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StickerPack {
    pub id: StickerPackId,
    pub name: String,
    pub stickers: Vec<Sticker>,
}

impl From<state::SourceGuild> for SourceGuild {
    fn from(guild: state::SourceGuild) -> Self {
        Self {
            id: guild.id,
            name: guild.name.to_string(),
            icon: guild.icon_key().map(Into::into),
            discoverable: guild.discoverable,
            verified: guild.verified,
            partnered: guild.partnered,
            presence_count: guild.presence_count,
            emojis: guild
                .emojis
                .iter()
                .map(|emoji| SourceEmoji {
                    id: emoji.id,
                    name: emoji.name.to_string(),
                    animated: emoji.animated,
                    key: emoji.image_key().into(),
                })
                .collect(),
            stickers: guild.stickers.iter().map(Sticker::from).collect(),
        }
    }
}

impl From<state::EmojiSource> for EmojiSource {
    fn from(source: state::EmojiSource) -> Self {
        match source {
            state::EmojiSource::Guild(guild) => Self::Guild {
                guild: guild.into(),
            },
            state::EmojiSource::Application { name } => Self::Application {
                name: name.to_string(),
            },
            _ => Self::Unknown,
        }
    }
}

impl From<state::StickerDetails> for StickerDetails {
    fn from(details: state::StickerDetails) -> Self {
        Self {
            sticker: Sticker::from(&details.sticker),
            origin: match details.origin {
                state::StickerOrigin::Pack(pack_id) => StickerOrigin::Pack { pack_id },
                state::StickerOrigin::Guild(guild_id) => StickerOrigin::Guild { guild_id },
                _ => StickerOrigin::Unknown,
            },
        }
    }
}

impl From<state::StickerPack> for StickerPack {
    fn from(pack: state::StickerPack) -> Self {
        Self {
            id: pack.id,
            name: pack.name.to_string(),
            stickers: pack.stickers.iter().map(Sticker::from).collect(),
        }
    }
}
