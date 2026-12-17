use std::sync::Arc;

use akari_core::model::{ChannelId, EmojiId, GuildId, MessageId, Permissions, UserId};
use akari_core::state;
use tokio::runtime::Runtime;

use crate::contents::{Contents, Found};
use crate::embeds::{self, RichText};
use crate::emoji::{EmojiAccess, EmojiSection, EmojiVersion, PickerEmoji};
use crate::formatted::FormattedText;
use crate::names::{Names, Speaker};
use crate::notifications::{AppBadge, NotificationRecord, PresenceStatus};
use crate::records::{
    AgeGate, Badge, Channel, ChannelBadge, ConnectionState, ContentStats, DisplaySettings,
    ForumPosts, ForumView, Guild, GuildBadge, GuildSettings, MentionsPage, Message, MessageActions,
    MessageReactions, MessageWindow, Nitro, PinnedMessage, PinsPage, PostCreation, PostNewCount,
    PostPreview, Reaction, ReadState, RepliedTo, ReplyTarget, ServerListItem, Slowmode,
    StarterMessage, ThreadBrowser, ThreadCreation, User, system_time,
};
use crate::runtime::run;
use crate::subscription::StoreSubscription;

/// An account's state. Reads are synchronous and cheap (one read lock each) and return
/// copies the host keeps until an event says they changed.
#[derive(uniffi::Object)]
pub struct Store {
    core: state::Store,
    contents: Arc<Contents>,
    runtime: &'static Runtime,
}

impl Store {
    pub(crate) fn new(
        core: state::Store,
        contents: Arc<Contents>,
        runtime: &'static Runtime,
    ) -> Arc<Self> {
        Arc::new(Self {
            core,
            contents,
            runtime,
        })
    }

    #[cfg(test)]
    pub(crate) fn core(&self) -> &state::Store {
        &self.core
    }

    fn target(
        &self,
        channel: ChannelId,
        id: MessageId,
        target: &state::ReplyTarget,
        names: &Names<'_>,
    ) -> ReplyTarget {
        let formatted = match target {
            state::ReplyTarget::Loaded(preview) if !preview.content.is_empty() => {
                let document = self.contents.reply_document(id, &preview.content);
                let text = akari_markdown::line_text(&preview.content);
                // The loaded message knows the users it mentions by name.
                let message = self.core.message(channel, id);
                let speaker = match &message {
                    Some(message) => Speaker::Message(message),
                    None => Speaker::Author((!preview.webhook).then_some(&*preview.author)),
                };
                Some(RichText {
                    formatted: FormattedText::new(&document, &text, names, speaker),
                    text: text.into_owned(),
                })
            }
            _ => None,
        };
        ReplyTarget::new(target, formatted)
    }

    fn message(&self, message: &state::Message, names: &Names<'_>, misses: &mut u32) -> Message {
        let (document, found) = self.contents.document(message);
        if found == Found::Miss {
            *misses += 1;
        }
        let formatted = FormattedText::new(
            &document,
            &message.content,
            names,
            Speaker::Message(message),
        );
        let shown = self
            .core
            .shown_embeds(message, document.has_spoilered_link());
        let hides_content = self
            .core
            .embeds_hide_link(&shown, document.is_single_link(&message.content));
        // Only a media post's first message has one: the rest take no lock for it.
        let thumbnail = message
            .attachments
            .iter()
            .any(state::Attachment::is_thumbnail)
            .then(|| self.core.shown_thumbnail(message))
            .flatten();
        let replied_to = message
            .replied_to()
            .map(|(channel_id, message_id)| RepliedTo {
                channel_id,
                message_id,
                mentions_author: self.core.reply_mentions_author(message),
            });
        Message {
            replied_to,
            edit: self
                .core
                .message_edit(message.channel_id, message.id)
                .map(Into::into),
            deleting: self.core.deleting(message.channel_id, message.id),
            ..Message::new(
                message,
                formatted,
                self.core.mentions_me(message),
                (self.core.shown_attachments(message), thumbnail),
                self.core.spoilers_shown(message.channel_id),
                embeds::embeds(
                    message,
                    &shown,
                    names,
                    document.spoiler_count(),
                    &self.contents,
                ),
                hides_content,
            )
        }
    }
}

#[uniffi::export]
impl Store {
    /// Changes from now on. Subscribe first, then read, then apply the events.
    pub fn subscribe(&self) -> Arc<StoreSubscription> {
        StoreSubscription::new(self.core.subscribe())
    }

    pub fn connection(&self) -> ConnectionState {
        ConnectionState::from(&self.core.connection())
    }

    /// `None` before the first READY.
    pub fn current_user(&self) -> Option<User> {
        self.core
            .current_user()
            .map(|current| User::from(&current.user))
    }

    /// A DM or group DM recipient.
    pub fn user(&self, id: UserId) -> Option<User> {
        self.core.user(id).map(|user| User::from(&*user))
    }

    /// The server list in the user's order, with their folders. Unavailable guilds are left
    /// out; see `unavailable_guild_ids`.
    pub fn server_list(&self) -> Vec<ServerListItem> {
        self.core
            .server_list()
            .iter()
            .filter_map(ServerListItem::new)
            .collect()
    }

    /// The user's notification settings for a guild, or for DMs with `None`.
    pub fn guild_settings(&self, guild_id: Option<GuildId>) -> GuildSettings {
        let settings = self.core.guild_settings(guild_id);
        GuildSettings::new(&settings, self.core.guild_muted(guild_id))
    }

    /// How media shows and animates; `DisplaySettingsChanged` says to read it again.
    pub fn display_settings(&self) -> DisplaySettings {
        self.core.display_settings().into()
    }

    /// The user's status as notifications see it: one this session chose, until the synced
    /// settings name another, else the synced one until it expires, else online. No event: a
    /// host reads it when it needs it.
    pub fn status(&self) -> PresenceStatus {
        self.core.status().into()
    }

    /// Quiet mode from the synced settings, on until it ends; no event, as for `status`.
    pub fn quiet_mode(&self) -> bool {
        self.core.quiet_mode()
    }

    /// The app icon's badge; `AppBadgeChanged` says to read it again.
    pub fn app_badge(&self) -> AppBadge {
        self.core.app_badge().into()
    }

    /// A notification the core keeps, by the IDs `NotificationAdded` carries; `None` once its
    /// channel was cleared or twenty newer ones came. Its content is parsed on each read.
    pub fn notification(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Option<NotificationRecord> {
        let record = self.core.notification(channel_id, message_id)?;
        let names = Names::in_guild(&self.core, record.channel_id, record.guild_id, false);
        let message = self.message(&record.message, &names, &mut 0);
        Some(NotificationRecord::new(&record, message, || {
            let source = &record.message;
            let document = akari_markdown::parse_notification(&source.content);
            let names = Names::for_notification(&self.core, record.channel_id, record.guild_id);
            RichText {
                formatted: FormattedText::new(
                    &document,
                    &source.content,
                    &names,
                    Speaker::Message(source),
                ),
                text: source.content.to_string(),
            }
        }))
    }

    /// The channel's notifications, oldest first, at most twenty: on either notification event a
    /// host withdraws those it shows that aren't listed.
    pub fn notification_ids(&self, channel_id: ChannelId) -> Vec<MessageId> {
        self.core.notification_ids(channel_id)
    }

    /// The skin tone the picker applies: the user's pick at once, else Discord's;
    /// `SkinToneChanged` says to read it again.
    pub fn skin_tone(&self) -> crate::emoji::SkinTone {
        self.core.skin_tone().into()
    }

    /// Whether the channel's messages wait behind the age gate; `AgeGateChanged` says to read
    /// it again.
    pub fn age_gate(&self, channel_id: ChannelId) -> AgeGate {
        self.core.age_gate(channel_id).into()
    }

    /// The channel hides its media's download options: a forum or media channel's post whose
    /// channel turned them off. The parent's `ChannelUpdated` says to read it again.
    pub fn hides_media_downloads(&self, channel_id: ChannelId) -> bool {
        self.core.hides_media_downloads(channel_id)
    }

    /// Of `ids`, the channels muted now by their own settings, in the order given; a thread by
    /// its own membership. A muted category or guild doesn't mute its channels, nor a muted
    /// channel its threads.
    pub fn muted_channels(&self, ids: Vec<ChannelId>) -> Vec<ChannelId> {
        self.core.muted_channels(&ids)
    }

    /// The badges of `ids`, in the order given. A channel the user can't view, or a kind
    /// without messages such as a category, has none.
    pub fn channel_badges(&self, ids: Vec<ChannelId>) -> Vec<ChannelBadge> {
        let badges = self.core.channel_badges(&ids);
        ids.into_iter()
            .zip(badges)
            .map(|(channel_id, badge)| ChannelBadge {
                channel_id,
                badge: Badge::from(badge),
            })
            .collect()
    }

    /// The badges of `ids`, in the order given. `unread` is false while a guild is muted;
    /// its mentions stay. A folder's badge is its guilds' sum.
    pub fn guild_badges(&self, ids: Vec<GuildId>) -> Vec<GuildBadge> {
        let badges = self.core.guild_badges(&ids);
        ids.into_iter()
            .zip(badges)
            .map(|(guild_id, badge)| GuildBadge {
                guild_id,
                badge: Badge::from(badge),
            })
            .collect()
    }

    /// Where the user stopped reading the channel; `None` when Discord sent nothing for it.
    pub fn read_state(&self, channel_id: ChannelId) -> Option<ReadState> {
        self.core.read_state(channel_id).map(ReadState::from)
    }

    /// DMs and group DMs with unread mentions, the newest message first: the rail's DM
    /// icons.
    pub fn unread_private_channels(&self) -> Vec<ChannelId> {
        self.core
            .unread_private_channels()
            .iter()
            .map(|channel| channel.id)
            .collect()
    }

    /// Available guilds in server list order: `server_list` with each folder's guilds in its
    /// place.
    pub fn guild_ids(&self) -> Vec<GuildId> {
        self.core
            .guild_list()
            .iter()
            .map(|guild| guild.id)
            .collect()
    }

    pub fn guild(&self, id: GuildId) -> Option<Guild> {
        self.core.guild(id).map(|guild| Guild::from(&*guild))
    }

    /// The user's servers' custom emoji as the picker lists them for reacting in the channel: the
    /// channel's own server first, then the rail's order, each server's emoji by name with those
    /// the user may use there first, each with whether the user may use it there. Left out, as in Discord's picker: emoji for roles the
    /// user lacks, other servers' where the channel doesn't allow external emoji, and servers
    /// left without any. Read again on `GuildEmojisChanged` while the picker shows.
    pub fn custom_emoji_sections(&self, channel_id: ChannelId) -> Vec<EmojiSection> {
        self.core
            .custom_emoji_sections(channel_id)
            .iter()
            .map(EmojiSection::from)
            .collect()
    }

    /// Whether the user may react with the custom emoji in the channel; `None` for an emoji none
    /// of the user's servers has, or a channel the store doesn't know.
    pub fn emoji_access(&self, channel_id: ChannelId, emoji_id: EmojiId) -> Option<EmojiAccess> {
        self.core.emoji_access(channel_id, emoji_id).map(Into::into)
    }

    /// The picker's Frequently Used in the channel, best first: the emoji the user reacted with
    /// (Akari's own count, at most 42; Discord's starter list of ten before the first), as the
    /// picker lists them there, the usable ones first and no unavailable one; Unicode emoji newer
    /// than `newest` are left out. No event: read it when the picker opens.
    pub fn recent_reactions(
        &self,
        channel_id: ChannelId,
        newest: EmojiVersion,
    ) -> Vec<PickerEmoji> {
        self.core
            .recent_reactions(channel_id, newest.into())
            .iter()
            .map(PickerEmoji::from)
            .collect()
    }

    /// The hover bar's three quick reactions in the channel: the recently used ones the user may
    /// use there (💯, 👍 and 👎 before the first), filled from 💯, 😆 and 💖, none newer than
    /// `newest`. No event: read it when the bar shows.
    pub fn quick_reactions(&self, channel_id: ChannelId, newest: EmojiVersion) -> Vec<PickerEmoji> {
        self.core
            .quick_reactions(channel_id, newest.into())
            .iter()
            .map(PickerEmoji::from)
            .collect()
    }

    /// The emoji whose names match `query`, at most `limit`, as the picker lists them in the
    /// channel: those the user may use first, then by how well they match (the whole name, its
    /// start, a word's start, anywhere), then the channel's own server, Unicode, the other
    /// servers. Runs on Akari's runtime, so a caller on the main thread only waits.
    pub async fn search_emoji(
        &self,
        channel_id: ChannelId,
        query: String,
        newest: EmojiVersion,
        limit: u32,
    ) -> Vec<PickerEmoji> {
        let core = self.core.clone();
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        run(self.runtime, async move {
            core.search_emoji(channel_id, &query, newest.into(), limit)
                .iter()
                .map(PickerEmoji::from)
                .collect()
        })
        .await
    }

    /// The server a custom emoji is from, among the user's servers.
    pub fn emoji_guild(&self, emoji_id: EmojiId) -> Option<GuildId> {
        self.core.emoji_guild(emoji_id)
    }

    /// The current user's Nitro subscription; `None` before READY too.
    pub fn nitro(&self) -> Nitro {
        self.core
            .current_user()
            .map_or(Nitro::None, |current| current.premium_type.into())
    }

    /// Guilds that are down or blocked in the user's region.
    pub fn unavailable_guild_ids(&self) -> Vec<GuildId> {
        self.core.unavailable_guilds()
    }

    /// The guild's channel list as Discord shows it, categories included, each channel followed
    /// by its listed threads, the last joined first.
    pub fn channel_list(&self, guild_id: GuildId) -> Vec<ChannelId> {
        self.core
            .channel_list(guild_id)
            .iter()
            .map(|channel| channel.id)
            .collect()
    }

    /// What a channel's Threads browser lists, as Discord's client shows it: the active threads
    /// the user can see, joined or not, and the archived ones `Account::load_older_threads`
    /// reached, each the newest message first. `ThreadActivity`, `OlderThreadsChanged`,
    /// `ChannelAdded`, `ChannelUpdated` and `ChannelRemoved` for its threads say when to read it
    /// again.
    pub fn thread_browser(&self, parent_id: ChannelId) -> ThreadBrowser {
        self.core.thread_browser(parent_id).into()
    }

    /// A forum's page for `view`: its active posts (frozen while it's the open forum, see
    /// `Account::open_forum`), its archived posts down to the loaded pages for the view's tags,
    /// the count of others' new posts. `ForumPostsChanged` says to read it again, as does
    /// `ChannelUpdated` for its posts.
    pub fn forum_posts(&self, forum_id: ChannelId, view: ForumView) -> ForumPosts {
        self.core.forum_posts(forum_id, &(&view).into()).into()
    }

    /// Of `post_ids`, the active posts with messages past the read position, mutes aside: their
    /// cards show unread. A post's `BadgeChanged`, `ChannelUpdated` or `ThreadActivity` changes it.
    pub fn unread_posts(&self, post_ids: Vec<ChannelId>) -> Vec<ChannelId> {
        self.core.unread_posts(&post_ids)
    }

    /// Of `post_ids`, the open forum's posts whose cards show NEW: never opened, not the user's
    /// own, made since the forum was read before this visit. Read with `unread_posts`.
    pub fn new_posts(&self, post_ids: Vec<ChannelId>) -> Vec<ChannelId> {
        self.core.new_posts(&post_ids)
    }

    /// Of `post_ids`, the active posts with new messages that the user opened before (unread,
    /// with a read state of their own): each with how many came since, never more than the post
    /// has, or no count until Discord says or with nothing to count ("1+"). `PostCountsChanged`
    /// says to read it again.
    pub fn post_new_counts(&self, post_ids: Vec<ChannelId>) -> Vec<PostNewCount> {
        self.core
            .post_new_counts(&post_ids)
            .into_iter()
            .map(PostNewCount::from)
            .collect()
    }

    /// A forum post's first message for its card; `None` until Akari has it
    /// (`Account::request_post_previews`). `PostPreviewChanged` says to read it again.
    pub fn post_preview(&self, post_id: ChannelId) -> Option<PostPreview> {
        Some(match self.core.post_preview(post_id)? {
            state::PostPreview::Loaded(message) => {
                let names = Names::new(&self.core, message.channel_id);
                PostPreview::Loaded {
                    message: self.message(&message, &names, &mut 0),
                }
            }
            _ => PostPreview::Deleted,
        })
    }

    /// DMs and group DMs, the latest conversation first.
    pub fn private_channel_list(&self) -> Vec<ChannelId> {
        self.core
            .private_channel_list()
            .iter()
            .map(|channel| channel.id)
            .collect()
    }

    pub fn channel(&self, id: ChannelId) -> Option<Channel> {
        self.core
            .channel(id)
            .map(|channel| Channel::from_store(&channel, &self.core))
    }

    /// The channels among `ids` the store knows, in the order given.
    pub fn channels(&self, ids: Vec<ChannelId>) -> Vec<Channel> {
        ids.into_iter().filter_map(|id| self.channel(id)).collect()
    }

    /// The current user's permissions in a guild channel or thread; `None` for DMs and
    /// unknown channels. In a thread, `SEND_MESSAGES` means the user may send there.
    pub fn permissions(&self, channel_id: ChannelId) -> Option<Permissions> {
        self.core.permissions(channel_id)
    }

    /// The longest message the current user may send: 4,000 characters with Nitro, else 2,000.
    pub fn message_length_limit(&self) -> u32 {
        u32::try_from(self.core.message_length_limit()).unwrap_or(u32::MAX)
    }

    /// The channel's slowmode as it applies to the current user; `None` without slowmode, in
    /// DMs and group DMs, and for unknown channels.
    pub fn slowmode(&self, channel_id: ChannelId) -> Option<Slowmode> {
        self.core.slowmode(channel_id).map(Slowmode::from)
    }

    /// Which threads the user may create in `parent_id`: none outside text and announcement
    /// channels, private ones only in text channels, none while timed out.
    pub fn thread_creation(&self, parent_id: ChannelId) -> ThreadCreation {
        self.core.thread_creation(parent_id).into()
    }

    /// What the user may post in `forum_id`: allowed where they may send messages in a forum or
    /// media channel, with the tags they may apply (moderated ones only with Manage Threads) and
    /// whether a post needs one. The cooldown between posts is `thread_slowmode`'s.
    pub fn post_creation(&self, forum_id: ChannelId) -> PostCreation {
        self.core.post_creation(forum_id).into()
    }

    /// Whether the user may start a thread from the message: a sent user message of the loaded
    /// window without a thread, where they may create public threads.
    pub fn can_start_thread(&self, channel_id: ChannelId, message_id: MessageId) -> bool {
        self.core.can_start_thread(channel_id, message_id)
    }

    /// What the user may do with the message, by the official client's rules: its type, flags
    /// and delivery, the user's permissions and timeout, a thread's archived and locked state.
    /// Nothing for a message the store doesn't have; a message only `pins` has answers there.
    /// The list decides Pin and Unpin where this connection listed the message, or lacks it while
    /// complete; otherwise the message's copy does. Read it again when the message, its channel,
    /// the user's permissions or the channel's pins (`PinsChanged`) change. Nothing for a thread's
    /// starter row: its one control is a Jump to `starter_message`'s message.
    pub fn message_actions(&self, channel_id: ChannelId, message_id: MessageId) -> MessageActions {
        self.core.message_actions(channel_id, message_id).into()
    }

    /// The message Up arrow in an empty composer edits: the newest loaded one whose
    /// `MessageActions.edit` is true, wherever the list is. `None` when there is none.
    pub fn newest_editable_message(&self, channel_id: ChannelId) -> Option<MessageId> {
        self.core.newest_editable_message(channel_id)
    }

    /// What Copy Message Link copies for a row: `https://discord.com/channels/{guild}/{channel}/
    /// {message}`, `@me` outside a guild.
    pub fn message_link(&self, channel_id: ChannelId, message_id: MessageId) -> String {
        self.core.message_link(channel_id, message_id)
    }

    /// The parent's slowmode for creating threads, apart from sending: each created thread
    /// starts it. `None` without slowmode.
    pub fn thread_slowmode(&self, parent_id: ChannelId) -> Option<Slowmode> {
        self.core.thread_slowmode(parent_id).map(Slowmode::from)
    }

    /// The message IDs and state of a viewed channel; `None` if it isn't viewed.
    pub fn window(&self, channel_id: ChannelId) -> Option<MessageWindow> {
        self.core
            .messages(channel_id)
            .map(|window| MessageWindow::from(&window))
    }

    /// The loaded, pending or failed messages among `ids`, in the order given.
    pub fn messages(&self, channel_id: ChannelId, ids: Vec<MessageId>) -> Vec<Message> {
        let Some(window) = self.core.messages(channel_id) else {
            return Vec::new();
        };
        let names = Names::new(&self.core, channel_id);
        let mut misses = 0;
        let messages = ids
            .into_iter()
            .filter_map(|id| {
                window
                    .messages
                    .binary_search_by_key(&id, |message| message.id)
                    .ok()
                    .and_then(|index| window.messages.get(index))
                    .or_else(|| window.pending.iter().find(|message| message.id == id))
                    .map(|message| self.message(message, &names, &mut misses))
            })
            .collect();
        if misses > 0 {
            tracing::debug!(
                target: "akari_ffi::content",
                channel_id = channel_id.get(),
                misses,
                "parsed on read"
            );
        }
        messages
    }

    /// The message's reactions, in Discord's order, new emoji at the end; empty when it has none
    /// or isn't loaded, and for a thread's starter row, which shows none.
    /// `MessageReactionsChanged` says to read them again, and `MessageUpdated` with the message
    /// itself.
    pub fn reactions(&self, channel_id: ChannelId, message_id: MessageId) -> Vec<Reaction> {
        self.core
            .reactions(channel_id, message_id)
            .iter()
            .map(Reaction::from)
            .collect()
    }

    /// The reactions of the messages among `message_ids` that have some, in the order given.
    pub fn message_reactions(
        &self,
        channel_id: ChannelId,
        message_ids: Vec<MessageId>,
    ) -> Vec<MessageReactions> {
        self.core
            .reactions_of(channel_id, &message_ids)
            .into_iter()
            .map(|(message_id, reactions)| MessageReactions {
                message_id,
                reactions: reactions.iter().map(Reaction::from).collect(),
            })
            .collect()
    }

    /// The message a reply answers, by its `Message.replied_to`: as Discord sent it along or a
    /// load brought it, kept current by its edits and its deletion. `ReplyTargetChanged` says to
    /// read it again. `NotLoaded` also for a message no loaded reply names.
    pub fn reply_target(&self, channel_id: ChannelId, target_id: MessageId) -> ReplyTarget {
        let names = Names::new(&self.core, channel_id);
        let target = self.core.reply_target(channel_id, target_id);
        self.target(channel_id, target_id, &target, &names)
    }

    /// `reply_target` for each of `target_ids`, in the order given.
    pub fn reply_targets(
        &self,
        channel_id: ChannelId,
        target_ids: Vec<MessageId>,
    ) -> Vec<ReplyTarget> {
        let names = Names::new(&self.core, channel_id);
        self.core
            .reply_targets(channel_id, &target_ids)
            .iter()
            .zip(&target_ids)
            .map(|(target, id)| self.target(channel_id, *id, target, &names))
            .collect()
    }

    /// Whether the channel has a pin newer than the one the user last acknowledged: the dot on
    /// the header's pins button. Never for a muted channel, a message-request or spam DM, a
    /// thread the user hasn't joined or that is archived, or a Server Guide resource channel.
    /// `PinsUnreadChanged` says to read it again; a mute or a join comes with
    /// `GuildSettingsChanged` or `ChannelUpdated`.
    pub fn pins_unread(&self, channel_id: ChannelId) -> bool {
        self.core.pins_unread(channel_id)
    }

    /// The channel's pinned messages, the newest pin first; read again on `PinsChanged`. A
    /// message's actions and reactions are read by its own IDs, as a list's are.
    pub fn pins(&self, channel_id: ChannelId) -> PinsPage {
        let page = self.core.pins(channel_id);
        let names = Names::new(&self.core, channel_id);
        let mut misses = 0;
        let page = PinsPage {
            items: page
                .items
                .iter()
                .map(|item| PinnedMessage {
                    message: self.message(&item.message, &names, &mut misses),
                    pinned_at: system_time(item.pinned_at),
                })
                .collect(),
            has_more: page.has_more,
            state: page.state.into(),
        };
        if misses > 0 {
            tracing::debug!(
                target: "akari_ffi::content",
                channel_id = channel_id.get(),
                misses,
                "parsed on read"
            );
        }
        page
    }

    /// The user's recent mentions, the newest first, as the inbox lists them; read again on
    /// `MentionsChanged`. A row's reactions are read by its own IDs, as a list's are; while
    /// `age_gate` of its channel is `Ask`, only its text shows.
    pub fn mentions(&self) -> MentionsPage {
        let page = self.core.mentions();
        let mut misses = 0;
        let items = page
            .items
            .iter()
            .map(|message| {
                let names = Names::new(&self.core, message.channel_id);
                self.message(message, &names, &mut misses)
            })
            .collect();
        if misses > 0 {
            tracing::debug!(target: "akari_ffi::content", misses, "parsed on read");
        }
        MentionsPage {
            items,
            has_more: page.has_more,
            state: page.state.into(),
            filter: page.filter.into(),
        }
    }

    /// Whether `Account.fetch_thread` or `check_thread` found this session that the user can't
    /// see the thread, or that it is gone.
    pub fn thread_unavailable(&self, thread_id: ChannelId) -> bool {
        self.core.thread_unavailable(thread_id)
    }

    /// The message `thread_id` started from, once its window holds the thread's first message;
    /// `None` for a thread started without one, or before that message is loaded.
    pub fn starter_message(&self, thread_id: ChannelId) -> Option<StarterMessage> {
        Some(match self.core.starter_message(thread_id)? {
            state::StarterMessage::Loaded(message) => {
                let names = Names::new(&self.core, message.channel_id);
                StarterMessage::Loaded {
                    message: self.message(&message, &names, &mut 0),
                }
            }
            state::StarterMessage::Loading => StarterMessage::Loading,
            state::StarterMessage::Unavailable => StarterMessage::Unavailable,
            state::StarterMessage::Failed => StarterMessage::Failed,
        })
    }

    /// A thread's newest message, which its box shows: from THREAD_LIST_SYNC, live messages and
    /// the thread's newest page, for the session; `None` while none is known. A change comes as
    /// `MessageUpdated` for the box's row: the parent's message with the thread's ID.
    pub fn latest_message(&self, thread_id: ChannelId) -> Option<Message> {
        let message = self.core.latest_message(thread_id)?;
        let names = Names::new(&self.core, thread_id);
        Some(self.message(&message, &names, &mut 0))
    }

    /// How this account's message contents were parsed so far.
    pub fn content_stats(&self) -> ContentStats {
        self.contents.stats()
    }
}

/// How long `content` is as Discord counts it: Unicode code points.
#[uniffi::export]
pub fn message_length(content: String) -> u32 {
    u32::try_from(akari_core::message_length(&content)).unwrap_or(u32::MAX)
}
