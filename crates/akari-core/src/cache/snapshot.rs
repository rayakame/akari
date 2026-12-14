use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Cache, CacheError, Writer};
use crate::model::ChannelId;
use crate::state::apply::Entities;
use crate::state::{
    CachedWindow, ChannelSettings, GuildSettings, Message, ReadStates, Store, UserSettings,
};

pub(crate) const MESSAGES_PER_CHANNEL: usize = 50;
pub(crate) const CHANNELS_WITH_MESSAGES: usize = 50;
// Free pages past this are given back to the file system after a flush.
const FREE_PAGES: i64 = 256;

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) entities: Entities,
    pub(crate) windows: HashMap<ChannelId, CachedWindow>,
    // How long take() held its caller, which is the main thread for close's.
    pub(crate) took: Duration,
    // Close's is logged even when it writes nothing, for `took`.
    pub(crate) last: bool,
}

impl Snapshot {
    // None before a session or a restore: writing that would delete the file's state.
    pub(crate) fn take(store: &Store) -> Option<Self> {
        let started = Instant::now();
        let (entities, windows) = store.cache_parts(MESSAGES_PER_CHANNEL);
        entities.current_user.as_ref()?;
        Some(Self {
            entities,
            windows: windows.into_iter().collect(),
            took: started.elapsed(),
            last: false,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Flushed {
    pub(crate) guilds: usize,
    pub(crate) channels: usize,
    pub(crate) windows: usize,
    pub(crate) messages: usize,
    // The current user, DM recipients, memberships, unavailable guilds, settings and read
    // states.
    pub(crate) other: usize,
    pub(crate) deleted: usize,
}

impl Flushed {
    pub(crate) fn rows(&self) -> usize {
        self.guilds + self.channels + self.windows + self.messages + self.other
    }
}

// What the file holds as far as this session knows; a flush writes only the difference.
#[derive(Default)]
pub(crate) struct Written {
    pub(crate) entities: Entities,
    windows: HashMap<ChannelId, CachedWindow>,
    // Until a checkpoint succeeds, rows the last writes replaced can still be in the files.
    checkpoint_due: bool,
}

impl Written {
    pub(crate) fn read(entities: Entities) -> Self {
        Self {
            entities,
            windows: HashMap::new(),
            checkpoint_due: false,
        }
    }
}

fn same<T: PartialEq>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

fn same_window(a: &CachedWindow, b: &CachedWindow) -> bool {
    a.viewed_at == b.viewed_at
        && a.targets == b.targets
        && a.messages.len() == b.messages.len()
        && a.messages.iter().zip(&b.messages).all(|(a, b)| same(a, b))
}

fn diff<'w, K: Copy + Eq + Hash, T: PartialEq>(
    old: &HashMap<K, Arc<T>>,
    new: &HashMap<K, Arc<T>>,
    writer: &mut Writer<'w>,
    put: fn(&mut Writer<'w>, &T) -> rusqlite::Result<()>,
    delete: fn(&mut Writer<'w>, K) -> rusqlite::Result<()>,
) -> rusqlite::Result<(usize, usize)> {
    let mut counts = (0, 0);
    for (key, value) in new {
        if !old.get(key).is_some_and(|known| same(known, value)) {
            put(writer, value)?;
            counts.0 += 1;
        }
    }
    for key in old.keys().filter(|key| !new.contains_key(key)) {
        delete(writer, *key)?;
        counts.1 += 1;
    }
    Ok(counts)
}

fn same_channel_settings(a: &ChannelSettings, b: &ChannelSettings) -> bool {
    a.muted == b.muted
        && a.mute_ends == b.mute_ends
        && a.level == b.level
        && a.unreads == b.unreads
        && a.opted_in == b.opted_in
}

// Excludes `new_forum_threads`, which isn't cached (docs/protocol/cache.md).
fn same_guild_settings(a: &Arc<GuildSettings>, b: &Arc<GuildSettings>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.muted == b.muted
            && a.mute_ends == b.mute_ends
            && a.level == b.level
            && a.unreads == b.unreads
            && a.suppress_everyone == b.suppress_everyone
            && a.suppress_roles == b.suppress_roles
            && a.hide_muted_channels == b.hide_muted_channels
            && a.opt_in == b.opt_in
            && (Arc::ptr_eq(&a.channels, &b.channels)
                || (a.channels.len() == b.channels.len()
                    && a.channels.iter().all(|(id, channel)| {
                        b.channels
                            .get(id)
                            .is_some_and(|other| same_channel_settings(channel, other))
                    }))))
}

fn settings_changes(
    old: &UserSettings,
    new: &UserSettings,
    writer: &mut Writer<'_>,
) -> rusqlite::Result<(usize, usize)> {
    let mut counts = (0, 0);
    for (guild, settings) in &new.guilds {
        if !old
            .guilds
            .get(guild)
            .is_some_and(|known| same_guild_settings(known, settings))
        {
            writer.put_guild_settings(*guild, settings)?;
            counts.0 += 1;
        }
    }
    for guild in old
        .guilds
        .keys()
        .filter(|guild| !new.guilds.contains_key(guild))
    {
        writer.delete_guild_settings(*guild)?;
        counts.1 += 1;
    }
    let same_folders = match (&old.folders, &new.folders) {
        (Some(old), Some(new)) => Arc::ptr_eq(old, new) || old == new,
        (old, new) => old.is_none() && new.is_none(),
    };
    if !same_folders {
        writer.put_folders(new.folders.as_deref())?;
        if new.folders.is_some() {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
    }
    if old.notification_flags != new.notification_flags {
        writer.put_notification_flags(new.notification_flags)?;
        counts.0 += 1;
    }
    if old.display != new.display {
        writer.put_display_settings(&new.display)?;
        counts.0 += 1;
    }
    if old.skin_tone != new.skin_tone {
        writer.put_skin_tone(new.skin_tone)?;
        counts.0 += 1;
    }
    if old.age_agreements != new.age_agreements {
        writer.put_age_agreements(&new.age_agreements)?;
        counts.0 += 1;
    }
    if old.reaction_uses != new.reaction_uses {
        writer.put_reaction_uses(&new.reaction_uses)?;
        counts.0 += 1;
    }
    Ok(counts)
}

fn read_state_changes(
    old: &ReadStates,
    new: &ReadStates,
    writer: &mut Writer<'_>,
) -> rusqlite::Result<(usize, usize)> {
    let mut counts = (0, 0);
    let (old, new) = (old.channels(), new.channels());
    for (channel, state) in new {
        if old.get(channel) != Some(state) {
            writer.put_read_state(*channel, state)?;
            counts.0 += 1;
        }
    }
    for channel in old.keys().filter(|channel| !new.contains_key(channel)) {
        writer.delete_read_state(*channel)?;
        counts.1 += 1;
    }
    Ok(counts)
}

fn pin_ack_changes(
    old: &ReadStates,
    new: &ReadStates,
    writer: &mut Writer<'_>,
) -> rusqlite::Result<(usize, usize)> {
    let mut counts = (0, 0);
    let (old, new) = (old.pin_acks(), new.pin_acks());
    for (channel, acked) in new {
        if old.get(channel) != Some(acked) {
            writer.put_pin_ack(*channel, *acked)?;
            counts.0 += 1;
        }
    }
    for channel in old.keys().filter(|channel| !new.contains_key(channel)) {
        writer.delete_pin_ack(*channel)?;
        counts.1 += 1;
    }
    Ok(counts)
}

// `written` follows only once the transaction committed, so a failed write is retried in full.
pub(crate) fn flush(
    cache: &mut Cache,
    written: &mut Written,
    next: Snapshot,
) -> Result<Flushed, CacheError> {
    let old = &written.entities;
    let new = &next.entities;
    let (flushed, evicted) = cache.write(|writer| {
        let mut flushed = Flushed::default();
        if let Some(current) = &new.current_user
            && !old
                .current_user
                .as_ref()
                .is_some_and(|known| same(known, current))
        {
            writer.put_current_user(current)?;
            flushed.other += 1;
        }
        let (put, deleted) = diff(
            &old.users,
            &new.users,
            writer,
            Writer::put_user,
            Writer::delete_user,
        )?;
        flushed.other += put;
        flushed.deleted += deleted;
        let (put, deleted) = diff(
            &old.guilds,
            &new.guilds,
            writer,
            Writer::put_guild,
            Writer::delete_guild,
        )?;
        flushed.guilds += put;
        flushed.deleted += deleted;
        let (put, deleted) = diff(
            &old.members,
            &new.members,
            writer,
            Writer::put_member,
            Writer::delete_member,
        )?;
        flushed.other += put;
        flushed.deleted += deleted;
        let (put, deleted) = diff(
            &old.channels,
            &new.channels,
            writer,
            Writer::put_channel,
            Writer::delete_channel,
        )?;
        flushed.channels += put;
        flushed.deleted += deleted;
        for id in new.unavailable.difference(&old.unavailable) {
            writer.put_unavailable(*id)?;
            flushed.other += 1;
        }
        for id in old.unavailable.difference(&new.unavailable) {
            writer.delete_unavailable(*id)?;
            flushed.deleted += 1;
        }
        let (put, deleted) = settings_changes(&old.settings, &new.settings, writer)?;
        flushed.other += put;
        flushed.deleted += deleted;
        let (put, deleted) = read_state_changes(&old.read_states, &new.read_states, writer)?;
        flushed.other += put;
        flushed.deleted += deleted;
        let (put, deleted) = pin_ack_changes(&old.read_states, &new.read_states, writer)?;
        flushed.other += put;
        flushed.deleted += deleted;
        for (channel, window) in &next.windows {
            if written
                .windows
                .get(channel)
                .is_some_and(|known| same_window(known, window))
            {
                continue;
            }
            let skip = window.messages.len().saturating_sub(MESSAGES_PER_CHANNEL);
            let messages: &[Arc<Message>] = &window.messages[skip..];
            writer.put_window(*channel, window.viewed_at, messages, &window.targets)?;
            flushed.windows += 1;
            flushed.messages += messages.len();
        }
        let (evicted, deleted) = writer.evict(CHANNELS_WITH_MESSAGES)?;
        flushed.deleted += deleted;
        Ok((flushed, evicted))
    })?;
    let Snapshot {
        entities, windows, ..
    } = next;
    written.entities = entities;
    written.windows.extend(windows);
    written
        .windows
        .retain(|channel, _| !evicted.contains(channel));
    written.checkpoint_due |= flushed.rows() > 0 || flushed.deleted > 0;
    if written.checkpoint_due {
        cache.release_free_pages(FREE_PAGES)?;
        // The app quits without closing the file, and the WAL would keep replaced and deleted
        // rows that secure_delete has already cleared from the database.
        cache.checkpoint()?;
        written.checkpoint_due = false;
    }
    Ok(flushed)
}
