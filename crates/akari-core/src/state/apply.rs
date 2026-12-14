use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::badges::{AppBadge, Badge, Badges, Dirty};
use super::clock::Clock;
use super::events::StoreEvent;
use super::order::{self, guild_order};
use super::permissions::compute;
use super::reactions::{ReactionChange, ReactionEmoji};
use super::read_states::{Ack, ReadStates};
use super::replies::{ReplyTarget, ReplyTo};
use super::send::{Cooldowns, DEFAULT_LENGTH_LIMIT, Slowmode, length_limit};
use super::settings::{
    DisplaySettings, GuildSettings, NotificationLevel, ServerListItem, StatusSetting, UserSettings,
    server_list,
};
use super::threads::ThreadIndex;
use super::types::{
    Channel, CurrentUser, Guild, Member, Message, Role, StarterMessage, ThreadInfo,
    ThreadMembership, User,
};
use super::windows::{
    Answered, CachedMessages, CachedWindow, Cursor, LoadKind, LoadTicket, MessageWindow, Outgoing,
    StarterAsk, StarterFetch, WindowLimits, Windows,
};
use crate::gateway::{
    AvailableGuild, ChannelDelete, ChannelUpdate, DispatchEvent, GatewayGuild, GuildDelete,
    GuildEmojisUpdate, GuildMemberUpdate, GuildRoleDelete, GuildRoleEvent, GuildUpdate,
    PresenceStatus, Ready, ThreadListSync, ThreadMemberUpdate, ThreadMembersUpdate, UserUpdate,
};
use crate::load_report::PageOutcome;
use crate::model::{self, ChannelId, EmojiId, GuildId, MessageId, Permissions, Timestamp, UserId};

#[derive(Default, Clone)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct Entities {
    pub(crate) current_user: Option<Arc<CurrentUser>>,
    // DM and group DM recipients only.
    pub(crate) users: HashMap<UserId, Arc<User>>,
    pub(crate) guilds: HashMap<GuildId, Arc<Guild>>,
    pub(crate) unavailable: HashSet<GuildId>,
    // Only the current user's member in each guild.
    pub(crate) members: HashMap<GuildId, Arc<Member>>,
    pub(crate) channels: HashMap<ChannelId, Arc<Channel>>,
    pub(crate) settings: UserSettings,
    pub(crate) read_states: ReadStates,
    // Threads READY or GUILD_CREATE listed without the user's member, joined with a default one.
    pub(crate) memberless: HashSet<ChannelId>,
    // Threads the store kept across READY or GUILD_CREATE without their listing them.
    pub(crate) kept_threads: HashSet<ChannelId>,
    // READY's newest explicit content scan.
    pub(crate) scan_version: Option<u32>,
}

impl Entities {
    pub(crate) fn from_ready(ready: Ready) -> Self {
        let current = CurrentUser::from_wire(ready.user);
        let me = current.user.id;
        let mut entities = Self {
            current_user: Some(Arc::new(current)),
            settings: UserSettings::from_ready(
                ready.user_guild_settings,
                ready.user_settings_proto,
                ready.notification_settings,
            ),
            read_states: ReadStates::from_ready(ready.read_state, ready.relationships),
            scan_version: ready.explicit_content_scan_version,
            ..Self::default()
        };
        let mut recipients = HashSet::new();
        for channel in ready.private_channels {
            let (channel, users) = split_recipients(channel);
            recipients.extend(channel.recipient_ids.iter().copied());
            entities.insert_users(users);
            entities.insert_channel(Channel::from_wire(channel, None));
        }
        entities.insert_users(
            ready
                .users
                .into_iter()
                .filter(|user| recipients.contains(&user.id)),
        );
        let mut merged_members = ready.merged_members.into_iter();
        for guild in ready.guilds {
            let members = merged_members.next().unwrap_or_default();
            match guild {
                GatewayGuild::Available(guild) => entities.insert_guild(*guild, members, Some(me)),
                GatewayGuild::Unavailable(guild) => {
                    entities.unavailable.insert(guild.id);
                }
            }
        }
        entities
    }

    pub(crate) fn from_guild(guild: AvailableGuild, me: Option<UserId>) -> Self {
        let mut next = Self::default();
        next.insert_guild(guild, Vec::new(), me);
        next
    }

    fn me(&self) -> Option<UserId> {
        self.current_user.as_ref().map(|current| current.user.id)
    }

    fn server_list(&self) -> Vec<ServerListItem> {
        let by_join = guild_order(
            self.guilds
                .values()
                .map(|guild| {
                    let joined = self
                        .members
                        .get(&guild.id)
                        .and_then(|member| member.joined_at);
                    (guild.clone(), joined)
                })
                .collect(),
        );
        server_list(
            self.settings.folders.as_deref(),
            by_join.iter().map(|guild| guild.id).collect(),
        )
    }

    fn insert_users(&mut self, users: impl IntoIterator<Item = model::User>) {
        for user in users {
            self.users.insert(user.id, Arc::new(User::from_wire(user)));
        }
    }

    fn insert_channel(&mut self, channel: Channel) {
        self.channels.insert(channel.id, Arc::new(channel));
    }

    fn insert_guild(
        &mut self,
        mut guild: AvailableGuild,
        mut members: Vec<model::GuildMember>,
        me: Option<UserId>,
    ) {
        let channels = std::mem::take(&mut guild.channels);
        let threads = std::mem::take(&mut guild.threads);
        members.append(&mut guild.members);
        let guild = Guild::from_wire(guild);
        let id = guild.id;
        for channel in channels {
            self.insert_channel(Channel::from_wire(channel, Some(id)));
        }
        // User accounts are only sent the threads they joined.
        for thread in threads {
            let mut thread = Channel::from_wire(thread, Some(id));
            if let Some(info) = thread.thread.as_deref_mut()
                && info.member.is_none()
            {
                info.member = Some(ThreadMembership::default());
                self.memberless.insert(thread.id);
            }
            self.insert_channel(thread);
        }
        let own = members
            .into_iter()
            .find(|member| me.is_some() && member_user(member) == me);
        if let Some(member) = own {
            self.members
                .insert(id, Arc::new(Member::from_wire(id, member)));
        }
        self.unavailable.remove(&id);
        self.guilds.insert(id, Arc::new(guild));
    }

    // The official client's rule: the newest pin is past the one acknowledged, in a channel that
    // can be unread (not muted, not a thread the user hasn't joined or that is archived, not a
    // message-request or spam DM, not a Server Guide resource channel).
    pub(crate) fn pins_unread(&self, channel: ChannelId, now: Timestamp) -> bool {
        let Some(stored) = self.channels.get(&channel) else {
            return false;
        };
        let Some(pinned) = stored.last_pin_timestamp else {
            return false;
        };
        let untracked = stored.is_guild_resource()
            || stored.message_request
            || stored.spam
            || stored
                .thread
                .as_deref()
                .is_some_and(|info| info.archived || !info.joined());
        if untracked || self.channel_muted_at(channel, now) {
            return false;
        }
        let acked = self.read_states.pins_acked(channel);
        pinned.unix_millis() > acked.map_or(0, Timestamp::unix_millis)
    }

    // A thread's own mute is on its member; neither a muted channel nor a muted category mutes it.
    pub(crate) fn channel_muted_at(&self, channel: ChannelId, now: Timestamp) -> bool {
        let Some(stored) = self.channels.get(&channel) else {
            return false;
        };
        stored
            .thread
            .as_deref()
            .and_then(|info| info.member)
            .is_some_and(|member| member.muted_now(now))
            || self
                .settings
                .guild(stored.guild_id)
                .and_then(|settings| settings.channels.get(&channel))
                .is_some_and(|own| own.muted_now(now))
    }

    // A thread inherits from its channel, which inherits from its category.
    pub(crate) fn notification_level(&self, channel: ChannelId) -> NotificationLevel {
        let guild = self
            .channels
            .get(&channel)
            .and_then(|stored| stored.guild_id);
        let settings = self.settings.guild(guild);
        let mut next = Some(channel);
        for _ in 0..3 {
            let Some(id) = next else {
                break;
            };
            if let Some(level) = settings
                .and_then(|settings| settings.channels.get(&id))
                .and_then(|own| own.level)
            {
                return level;
            }
            next = self.channels.get(&id).and_then(|stored| stored.parent_id);
        }
        self.guild_level(guild)
    }

    // The official client's `resolvedMessageNotifications` (module 543465): unlike the level
    // above, a thread's skips its channel's category.
    pub(crate) fn gate_level(&self, channel: &Channel) -> NotificationLevel {
        let settings = self.settings.guild(channel.guild_id);
        let own = |id: ChannelId| settings?.channels.get(&id)?.level;
        own(channel.id)
            .or_else(|| channel.parent_id.and_then(own))
            .unwrap_or_else(|| self.guild_level(channel.guild_id))
    }

    fn guild_level(&self, guild: Option<GuildId>) -> NotificationLevel {
        self.settings
            .guild(guild)
            .and_then(|settings| settings.level)
            .or_else(|| {
                guild
                    .and_then(|id| self.guilds.get(&id))
                    .map(|guild| guild.default_message_notifications)
            })
            .unwrap_or(NotificationLevel::AllMessages)
    }

    pub(crate) fn permissions(&self, channel: ChannelId, now_millis: i64) -> Option<Permissions> {
        let channel = self.channels.get(&channel)?;
        let guild_id = channel.guild_id?;
        let guild = self.guilds.get(&guild_id)?;
        let member = self.members.get(&guild_id)?;
        let me = self.me()?;
        let parent = if channel.is_thread() {
            Some(&**self.channels.get(&channel.parent_id?)?)
        } else {
            None
        };
        Some(compute(guild, me, member, channel, parent, now_millis))
    }

    fn guild_channels(&self, guild: GuildId) -> HashMap<ChannelId, Arc<Channel>> {
        self.channels
            .iter()
            .filter(|(_, channel)| channel.guild_id == Some(guild))
            .map(|(id, channel)| (*id, channel.clone()))
            .collect()
    }
}

fn member_user(member: &model::GuildMember) -> Option<UserId> {
    member.user.as_ref().map(|user| user.id).or(member.user_id)
}

fn split_recipients(mut channel: model::Channel) -> (model::Channel, Vec<model::User>) {
    let users = std::mem::take(&mut channel.recipients);
    if channel.recipient_ids.is_empty() {
        channel.recipient_ids = users.iter().map(|user| user.id).collect();
    }
    (channel, users)
}

enum Change<'a, T> {
    Added(&'a Arc<T>),
    Updated {
        before: &'a Arc<T>,
        after: &'a Arc<T>,
    },
    Removed(&'a Arc<T>),
}

// Sorted by key, so a diff's events come in a stable order.
fn changes<'a, K: Copy + Ord + Hash, T: PartialEq>(
    old: &'a HashMap<K, Arc<T>>,
    new: &'a HashMap<K, Arc<T>>,
) -> Vec<Change<'a, T>> {
    let keys: BTreeSet<K> = old.keys().chain(new.keys()).copied().collect();
    keys.into_iter()
        .filter_map(|key| match (old.get(&key), new.get(&key)) {
            (None, Some(added)) => Some(Change::Added(added)),
            (Some(before), Some(after)) if before != after => {
                Some(Change::Updated { before, after })
            }
            (Some(removed), None) => Some(Change::Removed(removed)),
            _ => None,
        })
        .collect()
}

fn push_channel_changes(
    old: &HashMap<ChannelId, Arc<Channel>>,
    new: &HashMap<ChannelId, Arc<Channel>>,
    skip: impl Fn(&Channel) -> bool,
    events: &mut Vec<StoreEvent>,
) {
    for change in changes(old, new) {
        match change {
            Change::Added(channel) if !skip(channel) => {
                events.push(StoreEvent::ChannelAdded(channel.clone()));
            }
            // A guild channel's newest message alone changes without an event, as it does live.
            Change::Updated { before, after }
                if !skip(after)
                    && !(after.guild_id.is_some() && before.same_apart_from_activity(after)) =>
            {
                events.push(StoreEvent::ChannelUpdated(after.clone()));
            }
            Change::Removed(channel) if !skip(channel) => events.push(StoreEvent::ChannelRemoved {
                channel_id: channel.id,
                guild_id: channel.guild_id,
            }),
            _ => {}
        }
    }
}

/// What the store derives from its entities, built before a READY or a restore takes the lock.
pub(crate) struct Derived {
    badges: Badges,
    threads: ThreadIndex,
    // Threads added after the build, whose badges the swap computes.
    late: Vec<ChannelId>,
}

impl Derived {
    pub(crate) fn build(entities: &Entities, now_millis: i64) -> Self {
        let threads = ThreadIndex::build(entities);
        Self {
            badges: Badges::build(entities, &threads, now_millis),
            threads,
            late: Vec::new(),
        }
    }

    pub(crate) fn add_thread(&mut self, thread: &Channel) {
        self.threads.add(thread);
        self.late.push(thread.id);
    }
}

// What a READY's swap replays of the local acks taken while it was prepared.
#[cfg_attr(test, derive(PartialEq))]
struct Journal {
    // READY's account.
    user: UserId,
    acks: Vec<(ChannelId, MessageId)>,
    // Undone since: nothing to replay, but their badges moved after the diff.
    undone: BTreeSet<ChannelId>,
}

// What the store made of a thread Get Channel brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Learned {
    Kept,
    NotAThread,
    // Its guild isn't in the store: down, or not restored yet.
    Unplaced,
}

pub(crate) struct ReadyDiff {
    events: Vec<StoreEvent>,
    removed_channels: Vec<ChannelId>,
}

#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct State {
    entities: Entities,
    badges: Badges,
    threads: ThreadIndex,
    // What the current write changed that can move a badge.
    dirty: Dirty,
    ready: bool,
    restored: bool,
    windows: Windows,
    cooldowns: Cooldowns,
    // Creating threads has a cooldown of its own in the parent (Discord's CreateThread slowmode).
    thread_cooldowns: Cooldowns,
    // The channels the user is reading: a channel and the thread beside it.
    reading: Vec<reading::Reading>,
    // The channels whose lists the host shows.
    open: Vec<ChannelId>,
    // Whether the main window has focus; until the host says otherwise, a launch the user started.
    focused: bool,
    // Marked unread while open: not read again until the user leaves or marks them read.
    held: Vec<ChannelId>,
    // Their local acks from the latest write, for the account to send.
    due: Vec<Ack>,
    // Channels whose cursor came from an unread update and may be behind Discord's.
    stale_cursors: HashSet<ChannelId>,
    // Open while a READY is prepared.
    journal: Option<Journal>,
    // Replayed acks that kept READY's mention count: their echo brings Discord's.
    recounts: HashMap<ChannelId, MessageId>,
    // The memberships of joined threads in guilds that are down, for their GUILD_CREATE.
    outage_members: HashMap<ChannelId, (GuildId, ThreadMembership)>,
    // The channels of guilds that are down, whose read states go if the user leaves meanwhile.
    outage_channels: HashMap<GuildId, Vec<ChannelId>>,
    // Joins for threads the store doesn't have yet, for the THREAD_CREATE that brings them.
    pending_joins: HashMap<ChannelId, ThreadMembership>,
    // Threads Get Channel refused or didn't find, for the session.
    unavailable_threads: HashSet<ChannelId>,
    // Threads Get Channel brought this session.
    fetched_threads: HashSet<ChannelId>,
    // Each thread's newest message, for its box; never cached.
    latest: HashMap<ChannelId, Arc<Message>>,
    // The user's own reactions whose requests are on their way.
    reacting: Vec<reactions::OwnReaction>,
    edits: super::edits::Edits,
    // Threads messages brought before their guild was known.
    unplaced_threads: HashMap<ChannelId, model::Channel>,
    // Unjoined threads kept across the last READY that neither the gateway nor a request has
    // brought since: archived meanwhile, for all the store knows.
    unconfirmed: HashSet<ChannelId>,
    // Each channel's pages of archived threads in this connection.
    older: HashMap<ChannelId, browser::OlderPages>,
    // READYs so far: an answer to a request asked before the last one says nothing about this
    // connection.
    generation: u64,
    // The channel whose Threads browser is open.
    browsing: Option<ChannelId>,
    // The forum whose page shows, as its list last refreshed.
    forum_list: Option<forum::ForumList>,
    // Each forum tag filter's pages of archived posts in this connection.
    forum_pages: HashMap<forum::PageKey, forum::ForumPages>,
    // Forum posts' first messages from post-data and searches (`None`: deleted), and what's asked.
    previews: forum::Previews,
    // Forum posts' new-message counts in this connection.
    post_counts: forum::PostCounts,
    page_tickets: u64,
    // Explicit content scans asked and given up on this session.
    scans: super::media::Scans,
    tone: super::picker::ToneWish,
    // Chosen through `Account::set_status`, until the synced settings name another status.
    chosen_status: Option<PresenceStatus>,
    notifications: super::notifications::Notifications,
    // The app badge as `AppBadgeChanged` last announced it.
    announced_badge: AppBadge,
    // The rows `mentions` showed at the end of the last write.
    shown_mentions: Vec<MessageId>,
    // Set when mention rows or entity visibility state changed since the last `note_mentions`.
    mentions_dirty: bool,
    clock: Arc<Clock>,
}

// What applying a dispatch produced for the account's ack queue.
#[derive(Default)]
pub(crate) struct Applied {
    // The acks of the channels being read that the event left unread.
    pub(crate) acks: Vec<Ack>,
    // The user's own message moved the channel's read state to it.
    pub(crate) read_by_message: Option<(ChannelId, MessageId)>,
}

impl State {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::with_limits(super::windows::DEFAULT_LIMITS, Arc::new(Clock::new()))
    }

    pub(crate) fn with_limits(limits: WindowLimits, clock: Arc<Clock>) -> Self {
        Self {
            entities: Entities::default(),
            badges: Badges::default(),
            threads: ThreadIndex::default(),
            dirty: Dirty::default(),
            ready: false,
            restored: false,
            windows: Windows::new(limits),
            cooldowns: Cooldowns::default(),
            thread_cooldowns: Cooldowns::default(),
            reading: Vec::new(),
            open: Vec::new(),
            focused: true,
            held: Vec::new(),
            due: Vec::new(),
            stale_cursors: HashSet::new(),
            journal: None,
            recounts: HashMap::new(),
            outage_members: HashMap::new(),
            outage_channels: HashMap::new(),
            pending_joins: HashMap::new(),
            unavailable_threads: HashSet::new(),
            fetched_threads: HashSet::new(),
            latest: HashMap::new(),
            reacting: Vec::new(),
            edits: super::edits::Edits::default(),
            unplaced_threads: HashMap::new(),
            unconfirmed: HashSet::new(),
            older: HashMap::new(),
            generation: 0,
            browsing: None,
            forum_list: None,
            forum_pages: HashMap::new(),
            previews: forum::Previews::default(),
            post_counts: forum::PostCounts::default(),
            page_tickets: 0,
            scans: super::media::Scans::default(),
            tone: super::picker::ToneWish::default(),
            chosen_status: None,
            notifications: super::notifications::Notifications::default(),
            announced_badge: AppBadge::default(),
            shown_mentions: Vec::new(),
            mentions_dirty: false,
            clock,
        }
    }

    // The store's clock, which the deadline task reads too.
    pub(crate) fn now_millis(&self) -> i64 {
        self.clock.now_millis()
    }

    pub(crate) fn replace(&mut self, mut next: Entities, events: &mut Vec<StoreEvent>) {
        self.keep_unreadable_settings(&mut next);
        self.keep_memberships(&mut next);
        self.keep_known_threads(&mut next);
        let derived = Derived::build(&next, self.now_millis());
        let diff = self.ready_diff(&next, &derived);
        self.swap(next, derived, diff, events);
    }

    // A READY whose settings proto didn't decode keeps what the store had from the proto.
    pub(crate) fn keep_unreadable_settings(&self, next: &mut Entities) {
        if std::mem::take(&mut next.settings.unreadable) {
            next.settings.folders = self.entities.settings.folders.clone();
            next.settings.display = self.entities.settings.display;
            next.settings.skin_tone = self.entities.settings.skin_tone;
            next.settings.status = self.entities.settings.status;
            next.settings.quiet = self.entities.settings.quiet;
        }
    }

    // A payload without the user's member says nothing about its mute or level, and one
    // without the join time nothing about when the user joined.
    pub(crate) fn keep_memberships(&self, next: &mut Entities) {
        let memberless = std::mem::take(&mut next.memberless);
        for (id, channel) in &mut next.channels {
            let Some(member) = channel.thread.as_deref().and_then(|info| info.member) else {
                continue;
            };
            let whole = memberless.contains(id);
            if !whole && member.joined_at.is_some() {
                continue;
            }
            let Some(known) = self.stored_member(*id) else {
                continue;
            };
            if let Some(info) = Arc::make_mut(channel).thread.as_deref_mut() {
                info.member = Some(if whole {
                    known
                } else {
                    with_join_time(member, Some(known))
                });
            }
        }
    }

    // The membership the store has for a thread: its own, one kept through an outage, or a
    // join waiting for its thread.
    fn stored_member(&self, thread: ChannelId) -> Option<ThreadMembership> {
        self.entities
            .channels
            .get(&thread)
            .and_then(|known| known.thread.as_deref()?.member)
            .or_else(|| self.outage_members.get(&thread).map(|(_, member)| *member))
            .or_else(|| self.pending_joins.get(&thread).copied())
    }

    // `None` before the first READY or a restore, which leave nothing to diff against.
    pub(crate) fn ready_diff(&self, next: &Entities, derived: &Derived) -> Option<ReadyDiff> {
        if !self.ready && !self.restored {
            return None;
        }
        let mut events = Vec::new();
        self.diff(next, &mut events);
        self.badges.diff(&derived.badges, &mut events);
        let removed_channels = self
            .entities
            .channels
            .keys()
            .filter(|channel| !next.channels.contains_key(channel))
            .copied()
            .collect();
        Some(ReadyDiff {
            events,
            removed_channels,
        })
    }

    pub(crate) fn begin_journal(&mut self, user: UserId) {
        self.journal = Some(Journal {
            user,
            acks: Vec::new(),
            undone: BTreeSet::new(),
        });
    }

    pub(crate) fn end_journal(&mut self) {
        self.journal = None;
    }

    #[cfg(test)]
    pub(crate) fn journaling(&self) -> bool {
        self.journal.is_some()
    }

    // Returns the old state, so the caller can drop it after releasing the lock.
    pub(crate) fn swap(
        &mut self,
        mut next: Entities,
        mut derived: Derived,
        mut diff: Option<ReadyDiff>,
        events: &mut Vec<StoreEvent>,
    ) -> (Entities, Derived) {
        // READY doesn't carry them: they're Akari's, kept with the account.
        if self.entities.me().is_none_or(|me| next.me() == Some(me)) {
            next.settings.age_agreements = self.entities.settings.age_agreements.clone();
            next.settings.reaction_uses = self.entities.settings.reaction_uses.clone();
        }
        // The first READY has no synced status to tell a change from.
        if self.ready {
            self.follow_status(self.entities.settings.status, next.settings.status);
        }
        self.recounts = match self.journal.take() {
            Some(journal) => self.replay(&journal, &mut next, &mut derived, diff.as_mut()),
            None => HashMap::new(),
        };
        // Known since the READY's own passes.
        for thread in self.keep_known_threads(&mut next) {
            derived.add_thread(&thread);
        }
        // Their badges weren't built with the READY's.
        let mut late = std::mem::take(&mut derived.late);
        late.extend(
            self.fetched_threads
                .iter()
                .filter(|id| next.channels.contains_key(id)),
        );
        if let Some(diff) = diff {
            events.extend(diff.events.into_iter().filter(|event| {
                !matches!(
                    event,
                    StoreEvent::ChannelRemoved { channel_id, .. }
                        if next.channels.contains_key(channel_id)
                )
            }));
            for channel in diff.removed_channels {
                if !next.channels.contains_key(&channel) {
                    self.windows.drop_channel(channel);
                    let down = self
                        .entities
                        .channels
                        .get(&channel)
                        .and_then(|c| c.guild_id)
                        .is_some_and(|guild| next.unavailable.contains(&guild));
                    if !down {
                        self.edits.forget_channel(channel);
                    }
                    self.latest.remove(&channel);
                }
            }
        }
        // Pages loaded before READY predate this session; a first READY without a restore leaves
        // never-loaded windows alone.
        if self.ready || self.restored {
            self.windows.mark_stale(events);
        } else {
            self.windows.mark_loaded_stale(events);
        }
        let first = !self.ready;
        self.ready = true;
        self.mentions_dirty = true;
        events.push(StoreEvent::Ready);
        self.dirty = Dirty::default();
        for thread in late {
            self.dirty.channel(thread);
        }
        self.keep_outage_members(&next);
        self.pending_joins.clear();
        let old = Derived {
            badges: std::mem::replace(&mut self.badges, derived.badges),
            threads: std::mem::replace(&mut self.threads, derived.threads),
            late: Vec::new(),
        };
        let old = (std::mem::replace(&mut self.entities, next), old);
        // Blocked or ignored while Akari was away.
        self.drop_ignored_mentions(events);
        // Before READY's reading acks the forum at "now".
        if first {
            self.begin_forum_visit(events);
        }
        self.ask_first_messages_again();
        // READY's cursors are fresh.
        self.stale_cursors.clear();
        self.forget_post_counts();
        self.forget_echoes();
        self.follow_ready();
        self.follow_ready_threads();
        self.place_waiting_threads(events);
        // A guild READY doesn't list won't come in this session.
        self.unplaced_threads.clear();
        self.notifications
            .new_session(&self.entities.read_states, events);
        self.refresh_badges(self.now_millis(), events);
        self.forget_gone_scans();
        old
    }

    pub(crate) fn me(&self) -> Option<UserId> {
        self.entities.me()
    }

    pub(crate) fn had_ready(&self) -> bool {
        self.ready
    }

    // Only before the first READY: a READY that came first is fresher than any cache, and one
    // being prepared would be swapped in undiffed.
    pub(crate) fn restore(
        &mut self,
        cached: Entities,
        derived: Derived,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        if self.ready || self.restored || self.journal.is_some() {
            let me = self
                .me()
                .or(self.journal.as_ref().map(|journal| journal.user));
            // The host's file can be another account's than READY's.
            if cached.me() == me {
                self.keep_cached_agreements(&cached, events);
                // A READY that beat the restore knows nothing of them; the flusher would erase them.
                Arc::make_mut(&mut self.entities.settings.reaction_uses)
                    .merge(&cached.settings.reaction_uses);
            }
            return false;
        }
        self.entities = cached;
        self.badges = derived.badges;
        self.threads = derived.threads;
        self.restored = true;
        self.mentions_dirty = true;
        events.push(StoreEvent::Restored);
        self.place_waiting_threads(events);
        true
    }

    fn diff(&self, next: &Entities, events: &mut Vec<StoreEvent>) {
        #[cfg(test)]
        tests::run_diff_hook();
        let old = &self.entities;
        if let Some(current) = &next.current_user
            && old.current_user.as_ref() != Some(current)
        {
            events.push(StoreEvent::CurrentUserUpdated(current.clone()));
        }
        for change in changes(&old.users, &next.users) {
            if let Change::Updated { after: user, .. } = change {
                events.push(StoreEvent::UserUpdated(user.clone()));
            }
        }

        let ids: BTreeSet<GuildId> = [&old.guilds, &next.guilds]
            .into_iter()
            .flat_map(HashMap::keys)
            .chain(old.unavailable.iter().chain(&next.unavailable))
            .copied()
            .collect();
        let mut kept = HashSet::new();
        for id in ids {
            let was_down = old.unavailable.contains(&id);
            let is_down = next.unavailable.contains(&id);
            match (old.guilds.get(&id), next.guilds.get(&id)) {
                (Some(before), Some(after)) => {
                    kept.insert(id);
                    if !before.shows_the_same(after) {
                        events.push(StoreEvent::GuildUpdated(after.clone()));
                    }
                    if before.emojis != after.emojis {
                        events.push(StoreEvent::GuildEmojisChanged { guild_id: id });
                    }
                }
                (None, Some(after)) => events.push(StoreEvent::GuildAdded(after.clone())),
                (Some(_), None) | (None, None) if is_down && !was_down => {
                    events.push(StoreEvent::GuildUnavailable { guild_id: id });
                }
                (Some(_), None) | (None, None) if !is_down => {
                    events.push(StoreEvent::GuildRemoved { guild_id: id });
                }
                _ => {}
            }
        }

        for change in changes(&old.members, &next.members) {
            if let Change::Added(member) | Change::Updated { after: member, .. } = change
                && kept.contains(&member.guild_id)
            {
                events.push(StoreEvent::CurrentMemberUpdated(member.clone()));
            }
        }
        // Channels of added, removed or unavailable guilds come with their guild's event.
        let implied = |channel: &Channel| channel.guild_id.is_some_and(|id| !kept.contains(&id));
        push_channel_changes(&old.channels, &next.channels, implied, events);

        let now = Timestamp::from_unix_millis(self.now_millis());
        let mut dots: Vec<ChannelId> = next
            .channels
            .keys()
            .filter(|id| old.channels.contains_key(id))
            .filter(|id| old.pins_unread(**id, now) != next.pins_unread(**id, now))
            .copied()
            .collect();
        dots.sort_unstable();
        events.extend(
            dots.into_iter()
                .map(|channel_id| StoreEvent::PinsUnreadChanged { channel_id }),
        );

        if old.server_list() != next.server_list() {
            events.push(StoreEvent::ServerListChanged);
        }
        if old.settings.display != next.settings.display {
            events.push(StoreEvent::DisplaySettingsChanged);
        }
        let wanted = self.tone.wanted;
        if wanted.unwrap_or(old.settings.skin_tone) != wanted.unwrap_or(next.settings.skin_tone) {
            events.push(StoreEvent::SkinToneChanged);
        }
        let settings: BTreeSet<Option<GuildId>> = [&old.settings.guilds, &next.settings.guilds]
            .into_iter()
            .flat_map(HashMap::keys)
            .copied()
            .collect();
        for guild_id in settings {
            if old.settings.guild(guild_id) != next.settings.guild(guild_id) {
                events.push(StoreEvent::GuildSettingsChanged { guild_id });
            }
        }
    }

    pub(crate) fn apply(&mut self, event: DispatchEvent, events: &mut Vec<StoreEvent>) -> Applied {
        let behind = self.lists_behind();
        let mut applied = Applied::default();
        self.apply_event(event, events, &mut applied);
        if events
            .iter()
            .any(|event| matches!(event, StoreEvent::MentionsChanged))
        {
            self.mentions_dirty = true;
        }
        self.tell_lists_behind(behind, events);
        self.settle(self.now_millis(), events);
        applied
    }

    // The end of a write that can move a cursor: the channel being read stays read.
    fn settle(&mut self, now_millis: i64, events: &mut Vec<StoreEvent>) {
        self.follow_reading();
        self.refresh_badges(now_millis, events);
    }

    fn refresh_badges(&mut self, now_millis: i64, events: &mut Vec<StoreEvent>) {
        self.flush_post_counts(events);
        if self.dirty.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut self.dirty);
        self.badges
            .update(&self.entities, &self.threads, dirty, now_millis, events);
    }

    // The channel, and its threads, whose permissions follow its overwrites.
    fn mark_channel(&mut self, channel: &Channel) {
        self.dirty.channel(channel.id);
        for thread in self.threads.of(channel.id) {
            self.dirty.channel(thread);
        }
    }

    fn apply_event(
        &mut self,
        event: DispatchEvent,
        events: &mut Vec<StoreEvent>,
        applied: &mut Applied,
    ) {
        use DispatchEvent as E;

        match event {
            E::Ready(ready) => {
                self.mentions_dirty = true;
                self.replace(Entities::from_ready(*ready), events);
            }
            E::ReadySupplemental(supplemental) => {
                for channel in supplemental.lazy_private_channels {
                    self.put_channel(channel, events);
                }
            }
            E::GuildCreate(guild) => {
                self.mentions_dirty = true;
                match *guild {
                    GatewayGuild::Available(guild) => self.guild_create(*guild, events),
                    GatewayGuild::Unavailable(guild) => {
                        self.tracking_server_list(events, |state, events| {
                            state.guild_down(guild.id, events);
                        });
                    }
                }
            }
            E::GuildUpdate(update) => {
                self.mentions_dirty = true;
                self.guild_update(*update, events);
            }
            E::GuildDelete(delete) => {
                self.mentions_dirty = true;
                self.tracking_server_list(events, |state, events| {
                    state.guild_delete(delete, events);
                });
            }
            E::GuildRoleCreate(event) | E::GuildRoleUpdate(event) => {
                self.mentions_dirty = true;
                self.put_role(*event, events);
            }
            E::GuildRoleDelete(delete) => {
                self.mentions_dirty = true;
                self.delete_role(delete, events);
            }
            E::GuildEmojisUpdate(update) => self.put_emojis(*update, events),
            E::GuildMemberUpdate(update) => {
                self.mentions_dirty = true;
                self.member_update(*update, events);
            }
            E::ChannelCreate(channel) => self.put_channel(*channel, events),
            E::ThreadCreate(thread) => {
                let (id, parent) = (thread.id, thread.parent_id);
                let (owner, newly_created) = (thread.owner_id, thread.newly_created);
                self.put_channel(*thread, events);
                self.note_post(parent, id);
                if newly_created {
                    self.read_own_post(parent, id, owner);
                    self.await_post(id);
                }
                self.forum_post_created(id, parent, owner, newly_created, events);
            }
            E::ChannelUpdate(update) | E::ThreadUpdate(update) => {
                self.mentions_dirty = true;
                self.channel_update(*update, events);
            }
            E::ChannelDelete(delete) | E::ThreadDelete(delete) => {
                self.mentions_dirty = true;
                self.channel_delete(delete, events);
            }
            E::UserUpdate(update) => {
                self.mentions_dirty = true;
                self.user_update(*update, events);
            }
            E::MessageCreate(message) => {
                let message = self.edits.admit(*message);
                let (channel, id, author) = (message.channel_id, message.id, message.author.id);
                let nonce = message
                    .nonce
                    .as_ref()
                    .and_then(model::Nonce::as_u64)
                    .map(MessageId::new);
                self.put_threads_of(std::slice::from_ref(&message), events);
                // A message in a thread kept across READY shows it's still there.
                self.unconfirmed.remove(&channel);
                let boxed = self.count_created(&message) | self.note_live_latest(&message);
                if boxed {
                    self.reread_boxes(channel, events);
                }
                self.note_first_message(&message, true, events);
                self.count_post_message(&message);
                let now = Timestamp::from_unix_millis(self.now_millis());
                let concern = self
                    .entities
                    .channels
                    .get(&channel)
                    .and_then(|stored| self.concern(stored, &message, now));
                let read = self.read_message(&message, concern);
                applied.read_by_message = read.by_message;
                let listed = self
                    .live_mention(&message, concern)
                    .then(|| message.clone());
                // Before the message's own rule, whose notification would have the same IDs.
                self.notify_post(&message, events);
                if read.fresh {
                    self.notify_message(&message, concern, now, events);
                }
                self.dirty.channel(channel);
                let forced = self.forced_through(&message);
                self.windows.live(message, &self.entities.users, events);
                if let Some(listed) = listed {
                    self.insert_mention(listed, events);
                }
                let moved = self.note_message(channel, id, events);
                if moved && !forced {
                    self.stale_cursors.remove(&channel);
                }
                if moved && !boxed {
                    self.note_thread_activity(channel, events);
                }
                if Some(author) == self.entities.me() {
                    self.note_own_message(channel, nonce);
                }
            }
            E::MessageUpdate(update) => {
                if let Some(thread) = update.thread.as_deref() {
                    self.put_thread(thread.clone(), events);
                }
                let (channel, id) = (update.channel_id, update.id);
                let pending = |state: &Self| {
                    matches!(
                        state.edits.edit(channel, id),
                        Some(crate::state::MessageEdit::Pending)
                    )
                };
                let was = pending(self);
                let update = self.edits.heard(*update);
                self.update_message(update, events);
                // The echo may end `Pending` with every copy as it was.
                if was != pending(self) {
                    self.announce(channel, id, events);
                }
            }
            E::MessageDelete(delete) => {
                self.remove_messages(delete.channel_id, &[delete.id], true, events);
            }
            E::MessageDeleteBulk(delete) => {
                self.remove_messages(delete.channel_id, &delete.ids, true, events);
            }
            E::UserGuildSettingsUpdate(settings) => {
                let guild_id = settings.guild_id;
                if self.entities.settings.put_guild(*settings) {
                    self.dirty.guild(guild_id);
                    events.push(StoreEvent::GuildSettingsChanged { guild_id });
                }
            }
            E::UserSettingsProtoUpdate(update) => {
                let shown = self.skin_tone();
                let status = self.entities.settings.status;
                self.tracking_server_list(events, |state, events| {
                    if state.entities.settings.apply_proto(*update) {
                        events.push(StoreEvent::DisplaySettingsChanged);
                    }
                });
                self.tone_moved(shown, events);
                self.follow_status(status, self.entities.settings.status);
            }
            E::NotificationSettingsUpdate(settings) => {
                self.set_notification_flags(settings.flags, None, events);
            }
            E::MessageAck(ack) => {
                // From any session, as the official client clears them (module 534765).
                if ack.ack_type == 0 {
                    self.notifications.clear(ack.channel_id, events);
                }
                self.apply_ack(&ack);
            }
            E::ChannelUnreadUpdate(update) => {
                self.note_unreads(update.guild_id, &update.channel_unread_updates, events);
            }
            E::PassiveUpdateV2(update) => {
                self.note_unreads(update.guild_id, &update.updated_channels, events);
            }
            E::RelationshipAdd(relationship) => {
                let user = relationship.id;
                let was = self.entities.read_states.is_friend(user);
                self.entities.read_states.relate(relationship);
                self.friendship_changed(user, was, events);
                self.relationship_changed(user, events);
            }
            E::RelationshipUpdate(update) => {
                let user = update.id;
                let was = self.entities.read_states.is_friend(user);
                self.entities.read_states.update_relationship(update);
                self.friendship_changed(user, was, events);
                self.relationship_changed(user, events);
            }
            E::RelationshipRemove(removed) => {
                let user = removed.id;
                let was = self.entities.read_states.is_friend(user);
                self.entities.read_states.unrelate(removed);
                self.friendship_changed(user, was, events);
                // The client filters its list again on every relationship dispatch (module 849171).
                self.drop_ignored_mentions(events);
            }
            E::RecentMentionDelete(delete) => {
                self.windows.remove_mention(delete.message_id, events);
            }
            E::ThreadMemberUpdate(update) => {
                self.mentions_dirty = true;
                self.thread_member_update(*update, events);
            }
            E::ThreadMembersUpdate(update) => {
                self.mentions_dirty = true;
                self.thread_members_update(*update, events);
            }
            E::ThreadListSync(sync) => {
                self.mentions_dirty = true;
                self.thread_list_sync(*sync, events);
            }
            E::ForumUnreads(unreads) => self.forum_unreads(&unreads),
            E::Resumed => {
                self.forget_unanswered_forum_unreads();
                self.notify_replayed(events);
            }
            E::MessageReactionAdd(reaction) => self.reaction_event(*reaction, true, events),
            E::MessageReactionRemove(reaction) => self.reaction_event(*reaction, false, events),
            E::MessageReactionRemoveAll(removal) => self.react(
                removal.channel_id,
                removal.message_id,
                &[ReactionChange::RemoveAll],
                events,
            ),
            E::MessageReactionRemoveEmoji(removal) => {
                if let Some(emoji) = ReactionEmoji::from_wire(removal.emoji) {
                    self.react(
                        removal.channel_id,
                        removal.message_id,
                        &[ReactionChange::RemoveEmoji(emoji)],
                        events,
                    );
                }
            }
            E::MessageReactionAddMany(many) => self.reactions_added(*many, events),
            E::ChannelPinsUpdate(update) => {
                self.changing_pins(update.channel_id, events, |state| {
                    if let Some(stored) = state.entities.channels.get_mut(&update.channel_id)
                        && stored.last_pin_timestamp != update.last_pin_timestamp
                    {
                        Arc::make_mut(stored).last_pin_timestamp = update.last_pin_timestamp;
                    }
                });
                self.name_pin(update.channel_id, events);
            }
            E::ChannelPinsAck(ack) => {
                self.changing_pins(ack.channel_id, events, |state| {
                    let newest = state
                        .entities
                        .channels
                        .get(&ack.channel_id)
                        .and_then(|stored| stored.last_pin_timestamp);
                    // Without a time the official client takes it to be for the newest pin.
                    let acked = ack.timestamp.filter(|time| time.unix_millis() > 0);
                    if let Some(acked) = acked.or(newest) {
                        state.entities.read_states.ack_pins(ack.channel_id, acked);
                    }
                });
            }
            E::Other(_) => {}
        }
    }

    fn changing_pins(
        &mut self,
        channel: ChannelId,
        events: &mut Vec<StoreEvent>,
        change: impl FnOnce(&mut Self),
    ) {
        let now = Timestamp::from_unix_millis(self.now_millis());
        let before = self.entities.pins_unread(channel, now);
        change(self);
        if self.entities.pins_unread(channel, now) != before {
            events.push(StoreEvent::PinsUnreadChanged {
                channel_id: channel,
            });
        }
    }

    fn tracking_server_list(
        &mut self,
        events: &mut Vec<StoreEvent>,
        change: impl FnOnce(&mut Self, &mut Vec<StoreEvent>),
    ) {
        let before = self.entities.server_list();
        change(self, events);
        if self.entities.server_list() != before {
            events.push(StoreEvent::ServerListChanged);
        }
    }

    fn put_user(&mut self, user: model::User, events: &mut Vec<StoreEvent>) {
        let user = User::from_wire(user);
        match self.entities.users.get(&user.id) {
            Some(known) if **known == user => {}
            Some(_) => {
                let user = Arc::new(user);
                self.entities.users.insert(user.id, user.clone());
                events.push(StoreEvent::UserUpdated(user));
            }
            None => {
                self.entities.users.insert(user.id, Arc::new(user));
            }
        }
    }

    fn put_channel(&mut self, channel: model::Channel, events: &mut Vec<StoreEvent>) {
        if let Some(guild) = channel.guild_id
            && !self.entities.guilds.contains_key(&guild)
        {
            tracing::debug!(
                channel_id = channel.id.get(),
                guild_id = guild.get(),
                "skipping a channel in an unknown guild"
            );
            return;
        }
        self.mentions_dirty = true;
        let (channel, users) = split_recipients(channel);
        for user in users {
            self.put_user(user, events);
        }
        let mut channel = Channel::from_wire(channel, None);
        self.unconfirmed.remove(&channel.id);
        if let Some(known) = self.entities.channels.get(&channel.id) {
            if let Some(last) = known.last_message_id {
                channel.note_message(last);
            }
            // Absent in most thread objects; only CHANNEL_PINS_UPDATE takes the last pin away.
            channel.last_pin_timestamp = channel.last_pin_timestamp.or(known.last_pin_timestamp);
            if let (Some(info), Some(before)) = (channel.thread.as_deref_mut(), &known.thread) {
                // An absent member isn't a leave: only a members update or READY says so.
                if info.member.is_none() {
                    info.member = before.member;
                }
                if info.member_ids_preview.is_empty() {
                    info.member_ids_preview = before.member_ids_preview.clone();
                }
            }
        }
        let newest_before = self
            .entities
            .channels
            .get(&channel.id)
            .and_then(|known| known.last_message_id);
        let stored = self.stored_member(channel.id);
        let waiting = self.pending_joins.remove(&channel.id);
        if let Some(info) = channel.thread.as_deref_mut() {
            if info.member.is_none() && waiting.is_some() {
                tracing::debug!(
                    channel_id = channel.id.get(),
                    "a kept join reached its thread"
                );
                info.member = waiting;
            }
            info.member = info.member.map(|member| with_join_time(member, stored));
        }
        let channel = Arc::new(channel);
        self.mark_channel(&channel);
        self.threads.add(&channel);
        let id = channel.id;
        let behind = self.list_behind(id);
        match self.entities.channels.get(&id) {
            Some(known) if *known == channel => {}
            Some(_) => {
                let stored = channel.clone();
                self.changing_pins(id, events, |state| {
                    state.entities.channels.insert(id, stored);
                });
                events.push(StoreEvent::ChannelUpdated(channel));
            }
            None => {
                let stored = channel.clone();
                self.changing_pins(id, events, |state| {
                    state.entities.channels.insert(id, stored);
                });
                // The open forum came after it was opened: its visit begins now.
                self.find_forum_position(id, events);
                events.push(StoreEvent::ChannelAdded(channel));
            }
        }
        // A request's answer brings thread objects too, outside any dispatch's check.
        self.tell_lists_behind([(id, behind)], events);
        if self.drop_stale_latest(id, newest_before) {
            self.reread_boxes(id, events);
        }
    }

    // DM lists sort by the newest message; guild channels change silently, or every message
    // in a busy server would be an event.
    fn note_message(
        &mut self,
        channel: ChannelId,
        id: MessageId,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        let Some(stored) = self.entities.channels.get_mut(&channel) else {
            return false;
        };
        let moved = Arc::make_mut(stored).note_message(id.cast());
        if moved && stored.guild_id.is_none() {
            events.push(StoreEvent::ChannelUpdated(stored.clone()));
        }
        moved
    }

    // Discord enforces slowmode per user, so a message from another device starts it too.
    fn note_own_message(&mut self, channel: ChannelId, nonce: Option<MessageId>) {
        if let Some(interval) = self.cooldown_interval(channel, self.now_millis()) {
            self.cooldowns
                .seen(channel, nonce, Instant::now(), interval);
        }
    }

    fn cooldown_interval(&self, channel: ChannelId, now_millis: i64) -> Option<Duration> {
        let slowmode = self.slowmode_parts(channel, now_millis)?;
        (!slowmode.1).then_some(slowmode.0)
    }

    fn slowmode_parts(&self, channel: ChannelId, now_millis: i64) -> Option<(Duration, bool)> {
        let stored = self.entities.channels.get(&channel)?;
        stored.guild_id?;
        if stored.rate_limit_per_user == 0 {
            return None;
        }
        let exempt = self
            .permissions(channel, now_millis)
            .is_some_and(|permissions| permissions.contains(Permissions::BYPASS_SLOWMODE));
        Some((
            Duration::from_secs(u64::from(stored.rate_limit_per_user)),
            exempt,
        ))
    }

    fn channel_update(&mut self, update: ChannelUpdate, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.channels.get(&update.id).cloned() else {
            tracing::debug!(
                channel_id = update.id.get(),
                "skipping an update for an unknown channel"
            );
            return;
        };
        for user in update.recipients.clone().unwrap_or_default() {
            self.put_user(user, events);
        }
        self.unconfirmed.remove(&update.id);
        let next = Arc::new(known.patch(update));
        if next != known {
            let id = next.id;
            let behind = self.list_behind(id);
            self.mark_channel(&next);
            if known.is_thread() {
                self.threads.remove(&known);
            }
            if next.is_thread() {
                self.threads.add(&next);
            }
            let stored = next.clone();
            self.changing_pins(id, events, |state| {
                state.entities.channels.insert(id, stored);
            });
            self.tell_lists_behind([(id, behind)], events);
            events.push(StoreEvent::ChannelUpdated(next.clone()));
            if self.drop_stale_latest(id, known.last_message_id) {
                self.reread_boxes(id, events);
            }
            self.forum_post_updated(&known, &next, events);
        }
    }

    fn thread_member_update(&mut self, update: ThreadMemberUpdate, events: &mut Vec<StoreEvent>) {
        let member = update.member;
        let Some(thread) = member.id else {
            tracing::debug!("skipping a thread member update without its thread");
            return;
        };
        if member
            .user_id
            .is_some_and(|user| Some(user) != self.entities.me())
        {
            return;
        }
        self.set_membership(thread, Some(ThreadMembership::from_wire(member)), events);
    }

    // Only the current user's membership is kept; others joining or leaving change nothing.
    fn thread_members_update(&mut self, update: ThreadMembersUpdate, events: &mut Vec<StoreEvent>) {
        let Some(me) = self.entities.me() else {
            return;
        };
        let member = if let Some(added) = update
            .added_members
            .into_iter()
            .find(|member| member.user_id == Some(me))
        {
            Some(ThreadMembership::from_wire(added))
        } else if update.removed_member_ids.contains(&me) {
            None
        } else {
            return;
        };
        self.set_membership(update.id, member, events);
    }

    // As the official client reads it: it adds and updates threads, keeps the ones it doesn't
    // list, and its members are the user's own memberships.
    fn thread_list_sync(&mut self, sync: ThreadListSync, events: &mut Vec<StoreEvent>) {
        let guild = sync.guild_id;
        for thread in sync.threads {
            self.put_thread(thread, events);
        }
        let me = self.entities.me();
        for member in sync.members {
            let Some(thread) = member.id else {
                continue;
            };
            if member.user_id.is_none_or(|user| Some(user) == me) {
                self.set_membership(thread, Some(ThreadMembership::from_wire(member)), events);
            }
        }
        for message in sync.most_recent_messages {
            let message = self.edits.admit(message);
            if self.note_latest(&message) {
                self.reread_boxes(message.channel_id, events);
            }
        }
        if let Some(guild) = guild {
            self.refresh_open_forum(guild, events);
        }
    }

    pub(crate) fn set_own_membership(
        &mut self,
        thread: ChannelId,
        joined_at: Option<Timestamp>,
        events: &mut Vec<StoreEvent>,
    ) {
        let joined = self
            .entities
            .channels
            .get(&thread)
            .and_then(|channel| channel.thread.as_deref())
            .map(ThreadInfo::joined);
        match (joined, joined_at) {
            (Some(false), Some(joined_at)) => {
                let member = ThreadMembership {
                    joined_at: Some(joined_at),
                    ..ThreadMembership::default()
                };
                self.set_membership(thread, Some(member), events);
            }
            (Some(true), None) => self.set_membership(thread, None, events),
            _ => return,
        }
        self.settle(self.now_millis(), events);
    }

    fn set_membership(
        &mut self,
        thread: ChannelId,
        member: Option<ThreadMembership>,
        events: &mut Vec<StoreEvent>,
    ) {
        let stored = self.stored_member(thread);
        let member = member.map(|member| with_join_time(member, stored));
        let Some(known) = self
            .entities
            .channels
            .get(&thread)
            .filter(|known| known.thread.is_some())
            .cloned()
        else {
            // Discord sends the thread with THREAD_CREATE, which can come after the join.
            if !self.entities.channels.contains_key(&thread) {
                tracing::debug!(
                    channel_id = thread.get(),
                    "keeping a membership change until its thread arrives"
                );
                match member {
                    Some(member) => self.pending_joins.insert(thread, member),
                    None => self.pending_joins.remove(&thread),
                };
            }
            return;
        };
        if known
            .thread
            .as_deref()
            .is_some_and(|info| info.member == member)
        {
            return;
        }
        let mut next = (*known).clone();
        if let Some(info) = next.thread.as_deref_mut() {
            info.member = member;
        }
        let next = Arc::new(next);
        self.dirty.channel(thread);
        self.mentions_dirty = true;
        self.entities.channels.insert(thread, next.clone());
        events.push(StoreEvent::ChannelUpdated(next));
    }

    // Clears ephemeral per-channel state; read states stay when a guild is only unavailable.
    fn forget_channel_state(&mut self, channel: ChannelId) {
        self.windows.drop_channel(channel);
        self.latest.remove(&channel);
        self.unconfirmed.remove(&channel);
        self.older.remove(&channel);
        self.forum_pages.retain(|key, _| key.forum != channel);
        self.forget_first_message(channel);
        self.forget_post_count(channel);
    }

    fn forget_gone_channel(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        self.windows.forget_mentions_in(channel, events);
        self.entities.read_states.forget(channel);
        self.release(channel);
        self.edits.forget_channel(channel);
    }

    fn channel_delete(&mut self, delete: ChannelDelete, events: &mut Vec<StoreEvent>) {
        let Some(removed) = self.entities.channels.remove(&delete.id) else {
            tracing::debug!(
                channel_id = delete.id.get(),
                "skipping the deletion of an unknown channel"
            );
            return;
        };
        self.forget_channel_state(removed.id);
        self.forget_gone_channel(removed.id, events);
        self.dirty.channel(removed.id);
        // Gone from the store, a post no longer leads the badges to its forum.
        if let Some(parent) = removed.parent_id {
            self.dirty.channel(parent);
        }
        events.push(StoreEvent::ChannelRemoved {
            channel_id: removed.id,
            guild_id: removed.guild_id,
        });
        self.forum_post_deleted(&removed, events);
        let threads: Vec<ChannelId> = self.threads.of(removed.id).collect();
        self.threads.remove(&removed);
        for thread in threads {
            if let Some(gone) = self.entities.channels.remove(&thread) {
                self.threads.remove(&gone);
            }
            self.forget_channel_state(thread);
            self.forget_gone_channel(thread, events);
            self.dirty.channel(thread);
            events.push(StoreEvent::ChannelRemoved {
                channel_id: thread,
                guild_id: removed.guild_id,
            });
        }
    }

    fn guild_create(&mut self, guild: AvailableGuild, events: &mut Vec<StoreEvent>) {
        let next = Entities::from_guild(guild, self.entities.me());
        self.add_guild(next, events);
    }

    // The store merges an available GUILD_CREATE here without `apply`.
    pub(crate) fn add_guild(&mut self, next: Entities, events: &mut Vec<StoreEvent>) {
        self.mentions_dirty = true;
        let behind = self.lists_behind();
        self.tracking_server_list(events, |state, events| state.merge_guild(next, events));
        self.tell_lists_behind(behind, events);
        self.settle(self.now_millis(), events);
    }

    fn merge_guild(&mut self, mut next: Entities, events: &mut Vec<StoreEvent>) {
        self.keep_memberships(&mut next);
        // Like READY, GUILD_CREATE lists only the joined threads.
        self.keep_known_threads(&mut next);
        let Some((&id, after)) = next.guilds.iter().next() else {
            return;
        };
        self.outage_members.retain(|_, (guild, _)| *guild != id);
        let down = self.outage_channels.remove(&id).unwrap_or_default();
        for channel in next.channels.keys() {
            self.pending_joins.remove(channel);
        }
        for (channel, merged) in &mut next.channels {
            if let Some(last) = self
                .entities
                .channels
                .get(channel)
                .and_then(|known| known.last_message_id)
            {
                Arc::make_mut(merged).note_message(last);
            }
        }
        self.dirty.guild(Some(id));
        let after = after.clone();
        self.follow_guild_threads(id, &mut next, events);
        for channel in down {
            if !next.channels.contains_key(&channel) {
                self.forget_gone_channel(channel, events);
            }
        }
        // A pin time alone is no `ChannelUpdated`: the dots of the channels that stay say so.
        let now = Timestamp::from_unix_millis(self.now_millis());
        let mut dots: Vec<(ChannelId, bool)> = next
            .channels
            .keys()
            .filter(|channel| self.entities.channels.contains_key(channel))
            .map(|channel| (*channel, self.entities.pins_unread(*channel, now)))
            .collect();
        dots.sort_unstable();
        match self.entities.guilds.get(&id).cloned() {
            Some(before) => {
                if before.emojis != after.emojis {
                    events.push(StoreEvent::GuildEmojisChanged { guild_id: id });
                }
                if !before.shows_the_same(&after) {
                    events.push(StoreEvent::GuildUpdated(after));
                }
                if let Some(member) = next.members.get(&id)
                    && self.entities.members.get(&id) != Some(member)
                {
                    events.push(StoreEvent::CurrentMemberUpdated(member.clone()));
                }
                let old = self.entities.guild_channels(id);
                push_channel_changes(&old, &next.channels, |_| false, events);
                for (id, channel) in old.iter().filter(|(id, _)| !next.channels.contains_key(id)) {
                    self.entities.channels.remove(id);
                    self.threads.remove(channel);
                    self.forget_gone_channel(*id, events);
                    self.forget_channel_state(*id);
                }
            }
            None => events.push(StoreEvent::GuildAdded(after)),
        }
        self.entities.unavailable.remove(&id);
        self.entities.guilds.extend(next.guilds);
        self.entities.members.extend(next.members);
        for channel in next.channels.values() {
            self.threads.add(channel);
        }
        self.entities.channels.extend(next.channels);
        for (channel_id, before) in dots {
            if self.entities.pins_unread(channel_id, now) != before {
                events.push(StoreEvent::PinsUnreadChanged { channel_id });
            }
        }
        self.place_waiting_threads(events);
    }

    fn guild_update(&mut self, update: GuildUpdate, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.guilds.get(&update.id).cloned() else {
            tracing::debug!(
                guild_id = update.id.get(),
                "skipping an update for an unknown guild"
            );
            return;
        };
        self.put_guild(known.patch(update), &known, events);
    }

    fn put_guild(&mut self, next: Guild, known: &Arc<Guild>, events: &mut Vec<StoreEvent>) {
        if next != **known {
            self.dirty.guild(Some(next.id));
            let next = Arc::new(next);
            self.entities.guilds.insert(next.id, next.clone());
            events.push(StoreEvent::GuildUpdated(next));
        }
    }

    fn guild_delete(&mut self, delete: GuildDelete, events: &mut Vec<StoreEvent>) {
        if delete.unavailable {
            self.guild_down(delete.id, events);
        } else if self.entities.guilds.contains_key(&delete.id)
            || self.entities.unavailable.contains(&delete.id)
        {
            let down = self.outage_channels.remove(&delete.id).unwrap_or_default();
            let channels: Vec<ChannelId> = self
                .entities
                .channels
                .values()
                .filter(|channel| channel.guild_id == Some(delete.id))
                .map(|channel| channel.id)
                .chain(down)
                .collect();
            for channel in channels {
                self.forget_gone_channel(channel, events);
            }
            self.outage_members
                .retain(|_, (guild, _)| *guild != delete.id);
            self.remove_guild_data(delete.id);
            self.entities.unavailable.remove(&delete.id);
            events.push(StoreEvent::GuildRemoved {
                guild_id: delete.id,
            });
        } else {
            tracing::debug!(
                guild_id = delete.id.get(),
                "skipping the deletion of an unknown guild"
            );
        }
    }

    fn guild_down(&mut self, id: GuildId, events: &mut Vec<StoreEvent>) {
        if self.entities.unavailable.insert(id) {
            self.stash_members(id);
            self.remove_guild_data(id);
            events.push(StoreEvent::GuildUnavailable { guild_id: id });
        }
    }

    fn stash_members(&mut self, guild: GuildId) {
        let mut channels = Vec::new();
        for channel in self.entities.channels.values() {
            if channel.guild_id != Some(guild) {
                continue;
            }
            channels.push(channel.id);
            if let Some(member) = channel.thread.as_deref().and_then(|info| info.member) {
                self.outage_members.insert(channel.id, (guild, member));
            }
        }
        self.outage_channels.insert(guild, channels);
    }

    // Before the swap: a guild READY lists as down keeps its threads' memberships until it's back.
    fn keep_outage_members(&mut self, next: &Entities) {
        self.outage_members
            .retain(|_, (guild, _)| next.unavailable.contains(guild));
        let mut forgotten = Vec::new();
        self.outage_channels.retain(|guild, channels| {
            let keep = next.unavailable.contains(guild);
            if !keep {
                forgotten.extend(
                    channels
                        .iter()
                        .copied()
                        .filter(|channel| !next.channels.contains_key(channel)),
                );
            }
            keep
        });
        for channel in forgotten {
            self.edits.forget_channel(channel);
        }
        let down: Vec<GuildId> = next
            .unavailable
            .iter()
            .filter(|guild| self.entities.guilds.contains_key(guild))
            .copied()
            .collect();
        for guild in down {
            self.stash_members(guild);
        }
    }

    fn remove_guild_data(&mut self, id: GuildId) {
        self.dirty.guild(Some(id));
        self.entities.guilds.remove(&id);
        self.entities.members.remove(&id);
        let threads = &mut self.threads;
        let mut removed = Vec::new();
        self.entities.channels.retain(|channel_id, channel| {
            let keep = channel.guild_id != Some(id);
            if !keep {
                threads.remove(channel);
                removed.push(*channel_id);
            }
            keep
        });
        for channel_id in removed {
            self.forget_channel_state(channel_id);
        }
    }

    fn put_role(&mut self, event: GuildRoleEvent, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.guilds.get(&event.guild_id).cloned() else {
            tracing::debug!(
                guild_id = event.guild_id.get(),
                "skipping a role in an unknown guild"
            );
            return;
        };
        let role = Role::from_wire(event.role);
        let mut roles = known.roles.to_vec();
        match roles.iter_mut().find(|existing| existing.id == role.id) {
            Some(existing) => *existing = role,
            None => roles.push(role),
        }
        let mut next = (*known).clone();
        next.roles = roles.into();
        self.put_guild(next, &known, events);
    }

    fn put_emojis(&mut self, update: GuildEmojisUpdate, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.guilds.get(&update.guild_id) else {
            return;
        };
        let emojis = super::convert::guild_emojis(update.emojis);
        if *emojis == *known.emojis {
            return;
        }
        let mut next = (**known).clone();
        next.emojis = emojis;
        self.entities.guilds.insert(update.guild_id, Arc::new(next));
        events.push(StoreEvent::GuildEmojisChanged {
            guild_id: update.guild_id,
        });
    }

    fn delete_role(&mut self, delete: GuildRoleDelete, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.guilds.get(&delete.guild_id).cloned() else {
            return;
        };
        if !known.roles.iter().any(|role| role.id == delete.role_id) {
            tracing::debug!(
                role_id = delete.role_id.get(),
                "skipping the deletion of an unknown role"
            );
            return;
        }
        let mut next = (*known).clone();
        next.roles = known
            .roles
            .iter()
            .filter(|role| role.id != delete.role_id)
            .cloned()
            .collect();
        self.put_guild(next, &known, events);
    }

    fn member_update(&mut self, update: GuildMemberUpdate, events: &mut Vec<StoreEvent>) {
        let guild = update.guild_id;
        if self.entities.me() != Some(update.user.id) {
            return;
        }
        if !self.entities.guilds.contains_key(&guild) {
            tracing::debug!(
                guild_id = guild.get(),
                "skipping a member in an unknown guild"
            );
            return;
        }
        let known = self.entities.members.get(&guild).cloned();
        let base = known.as_deref().cloned().unwrap_or_else(|| Member {
            guild_id: guild,
            nick: None,
            avatar: None,
            roles: Box::new([]),
            joined_at: None,
            communication_disabled_until: None,
            flags: 0,
            pending: false,
        });
        let next = Arc::new(base.patch(update));
        if known.as_ref() != Some(&next) {
            self.dirty.guild(Some(guild));
            self.entities.members.insert(guild, next.clone());
            events.push(StoreEvent::CurrentMemberUpdated(next));
        }
    }

    fn user_update(&mut self, update: UserUpdate, events: &mut Vec<StoreEvent>) {
        let Some(known) = self.entities.current_user.clone() else {
            return;
        };
        if known.user.id != update.id {
            tracing::debug!(
                user_id = update.id.get(),
                "skipping an update for another user"
            );
            return;
        }
        let next = Arc::new(known.patch(update));
        if next != known {
            self.entities.current_user = Some(next.clone());
            events.push(StoreEvent::CurrentUserUpdated(next));
        }
    }

    pub(crate) fn view_channel(&mut self, channel: ChannelId, events: &mut Vec<StoreEvent>) {
        self.windows.view(channel, events);
    }

    pub(crate) fn begin_load(
        &mut self,
        channel: ChannelId,
        kind: LoadKind,
        placing: u64,
        events: &mut Vec<StoreEvent>,
    ) -> Option<LoadTicket> {
        let newest = self
            .entities
            .channels
            .get(&channel)
            .and_then(|stored| stored.last_message_id)
            .map(|newest| newest.cast());
        self.windows
            .begin_load(channel, kind, placing, newest, events)
    }

    pub(crate) fn finish_load(
        &mut self,
        ticket: LoadTicket,
        page: Vec<model::Message>,
        reached_end: bool,
        events: &mut Vec<StoreEvent>,
    ) -> PageOutcome {
        let present =
            ticket.cursor == Cursor::Latest || (ticket.kind == LoadKind::Newer && reached_end);
        let newest = page
            .iter()
            .map(|message| message.id)
            .max()
            .filter(|_| present);
        // A refresh the window no longer needs is dropped: its rows aren't the page's.
        let dropped_refresh =
            ticket.kind == LoadKind::Refresh && !self.windows.is_stale(ticket.channel);
        let first = page
            .iter()
            .any(|message| message.id.get() == ticket.channel.get())
            && !dropped_refresh;
        let wire_reactions = self.snapshot_wire_reactions(
            ticket.channel,
            page.iter()
                .map(|message| (message.id, message.reactions.as_slice())),
        );
        self.put_threads_of(&page, events);
        let page = page
            .into_iter()
            .map(|message| self.edits.admit(message))
            .collect();
        let finished =
            self.windows
                .finish_load(ticket, page, &self.entities.users, reached_end, events);
        let outcome = finished.outcome;
        let deleted = finished.deleted;
        if outcome == PageOutcome::Applied
            && !finished.dropped_refresh
            && !wire_reactions.is_empty()
        {
            self.reconcile_reacting_after_load(
                ticket.channel,
                &wire_reactions,
                &finished.took_reactions,
                events,
            );
        }
        for id in deleted {
            self.delete_first_message(ticket.channel, id, events);
            self.edits.forget(ticket.channel, id);
        }
        if outcome == PageOutcome::Applied
            && !dropped_refresh
            && ticket.cursor == Cursor::Latest
            && self.windows.at_present(ticket.channel)
            && self.note_newest_window(ticket.channel)
        {
            self.reread_boxes(ticket.channel, events);
        }
        if first && outcome == PageOutcome::Applied {
            self.first_message_loaded(ticket.channel, events);
        }
        if outcome != PageOutcome::Outdated
            && !dropped_refresh
            && let Some(newest) = newest
        {
            self.reach_present(ticket.channel, newest, events);
        }
        self.settle(self.now_millis(), events);
        outcome
    }

    pub(crate) fn supersede_around(&mut self, channel: ChannelId, placing: u64) {
        self.windows.supersede_around(channel, placing);
    }

    pub(crate) fn abort_load(&mut self, ticket: LoadTicket, events: &mut Vec<StoreEvent>) {
        self.windows.abort_load(ticket, events);
    }

    pub(crate) fn fill_from_cache(
        &mut self,
        ticket: LoadTicket,
        mut cached: CachedMessages,
        events: &mut Vec<StoreEvent>,
    ) {
        self.show_reacting_in_cache(ticket.channel, &mut cached.messages);
        if !self.edits.is_empty() {
            self.show_saved_text_in_cache(&mut cached);
        }
        self.windows.fill_from_cache(ticket, cached, events);
    }

    pub(crate) fn stale_channels(&self) -> Vec<ChannelId> {
        self.windows.stale_channels()
    }

    pub(crate) fn cache_parts(
        &self,
        per_window: usize,
    ) -> (Entities, Vec<(ChannelId, CachedWindow)>) {
        // Before a session nothing confirms a window is still current.
        let mut windows = if self.ready {
            self.windows.cache_windows(per_window)
        } else {
            Vec::new()
        };
        if !self.edits.is_empty() {
            for (_, window) in &mut windows {
                for message in &mut window.messages {
                    *message = self.with_discord_text(message);
                }
                for (&(channel, message), target) in &mut window.targets {
                    self.target_with_discord_text(channel, message, target);
                }
            }
        }
        let mut entities = self.entities.clone();
        // An unjoined thread is kept only for its own cached window or a cached message's box; the
        // rest come again with the next subscription's sync and pages.
        let shown: HashSet<ChannelId> = windows
            .iter()
            .flat_map(|(_, window)| &window.messages)
            .filter(|message| message.has_thread())
            .map(|message| message.id.cast())
            .chain(windows.iter().map(|(channel, _)| *channel))
            .collect();
        entities.channels.retain(|id, channel| {
            channel
                .thread
                .as_deref()
                .is_none_or(|info| info.joined() || shown.contains(id))
        });
        (entities, windows)
    }

    pub(crate) fn viewed_channels(&self) -> Vec<Arc<Channel>> {
        self.windows
            .channels()
            .filter_map(|channel| self.entities.channels.get(&channel).cloned())
            .collect()
    }

    // The cooldown starts in the same write, so a UI that reads slowmode on the pending
    // message's event sees it.
    pub(crate) fn queue(
        &mut self,
        channel: ChannelId,
        message: Message,
        reply: Option<ReplyTo>,
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) -> bool {
        let send = message.id;
        match reply {
            Some(reply) => {
                let Some((preview, edited_timestamp)) =
                    self.answered(channel, reply.message, now_millis)
                else {
                    return false;
                };
                let guild = self
                    .entities
                    .channels
                    .get(&channel)
                    .and_then(|channel| channel.guild_id);
                let mention = reply.mention && self.me() != Some(preview.author.id);
                let pinged = mention.then(|| preview.author.clone());
                let message = Arc::new(message.answering(reply.message, pinged, guild));
                let answers = Some(Answered {
                    target: reply.message,
                    preview,
                    edited_timestamp,
                    mention,
                });
                if !self.windows.queue(channel, message, answers, events) {
                    return false;
                }
            }
            None => {
                if !self.windows.queue(channel, Arc::new(message), None, events) {
                    return false;
                }
            }
        }
        self.start_cooldown(channel, send, now_millis);
        true
    }

    pub(crate) fn target_gone(
        &mut self,
        channel: ChannelId,
        target: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.windows.target_gone(channel, target, events);
    }

    pub(crate) fn confirm(
        &mut self,
        channel: ChannelId,
        pending: MessageId,
        message: model::Message,
        events: &mut Vec<StoreEvent>,
    ) {
        let message = self.edits.admit(message);
        self.windows
            .confirm(channel, pending, message, &self.entities.users, events);
    }

    pub(crate) fn fail(
        &mut self,
        channel: ChannelId,
        pending: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.windows.fail(channel, pending, events);
    }

    pub(crate) fn retry(
        &mut self,
        channel: ChannelId,
        pending: MessageId,
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) -> Option<Outgoing> {
        let message = self.windows.retry(channel, pending, events)?;
        self.start_cooldown(channel, pending, now_millis);
        Some(message)
    }

    pub(crate) fn discard(
        &mut self,
        channel: ChannelId,
        pending: MessageId,
        events: &mut Vec<StoreEvent>,
    ) {
        self.windows.discard(channel, pending, events);
    }

    pub(crate) fn messages(&self, channel: ChannelId) -> Option<MessageWindow> {
        self.windows.snapshot(channel)
    }

    pub(crate) fn pending(&self, channel: ChannelId, id: MessageId) -> Option<Outgoing> {
        self.windows.pending(channel, id)
    }

    // A post's first message or a pin can be here outside the channel's window: media asks for it.
    pub(crate) fn message(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.windows
            .message(channel, id)
            .or_else(|| self.preview_message(channel, id))
            .or_else(|| self.windows.pinned(channel, id))
    }

    pub(crate) fn current_user(&self) -> Option<Arc<CurrentUser>> {
        self.entities.current_user.clone()
    }

    pub(crate) fn user(&self, id: UserId) -> Option<Arc<User>> {
        self.entities.users.get(&id).cloned()
    }

    pub(crate) fn guilds(&self) -> Vec<Arc<Guild>> {
        self.entities.guilds.values().cloned().collect()
    }

    pub(crate) fn guild(&self, id: GuildId) -> Option<Arc<Guild>> {
        self.entities.guilds.get(&id).cloned()
    }

    pub(crate) fn emoji_guild(&self, emoji: EmojiId) -> Option<GuildId> {
        self.entities
            .guilds
            .values()
            .find(|guild| {
                guild
                    .emojis
                    .binary_search_by_key(&emoji, |known| known.id)
                    .is_ok()
            })
            .map(|guild| guild.id)
    }

    pub(crate) fn unavailable_guilds(&self) -> Vec<GuildId> {
        let mut ids: Vec<GuildId> = self.entities.unavailable.iter().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub(crate) fn current_member(&self, guild: GuildId) -> Option<Arc<Member>> {
        self.entities.members.get(&guild).cloned()
    }

    pub(crate) fn server_list(&self) -> Vec<ServerListItem> {
        self.entities.server_list()
    }

    pub(crate) fn guild_settings(&self, guild: Option<GuildId>) -> Arc<GuildSettings> {
        self.entities
            .settings
            .guild(guild)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn display_settings(&self) -> DisplaySettings {
        self.entities.settings.display
    }

    // Akari clears every open channel where the official client clears the selected one.
    pub(crate) fn set_focused(&mut self, focused: bool, events: &mut Vec<StoreEvent>) {
        if focused && !self.focused {
            for channel in &self.open {
                self.notifications.clear(*channel, events);
            }
        }
        self.focused = focused;
    }

    #[cfg(test)]
    pub(crate) fn focused(&self) -> bool {
        self.focused
    }

    pub(crate) fn choose_status(&mut self, status: PresenceStatus) {
        self.chosen_status = Some(status);
    }

    pub(crate) fn chosen_status(&self) -> Option<PresenceStatus> {
        self.chosen_status
    }

    fn follow_status(&mut self, before: StatusSetting, after: StatusSetting) {
        if before != after {
            self.chosen_status = None;
        }
    }

    pub(crate) fn status(&self, now: Timestamp) -> PresenceStatus {
        self.chosen_status
            .unwrap_or_else(|| self.entities.settings.status.now(now))
    }

    pub(crate) fn quiet_mode(&self, now: Timestamp) -> bool {
        self.entities.settings.quiet.on_now(now)
    }

    pub(crate) fn channel_muted_at(&self, channel: ChannelId, now: Timestamp) -> bool {
        self.entities.channel_muted_at(channel, now)
    }

    pub(crate) fn notification_level(&self, channel: ChannelId) -> NotificationLevel {
        self.entities.notification_level(channel)
    }

    /// A copy of the entities with `flags`, or `None` when the flags are already these.
    pub(crate) fn with_notification_flags(&self, flags: u64) -> Option<Entities> {
        (self.entities.settings.notification_flags != flags).then(|| {
            let mut next = self.entities.clone();
            next.settings.notification_flags = flags;
            next
        })
    }

    // `badges` were built for the new flags; without them they are rebuilt here.
    pub(crate) fn set_notification_flags(
        &mut self,
        flags: u64,
        badges: Option<Badges>,
        events: &mut Vec<StoreEvent>,
    ) {
        if self.entities.settings.notification_flags == flags {
            return;
        }
        self.entities.settings.notification_flags = flags;
        match badges {
            Some(badges) => {
                self.badges.diff(&badges, events);
                self.badges = badges;
            }
            None => {
                self.dirty.all();
                self.refresh_badges(self.now_millis(), events);
            }
        }
    }

    pub(crate) fn end_mutes(
        &mut self,
        guilds: &[Option<GuildId>],
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) {
        for guild_id in guilds {
            self.dirty.guild(*guild_id);
            events.push(StoreEvent::GuildSettingsChanged {
                guild_id: *guild_id,
            });
        }
        self.refresh_badges(now_millis, events);
    }

    pub(crate) fn channel_badge(&self, channel: ChannelId) -> Badge {
        self.badges.channel(channel)
    }

    pub(crate) fn guild_badge(&self, guild: GuildId) -> Badge {
        self.badges.guild(guild)
    }

    pub(crate) fn app_badge(&self) -> AppBadge {
        self.badges
            .app_badge(self.entities.read_states.pending_requests())
    }

    pub(crate) fn note_app_badge(&mut self, events: &mut Vec<StoreEvent>) {
        let badge = self.app_badge();
        if badge != self.announced_badge {
            self.announced_badge = badge;
            events.push(StoreEvent::AppBadgeChanged);
        }
    }

    pub(crate) fn unread_private_channels(&self) -> Vec<Arc<Channel>> {
        order::private_channel_order(self.channels_where(|channel| {
            channel.guild_id.is_none()
                && !channel.message_request
                && !channel.spam
                && self.badges.channel(channel.id).mentions > 0
        }))
    }

    pub(crate) fn next_mute_end(&self, after: Timestamp) -> Option<Timestamp> {
        self.entities
            .settings
            .mute_ends()
            .map(|(_, end)| end)
            .filter(|end| *end > after)
            .chain(self.badges.next_thread_mute_end(after))
            .min()
    }

    pub(crate) fn listed(&self, channel: ChannelId) -> bool {
        self.badges.listed(channel)
    }

    // The last joined first, as Discord's sidebar; the newest first among equal or unknown times.
    pub(crate) fn listed_threads(&self, parent: ChannelId) -> Vec<Arc<Channel>> {
        let mut threads: Vec<Arc<Channel>> = self
            .threads
            .of(parent)
            .filter(|thread| self.listed(*thread))
            .filter_map(|thread| self.entities.channels.get(&thread).cloned())
            .collect();
        threads.sort_by_key(|thread| {
            let joined = thread
                .thread
                .as_deref()
                .and_then(|info| info.member)
                .and_then(|member| member.joined_at);
            Reverse((joined, thread.id))
        });
        threads
    }

    pub(crate) fn next_window_end(&self, after: Timestamp) -> Option<Timestamp> {
        self.badges.next_window_end(after)
    }

    pub(crate) fn windows_ending(&self, after: Timestamp, until: Timestamp) -> Vec<ChannelId> {
        self.badges.windows_ending(after, until)
    }

    // Whether a write since the last call brought a deadline before the ones ahead.
    pub(crate) fn take_sooner_deadline(&mut self) -> bool {
        self.badges.take_sooner()
    }

    // Their badges are computed again at `now_millis`, which moves them out of the list.
    pub(crate) fn end_windows(
        &mut self,
        threads: &[ChannelId],
        now_millis: i64,
        events: &mut Vec<StoreEvent>,
    ) {
        for thread in threads {
            self.dirty.channel(*thread);
        }
        self.refresh_badges(now_millis, events);
    }

    pub(crate) fn mutes_ending(&self, after: Timestamp, until: Timestamp) -> Vec<Option<GuildId>> {
        let ended: BTreeSet<Option<GuildId>> = self
            .entities
            .settings
            .mute_ends()
            .filter(|(_, end)| *end > after && *end <= until)
            .map(|(guild, _)| guild)
            .chain(self.badges.thread_mutes_ending(after, until))
            .collect();
        ended.into_iter().collect()
    }

    #[cfg(test)]
    pub(crate) fn settings(&self) -> &UserSettings {
        &self.entities.settings
    }

    pub(crate) fn channel(&self, id: ChannelId) -> Option<Arc<Channel>> {
        self.entities.channels.get(&id).cloned()
    }

    fn channels_where(&self, keep: impl Fn(&Channel) -> bool) -> Vec<Arc<Channel>> {
        self.entities
            .channels
            .values()
            .filter(|channel| keep(channel))
            .cloned()
            .collect()
    }

    pub(crate) fn guild_channels(&self, guild: GuildId) -> Vec<Arc<Channel>> {
        self.channels_where(|channel| channel.guild_id == Some(guild) && !channel.is_thread())
    }

    pub(crate) fn threads(&self, guild: GuildId) -> Vec<Arc<Channel>> {
        self.channels_where(|channel| channel.guild_id == Some(guild) && channel.is_thread())
    }

    pub(crate) fn private_channels(&self) -> Vec<Arc<Channel>> {
        self.channels_where(|channel| channel.guild_id.is_none())
    }

    pub(crate) fn slowmode(
        &self,
        channel: ChannelId,
        now_millis: i64,
        now: Instant,
        wall: SystemTime,
    ) -> Option<Slowmode> {
        let (interval, exempt) = self.slowmode_parts(channel, now_millis)?;
        Some(Slowmode {
            interval,
            exempt,
            until: if exempt {
                None
            } else {
                self.cooldowns.until(channel, now, wall)
            },
        })
    }

    pub(crate) fn length_limit(&self) -> usize {
        self.entities
            .current_user
            .as_ref()
            .map_or(DEFAULT_LENGTH_LIMIT, |me| length_limit(me.premium_type))
    }

    fn start_cooldown(&mut self, channel: ChannelId, send: MessageId, now_millis: i64) {
        if let Some(interval) = self.cooldown_interval(channel, now_millis) {
            self.cooldowns
                .start(channel, send, Instant::now(), interval);
        }
    }

    pub(crate) fn drop_cooldown(&mut self, channel: ChannelId, send: MessageId) {
        self.cooldowns.drop_started_by(channel, send);
    }

    pub(crate) fn hold_cooldown(&mut self, channel: ChannelId, wait: Duration, now_millis: i64) {
        if self.slowmode_parts(channel, now_millis).is_some() {
            self.cooldowns.hold(channel, Instant::now(), wait);
        }
    }

    pub(crate) fn permissions(&self, channel: ChannelId, now_millis: i64) -> Option<Permissions> {
        self.entities.permissions(channel, now_millis)
    }

    pub(crate) fn pins_unread(&self, channel: ChannelId, now: Timestamp) -> bool {
        self.entities.pins_unread(channel, now)
    }

    pub(crate) fn reply_target(&self, channel: ChannelId, target: MessageId) -> ReplyTarget {
        self.windows.reply_target(channel, target)
    }

    pub(crate) fn reply_targets(
        &self,
        channel: ChannelId,
        targets: &[MessageId],
    ) -> Vec<ReplyTarget> {
        targets
            .iter()
            .map(|target| self.windows.reply_target(channel, *target))
            .collect()
    }

    pub(crate) fn reply_mentions_author(&self, reply: &Message) -> bool {
        let Some((channel, target)) = reply.replied_to() else {
            return false;
        };
        match self.windows.reply_target(channel, target) {
            ReplyTarget::Loaded(preview) => reply.mentions_user(preview.author.id),
            ReplyTarget::Deleted | ReplyTarget::NotLoaded => false,
        }
    }

    pub(crate) fn starter_message(&self, thread: ChannelId) -> Option<StarterMessage> {
        self.windows.starter_message(thread)
    }

    pub(crate) fn wants_starter(&self, thread: ChannelId) -> bool {
        self.windows.wanted_starter(thread).is_some()
    }

    pub(crate) fn starter_to_fetch(&mut self, thread: ChannelId) -> Option<StarterAsk> {
        self.windows.starter_to_fetch(thread)
    }

    pub(crate) fn settle_starter(
        &mut self,
        ask: StarterAsk,
        fetch: StarterFetch,
        events: &mut Vec<StoreEvent>,
    ) {
        let fetch = match fetch {
            StarterFetch::Found(original) => {
                let original = self.edits.admit(*original);
                self.put_threads_of(std::slice::from_ref(&original), events);
                StarterFetch::Found(original)
            }
            StarterFetch::Gone => StarterFetch::Gone,
            StarterFetch::Failed => StarterFetch::Failed,
        };
        self.windows
            .settle_starter(ask, fetch, &self.entities.users, events);
        self.settle(self.now_millis(), events);
    }

    pub(crate) fn fail_starter(&mut self, thread: ChannelId, events: &mut Vec<StoreEvent>) {
        self.windows.fail_starter(thread, events);
    }

    // Get Channel's answer, as a THREAD_CREATE would bring it.
    pub(crate) fn learn_thread(
        &mut self,
        thread: model::Channel,
        events: &mut Vec<StoreEvent>,
    ) -> Learned {
        let id = thread.id;
        if !matches!(
            thread.kind,
            model::ChannelType::NewsThread
                | model::ChannelType::PublicThread
                | model::ChannelType::PrivateThread
        ) {
            return Learned::NotAThread;
        }
        // The gateway's copy is newer than an answer to a request sent before it.
        if self.entities.channels.contains_key(&id) && !self.unconfirmed.contains(&id) {
            return Learned::Kept;
        }
        self.put_channel(thread, events);
        if !self.entities.channels.contains_key(&id) {
            return Learned::Unplaced;
        }
        self.fetched_threads.insert(id);
        self.settle(self.now_millis(), events);
        Learned::Kept
    }

    // READY lists only the joined, active threads, so it says nothing about the unjoined ones the
    // store has (from messages, syncs, pages or Get Channel) nor about one fetched this session;
    // they stay while their guild and parent do, an unjoined archived one while something shows
    // it. Returns the threads it put into `next`.
    pub(crate) fn keep_known_threads(&self, next: &mut Entities) -> Vec<Arc<Channel>> {
        let mut kept = Vec::new();
        for thread in self.entities.channels.values() {
            let Some(info) = thread.thread.as_deref() else {
                continue;
            };
            if info.joined() && !self.fetched_threads.contains(&thread.id) {
                continue;
            }
            // Pages and searches bring many: only what still shows one keeps it.
            if !info.joined()
                && info.archived
                && !self.fetched_threads.contains(&thread.id)
                && !self.shows(thread)
            {
                continue;
            }
            let placed = thread
                .guild_id
                .is_some_and(|guild| next.guilds.contains_key(&guild))
                && thread
                    .parent_id
                    .is_some_and(|parent| next.channels.contains_key(&parent));
            if placed && !next.channels.contains_key(&thread.id) {
                next.channels.insert(thread.id, thread.clone());
                next.kept_threads.insert(thread.id);
                kept.push(thread.clone());
            }
        }
        kept
    }

    pub(crate) fn thread_unavailable(&self, thread: ChannelId) -> bool {
        self.unavailable_threads.contains(&thread)
    }

    pub(crate) fn mark_thread_unavailable(
        &mut self,
        parent: ChannelId,
        thread: ChannelId,
        events: &mut Vec<StoreEvent>,
    ) {
        if !self.unavailable_threads.insert(thread) {
            return;
        }
        let guild_id = self
            .entities
            .channels
            .get(&parent)
            .and_then(|channel| channel.guild_id);
        if let Some(guild_id) = guild_id {
            events.push(StoreEvent::ThreadUnavailable {
                guild_id,
                thread_id: thread,
            });
        }
        // Discord says it's gone or hidden; the store may have it from the cache.
        if self.entities.channels.contains_key(&thread) {
            let delete = ChannelDelete {
                id: thread,
                guild_id,
                parent_id: Some(parent),
            };
            self.channel_delete(delete, events);
        }
    }
}

pub(crate) fn wall_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

mod actions;
mod boxes;
mod browser;
mod concern;
mod creating;
mod edits;
mod forum;
mod media;
mod mentions;
mod notify;
mod picker;
mod pins;
mod reactions;
mod reading;

pub(crate) use browser::{OLDER_PAGE, OlderPage};
pub(crate) use edits::{DeleteStart, EditAsk, WantedEdit};
pub(crate) use forum::{ForumUnreadsAsk, PageKey};
pub(crate) use reactions::{OwnChange, ReactionAsk, Wanted};
pub(crate) use reading::{Unread, UnreadNeeds};

#[cfg(test)]
pub(crate) mod tests;

// A member without its join time keeps the stored one, which orders the list; only a leave
// clears it.
fn with_join_time(member: ThreadMembership, stored: Option<ThreadMembership>) -> ThreadMembership {
    ThreadMembership {
        joined_at: member
            .joined_at
            .or(stored.and_then(|stored| stored.joined_at)),
        ..member
    }
}
