use std::sync::Arc;

use akari_core::model::{
    ChannelId, EmojiId, GuildId, MessageId, StickerId, StickerPackId, TagId, UserId,
};
use tokio::runtime::Runtime;

use crate::contents::Contents;
use crate::errors::{
    CreateThreadError, EditError, GatewayError, ImageError, PinError, ReactionError, RequestError,
};
use crate::images::{ImageKey, ImageRequest, PendingImage, PendingSave};
use crate::records::{
    EmojiSource, ForumView, LoadReport, MarkOutcome, MentionsFilter, ReactionEmoji, ReactorsPage,
    SourceGuild, StickerDetails, StickerPack,
};
use crate::runtime::run;
use crate::store::Store;

/// A logged-in account. Releasing the last reference ends the session like `close()`.
#[derive(uniffi::Object)]
pub struct Account {
    core: Arc<akari_core::Account>,
    runtime: &'static Runtime,
    contents: Arc<Contents>,
}

impl Account {
    pub(crate) fn new(core: akari_core::Account, runtime: &'static Runtime) -> Arc<Self> {
        let contents = Contents::new();
        core.set_message_preparer(contents.clone());
        Arc::new(Self {
            core: Arc::new(core),
            runtime,
            contents,
        })
    }

    #[cfg(test)]
    pub(crate) fn contents(&self) -> &Arc<Contents> {
        &self.contents
    }
}

#[uniffi::export]
impl Account {
    /// The account's state; it stays readable after the account is closed.
    pub fn store(&self) -> Arc<Store> {
        Store::new(
            self.core.store().clone(),
            self.contents.clone(),
            self.runtime,
        )
    }

    /// Connects, or resumes after `disconnect()` (a new session after more than 3 minutes).
    /// Fails with `Closed` after `close()`.
    pub fn connect(&self) -> Result<(), GatewayError> {
        let _entered = self.runtime.enter();
        self.core.connect().map_err(Into::into)
    }

    /// Closes the connection but keeps the session, e.g. before the Mac sleeps.
    pub fn disconnect(&self) {
        self.core.disconnect();
    }

    /// Ends the session.
    pub fn close(&self) {
        self.core.close();
    }

    /// Starts getting the image for `request`: a kept file with enough pixels, else a download
    /// from Discord, never with the token. Asks for the same image share a download. Offline,
    /// only kept files answer.
    pub fn request_image(&self, request: ImageRequest) -> Arc<PendingImage> {
        PendingImage::start(self.core.clone(), request.into(), self.runtime)
    }

    /// A link to the original for Open in Browser and Copy Link; an attachment's link is
    /// renewed when it's about to expire. The one signed link that leaves the core, for the
    /// user's own action: the host hands it to the system at once and never logs or keeps it.
    pub async fn original_url(&self, key: ImageKey) -> Result<String, ImageError> {
        let core = self.core.clone();
        let key = key.into();
        run(self.runtime, async move { core.original_url(&key).await })
            .await
            .map_err(Into::into)
    }

    /// Starts writing the original to the file at `destination`, whatever its size; the
    /// `PendingSave` answers with its bytes. The file is replaced only once the original is
    /// whole, so a save that fails or is cancelled before then leaves what was there; on another
    /// volume it's copied over, and a copy that fails leaves no file.
    pub fn save_original(&self, key: ImageKey, destination: String) -> Arc<PendingSave> {
        PendingSave::start(self.core.clone(), key.into(), destination, self.runtime)
    }

    /// Deletes the account's kept images.
    pub async fn clear_images(&self) {
        let core = self.core.clone();
        run(self.runtime, async move { core.clear_images().await }).await;
    }

    /// Writes what changed to the disk cache now, e.g. before the app quits. Resolves when
    /// it's written, or at once without a cache.
    pub async fn flush_cache(&self) {
        let core = self.core.clone();
        run(self.runtime, async move { core.flush_cache().await }).await;
    }

    /// The user agreed to see the guild's age-restricted channels; kept with the account.
    pub fn agree_to_age_restricted(&self, guild_id: GuildId) {
        self.core.agree_to_age_restricted(guild_id);
    }

    /// The skin tone for emoji of one person: the store has it at once, Discord's settings 10 s
    /// later with any later pick, once this session's READY came; a refusal shows Discord's tone
    /// again.
    pub fn set_skin_tone(&self, tone: crate::emoji::SkinTone) {
        self.core.set_skin_tone(tone.into());
    }

    /// Saves a skin tone pick still waiting for its save now, e.g. before the app quits.
    /// Resolves once Discord answered, or at once with nothing to save.
    pub async fn flush_settings(&self) {
        let core = self.core.clone();
        run(self.runtime, async move { core.flush_settings().await }).await;
    }

    /// Keeps the channel's messages and adds new ones from the gateway.
    pub fn view_channel(&self, channel_id: ChannelId) {
        self.core.view_channel(channel_id);
    }

    /// The channels whose message lists the host shows (the open channel and the thread beside
    /// it), read or not; an empty list when none shows. A channel marked unread while it is open
    /// stays unread until it leaves these, and one that leaves stops being read.
    pub fn set_open_channels(&self, channel_ids: Vec<ChannelId>) {
        self.core.set_open_channels(&channel_ids);
    }

    /// Whether the main window has focus (it is the key window), as the official client tracks
    /// it: the open channels don't notify while it has, regaining it clears their notifications,
    /// and Discord hears "focused" or "unfocused" in every later request and the next Identify.
    /// Focused until the host says otherwise.
    pub fn set_window_focused(&self, focused: bool) {
        self.core.set_window_focused(focused);
    }

    /// The channels the user is reading at their newest messages, at most two (a channel and
    /// the thread beside it); further ones are ignored, and an empty list reads none. Each is
    /// acked up to the newest message its list shows at the present, and again as that list
    /// grows, paced per channel; a forum, whose page shows, at "now" while it has new posts or
    /// posts with unread activity. Hosts name a channel only while the user is engaged with it at
    /// the bottom of its list. A dropped connection clears them: set them again once online and
    /// the lists are refreshed.
    pub fn set_reading(&self, channel_ids: Vec<ChannelId>) {
        self.core.set_reading(&channel_ids);
    }

    /// Marks the channel read now (Escape, the context menu).
    pub fn mark_read(&self, channel_id: ChannelId) {
        self.core.mark_read(channel_id);
    }

    /// Marks the channel unread from the message on (a message's Mark Unread, Option-click): the
    /// badge changes at once, and an error means it already went back. `Replaced` when something
    /// later took the mark's place before it counted: the store shows that instead, and nothing
    /// failed. `InvalidRequest`, before asking, where `MessageActions.mark_unread` is false.
    pub async fn mark_unread(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<MarkOutcome, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.mark_unread(channel_id, message_id).await
        })
        .await
        .map(Into::into)
        .map_err(Into::into)
    }

    /// Adds the user's reaction with `emoji` (by its `id`, or its `name` for a Unicode one), never
    /// a super reaction, to the message the row shows. The store has it at once
    /// (`MessageReactionsChanged`); an error means the store went back to what Discord has. A call
    /// made while one runs for the same emoji replaces it, and that one returns without an error.
    /// `InvalidRequest` where `MessageActions` says no: `react` for an emoji the message doesn't
    /// have, `toggle_reaction` for one it has.
    pub async fn react(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        emoji: ReactionEmoji,
        location: ReactionLocation,
    ) -> Result<(), ReactionError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.react(channel_id, message_id, &emoji.into(), location.into())
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// Takes the user's reaction back, as `react` adds it; one that is the user's only as a
    /// super reaction is removed as one. Needs `MessageActions.toggle_reaction`.
    pub async fn unreact(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        emoji: ReactionEmoji,
        location: ReactionLocation,
    ) -> Result<(), ReactionError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.unreact(channel_id, message_id, &emoji.into(), location.into())
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// Removes `user_id`'s reaction of `kind` (the reactions window's ✕). The user's own goes as
    /// `unreact` does, that kind only, or, without `toggle_reaction`, by ID whatever the
    /// permissions; anyone else's needs `MessageActions.remove_reactions`, else `InvalidRequest`
    /// before asking. A removal by ID changes the store when the gateway says so.
    pub async fn remove_reaction(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        emoji: ReactionEmoji,
        kind: ReactionKind,
        user_id: UserId,
    ) -> Result<(), ReactionError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.remove_reaction(channel_id, message_id, &emoji.into(), kind.into(), user_id)
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// Removes every reaction of the message, or every one with `emoji`; the store changes when
    /// the gateway says so. `InvalidRequest`, before asking, without
    /// `MessageActions.remove_reactions`.
    pub async fn remove_reactions(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        emoji: Option<ReactionEmoji>,
    ) -> Result<(), ReactionError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            let emoji = emoji.map(Into::into);
            core.remove_reactions(channel_id, message_id, emoji.as_ref())
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// The users who reacted with `emoji`, up to `limit` (1 to 100; the official client asks
    /// 100 for its list and 3 for a reaction's tooltip), those after the user `after`. Nothing
    /// is kept: each call asks Discord. `InvalidRequest`, without a request, for a thread's
    /// starter row, which shows no reactions.
    pub async fn reactors(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        emoji: ReactionEmoji,
        kind: ReactionKind,
        after: Option<UserId>,
        limit: u8,
    ) -> Result<ReactorsPage, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.reactors(
                channel_id,
                message_id,
                &emoji.into(),
                kind.into(),
                after,
                limit,
            )
            .await
        })
        .await
        .map(Into::into)
        .map_err(Into::into)
    }

    /// Marks these guilds read now with one bulk ack (Shift+Escape, a server's or a folder's
    /// context menu).
    pub fn mark_guilds_read(&self, guild_ids: Vec<GuildId>) {
        self.core.mark_guilds_read(&guild_ids);
    }

    /// Loads messages into the channel's window within Discord's rate limits. `Latest` and
    /// `Around` view the channel first; `Older` and `Newer` do nothing without a window.
    /// `placing` from `reserve_placing`, taken where the user acted, orders a `Latest` or
    /// `Around` load before later supersedes and loads; `None` takes its place when it begins.
    /// Returns where the load's time went, or `None` when there was nothing to load.
    pub async fn load_messages(
        &self,
        channel_id: ChannelId,
        load: MessageLoad,
        placing: Option<u64>,
    ) -> Result<Option<LoadReport>, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            match placing {
                Some(placing) => {
                    core.load_messages_placed(channel_id, load.into(), placing)
                        .await
                }
                None => core.load_messages(channel_id, load.into()).await,
            }
        })
        .await
        .map(|report| report.map(Into::into))
        .map_err(Into::into)
    }

    /// Fetches a thread that a "started a thread" line in `parent_id` names when the store
    /// doesn't have it (archived, or never synced) and keeps it, unjoined unless the user is a
    /// member. Returns whether the store has it now; when Discord refuses it or it is gone,
    /// `Store.thread_unavailable` says so for the session.
    pub async fn fetch_thread(
        &self,
        parent_id: ChannelId,
        thread_id: ChannelId,
    ) -> Result<bool, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.fetch_thread(parent_id, thread_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Asks Discord about a thread the store may already have, e.g. a split view remembered from
    /// an earlier session: like `fetch_thread`, but it asks even then. Returns whether the store
    /// has it now; when Discord refuses it or it is gone, the store also drops it
    /// (`ChannelRemoved`).
    pub async fn check_thread(
        &self,
        parent_id: ChannelId,
        thread_id: ChannelId,
    ) -> Result<bool, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.check_thread(parent_id, thread_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Loads the next page of `parent_id`'s archived threads into `Store::thread_browser`, as
    /// the official client's Threads browser does: 25 at a time. Nothing is asked while a page
    /// loads, after the last one, or after a failure until the next connection.
    pub async fn load_older_threads(&self, parent_id: ChannelId) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.load_older_threads(parent_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// The channel whose Threads browser is open, `None` once it closes. A new connection lets
    /// go of unjoined archived threads nothing shows (no window, box or "started a thread"
    /// line); the open browser's stay.
    pub fn set_browsing(&self, parent_id: Option<ChannelId>) {
        self.core.set_browsing(parent_id);
    }

    /// The forum whose page shows, `None` once it closes. Opening one refreshes its list and asks
    /// for its first 10 posts' messages; while it stays open, who's listed and in what order
    /// change only with `refresh_forum`, a new connection or the guild's thread sync, a deletion
    /// or a pin.
    pub fn open_forum(&self, forum_id: Option<ChannelId>) {
        self.core.open_forum(forum_id);
    }

    /// The open forum's list as the store has it now: others' new posts join, the count starts
    /// over (the "N New Posts" pill).
    pub fn refresh_forum(&self, forum_id: ChannelId) {
        self.core.refresh_forum(forum_id);
    }

    /// Loads the next page of the forum's archived posts for `view`'s tags, 25 at a time, each
    /// tag filter paging on its own. Nothing is asked while a page loads, after the last one, or
    /// after a failure until the next connection.
    pub async fn load_older_posts(
        &self,
        forum_id: ChannelId,
        view: ForumView,
    ) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.load_older_posts(forum_id, &(&view).into()).await
        })
        .await
        .map_err(Into::into)
    }

    /// Searches the forum's posts, active and archived, by name within `view`'s tags: Discord's
    /// first 25 matches in its order, kept in the store. `None` while Discord hasn't indexed the
    /// forum yet.
    pub async fn search_posts(
        &self,
        forum_id: ChannelId,
        name: String,
        view: ForumView,
    ) -> Result<Option<Vec<ChannelId>>, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.search_posts(forum_id, &name, &(&view).into()).await
        })
        .await
        .map_err(Into::into)
    }

    /// Asks for the first messages of `post_ids`, whose cards show without them: 10 a request,
    /// one request at a time; a post asked already, or that failed in the last 30 s, isn't asked
    /// again. `Store::post_preview` has them; `PostPreviewChanged` says when.
    pub fn request_post_previews(&self, forum_id: ChannelId, post_ids: Vec<ChannelId>) {
        self.core.request_post_previews(forum_id, &post_ids);
    }

    /// Searches `parent_id`'s threads, active and archived, by name, as the official client
    /// does on Enter: Discord's first 25 matches in its order, kept in the store. `None` while
    /// Discord hasn't indexed the channel yet.
    pub async fn search_threads(
        &self,
        parent_id: ChannelId,
        name: String,
    ) -> Result<Option<Vec<ChannelId>>, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.search_threads(parent_id, &name).await
        })
        .await
        .map_err(Into::into)
    }

    /// The server or app a custom emoji is from; a server only while it's discoverable (for the
    /// user's own servers, `Store.emoji_guild`).
    pub async fn emoji_source(&self, emoji_id: EmojiId) -> Result<EmojiSource, RequestError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.emoji_source(emoji_id).await },
        )
        .await
        .map(Into::into)
        .map_err(Into::into)
    }

    /// A sticker, and its pack or server.
    pub async fn sticker(&self, sticker_id: StickerId) -> Result<StickerDetails, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move { core.sticker(sticker_id).await })
            .await
            .map(Into::into)
            .map_err(Into::into)
    }

    /// The discoverable server a sticker is from, with its stickers.
    pub async fn sticker_guild(&self, sticker_id: StickerId) -> Result<SourceGuild, RequestError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.sticker_guild(sticker_id).await },
        )
        .await
        .map(Into::into)
        .map_err(Into::into)
    }

    /// One of Discord's sticker packs, with its stickers.
    pub async fn sticker_pack(&self, pack_id: StickerPackId) -> Result<StickerPack, RequestError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.sticker_pack(pack_id).await },
        )
        .await
        .map(Into::into)
        .map_err(Into::into)
    }

    /// Joins the thread; the store has it joined once Discord says yes. `InvalidRequest` for an
    /// archived thread or one the store doesn't have, before asking.
    pub async fn join_thread(
        &self,
        thread_id: ChannelId,
        location: ThreadLocation,
    ) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.join_thread(thread_id, location.into()).await
        })
        .await
        .map_err(Into::into)
    }

    /// Leaves the thread, as `join_thread` joins it.
    pub async fn leave_thread(
        &self,
        thread_id: ChannelId,
        location: ThreadLocation,
    ) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.leave_thread(thread_id, location.into()).await
        })
        .await
        .map_err(Into::into)
    }

    /// Creates a thread in `parent_id`, from `message_id` when given (never private then), and
    /// returns it once the store has it; the parent's slowmode for new threads starts. Refused
    /// with `InvalidRequest` before asking: a name empty or over 100 characters once trimmed, a
    /// loaded message that can't start a thread, a kind the user may not create; with `Slowmode`
    /// while that slowmode runs. The first message is an ordinary send in the thread afterwards.
    pub async fn create_thread(
        &self,
        parent_id: ChannelId,
        message_id: Option<MessageId>,
        name: String,
        is_private: bool,
        location: CreateThreadLocation,
    ) -> Result<ChannelId, CreateThreadError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.create_thread(parent_id, message_id, &name, is_private, location.into())
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// Creates a post in the forum `forum_id` with its first message, in one request, and
    /// returns it once the store has it as the user's own new post, with its first message; the
    /// forum's slowmode for new posts starts. `tag_ids` go in the order given. Refused with
    /// `InvalidRequest` before asking: a forum the user may not post in, a name empty or over 100
    /// characters once trimmed, a message empty or over the length limit, more than 5 tags or
    /// one the user may not apply; with `TagRequired` when the forum wants a tag; with
    /// `Slowmode` while that slowmode runs.
    pub async fn create_post(
        &self,
        forum_id: ChannelId,
        name: String,
        tag_ids: Vec<TagId>,
        content: String,
    ) -> Result<ChannelId, CreateThreadError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.create_post(forum_id, &name, &tag_ids, &content).await
        })
        .await
        .map_err(Into::into)
    }

    /// Drops the pages of `Around` loads running for the channel, so they don't replace its
    /// window: Escape or a mark as read during a jump, where no `Latest` load overtakes them.
    pub fn supersede_around_loads(&self, channel_id: ChannelId) {
        self.core.supersede_around_loads(channel_id);
    }

    /// The next place among loads and supersedes, for `load_messages`; take it where the user
    /// acts, so a supersede after it overtakes the load even before the load begins.
    pub fn reserve_placing(&self) -> u64 {
        self.core.reserve_placing()
    }

    /// The user started a reply to the message in the channel: a reply to it can be sent also
    /// once it leaves the loaded messages, and its `reply_target` stays loaded. One message per
    /// channel; another call replaces it. Held until a reply is queued in the channel,
    /// `release_reply`, the channel's removal or `close`. False, leaving any existing hold for
    /// the channel intact, where `message_actions` has no `reply` for the message or Discord
    /// refused a reply to it as deleted.
    pub fn hold_reply(&self, channel_id: ChannelId, message_id: MessageId) -> bool {
        self.core.hold_reply(channel_id, message_id)
    }

    /// The user cancelled the reply `hold_reply` was called for.
    pub fn release_reply(&self, channel_id: ChannelId) {
        self.core.release_reply(channel_id);
    }

    /// Shows the message as pending at once and resolves with Discord's ID. On an error the
    /// message stays as failed until retried or discarded. With `reply` it answers that
    /// message, as `queue_message` says.
    #[uniffi::method(default(reply = None))]
    pub async fn send_message(
        &self,
        channel_id: ChannelId,
        content: String,
        reply: Option<ReplyTo>,
    ) -> Result<MessageId, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.send_message(channel_id, content, reply.map(Into::into))
                .await
        })
        .await
        .map_err(Into::into)
    }

    /// Shows the message as pending and returns its provisional ID, or refuses (empty or too
    /// long content, a closed account) before anything is queued; `deliver_message` sends it.
    ///
    /// With `reply` the message answers that message of the channel: the pending row is a
    /// reply with its `replied_to`, its target reads as `Loaded` at once, and a retry keeps the
    /// target and the ping. A message whose `message_actions` has no `reply`, one of another
    /// channel, one that is neither loaded nor held by `hold_reply`, or one Discord refused a
    /// reply to as deleted is refused with `InvalidRequest`. A reply to the user's own message
    /// never pings.
    #[uniffi::method(default(reply = None))]
    pub fn queue_message(
        &self,
        channel_id: ChannelId,
        content: String,
        reply: Option<ReplyTo>,
    ) -> Result<MessageId, RequestError> {
        self.core
            .queue_message(channel_id, &content, reply.map(Into::into))
            .map_err(Into::into)
    }

    /// Sends a message `queue_message` queued; a detached window jumps to the present, as with
    /// `send_message`. On an error the message stays as failed. A second call for a message
    /// already on its way fails with `InvalidRequest`.
    pub async fn deliver_message(
        &self,
        channel_id: ChannelId,
        pending_id: MessageId,
    ) -> Result<MessageId, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.deliver_message(channel_id, pending_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Sends a failed message again with the same nonce; a reply with its target and its ping
    /// as it was queued.
    pub async fn retry_message(
        &self,
        channel_id: ChannelId,
        pending_id: MessageId,
    ) -> Result<MessageId, RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.retry_message(channel_id, pending_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Drops a failed message.
    pub fn discard_message(&self, channel_id: ChannelId, pending_id: MessageId) {
        self.core.discard_message(channel_id, pending_id);
    }

    /// Saves `content` as the new text of the message the row shows. Every place shows it at once
    /// with `Message.edit` `Pending` (`MessageUpdated`) until Discord's answer or its echo,
    /// whichever comes first; a refusal shows Discord's text again and leaves `Failed` with the
    /// saved text and the reason, which the error repeats. A save while one runs replaces it, and
    /// that call returns without an error. Text the message shows already sends nothing, also when
    /// it is blank or past the limit. `Request { InvalidRequest }` before asking where
    /// `MessageActions.edit` says no, or for other blank text on a message without attachments or
    /// stickers (offer to delete it instead); `Request { TooLong }` for other text past
    /// `Store::message_length_limit`.
    pub async fn edit_message(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
        content: String,
    ) -> Result<(), EditError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.edit_message(channel_id, message_id, &content).await
        })
        .await
        .map_err(Into::into)
    }

    /// Deletes the message the row shows. A failed send goes at once, without a request
    /// (`MessageDeleted`). Any other has `Message.deleting` (dim the row) until Discord
    /// answers, then goes everywhere (`MessageDeleted`); a refusal undims it and is returned.
    /// `InvalidRequest` where `MessageActions.delete` says no.
    pub async fn delete_message(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.delete_message(channel_id, message_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Forgets a refused edit (by the message's own IDs): the editor took its text back, or the
    /// user gave it up. Nothing for an edit on its way.
    pub fn dismiss_edit(&self, channel_id: ChannelId, message_id: MessageId) {
        self.core.dismiss_edit(channel_id, message_id);
    }

    /// Asks for the first page of the channel's pins (`Store::pins`) where the list needs one; a
    /// failure leaves it `Failed` and is returned. Call it whenever the list shows `NotLoaded`.
    pub async fn load_pins(&self, channel_id: ChannelId) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(
            self.runtime,
            async move { core.load_pins(channel_id).await },
        )
        .await
        .map_err(Into::into)
    }

    /// Asks for the next page while `PinsPage.has_more` says so, also after a failed one: after
    /// this connection's last pin, or the first page when none is left.
    pub async fn load_more_pins(&self, channel_id: ChannelId) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.load_more_pins(channel_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Pins the message the row shows, opening an archived thread first; the store changes with
    /// the gateway. Without `MessageActions.pin`: `Request { InvalidRequest }`, nothing asked.
    pub async fn pin(&self, channel_id: ChannelId, message_id: MessageId) -> Result<(), PinError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.pin(channel_id, message_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Unpins the message, also one only the pins list has; one that is gone counts as unpinned.
    /// Needs `MessageActions.unpin`.
    pub async fn unpin(
        &self,
        channel_id: ChannelId,
        message_id: MessageId,
    ) -> Result<(), PinError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.unpin(channel_id, message_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// Acks the channel's pins while `Store::pins_unread` says so: the dot goes at once. Call it
    /// when the pins show, and again on `PinsUnreadChanged` while they do.
    pub fn ack_pins(&self, channel_id: ChannelId) {
        self.core.ack_pins(channel_id);
    }

    /// Asks for the first page of the user's recent mentions (`Store::mentions`) when the list
    /// reads `NotLoaded` or its first page failed; otherwise returns at once. Call it whenever the
    /// inbox shows the list `NotLoaded`. A failure is thrown; the page, not the error, says
    /// whether the list reads `Failed` (not after `Closed`, nor for a request made stale).
    pub async fn load_mentions(&self) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move { core.load_mentions().await })
            .await
            .map_err(Into::into)
    }

    /// Asks for the next page while the inbox is open (`set_inbox_open(true)`) and
    /// `MentionsPage.has_more` says so, also after a failed one; returns at once otherwise.
    pub async fn load_more_mentions(&self) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move { core.load_more_mentions().await })
            .await
            .map_err(Into::into)
    }

    /// The inbox's ✓: the row goes at once and Discord's answer is returned; a refusal brings
    /// nothing back. The request goes on if the caller stops waiting.
    pub async fn remove_mention(&self, message_id: MessageId) -> Result<(), RequestError> {
        let core = self.core.clone();
        run(self.runtime, async move {
            core.remove_mention(message_id).await
        })
        .await
        .map_err(Into::into)
    }

    /// The inbox's filter, kept by the host on the device: narrowing takes out the rows it
    /// excludes, and the list reads `NotLoaded` until the next first page.
    pub fn set_mentions_filter(&self, filter: MentionsFilter) {
        self.core.set_mentions_filter(filter.into());
    }

    /// Whether the inbox shows: closed, the list keeps a page's worth, its newest rows.
    pub fn set_inbox_open(&self, open: bool) {
        self.core.set_inbox_open(open);
    }
}

/// Where the user chose to join or leave a thread, which Discord's own client tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ThreadLocation {
    /// The "…" menu of a thread beside its parent.
    SidebarOverflow,
    /// The "…" menu of a thread open full width.
    ToolbarOverflow,
    /// A thread row's context menu.
    ContextMenu,
    /// The Follow button under a forum post's first message.
    ForumToolbar,
}

impl From<ThreadLocation> for akari_core::ThreadLocation {
    fn from(location: ThreadLocation) -> Self {
        match location {
            ThreadLocation::SidebarOverflow => Self::SidebarOverflow,
            ThreadLocation::ToolbarOverflow => Self::ToolbarOverflow,
            ThreadLocation::ContextMenu => Self::ContextMenu,
            ThreadLocation::ForumToolbar => Self::ForumToolbar,
        }
    }
}

/// Where the user reacted, which Discord's own client tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReactionLocation {
    /// The reactions window's ✕, and the official client's default.
    Message,
    /// A reaction under a message, or the add button at the row's end.
    InlineButton,
    /// A quick reaction in the hover bar.
    HoverBar,
    /// A quick reaction in the message's menu.
    ContextMenu,
    /// The emoji picker.
    Picker,
    /// The bar under a forum post's first message.
    ForumToolbar,
}

impl From<ReactionLocation> for akari_core::ReactionLocation {
    fn from(location: ReactionLocation) -> Self {
        match location {
            ReactionLocation::Message => Self::Message,
            ReactionLocation::InlineButton => Self::InlineButton,
            ReactionLocation::HoverBar => Self::HoverBar,
            ReactionLocation::ContextMenu => Self::ContextMenu,
            ReactionLocation::Picker => Self::Picker,
            ReactionLocation::ForumToolbar => Self::ForumToolbar,
        }
    }
}

/// Which of an emoji's two counts: plain reactions or super reactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReactionKind {
    Normal,
    Burst,
}

impl From<ReactionKind> for akari_core::ReactionKind {
    fn from(kind: ReactionKind) -> Self {
        match kind {
            ReactionKind::Normal => Self::Normal,
            ReactionKind::Burst => Self::Burst,
        }
    }
}

/// Where the user started creating a thread, which Discord's own client tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CreateThreadLocation {
    /// A message's context menu.
    Message,
    /// The Threads browser's Create button.
    ThreadBrowserToolbar,
    /// The Threads browser's "Create Thread" when it lists none.
    ThreadBrowserEmptyState,
    /// The shortcut for creating a thread.
    KeyboardShortcut,
}

impl From<CreateThreadLocation> for akari_core::CreateThreadLocation {
    fn from(location: CreateThreadLocation) -> Self {
        match location {
            CreateThreadLocation::Message => Self::Message,
            CreateThreadLocation::ThreadBrowserToolbar => Self::ThreadBrowserToolbar,
            CreateThreadLocation::ThreadBrowserEmptyState => Self::ThreadBrowserEmptyState,
            CreateThreadLocation::KeyboardShortcut => Self::KeyboardShortcut,
        }
    }
}

/// Which messages `Account::load_messages` loads. `limit` is clamped to 1–100.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MessageLoad {
    /// The newest messages: fills a window, refreshes a stale one, or jumps to the present; not
    /// when it would replace the window for a later-placed `Around` (`PageOutcome::Overtaken`).
    Latest { limit: u8 },
    /// Before the window's first message.
    Older { limit: u8 },
    /// After the window's last message, towards the present.
    Newer { limit: u8 },
    /// Replaces the window with the messages around `message_id`, unless a later-placed `Latest`
    /// or `Around` load, or `Account::supersede_around_loads`, comes first.
    Around { message_id: MessageId, limit: u8 },
}

impl From<MessageLoad> for akari_core::MessageLoad {
    fn from(load: MessageLoad) -> Self {
        match load {
            MessageLoad::Latest { limit } => Self::Latest { limit },
            MessageLoad::Older { limit } => Self::Older { limit },
            MessageLoad::Newer { limit } => Self::Newer { limit },
            MessageLoad::Around { message_id, limit } => Self::Around {
                id: message_id,
                limit,
            },
        }
    }
}

/// What a message to send answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ReplyTo {
    /// A message of the channel the reply goes to.
    pub message_id: MessageId,
    /// Whether the reply pings the message's author: `MessageActions.reply_pings` unless the
    /// user turned it off (Shift, or the reply bar's toggle).
    pub mention: bool,
}

impl From<ReplyTo> for akari_core::ReplyTo {
    fn from(reply: ReplyTo) -> Self {
        Self {
            message: reply.message_id,
            mention: reply.mention,
        }
    }
}
