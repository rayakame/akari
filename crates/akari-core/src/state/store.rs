use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::{Mutex, Notify, mpsc};

use super::apply::{
    Applied, DeleteStart, Derived, EditAsk, Entities, ForumUnreadsAsk, Learned, OlderPage,
    OwnChange, PageKey, ReactionAsk, ReadyDiff, State, Unread, UnreadNeeds, Wanted, WantedEdit,
};
use super::badges::{AppBadge, Badge, Badges};
use super::clock::Clock;
use super::edits::{EditError, EditOutcome, MessageEdit};
use super::embeds::ShownEmbed;
use super::events::{ConnectionState, StoreEvent};
use super::media::{AgeGate, ShownAttachment};
use super::notifications::NotificationRecord;
use super::order;
use super::picker::{self, EmojiAccess, EmojiSection, PickerEmoji};
use super::reactions::{Reaction, ReactionEmoji};
use super::read_states::{Ack, ReadState};
use super::replies::{ReplyTarget, ReplyTo};
use super::send::Slowmode;
use super::settings::{DisplaySettings, GuildSettings, NotificationLevel, ServerListItem};
use super::threads::ThreadIndex;
use super::types::{
    Channel, CurrentUser, ForumPosts, ForumView, Guild, Member, Message, MessageActions,
    PostCreation, PostNewCount, PostPreview, StarterMessage, ThreadBrowser, ThreadCreation, User,
};
#[cfg(test)]
use super::windows::DEFAULT_LIMITS;
use super::windows::{
    CachedMessages, CachedWindow, LoadKind, LoadTicket, MentionsAsk, MentionsFilter, MentionsLoad,
    MentionsPage, MessageWindow, Outgoing, PinsAsk, PinsLoad, PinsPage, StarterAsk, StarterFetch,
    WindowLimits,
};
use crate::backlog::Backlog;
use crate::emoji::{EmojiVersion, Query};
use crate::gateway::{DispatchEvent, GatewayGuild, PresenceStatus, Ready};
use crate::load_report::PageOutcome;
use crate::model::{self, ChannelId, EmojiId, GuildId, MessageId, Permissions, Timestamp, UserId};

#[cfg(test)]
thread_local! {
    static DEADLINE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often the deadline task read its next deadline on this thread.
#[cfg(test)]
pub(crate) fn deadline_reads() -> usize {
    DEADLINE_READS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn deadline_reads_reset() {
    DEADLINE_READS.with(|reads| reads.set(0));
}

// Main-thread readers (SwiftUI, AppKit) wait at most this long for a write.
const LONG_HOLD: Duration = Duration::from_millis(4);

pub(crate) struct PreparedReady {
    entities: Entities,
    derived: Derived,
    diff: Option<ReadyDiff>,
    read_states: HashMap<ChannelId, ReadState>,
    preparing: Preparing,
}

// What a READY's swap leaves: its read states as it delivered them, before the local acks replayed
// on top, and the state it replaced, for the caller to drop outside its locks.
pub(crate) struct Replaced {
    pub(crate) read_states: HashMap<ChannelId, ReadState>,
    // The channels the swap left held.
    pub(crate) held: Vec<ChannelId>,
    _old: (Entities, Derived),
}

// An open READY journal. Ends it if dropped before the swap, e.g. by a panic while converting.
pub(crate) struct Preparing {
    store: Store,
    swapped: bool,
}

impl Drop for Preparing {
    fn drop(&mut self) {
        if !self.swapped {
            self.store
                .write("READY", |inner, _| inner.state.end_journal());
        }
    }
}

/// An account's state, kept current by its gateway connection. Cheap to clone. Reads
/// return snapshots: values later changes never touch.
#[derive(Clone)]
pub struct Store {
    shared: Arc<Shared>,
}

struct Shared {
    inner: RwLock<Inner>,
    // What the badges and the deadlines call now.
    clock: Arc<Clock>,
    // A write brought a deadline sooner than the ones the deadline task knew.
    sooner: Notify,
    // Bumped by every write, so the disk cache skips snapshots while nothing changed.
    changes: AtomicU64,
    // Hands out the order of loads and supersedes that place a window, without the lock.
    placings: AtomicU64,
    #[cfg(test)]
    park: std::sync::Mutex<Option<Park>>,
    #[cfg(test)]
    diff_park: std::sync::Mutex<Option<Park>>,
    #[cfg(test)]
    ready_thread: std::sync::Mutex<Option<std::thread::ThreadId>>,
    #[cfg(test)]
    slow_write: std::sync::Mutex<Option<std::time::Duration>>,
    #[cfg(test)]
    long_holds: std::sync::Mutex<Vec<(&'static str, std::time::Duration)>>,
    #[cfg(test)]
    holds: std::sync::Mutex<Option<Vec<(&'static str, std::time::Duration)>>>,
}

#[cfg(test)]
type Park = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

struct Inner {
    state: State,
    connection: ConnectionState,
    subscribers: Vec<Subscriber>,
    finished: bool,
}

struct Subscriber {
    events: mpsc::UnboundedSender<StoreEvent>,
    buffered: Arc<AtomicUsize>,
    backlog: Backlog,
}

/// The change events of a [`Store`]. Unread events are buffered; the store never waits
/// for a subscriber.
pub struct Subscription {
    events: Mutex<mpsc::UnboundedReceiver<StoreEvent>>,
    buffered: Arc<AtomicUsize>,
}

impl Subscription {
    /// The next change. `None` once the account is closed and every event has been read.
    pub async fn next(&self) -> Option<StoreEvent> {
        let event = self.events.lock().await.recv().await?;
        self.buffered.fetch_sub(1, Ordering::Relaxed);
        Some(event)
    }

    /// The next changes in order, at most `max` and at least one; waits while none are
    /// buffered. Empty once the account is closed and every event has been read.
    pub async fn next_batch(&self, max: usize) -> Vec<StoreEvent> {
        let mut batch = Vec::new();
        let taken = self
            .events
            .lock()
            .await
            .recv_many(&mut batch, max.max(1))
            .await;
        self.buffered.fetch_sub(taken, Ordering::Relaxed);
        batch
    }

    pub(crate) fn buffered(&self) -> usize {
        self.buffered.load(Ordering::Relaxed)
    }
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Inner {
    // Runs while the write lock is held, so every subscriber sees changes in their order.
    fn publish(&mut self, events: Vec<StoreEvent>) {
        if events.is_empty() {
            return;
        }
        self.subscribers.retain_mut(|subscriber| {
            for event in &events {
                let buffered = subscriber.buffered.fetch_add(1, Ordering::Relaxed) + 1;
                if subscriber.backlog.warns_at(buffered) {
                    tracing::warn!(buffered, "store events are piling up unread");
                }
                if subscriber.events.send(event.clone()).is_err() {
                    return false;
                }
            }
            true
        });
    }
}

fn same(a: &ConnectionState, b: &ConnectionState) -> bool {
    matches!(
        (a, b),
        (ConnectionState::Offline, ConnectionState::Offline)
            | (ConnectionState::Connecting, ConnectionState::Connecting)
            | (ConnectionState::Online, ConnectionState::Online)
    )
}

impl Store {
    pub(crate) fn new(limits: WindowLimits) -> Self {
        let clock = Arc::new(Clock::new());
        Self {
            shared: Arc::new(Shared {
                changes: AtomicU64::new(0),
                placings: AtomicU64::new(0),
                clock: clock.clone(),
                sooner: Notify::new(),
                inner: RwLock::new(Inner {
                    state: State::with_limits(limits, clock),
                    connection: ConnectionState::Offline,
                    subscribers: Vec::new(),
                    finished: false,
                }),
                #[cfg(test)]
                park: std::sync::Mutex::new(None),
                #[cfg(test)]
                diff_park: std::sync::Mutex::new(None),
                #[cfg(test)]
                ready_thread: std::sync::Mutex::new(None),
                #[cfg(test)]
                slow_write: std::sync::Mutex::new(None),
                #[cfg(test)]
                long_holds: std::sync::Mutex::new(Vec::new()),
                #[cfg(test)]
                holds: std::sync::Mutex::new(None),
            }),
        }
    }

    // Never steps back, so a window or mute that ended stays ended.
    pub(crate) fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(self.now_millis())
    }

    fn now_millis(&self) -> i64 {
        self.shared.clock.now_millis()
    }

    fn read<T>(&self, read: impl FnOnce(&Inner) -> T) -> T {
        let inner = self
            .shared
            .inner
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        #[cfg(test)]
        super::badges::hooks::reading(true);
        let value = read(&inner);
        #[cfg(test)]
        super::badges::hooks::reading(false);
        value
    }

    fn write<T>(
        &self,
        event: &'static str,
        write: impl FnOnce(&mut Inner, &mut Vec<StoreEvent>) -> T,
    ) -> T {
        let mut inner = self
            .shared
            .inner
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let taken = Instant::now();
        let mut events = Vec::new();
        #[cfg(test)]
        super::badges::hooks::writing(true);
        let value = write(&mut inner, &mut events);
        let sooner = inner.state.take_sooner_deadline();
        inner.state.note_app_badge(&mut events);
        inner.state.note_mentions(&mut events);
        #[cfg(test)]
        super::badges::hooks::writing(false);
        self.shared.changes.fetch_add(1, Ordering::Relaxed);
        inner.publish(events);
        #[cfg(test)]
        self.slow_down();
        let held = taken.elapsed();
        drop(inner);
        if sooner {
            self.shared.sooner.notify_one();
        }
        #[cfg(test)]
        if let Ok(mut holds) = self.shared.holds.lock()
            && let Some(holds) = holds.as_mut()
        {
            holds.push((event, held));
        }
        if held > LONG_HOLD {
            tracing::warn!(
                event,
                held_ms = held.as_millis(),
                "the store's write lock was held too long"
            );
            #[cfg(test)]
            if let Ok(mut long) = self.shared.long_holds.lock() {
                long.push((event, held));
            }
        }
        value
    }

    pub(crate) fn apply(&self, event: DispatchEvent) -> Applied {
        match event {
            DispatchEvent::Ready(ready) => {
                let next = self.prepare_ready(*ready);
                self.replace(next);
                Applied::default()
            }
            DispatchEvent::GuildCreate(guild) => match *guild {
                GatewayGuild::Available(guild) => {
                    // A large guild takes a while to convert; readers mustn't wait for it.
                    let me = self.read(|inner| inner.state.me());
                    let next = Entities::from_guild(*guild, me);
                    #[cfg(test)]
                    self.park();
                    let acks = self.write("GUILD_CREATE", |inner, events| {
                        inner.state.add_guild(next, events);
                        inner.state.take_reading_acks()
                    });
                    Applied {
                        acks,
                        ..Applied::default()
                    }
                }
                unavailable => {
                    let event = DispatchEvent::GuildCreate(Box::new(unavailable));
                    self.write("GUILD_CREATE", |inner, events| {
                        let mut applied = inner.state.apply(event, events);
                        applied.acks = inner.state.take_reading_acks();
                        applied
                    })
                }
            },
            DispatchEvent::NotificationSettingsUpdate(settings) => {
                self.set_notification_flags(settings.flags);
                Applied::default()
            }
            event => {
                let name = event.name();
                self.write(name, |inner, events| {
                    let mut applied = inner.state.apply(event, events);
                    applied.acks = inner.state.take_reading_acks();
                    applied
                })
            }
        }
    }

    // New flags can move every badge. They are built from a copy before the write lock; a write
    // in between means the copy is stale, and they are rebuilt under the lock instead.
    fn set_notification_flags(&self, flags: u64) {
        let start = self.shared.changes.load(Ordering::SeqCst);
        let Some(next) = self.read(|inner| inner.state.with_notification_flags(flags)) else {
            return;
        };
        let badges = Badges::build(&next, &ThreadIndex::build(&next), self.now_millis());
        drop(next);
        self.write("NOTIFICATION_SETTINGS_UPDATE", |inner, events| {
            let current = self.shared.changes.load(Ordering::SeqCst) == start;
            inner
                .state
                .set_notification_flags(flags, current.then_some(badges), events);
        });
    }

    pub(crate) fn prepare_ready(&self, ready: Ready) -> PreparedReady {
        self.prepare(self.begin_ready(ready.user.user.id), ready)
    }

    // From here until the swap, local acks also go into READY's journal.
    pub(crate) fn begin_ready(&self, user: UserId) -> Preparing {
        self.write("READY", |inner, _| inner.state.begin_journal(user));
        Preparing {
            store: self.clone(),
            swapped: false,
        }
    }

    // Converting and diffing a large READY takes milliseconds, so readers mustn't wait for
    // it. Only the pump changes entities, apart from local acks, which the swap replays.
    pub(crate) fn prepare(&self, preparing: Preparing, ready: Ready) -> PreparedReady {
        let mut entities = Entities::from_ready(ready);
        let read_states = entities.read_states.channels().clone();
        self.read(|inner| {
            inner.state.keep_memberships(&mut entities);
            inner.state.keep_known_threads(&mut entities);
        });
        let mut derived = Derived::build(&entities, self.now_millis());
        #[cfg(test)]
        Self::park_in(&self.shared.diff_park);
        let diff = self.read(|inner| {
            inner.state.keep_unreadable_settings(&mut entities);
            // Known since the first pass; the diff mustn't report them removed.
            for thread in inner.state.keep_known_threads(&mut entities) {
                derived.add_thread(&thread);
            }
            inner.state.ready_diff(&entities, &derived)
        });
        #[cfg(test)]
        {
            if let Ok(mut thread) = self.shared.ready_thread.lock() {
                *thread = Some(std::thread::current().id());
            }
            self.park();
        }
        PreparedReady {
            entities,
            derived,
            diff,
            read_states,
            preparing,
        }
    }

    pub(crate) fn replace(&self, next: PreparedReady) -> Replaced {
        let PreparedReady {
            entities,
            derived,
            diff,
            read_states,
            mut preparing,
        } = next;
        let (old, held) = self.write("READY", |inner, events| {
            let old = inner.state.swap(entities, derived, diff, events);
            (old, inner.state.held_channels())
        });
        preparing.swapped = true;
        Replaced {
            read_states,
            held,
            _old: old,
        }
    }

    pub(crate) fn hold_marked(&self, marking: impl Fn(ChannelId) -> bool) {
        self.write("hold marked", |inner, _| {
            inner.state.hold_marked(marking);
        });
    }

    pub(crate) fn set_connection(&self, connection: ConnectionState) {
        self.set_connection_if(connection, || true);
    }

    // `allowed` runs under the write lock, so a change made before it can't be overtaken.
    pub(crate) fn set_connection_if(
        &self,
        connection: ConnectionState,
        allowed: impl FnOnce() -> bool,
    ) {
        self.write("connection", |inner, events| {
            let closed = matches!(inner.connection, ConnectionState::Closed { .. });
            if closed || same(&inner.connection, &connection) {
                return;
            }
            if !allowed() {
                if matches!(connection, ConnectionState::Online) {
                    inner.state.connection_lost();
                }
                return;
            }
            if matches!(inner.connection, ConnectionState::Online) {
                inner.state.connection_lost();
            }
            inner.connection = connection.clone();
            events.push(StoreEvent::Connection(connection));
        });
    }

    pub(crate) fn begin_connecting(&self) {
        self.write("connection", |inner, events| {
            if matches!(inner.connection, ConnectionState::Offline) {
                inner.connection = ConnectionState::Connecting;
                events.push(StoreEvent::Connection(ConnectionState::Connecting));
            }
        });
    }

    pub(crate) fn next_placing(&self) -> u64 {
        self.shared.placings.fetch_add(1, Ordering::Relaxed) + 1
    }

    // `placing` from `next_placing` where the host asked for the load; `None` takes one now.
    pub(crate) fn begin_load(
        &self,
        channel: ChannelId,
        kind: LoadKind,
        placing: Option<u64>,
    ) -> Option<LoadTicket> {
        let placing = placing.unwrap_or_else(|| self.next_placing());
        let mut ticket = None;
        self.write("load", |inner, events| {
            ticket = inner.state.begin_load(channel, kind, placing, events);
        });
        ticket
    }

    pub(crate) fn finish_load(
        &self,
        ticket: LoadTicket,
        page: Vec<model::Message>,
        reached_end: bool,
    ) -> (PageOutcome, Vec<Ack>) {
        self.write("load", |inner, events| {
            let outcome = inner.state.finish_load(ticket, page, reached_end, events);
            (outcome, inner.state.take_reading_acks())
        })
    }

    // The parent message to fetch for `thread`'s starter, if it's needed and not asked for yet.
    // Read first: a write for every page would bump `changes` and the cache's snapshots.
    pub(crate) fn starter_to_fetch(&self, thread: ChannelId) -> Option<StarterAsk> {
        if !self.read(|inner| inner.state.wants_starter(thread)) {
            return None;
        }
        self.write("starter", |inner, _| inner.state.starter_to_fetch(thread))
    }

    pub(crate) fn settle_starter(&self, ask: StarterAsk, fetch: StarterFetch) {
        self.write("starter", |inner, events| {
            inner.state.settle_starter(ask, fetch, events);
        });
    }

    // Read first: a host may ask on every scroll, and a write bumps `changes` for the cache.
    pub(crate) fn begin_older_threads(&self, parent: ChannelId) -> Option<OlderPage> {
        if !self.read(|inner| inner.state.can_load_older_threads(parent)) {
            return None;
        }
        self.write("older threads", |inner, events| {
            inner.state.begin_older_threads(parent, events)
        })
    }

    pub(crate) fn finish_older_threads(
        &self,
        parent: ChannelId,
        page: OlderPage,
        results: model::ThreadSearchResults,
    ) {
        self.write("older threads", |inner, events| {
            inner
                .state
                .finish_older_threads(parent, page, results, events);
        });
    }

    pub(crate) fn fail_older_threads(&self, parent: ChannelId, page: OlderPage) {
        self.write("older threads", |inner, events| {
            inner.state.fail_older_threads(parent, page, events);
        });
    }

    pub(crate) fn abandon_older_threads(&self, parent: ChannelId, page: OlderPage) {
        self.write("older threads", |inner, events| {
            inner.state.abandon_older_threads(parent, page, events);
        });
    }

    // Read first: a host asks each time its pins popout opens.
    pub(crate) fn begin_pins(&self, channel: ChannelId, load: PinsLoad) -> Option<PinsAsk> {
        if !self.read(|inner| inner.state.wants_pins(channel, load)) {
            return None;
        }
        self.write("pins", |inner, events| {
            inner.state.begin_pins(channel, load, events)
        })
    }

    pub(crate) fn finish_pins(&self, ask: PinsAsk, page: model::MessagePins) {
        self.write("pins", |inner, events| {
            inner.state.finish_pins(ask, page, events);
        });
    }

    pub(crate) fn fail_pins(&self, ask: PinsAsk) {
        self.write("pins", |inner, events| inner.state.fail_pins(ask, events));
    }

    pub(crate) fn abandon_pins(&self, ask: PinsAsk) {
        self.write("pins", |inner, events| {
            inner.state.abandon_pins(ask, events);
        });
    }

    // Read first: a host asks each time its inbox opens.
    pub(crate) fn begin_mentions(&self, load: MentionsLoad) -> Option<MentionsAsk> {
        if !self.read(|inner| inner.state.wants_mentions(load)) {
            return None;
        }
        self.write("mentions", |inner, events| {
            inner.state.begin_mentions(load, events)
        })
    }

    pub(crate) fn finish_mentions(
        &self,
        ask: MentionsAsk,
        messages: Vec<model::Message>,
        received: usize,
    ) {
        self.write("mentions", |inner, events| {
            inner.state.finish_mentions(ask, messages, received, events);
        });
    }

    pub(crate) fn fail_mentions(&self, ask: MentionsAsk) {
        self.write("mentions", |inner, events| {
            inner.state.fail_mentions(ask, events);
        });
    }

    pub(crate) fn abandon_mentions(&self, ask: MentionsAsk) {
        self.write("mentions", |inner, events| {
            inner.state.abandon_mentions(ask, events);
        });
    }

    pub(crate) fn remove_mention(&self, message: MessageId) {
        self.write("mention removed", |inner, events| {
            inner.state.remove_mention(message, events);
        });
    }

    pub(crate) fn set_mentions_filter(&self, filter: MentionsFilter) {
        self.write("mentions filter", |inner, events| {
            inner.state.set_mentions_filter(filter, events);
        });
    }

    pub(crate) fn set_inbox_open(&self, open: bool) {
        self.write("inbox", |inner, events| {
            inner.state.set_inbox_open(open, events);
        });
    }

    pub(crate) fn message_gone(&self, channel: ChannelId, message: MessageId) {
        self.write("message gone", |inner, events| {
            inner
                .state
                .remove_messages(channel, &[message], false, events);
        });
    }

    pub(crate) fn ack_pins(&self, channel: ChannelId) -> bool {
        if !self.pins_unread(channel) {
            return false;
        }
        self.write("pins ack", |inner, events| {
            inner.state.ack_pins(channel, events)
        })
    }

    // The connection a search is asked in, for `keep_found_threads`.
    pub(crate) fn generation(&self) -> u64 {
        self.read(|inner| inner.state.generation())
    }

    pub(crate) fn keep_found_threads(
        &self,
        results: model::ThreadSearchResults,
        asked: u64,
    ) -> Option<Vec<ChannelId>> {
        self.write("found threads", |inner, events| {
            inner.state.keep_found_threads(results, asked, events)
        })
    }

    pub(crate) fn set_browsing(&self, parent: Option<ChannelId>) {
        self.write("browsing", |inner, _| inner.state.set_browsing(parent));
    }

    /// A forum post's first message for its card: from post-data, a search, its own messages or
    /// its window; `None` until one of them has it ([`Account::request_post_previews`]).
    /// `PostPreviewChanged` says to read it again.
    ///
    /// [`Account::request_post_previews`]: crate::Account::request_post_previews
    pub fn post_preview(&self, post: ChannelId) -> Option<PostPreview> {
        self.read(|inner| inner.state.post_preview(post))
    }

    // Read first, as `begin_older_threads`: cards ask on every scroll.
    pub(crate) fn want_post_previews(&self, forum: ChannelId, posts: &[ChannelId]) -> bool {
        if !self.read(|inner| inner.state.wants_post_previews(posts)) {
            return false;
        }
        self.write("post previews", |inner, events| {
            inner.state.want_post_previews(forum, posts, events)
        })
    }

    pub(crate) fn next_post_batch(&self) -> Option<(ChannelId, Vec<ChannelId>)> {
        self.write("post previews", |inner, _| inner.state.next_post_batch())
    }

    pub(crate) fn finish_post_batch(
        &self,
        forum: ChannelId,
        asked: &[ChannelId],
        answer: Option<model::PostData>,
    ) {
        self.write("post previews", |inner, events| {
            inner.state.finish_post_batch(forum, asked, answer, events);
        });
    }

    pub(crate) fn open_forum(&self, forum: Option<ChannelId>) -> Vec<ChannelId> {
        self.write("forum", |inner, events| {
            inner.state.open_forum(forum, events)
        })
    }

    pub(crate) fn refresh_forum(&self, forum: ChannelId) {
        self.write("forum", |inner, events| {
            inner.state.refresh_forum(forum, events)
        });
    }

    pub(crate) fn next_forum_unreads(&self, wait: Duration) -> Option<ForumUnreadsAsk> {
        self.write("forum unreads", |inner, _| {
            inner.state.next_forum_unreads(wait)
        })
    }

    pub(crate) fn forget_forum_unreads(&self, id: u64) {
        self.write("forum unreads", |inner, _| {
            inner.state.forget_forum_unreads(id);
        });
    }

    // Read first, as `begin_older_threads`.
    pub(crate) fn begin_older_posts(&self, key: &PageKey) -> Option<OlderPage> {
        if !self.read(|inner| inner.state.can_load_older_posts(key)) {
            return None;
        }
        self.write("older posts", |inner, events| {
            inner.state.begin_older_posts(key.clone(), events)
        })
    }

    pub(crate) fn finish_older_posts(
        &self,
        key: &PageKey,
        page: OlderPage,
        results: model::ThreadSearchResults,
    ) {
        self.write("older posts", |inner, events| {
            inner.state.finish_older_posts(key, page, results, events);
        });
    }

    pub(crate) fn fail_older_posts(&self, key: &PageKey, page: OlderPage) {
        self.write("older posts", |inner, events| {
            inner.state.fail_older_posts(key, page, events);
        });
    }

    pub(crate) fn abandon_older_posts(&self, key: &PageKey, page: OlderPage) {
        self.write("older posts", |inner, events| {
            inner.state.abandon_older_posts(key, page, events);
        });
    }

    pub(crate) fn learn_thread(&self, thread: model::Channel) -> Learned {
        self.write("thread", |inner, events| {
            inner.state.learn_thread(thread, events)
        })
    }

    // Discord refuses joining or leaving an archived thread.
    pub(crate) fn can_change_membership(&self, thread: ChannelId) -> bool {
        self.read(|inner| {
            inner
                .state
                .channel(thread)
                .and_then(|channel| channel.thread.as_deref().map(|info| !info.archived))
                .unwrap_or(false)
        })
    }

    // `Some(joined_at)` joins, `None` leaves; a membership the gateway already brought stays.
    pub(crate) fn set_own_membership(&self, thread: ChannelId, joined_at: Option<Timestamp>) {
        self.write("thread member", |inner, events| {
            inner.state.set_own_membership(thread, joined_at, events);
        });
    }

    pub(crate) fn mark_thread_unavailable(&self, parent: ChannelId, thread: ChannelId) {
        self.write("thread", |inner, events| {
            inner.state.mark_thread_unavailable(parent, thread, events);
        });
    }

    pub(crate) fn fail_starter(&self, thread: ChannelId) {
        self.write("starter", |inner, events| {
            inner.state.fail_starter(thread, events);
        });
    }

    pub(crate) fn supersede_around(&self, channel: ChannelId) {
        let placing = self.next_placing();
        self.write("load", |inner, _| {
            inner.state.supersede_around(channel, placing);
        });
    }

    // Returns the acks of the channels whose lists show unread messages; before the first READY,
    // none.
    pub(crate) fn set_reading(&self, channels: &[ChannelId]) -> Vec<Ack> {
        self.write("reading", |inner, events| {
            inner.state.set_reading(channels, events)
        })
    }

    pub(crate) fn set_open_channels(&self, channels: &[ChannelId]) {
        self.write("open", |inner, events| {
            inner.state.set_open(channels, events)
        });
    }

    pub(crate) fn set_window_focused(&self, focused: bool) {
        self.write("focus", |inner, events| {
            inner.state.set_focused(focused, events);
        });
    }

    pub(crate) fn clear_notifications(&self, channel: ChannelId) {
        self.write("MESSAGE_ACK", |inner, events| {
            inner.state.clear_notifications(channel, events);
        });
    }

    #[cfg(test)]
    pub(crate) fn window_focused(&self) -> bool {
        self.read(|inner| inner.state.focused())
    }

    #[cfg(test)]
    pub(crate) fn holds(&self, channel: ChannelId) -> bool {
        self.read(|inner| inner.state.holds(channel))
    }

    // A connection that dropped may come back in a new session: until the host says the user
    // still reads the channels, nothing acks them.
    pub(crate) fn stop_reading(&self) {
        self.write("reading", |inner, events| {
            inner.state.stop_reading(events);
        });
    }

    pub(crate) fn undo_ack(
        &self,
        channel: ChannelId,
        undo: Option<ReadState>,
        after: Option<ReadState>,
        was_held: bool,
    ) -> bool {
        self.write("undo", |inner, events| {
            inner.state.undo_ack(channel, undo, after, was_held, events)
        })
    }

    pub(crate) fn want_reaction(
        &self,
        channel: ChannelId,
        row: MessageId,
        emoji: &ReactionEmoji,
        change: OwnChange,
    ) -> Option<Wanted> {
        let now = self.now_millis();
        self.write("reaction", |inner, events| {
            inner
                .state
                .want_reaction(channel, row, emoji, change, now, events)
        })
    }

    pub(crate) fn ask_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
    ) -> Option<ReactionAsk> {
        self.write("reaction", |inner, _| {
            inner.state.ask_reaction(channel, message, emoji)
        })
    }

    pub(crate) fn reaction_answered(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
        done: bool,
    ) -> bool {
        self.write("reaction", |inner, _| {
            inner.state.reaction_answered(channel, message, emoji, done)
        })
    }

    pub(crate) fn settle_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &ReactionEmoji,
    ) {
        self.write("reaction", |inner, events| {
            inner.state.settle_reaction(channel, message, emoji, events);
        });
    }

    // `None` when the message's actions don't offer it, or for a change to blank text on its own.
    pub(crate) fn want_edit(
        &self,
        channel: ChannelId,
        row: MessageId,
        content: &str,
    ) -> Option<WantedEdit> {
        let now = self.now_millis();
        self.write("edit", |inner, events| {
            inner.state.want_edit(channel, row, content, now, events)
        })
    }

    // Whether saving `content` would show or ask for anything; `None` for a message not shown.
    pub(crate) fn edit_changes(
        &self,
        channel: ChannelId,
        row: MessageId,
        content: &str,
    ) -> Option<bool> {
        self.read(|inner| inner.state.edit_changes(channel, row, content))
    }

    pub(crate) fn ask_edit(&self, channel: ChannelId, message: MessageId) -> Option<EditAsk> {
        self.write("edit", |inner, events| {
            inner.state.ask_edit(channel, message, events)
        })
    }

    pub(crate) fn edit_answered(
        &self,
        channel: ChannelId,
        message: MessageId,
        outcome: Result<Option<model::Message>, EditError>,
    ) -> EditOutcome {
        self.write("edit", |inner, events| {
            inner.state.edit_answered(channel, message, outcome, events)
        })
    }

    pub(crate) fn dismiss_edit(&self, channel: ChannelId, message: MessageId) {
        self.write("edit", |inner, events| {
            inner.state.dismiss_edit(channel, message, events);
        });
    }

    // `None` when the message's actions don't offer it.
    pub(crate) fn begin_delete(&self, channel: ChannelId, row: MessageId) -> Option<DeleteStart> {
        let now = self.now_millis();
        self.write("delete", |inner, events| {
            inner.state.begin_delete(channel, row, now, events)
        })
    }

    pub(crate) fn delete_answered(&self, channel: ChannelId, message: MessageId, deleted: bool) {
        self.write("delete", |inner, events| {
            inner
                .state
                .delete_answered(channel, message, deleted, events);
        });
    }

    // The emoji as the message the row shows has it, which knows a custom emoji's name, else as
    // the user's server has it.
    pub(crate) fn reaction_emoji(
        &self,
        channel: ChannelId,
        row: MessageId,
        emoji: &ReactionEmoji,
    ) -> ReactionEmoji {
        let mut named = self
            .reactions(channel, row)
            .iter()
            .find(|known| known.emoji.same(emoji))
            .map_or(emoji, |known| &known.emoji)
            .clone();
        self.read(|inner| inner.state.name_custom_emoji(&mut named));
        named
    }

    // The store's own record of each user it knows unchanged.
    pub(crate) fn known_users(&self, users: Vec<crate::model::User>) -> Vec<Arc<User>> {
        self.read(|inner| {
            users
                .into_iter()
                .map(|user| {
                    let user = User::from_wire(user);
                    inner
                        .state
                        .user(user.id)
                        .filter(|known| **known == user)
                        .unwrap_or_else(|| Arc::new(user))
                })
                .collect()
        })
    }

    // `None` when the message's actions don't offer it.
    pub(crate) fn mark_unread(&self, channel: ChannelId, message: MessageId) -> Option<Unread> {
        let now = self.now_millis();
        self.write("mark unread", |inner, events| {
            inner.state.mark_unread(channel, message, now, events)
        })
    }

    pub(crate) fn unread_needs(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<UnreadNeeds> {
        let now = self.now_millis();
        self.read(|inner| inner.state.unread_needs(channel, message, now))
    }

    // `None` when the channel was read already.
    pub(crate) fn mark_read(&self, channel: ChannelId) -> Option<Ack> {
        self.write("mark read", |inner, events| {
            inner.state.mark_read(channel, events)
        })
    }

    pub(crate) fn ack_for_read(&self, channel: ChannelId) -> Option<Ack> {
        self.write("mark read", |inner, events| {
            inner.state.ack_for_read(channel, events)
        })
    }

    pub(crate) fn channels_in_guilds(
        &self,
        guilds: &[GuildId],
        candidates: &[ChannelId],
    ) -> Vec<ChannelId> {
        self.read(|inner| inner.state.channels_in_guilds(guilds, candidates))
    }

    // Empty when nothing but forums would be acked.
    pub(crate) fn mark_guilds_read(&self, guilds: &[GuildId], forced: &[ChannelId]) -> Vec<Ack> {
        let now = self.now_millis();
        self.write("mark read", |inner, events| {
            inner.state.mark_guilds_read(guilds, forced, now, events)
        })
    }

    pub(crate) fn restore(&self, cached: Entities) -> bool {
        let derived = Derived::build(&cached, self.now_millis());
        let restored = self.write("restore", |inner, events| {
            inner.state.restore(cached, derived, events)
        });
        if !restored {
            tracing::info!(target: "akari_core::cache", reason = "ready_first", "cache not used");
        }
        restored
    }

    pub(crate) fn fill_from_cache(&self, ticket: LoadTicket, cached: CachedMessages) {
        self.write("load", |inner, events| {
            inner.state.fill_from_cache(ticket, cached, events);
        });
    }

    pub(crate) fn abort_load(&self, ticket: LoadTicket) {
        self.write("load", |inner, events| {
            inner.state.abort_load(ticket, events)
        });
    }

    // Waits until a write brings a deadline before the ones ahead; a write before the call counts.
    pub(crate) async fn deadline_sooner(&self) {
        self.shared.sooner.notified().await;
    }

    // The next mute end or thread window end after `after`.
    pub(crate) fn next_deadline(&self, after: Timestamp) -> Option<Timestamp> {
        #[cfg(test)]
        DEADLINE_READS.with(|reads| reads.set(reads.get() + 1));
        self.read(|inner| {
            let mutes = inner.state.next_mute_end(after);
            mutes
                .into_iter()
                .chain(inner.state.next_window_end(after))
                .min()
        })
    }

    // Reports the guilds whose mute, or a channel's, ended within `after..=until`, and the
    // threads whose window did.
    pub(crate) fn end_deadlines(&self, after: Timestamp, until: Timestamp) {
        let ended = self.read(|inner| inner.state.mutes_ending(after, until));
        if !ended.is_empty() {
            self.write("mutes", |inner, events| {
                inner.state.end_mutes(&ended, until.unix_millis(), events);
            });
        }
        let ended = self.read(|inner| inner.state.windows_ending(after, until));
        if !ended.is_empty() {
            self.write("windows", |inner, events| {
                inner.state.end_windows(&ended, until.unix_millis(), events);
            });
        }
    }

    pub(crate) fn changes(&self) -> u64 {
        self.shared.changes.load(Ordering::Relaxed)
    }

    // Arc clones under the read lock; the disk work happens elsewhere.
    pub(crate) fn cache_parts(
        &self,
        per_window: usize,
    ) -> (Entities, Vec<(ChannelId, CachedWindow)>) {
        self.read(|inner| inner.state.cache_parts(per_window))
    }

    pub(crate) fn had_ready(&self) -> bool {
        self.read(|inner| inner.state.had_ready())
    }

    pub(crate) fn stale_channels(&self) -> Vec<ChannelId> {
        self.read(|inner| inner.state.stale_channels())
    }

    pub(crate) fn viewed_channels(&self) -> Vec<Arc<Channel>> {
        self.read(|inner| inner.state.viewed_channels())
    }

    // False, with nothing queued, for a reply to a message that may not be answered there.
    pub(crate) fn queue_message(
        &self,
        channel: ChannelId,
        message: Message,
        reply: Option<ReplyTo>,
    ) -> bool {
        let now = self.now_millis();
        let mut queued = false;
        self.write("send", |inner, events| {
            queued = inner.state.queue(channel, message, reply, now, events);
        });
        queued
    }

    pub(crate) fn hold_reply(&self, channel: ChannelId, target: MessageId) -> bool {
        let now = self.now_millis();
        self.write("reply", |inner, events| {
            inner.state.hold_reply(channel, target, now, events)
        })
    }

    pub(crate) fn release_reply(&self, channel: ChannelId) {
        self.write("reply", |inner, _| inner.state.release_reply(channel));
    }

    pub(crate) fn release_replies(&self) {
        self.write("reply", |inner, _| inner.state.release_replies());
    }

    #[cfg(test)]
    pub(crate) fn held_reply(&self, channel: ChannelId) -> Option<MessageId> {
        self.read(|inner| inner.state.held_reply(channel))
    }

    pub(crate) fn answers(&self, channel: ChannelId, target: MessageId) -> bool {
        let now = self.now_millis();
        self.read(|inner| inner.state.answered(channel, target, now).is_some())
    }

    pub(crate) fn reply_target_gone(&self, channel: ChannelId, target: MessageId) {
        self.write("send", |inner, events| {
            inner.state.target_gone(channel, target, events);
        });
    }

    pub(crate) fn confirm_message(
        &self,
        channel: ChannelId,
        pending: MessageId,
        message: model::Message,
    ) {
        self.write("send", |inner, events| {
            inner.state.confirm(channel, pending, message, events);
        });
    }

    pub(crate) fn fail_message(&self, channel: ChannelId, pending: MessageId) {
        self.write("send", |inner, events| {
            inner.state.fail(channel, pending, events)
        });
    }

    pub(crate) fn retry_message(&self, channel: ChannelId, pending: MessageId) -> Option<Outgoing> {
        let mut message = None;
        let now = self.now_millis();
        self.write("send", |inner, events| {
            message = inner.state.retry(channel, pending, now, events);
        });
        message
    }

    pub(crate) fn pending_message(&self, channel: ChannelId, id: MessageId) -> Option<Outgoing> {
        self.read(|inner| inner.state.pending(channel, id))
    }

    pub(crate) fn drop_cooldown(&self, channel: ChannelId, send: MessageId) {
        self.write("send", |inner, _| inner.state.drop_cooldown(channel, send));
    }

    pub(crate) fn hold_cooldown(&self, channel: ChannelId, wait: Duration) {
        let now = self.now_millis();
        self.write("send", |inner, _| {
            inner.state.hold_cooldown(channel, wait, now);
        });
    }

    pub(crate) fn discard_message(&self, channel: ChannelId, pending: MessageId) {
        self.write("send", |inner, events| {
            inner.state.discard(channel, pending, events)
        });
    }

    pub(crate) fn view_channel(&self, channel: ChannelId) {
        self.write("view", |inner, events| {
            inner.state.view_channel(channel, events)
        });
    }

    pub(crate) fn finish(&self) {
        self.write("finish", |inner, _| {
            inner.finished = true;
            inner.subscribers.clear();
        });
    }

    /// Changes from now on, in the order they happen. Subscribe first, then read, then
    /// apply the events: one may describe a change the read already shows, and applying
    /// it again is harmless.
    pub fn subscribe(&self) -> Subscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        let buffered = Arc::new(AtomicUsize::new(0));
        self.write("subscribe", |inner, _| {
            if !inner.finished {
                inner.subscribers.push(Subscriber {
                    events: sender,
                    buffered: buffered.clone(),
                    backlog: Backlog::default(),
                });
            }
        });
        Subscription {
            events: Mutex::new(receiver),
            buffered,
        }
    }

    pub fn connection(&self) -> ConnectionState {
        self.read(|inner| inner.connection.clone())
    }

    /// `None` before the first READY.
    pub fn current_user(&self) -> Option<Arc<CurrentUser>> {
        self.read(|inner| inner.state.current_user())
    }

    /// A DM or group DM recipient.
    pub fn user(&self, id: UserId) -> Option<Arc<User>> {
        self.read(|inner| inner.state.user(id))
    }

    /// Available guilds, in no particular order.
    pub fn guilds(&self) -> Vec<Arc<Guild>> {
        self.read(|inner| inner.state.guilds())
    }

    /// The server list in the user's order, with their folders. Guilds the settings don't
    /// place yet (joined since) come first, the newest join first. Unavailable guilds are
    /// left out.
    pub fn server_list(&self) -> Vec<ServerListItem> {
        self.read(|inner| inner.state.server_list())
    }

    /// Available guilds in server list order: [`server_list`](Self::server_list) with every
    /// folder's guilds in its place.
    pub fn guild_list(&self) -> Vec<Arc<Guild>> {
        self.read(|inner| {
            let state = &inner.state;
            state
                .server_list()
                .into_iter()
                .flat_map(|item| match item {
                    ServerListItem::Guild(id) => vec![id],
                    ServerListItem::Folder(folder) => folder.guilds.to_vec(),
                })
                .filter_map(|id| state.guild(id))
                .collect()
        })
    }

    /// The user's notification settings for a guild, or for DMs with `None`.
    pub fn guild_settings(&self, guild: Option<GuildId>) -> Arc<GuildSettings> {
        self.read(|inner| inner.state.guild_settings(guild))
    }

    /// How media shows and animates, from the user's settings; Discord's defaults where the
    /// user set nothing. `DisplaySettingsChanged` says when to read it again.
    pub fn display_settings(&self) -> DisplaySettings {
        self.read(|inner| inner.state.display_settings())
    }

    /// The user's status as notifications see it: one chosen with
    /// [`Account::set_status`](crate::Account::set_status) until the synced settings name
    /// another, else the synced one until it expires, else Online.
    pub fn status(&self) -> PresenceStatus {
        let now = self.now();
        self.read(|inner| inner.state.status(now))
    }

    /// Quiet mode from the synced settings, on until it ends.
    pub fn quiet_mode(&self) -> bool {
        let now = self.now();
        self.read(|inner| inner.state.quiet_mode(now))
    }

    /// A notification the store keeps, by its IDs; `None` once its channel was cleared or twenty
    /// newer ones came.
    pub fn notification(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Option<Arc<NotificationRecord>> {
        self.read(|inner| inner.state.notification(channel, message))
    }

    /// The channel's notifications, oldest first, at most twenty.
    pub fn notification_ids(&self, channel: ChannelId) -> Vec<MessageId> {
        self.read(|inner| inner.state.notification_ids(channel))
    }

    pub(crate) fn choose_status(&self, status: PresenceStatus) {
        self.write("status", |inner, _| inner.state.choose_status(status));
    }

    // `None` once the synced settings named another status, which Discord then already has.
    pub(crate) fn chosen_status(&self) -> Option<PresenceStatus> {
        self.read(|inner| inner.state.chosen_status())
    }

    /// The skin tone the picker applies to emoji of one person: the user's pick at once, else
    /// Discord's synced setting. `SkinToneChanged` says when to read it again.
    pub fn skin_tone(&self) -> crate::emoji::SkinTone {
        self.read(|inner| inner.state.skin_tone())
    }

    /// Muted now by its own settings, for a thread by its own membership. Neither a muted
    /// category nor a muted guild makes its channels muted, nor a muted channel its threads;
    /// see [`guild_settings`](Self::guild_settings).
    pub fn channel_muted(&self, channel: ChannelId) -> bool {
        let now = self.now();
        self.read(|inner| inner.state.channel_muted_at(channel, now))
    }

    /// Of `ids`, the channels muted now by their own settings, in the order given.
    pub fn muted_channels(&self, ids: &[ChannelId]) -> Vec<ChannelId> {
        let now = self.now();
        self.read(|inner| {
            ids.iter()
                .copied()
                .filter(|id| inner.state.channel_muted_at(*id, now))
                .collect()
        })
    }

    /// Whether the guild (`None`: DMs) is muted now. Its channels aren't muted by it.
    pub fn guild_muted(&self, guild: Option<GuildId>) -> bool {
        let now = self.now();
        self.read(|inner| inner.state.guild_settings(guild).muted_now(now))
    }

    /// The level the badges read for a channel: its own, else its nearest parent's (a thread's
    /// channel, then its category), else the guild's, else the guild's default. A thread's
    /// notifications follow its own [`ThreadMembership::level`](super::ThreadMembership) first.
    pub fn notification_level(&self, channel: ChannelId) -> NotificationLevel {
        self.read(|inner| inner.state.notification_level(channel))
    }

    pub fn guild(&self, id: GuildId) -> Option<Arc<Guild>> {
        self.read(|inner| inner.state.guild(id))
    }

    /// The server a custom emoji is from, among the user's available servers; `None` for an
    /// emoji from a server the user isn't in, or one that's down.
    pub fn emoji_guild(&self, emoji: EmojiId) -> Option<GuildId> {
        self.read(|inner| inner.state.emoji_guild(emoji))
    }

    /// The reaction a forum's post cards offer before they have any: its default reaction, a
    /// custom one with its server's name and animation. A custom one the user may not use (from a
    /// server the user isn't in, deleted, or for roles the user lacks) is left out.
    pub fn forum_default_reaction(&self, forum: ChannelId) -> Option<ReactionEmoji> {
        self.read(|inner| inner.state.forum_default_reaction(forum))
    }

    /// Guilds that are down or blocked in the user's region.
    pub fn unavailable_guilds(&self) -> Vec<GuildId> {
        self.read(|inner| inner.state.unavailable_guilds())
    }

    /// The current user's membership in a guild.
    pub fn current_member(&self, guild: GuildId) -> Option<Arc<Member>> {
        self.read(|inner| inner.state.current_member(guild))
    }

    /// Whether `message` mentions the current user: by ID, through @everyone or @here, or
    /// through one of the current member's roles. Suppress settings don't change it: the
    /// official client still highlights such a message and only leaves out its badge.
    pub fn mentions_me(&self, message: &Message) -> bool {
        self.read(|inner| inner.state.mentions_me(message))
    }

    /// What the channel's row shows. `Badge::default()` for channels the user can't view
    /// and for kinds without messages, such as categories.
    pub fn channel_badge(&self, channel: ChannelId) -> Badge {
        self.read(|inner| inner.state.channel_badge(channel))
    }

    /// The badges of `ids`, in the order given, in one read.
    pub fn channel_badges(&self, ids: &[ChannelId]) -> Vec<Badge> {
        self.read(|inner| {
            ids.iter()
                .map(|id| inner.state.channel_badge(*id))
                .collect()
        })
    }

    /// The badges of `ids`, in the order given, in one read.
    pub fn guild_badges(&self, ids: &[GuildId]) -> Vec<Badge> {
        self.read(|inner| ids.iter().map(|id| inner.state.guild_badge(*id)).collect())
    }

    /// The sum over the guild's channels and listed threads that count for it. `unread` is
    /// false while the guild is muted; its mentions stay.
    pub fn guild_badge(&self, guild: GuildId) -> Badge {
        self.read(|inner| inner.state.guild_badge(guild))
    }

    /// The app icon's badge: the rail's mentions, the DMs' unread messages and pending friend
    /// requests, else a dot for an unread guild.
    pub fn app_badge(&self) -> AppBadge {
        self.read(|inner| inner.state.app_badge())
    }

    /// DMs and group DMs with unread mentions, the newest message first: the rail's DM
    /// icons. Every message in an unmuted DM counts as a mention.
    pub fn unread_private_channels(&self) -> Vec<Arc<Channel>> {
        self.read(|inner| inner.state.unread_private_channels())
    }

    /// Where the user stopped reading the channel, and its unread mentions. `None` while there
    /// is none: Discord sent none and no message or ack has come since, so a guild channel
    /// counts as read up to when the user joined and a DM until its next message. One the
    /// store started itself is `estimated`.
    pub fn read_state(&self, channel: ChannelId) -> Option<ReadState> {
        self.read(|inner| inner.state.read_state(channel))
    }

    /// A guild channel, category, thread, DM or group DM.
    pub fn channel(&self, id: ChannelId) -> Option<Arc<Channel>> {
        self.read(|inner| inner.state.channel(id))
    }

    /// Whether [`Account::fetch_thread`](crate::Account::fetch_thread) or
    /// [`Account::check_thread`](crate::Account::check_thread) found this session that the user
    /// can't see the thread, or that it is gone.
    pub fn thread_unavailable(&self, thread: ChannelId) -> bool {
        self.read(|inner| inner.state.thread_unavailable(thread))
    }

    /// A guild's channels and categories without threads, in no particular order.
    pub fn guild_channels(&self, guild: GuildId) -> Vec<Arc<Channel>> {
        self.read(|inner| inner.state.guild_channels(guild))
    }

    /// A guild's channel list as Discord shows it: [`display_order`], only channels the
    /// user can view, the categories holding them, and empty categories the user can
    /// view. Each channel is followed by its listed threads, the last joined first: those the
    /// user joined that aren't archived and are inside their inactivity window
    /// ([`Channel::window_end`]), unread, or with mentions. The parent's mute and "hide muted
    /// channels" don't change which threads are listed.
    ///
    /// [`display_order`]: super::display_order
    pub fn channel_list(&self, guild: GuildId) -> Vec<Arc<Channel>> {
        let now = self.now_millis();
        self.read(|inner| {
            let state = &inner.state;
            let ordered = order::display_order(&state.guild_channels(guild));
            let visible = order::visible_channels(ordered, |channel| {
                state
                    .permissions(channel.id, now)
                    .is_some_and(|permissions| permissions.contains(Permissions::VIEW_CHANNEL))
            });
            let mut list = Vec::with_capacity(visible.len());
            for channel in visible {
                let threads = state.listed_threads(channel.id);
                list.push(channel);
                list.extend(threads);
            }
            list
        })
    }

    /// The threads the store has in a guild: the joined ones, and those the user hasn't joined
    /// that messages, THREAD_LIST_SYNC or a fetch brought.
    pub fn threads(&self, guild: GuildId) -> Vec<Arc<Channel>> {
        self.read(|inner| inner.state.threads(guild))
    }

    /// What a channel's Threads browser lists, as Discord's client shows it: the active threads
    /// the user can see, joined or not, and the archived ones [`Account::load_older_threads`]
    /// reached, each the newest message first. Active threads are only those the gateway, or a
    /// request, brought since the last READY; a private thread needs the user's membership or
    /// Manage Threads.
    ///
    /// [`Account::load_older_threads`]: crate::Account::load_older_threads
    pub fn thread_browser(&self, parent: ChannelId) -> ThreadBrowser {
        self.read(|inner| inner.state.thread_browser(parent))
    }

    /// A forum's page for `view`: its active posts (frozen while it's the open forum, see
    /// [`Account::open_forum`]), its archived posts down to the loaded pages for the view's tags
    /// ([`Account::load_older_posts`]) and the count of others' new posts. `ForumPostsChanged`
    /// says to read it again, as do `ChannelUpdated` for its posts.
    ///
    /// [`Account::open_forum`]: crate::Account::open_forum
    /// [`Account::load_older_posts`]: crate::Account::load_older_posts
    pub fn forum_posts(&self, forum: ChannelId, view: &ForumView) -> ForumPosts {
        self.read(|inner| inner.state.forum_posts(forum, view))
    }

    /// Of `posts`, the active ones with messages past the read position, mutes aside: their cards
    /// show unread. Read again on a post's `BadgeChanged`, `ChannelUpdated` or `ThreadActivity`.
    pub fn unread_posts(&self, posts: &[ChannelId]) -> Vec<ChannelId> {
        self.read(|inner| inner.state.unread_posts(posts))
    }

    /// Of `posts`, the open forum's whose cards show NEW: never opened, not the user's own, made
    /// since the forum was read before this visit. Read again when `unread_posts` is.
    pub fn new_posts(&self, posts: &[ChannelId]) -> Vec<ChannelId> {
        self.read(|inner| inner.state.new_posts(posts))
    }

    /// Of `posts`, the active ones with new messages in a post the user opened before: unread,
    /// with a read state of the user's own and an ack. `count` is how many messages came since,
    /// never more than the post has; `None` until Discord says ([`Account::open_forum`] asks) or
    /// with nothing to count, where the official client says "1+". Read again on
    /// `PostCountsChanged`.
    ///
    /// [`Account::open_forum`]: crate::Account::open_forum
    pub fn post_new_counts(&self, posts: &[ChannelId]) -> Vec<PostNewCount> {
        self.read(|inner| inner.state.post_new_counts(posts))
    }

    /// DMs and group DMs, in no particular order.
    pub fn private_channels(&self) -> Vec<Arc<Channel>> {
        self.read(|inner| inner.state.private_channels())
    }

    /// DMs and group DMs as the DM list shows them: the latest conversation first. One
    /// without messages counts from when it was created.
    pub fn private_channel_list(&self) -> Vec<Arc<Channel>> {
        let listed = self
            .read(|inner| inner.state.private_channels())
            .into_iter()
            .filter(|channel| !channel.message_request && !channel.spam)
            .collect();
        order::private_channel_order(listed)
    }

    /// The user's servers' custom emoji as the picker lists them for reacting in `channel`: the
    /// channel's own server first, then the rest in the rail's order, each server's emoji by
    /// name, those the user may use there first.
    /// Left out, as in Discord's picker: another server's emoji where the channel doesn't allow
    /// external emoji, emoji for roles the user lacks, and servers left without any. Empty for a
    /// channel the store doesn't know. Read again on `GuildEmojisChanged`.
    pub fn custom_emoji_sections(&self, channel: ChannelId) -> Vec<EmojiSection> {
        let now = self.now_millis();
        self.read(|inner| inner.state.custom_emoji_sections(channel, now))
    }

    /// Whether the user may react with the custom emoji in `channel`; `None` for an emoji none of
    /// the user's servers has, or a channel the store doesn't know.
    pub fn emoji_access(&self, channel: ChannelId, emoji: EmojiId) -> Option<EmojiAccess> {
        let now = self.now_millis();
        self.read(|inner| inner.state.emoji_access(channel, emoji, now))
    }

    /// The user's recently used reactions as the picker's Frequently Used lists them in
    /// `channel`, best first: Akari's own count of the emoji the user reacted with (at most
    /// [`RECENT_REACTIONS`](super::RECENT_REACTIONS)), until the first one Discord's starter list
    /// of ten, the usable ones first, without what the picker leaves out there, unavailable
    /// emoji, custom emoji none of the user's servers has, and Unicode emoji newer than `newest`
    /// (what the host's font draws). No event: read it when the picker opens.
    pub fn recent_reactions(&self, channel: ChannelId, newest: EmojiVersion) -> Vec<PickerEmoji> {
        let now = self.now_millis();
        self.read(|inner| inner.state.recent_reactions(channel, newest, now))
    }

    /// The hover bar's three quick reactions in `channel`: the recently used ones the user may
    /// use there (💯, 👍 and 👎 before the first), filled from 💯, 😆 and 💖 as Discord's client
    /// does, none newer than `newest`. No event: read it when the bar shows.
    pub fn quick_reactions(&self, channel: ChannelId, newest: EmojiVersion) -> Vec<PickerEmoji> {
        let now = self.now_millis();
        self.read(|inner| inner.state.quick_reactions(channel, newest, now))
    }

    /// The emoji whose names match `query` (a Unicode emoji's short name, other short codes and
    /// Unicode's name; a custom emoji's name; any case, colons around left out, spaces, hyphens
    /// and underscores not counted), at most `limit`, as the picker lists them in `channel`:
    /// those the user may use first, then by how well they match (the whole name, its start, a
    /// word's start, anywhere), then the channel's own server, Unicode, the other servers.
    /// Unicode emoji newer than `newest` are left out. The store's lock is held for the custom
    /// emoji only.
    pub fn search_emoji(
        &self,
        channel: ChannelId,
        query: &str,
        newest: EmojiVersion,
        limit: usize,
    ) -> Vec<PickerEmoji> {
        let Some(query) = Query::new(query) else {
            return Vec::new();
        };
        let now = self.now_millis();
        let mut found = self.read(|inner| inner.state.custom_matches(channel, &query, now));
        found.extend(picker::unicode_matches(&query, newest));
        picker::ranked(found, limit)
    }

    /// The current user's permissions in a guild channel or thread; in a thread,
    /// `SEND_MESSAGES` means the user may send there. `None` for DMs and for channels,
    /// guilds or memberships the store doesn't know.
    pub fn permissions(&self, channel: ChannelId) -> Option<Permissions> {
        let now = self.now_millis();
        self.read(|inner| inner.state.permissions(channel, now))
    }

    /// How the message's attachments show, in Discord's order: the images and videos of its
    /// mosaic, then its files; each one's cover from the user's settings, the conversation and
    /// Discord's scan. Read again on `MessageUpdated`, `DisplaySettingsChanged` and `Ready`.
    pub fn shown_attachments(&self, message: &Message) -> Vec<ShownAttachment> {
        let now = self.now_millis();
        self.read(|inner| inner.state.shown_attachments(message, now))
    }

    /// A media post's tile: the first message's attachment Discord marks as the thumbnail, when
    /// it is an image or video with a size, covered as other media is. It is never among
    /// [`Store::shown_attachments`]. Read again when those are.
    pub fn shown_thumbnail(&self, message: &Message) -> Option<ShownAttachment> {
        let now = self.now_millis();
        self.read(|inner| inner.state.shown_thumbnail(message, now))
    }

    /// How a message's embeds show, after Discord's merge, promotion and filters, each with its
    /// cover; `spoilered_link` says the content has a link inside a spoiler (the host's markdown
    /// knows), which covers them all. Read again with the message.
    pub fn shown_embeds(&self, message: &Message, spoilered_link: bool) -> Vec<ShownEmbed> {
        if message.embeds.is_empty() {
            return Vec::new();
        }
        let now = self.now_millis();
        self.read(|inner| inner.state.shown_embeds(message, spoilered_link, now))
    }

    /// Discord hides the content when it's one link (`single_link`, the host's markdown says)
    /// shown alone as an image or GIF by the message's one embed.
    pub fn embeds_hide_link(&self, shown: &[ShownEmbed], single_link: bool) -> bool {
        self.read(|inner| inner.state.embeds_hide_link(shown, single_link))
    }

    /// Whether the channel's spoilers show without a click (`render_spoilers`).
    pub fn spoilers_shown(&self, channel: ChannelId) -> bool {
        let now = self.now_millis();
        self.read(|inner| inner.state.spoilers_shown(channel, now))
    }

    /// Whether the channel's messages wait behind the age gate; `AgeGateChanged` says when to
    /// read it again.
    pub fn age_gate(&self, channel: ChannelId) -> AgeGate {
        self.read(|inner| inner.state.age_gate(channel))
    }

    /// The channel hides its media's download options: a forum or media channel's post whose
    /// channel turned them off. The parent's `ChannelUpdated` says to read it again.
    pub fn hides_media_downloads(&self, channel: ChannelId) -> bool {
        self.read(|inner| inner.state.hides_media_downloads(channel))
    }

    pub(crate) fn wish_skin_tone(&self, tone: crate::emoji::SkinTone) {
        self.write("tone", |inner, events| {
            inner.state.wish_skin_tone(tone, events);
        });
    }

    pub(crate) fn skin_tone_waits(&self) -> bool {
        self.read(|inner| inner.state.skin_tone_waits())
    }

    pub(crate) fn skin_tone_ask(&self) -> Option<picker::ToneAsk> {
        self.write("tone", |inner, events| inner.state.skin_tone_ask(events))
    }

    pub(crate) fn skin_tone_answered(&self, tone: crate::emoji::SkinTone, saved: bool) {
        self.write("tone", |inner, events| {
            inner.state.skin_tone_answered(tone, saved, events);
        });
    }

    pub(crate) fn agree_to_age_restricted(&self, guild: GuildId) {
        self.write("age", |inner, events| {
            inner.state.agree_to_age_restricted(guild, events);
        });
    }

    pub(crate) fn scans_due(&self, retry: bool) -> Vec<(ChannelId, Vec<MessageId>)> {
        self.read(|inner| inner.state.scans_due(retry))
    }

    pub(crate) fn fail_scans(&self, ids: &[MessageId]) {
        self.write("scan", |inner, _| inner.state.fail_scans(ids));
    }

    pub(crate) fn ask_scans(&self, ids: &[MessageId]) {
        self.write("scan", |inner, _| inner.state.ask_scans(ids));
    }

    pub(crate) fn settle_scans(&self, channel: ChannelId, ids: &[MessageId]) {
        self.write("scan", |inner, events| {
            inner.state.settle_scans(channel, ids, events);
        });
    }

    /// The longest message the current user may send: 4,000 characters with Nitro, else 2,000.
    pub fn message_length_limit(&self) -> usize {
        self.read(|inner| inner.state.length_limit())
    }

    /// The channel's slowmode as it applies to the current user; `None` without slowmode, in
    /// DMs and group DMs, and for unknown channels.
    pub fn slowmode(&self, channel: ChannelId) -> Option<Slowmode> {
        let now = self.now_millis();
        self.read(|inner| {
            inner
                .state
                .slowmode(channel, now, Instant::now(), SystemTime::now())
        })
    }

    /// Which threads the user may create in `parent`: public ones with Create Public Threads and
    /// Read Message History, private ones with Create Private Threads and only in text channels,
    /// both only with Send Messages in Threads, as the first message needs it. None outside text
    /// and announcement channels, and none while the user is timed out.
    pub fn thread_creation(&self, parent: ChannelId) -> ThreadCreation {
        let now = self.now_millis();
        self.read(|inner| inner.state.thread_creation(parent, now))
    }

    /// What the user may post in `forum`: `allowed` in a forum or media channel where they may
    /// send messages (not while timed out); `tags` the forum's tags they may apply, in its
    /// order, moderated ones only with Manage Threads; `requires_tag` when a post needs one. The
    /// cooldown between posts is [`Store::thread_slowmode`]'s.
    pub fn post_creation(&self, forum: ChannelId) -> PostCreation {
        let now = self.now_millis();
        self.read(|inner| inner.state.post_creation(forum, now))
    }

    /// Whether the user may start a thread from the message: a sent user message of the loaded
    /// window that has no thread yet, in a channel where they may create public threads.
    pub fn can_start_thread(&self, channel: ChannelId, message: MessageId) -> bool {
        let now = self.now_millis();
        self.read(|inner| inner.state.can_start_thread(channel, message, now))
    }

    /// What the user may do with the message, by the official client's rules: the message's
    /// type, flags and delivery, the user's permissions in its channel (a DM or group DM asks
    /// none, its system DM allows next to nothing), their timeout, and a thread's archived and
    /// locked state. Nothing for a message the store doesn't have, nor for a thread's starter row,
    /// which offers only the client's Jump to the message it shows. A message only the pins list
    /// has answers there. The list decides Pin and Unpin where this connection listed the
    /// message, or lacks it while complete; otherwise the message's copy does. Read again when
    /// the message, its channel, the user's permissions or the channel's pins (`PinsChanged`)
    /// change.
    pub fn message_actions(&self, channel: ChannelId, message: MessageId) -> MessageActions {
        let now = self.now_millis();
        self.read(|inner| inner.state.message_actions(channel, message, now))
    }

    /// The channel and ID of the message the row `row` of `channel` shows: the row's own, but
    /// for a viewed thread's starter row whose message is loaded, which shows that message of
    /// the parent channel. Requests for a row take these IDs; a starter row makes none. `None`
    /// for a row the store doesn't have.
    pub fn shown_message(
        &self,
        channel: ChannelId,
        row: MessageId,
    ) -> Option<(ChannelId, MessageId)> {
        self.read(|inner| inner.state.shown_message(channel, row))
    }

    /// The link Copy Message Link copies for the row `row` of `channel`:
    /// `https://discord.com/channels/{guild}/{channel}/{message}`, with `@me` outside a guild.
    pub fn message_link(&self, channel: ChannelId, row: MessageId) -> String {
        self.read(|inner| inner.state.message_link(channel, row))
    }

    /// [`Store::message_actions`] for a message the caller holds, which the store may have let
    /// go of: a reply's target, a row a jump trimmed away.
    pub fn message_actions_of(&self, message: &Message) -> MessageActions {
        let now = self.now_millis();
        self.read(|inner| inner.state.message_actions_of(message, now))
    }

    /// The parent's slowmode for creating threads, which Discord counts apart from sending: each
    /// thread the user creates starts it. `None` without slowmode, as [`Store::slowmode`].
    pub fn thread_slowmode(&self, parent: ChannelId) -> Option<Slowmode> {
        let now = self.now_millis();
        self.read(|inner| {
            inner
                .state
                .thread_slowmode(parent, now, Instant::now(), SystemTime::now())
        })
    }

    pub(crate) fn may_start_thread(&self, channel: ChannelId, message: MessageId) -> bool {
        let now = self.now_millis();
        self.read(|inner| inner.state.may_start_thread(channel, message, now))
    }

    pub(crate) fn start_thread_cooldown(&self, parent: ChannelId) {
        let now = self.now_millis();
        self.write("thread cooldown", |inner, _| {
            inner.state.start_thread_cooldown(parent, now);
        });
    }

    pub(crate) fn hold_thread_cooldown(&self, parent: ChannelId, wait: Duration) {
        let now = self.now_millis();
        self.write("thread cooldown", |inner, _| {
            inner.state.hold_thread_cooldown(parent, wait, now);
        });
    }

    pub(crate) fn keep_created_thread(&self, thread: model::Channel) -> Option<ChannelId> {
        self.write("thread", |inner, events| {
            inner.state.keep_created_thread(thread, events)
        })
    }

    pub(crate) fn keep_created_post(
        &self,
        post: model::Channel,
        first: Option<model::Message>,
    ) -> (Option<ChannelId>, Vec<Ack>) {
        self.write("post", |inner, events| {
            inner.state.keep_created_post(post, first, events)
        })
    }

    /// The loaded messages of a viewed channel; `None` if it isn't viewed.
    pub fn messages(&self, channel: ChannelId) -> Option<MessageWindow> {
        self.read(|inner| inner.state.messages(channel))
    }

    /// The message `thread` started from, once its window holds the thread's first message;
    /// `None` for a thread started without one, or before that message is loaded.
    pub fn starter_message(&self, thread: ChannelId) -> Option<StarterMessage> {
        self.read(|inner| inner.state.starter_message(thread))
    }

    /// A copy of the message the store has: a window's, a starter's, a post's first message, a
    /// pin or a recent mention.
    pub fn message(&self, channel: ChannelId, id: MessageId) -> Option<Arc<Message>> {
        self.read(|inner| inner.state.stored_message(channel, id))
    }

    /// The user's own edit of the message while Discord hasn't taken it: `Pending` while every
    /// copy shows the saved text and Discord hasn't confirmed it, `Failed` after a refusal (the
    /// message shows Discord's text again) until the next save,
    /// [`Account::dismiss_edit`](crate::Account::dismiss_edit) or the message's deletion. By the
    /// message's own IDs. A change comes as `MessageUpdated` for its row, and `PinsChanged`
    /// where the pins list has it.
    pub fn message_edit(&self, channel: ChannelId, message: MessageId) -> Option<MessageEdit> {
        self.read(|inner| inner.state.message_edit(channel, message))
    }

    /// Whether the user's delete of the message waits for Discord's answer: the row dims. By
    /// the message's own IDs. A change comes as `MessageUpdated` for its row and `PinsChanged`
    /// where the pins list has it, or `MessageDeleted`.
    pub fn deleting(&self, channel: ChannelId, message: MessageId) -> bool {
        self.read(|inner| inner.state.deleting(channel, message))
    }

    /// The message Up arrow in an empty composer edits: the newest loaded one (not pending or
    /// failed) whose [`MessageActions::edit`] is true, wherever the window is.
    pub fn newest_editable_message(&self, channel: ChannelId) -> Option<MessageId> {
        let now = self.now_millis();
        self.read(|inner| inner.state.newest_editable_message(channel, now))
    }

    /// The message's reactions, in Discord's order, new emoji at the end; empty when it has
    /// none or isn't loaded. Read again on `MessageReactionsChanged`, and with the message
    /// itself on `MessageUpdated`. A thread's starter row shows none; a forum post's ID in both
    /// places answers for its first message, and a message only the pins list has answers there
    /// too (read again on `PinsChanged`).
    pub fn reactions(&self, channel: ChannelId, message: MessageId) -> Arc<[Reaction]> {
        self.read(|inner| inner.state.reactions(channel, message))
    }

    /// [`Store::reactions`] of the messages among `messages` that have some, in the order
    /// given, as one read.
    pub fn reactions_of(
        &self,
        channel: ChannelId,
        messages: &[MessageId],
    ) -> Vec<(MessageId, Arc<[Reaction]>)> {
        self.read(|inner| inner.state.reactions_of(channel, messages))
    }

    /// Whether the channel has a pin newer than the one the user last acknowledged: the dot
    /// on the header's pins button. Never for a muted channel, a message-request or spam DM, a
    /// thread the user hasn't joined or that is archived, or a Server Guide resource channel.
    /// `PinsUnreadChanged` says when a pin, an acknowledgement, an archive or the channel's flags
    /// changed it; a mute or a join comes with `GuildSettingsChanged` or `ChannelUpdated`.
    pub fn pins_unread(&self, channel: ChannelId) -> bool {
        let now = Timestamp::from_unix_millis(self.now_millis());
        self.read(|inner| inner.state.pins_unread(channel, now))
    }

    /// The channel's pinned messages, the newest pin first, a page at a time from
    /// [`Account::load_pins`](crate::Account::load_pins); read it again on `PinsChanged`.
    pub fn pins(&self, channel: ChannelId) -> PinsPage {
        self.read(|inner| inner.state.pins(channel))
    }

    /// The user's recent mentions, the newest first, as the inbox lists them: pages from
    /// [`Account::load_mentions`](crate::Account::load_mentions), and live mentions under the
    /// list's filter once one was asked for. Read it again on `MentionsChanged`. A message's
    /// reactions are read by its own IDs; where [`Store::age_gate`] asks, only its text shows.
    pub fn mentions(&self) -> MentionsPage {
        self.read(|inner| inner.state.mentions())
    }

    /// The message a reply answers, by the IDs [`Message::replied_to`] gives (the target's
    /// channel and its ID): as Discord sent it along with a reply, or as a load brought it,
    /// kept current by its edits and its deletion. `ReplyTargetChanged` says to read it again.
    /// `NotLoaded` also for a message no loaded reply names.
    pub fn reply_target(&self, channel: ChannelId, target: MessageId) -> ReplyTarget {
        self.read(|inner| inner.state.reply_target(channel, target))
    }

    /// [`Store::reply_target`] for each of `targets`, in the order given, as one read.
    pub fn reply_targets(&self, channel: ChannelId, targets: &[MessageId]) -> Vec<ReplyTarget> {
        self.read(|inner| inner.state.reply_targets(channel, targets))
    }

    /// Whether `reply` mentions the author of the message it answers (it pinged them, or names
    /// them in its text): the "@" before the name in its preview. False while the target isn't
    /// loaded, so read again on its `ReplyTargetChanged`.
    pub fn reply_mentions_author(&self, reply: &Message) -> bool {
        self.read(|inner| inner.state.reply_mentions_author(reply))
    }

    /// A thread's newest message, which its box shows: from THREAD_LIST_SYNC, live messages and
    /// the thread's newest page, kept for the session only; `None` while none is known. A change comes as `MessageUpdated`
    /// for the rows showing the box.
    pub fn latest_message(&self, thread: ChannelId) -> Option<Arc<Message>> {
        self.read(|inner| inner.state.latest_message(thread))
    }

    #[cfg(test)]
    pub(crate) fn ready_thread(&self) -> Option<std::thread::ThreadId> {
        self.shared
            .ready_thread
            .lock()
            .ok()
            .and_then(|thread| *thread)
    }

    #[cfg(test)]
    pub(crate) fn journaling(&self) -> bool {
        self.read(|inner| inner.state.journaling())
    }

    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        self.read(|inner| inner.subscribers.len())
    }

    #[cfg(test)]
    pub(crate) fn park_next_conversion(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (parked, on_parked) = std::sync::mpsc::channel();
        let (release, on_release) = std::sync::mpsc::channel();
        if let Ok(mut park) = self.shared.park.lock() {
            *park = Some((parked, on_release));
        }
        (on_parked, release)
    }

    // Between READY's build and its diff.
    #[cfg(test)]
    pub(crate) fn park_next_diff(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (parked, on_parked) = std::sync::mpsc::channel();
        let (release, on_release) = std::sync::mpsc::channel();
        if let Ok(mut park) = self.shared.diff_park.lock() {
            *park = Some((parked, on_release));
        }
        (on_parked, release)
    }

    #[cfg(test)]
    pub(crate) fn delay_next_write(&self, delay: std::time::Duration) {
        if let Ok(mut slow) = self.shared.slow_write.lock() {
            *slow = Some(delay);
        }
    }

    #[cfg(test)]
    pub(crate) fn record_holds(&self) {
        if let Ok(mut holds) = self.shared.holds.lock() {
            *holds = Some(Vec::new());
        }
    }

    #[cfg(test)]
    pub(crate) fn take_holds(&self) -> Vec<(&'static str, std::time::Duration)> {
        self.shared
            .holds
            .lock()
            .ok()
            .and_then(|mut holds| holds.as_mut().map(std::mem::take))
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn long_holds(&self) -> Vec<(&'static str, std::time::Duration)> {
        self.shared
            .long_holds
            .lock()
            .map(|holds| holds.clone())
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn slow_down(&self) {
        let delay = self
            .shared
            .slow_write
            .lock()
            .ok()
            .and_then(|mut slow| slow.take());
        if let Some(delay) = delay {
            std::thread::sleep(delay);
        }
    }

    #[cfg(test)]
    fn park(&self) {
        Self::park_in(&self.shared.park);
    }

    #[cfg(test)]
    fn park_in(slot: &std::sync::Mutex<Option<Park>>) {
        let park = slot.lock().ok().and_then(|mut park| park.take());
        if let Some((parked, release)) = park {
            let _ = parked.send(());
            let _ = release.recv();
        }
    }
}

#[cfg(test)]
mod tests;
