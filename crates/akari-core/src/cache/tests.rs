use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::snapshot::Flushed;
use super::*;
use crate::gateway::DispatchEvent;
use crate::model::{
    ChannelType, MessageReferenceType, MessageType, OverwriteType, Permissions, PremiumType,
    Snowflake, StickerFormatType, Timestamp,
};
use crate::state::apply::Entities;
use crate::state::{
    Attachment, Call, Channel, ChannelSettings, CurrentUser, Delivery, Discriminator,
    DisplaySettings, Embed, EmbedAuthor, EmbedField, EmbedFooter, EmbedMedia, EmbedProvider,
    ExplicitContentSettings, FolderEntry, ForumLayout, ForumSettings, ForumSort, ForumTag, Guild,
    GuildEmoji, GuildSettings, ImageHash, Member, Message, MessageReference, NotificationLevel,
    PermissionOverwrite, Reaction, ReactionEmoji, Redaction, ReplyPreview, ReplyTarget, Role,
    RoleSubscription, SpoilerSetting, Sticker, StickerAnimation, SystemData, TagEmoji, TagMatching,
    ThreadInfo, ThreadMembership, Unreads, User, UserSettings,
};
use crate::state::{CachedWindow, DEFAULT_LIMITS, ReadState, Store, StoreEvent};
use crate::state::{ReactionUse, ReactionUses};

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "akari-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    // Takes over a directory another handle was forgotten for.
    pub(crate) fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn file(&self, user: u64) -> PathBuf {
        file(&self.0, UserId::new(user))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ME: u64 = 1;

pub(crate) fn time(unix_nanos: i64) -> Timestamp {
    Timestamp::from_unix_nanos(unix_nanos)
}

pub(crate) fn user(id: u64, name: &str) -> User {
    User {
        id: Snowflake::new(id),
        username: name.to_lowercase().into(),
        global_name: Some(name.into()),
        discriminator: Discriminator::Migrated,
        avatar: Some(ImageHash::parse("a_0123456789abcdef0123456789abcdef")),
        bot: false,
        system: false,
        public_flags: 64,
    }
}

pub(crate) fn current_user() -> CurrentUser {
    CurrentUser {
        user: user(ME, "Me"),
        premium_type: PremiumType::Tier2,
        mfa_enabled: true,
        verified: true,
        nsfw_allowed: Some(false),
    }
}

pub(crate) fn guild(id: u64, name: &str) -> Guild {
    Guild {
        id: Snowflake::new(id),
        name: name.into(),
        icon: Some(ImageHash::parse("0123456789abcdef0123456789abcdef")),
        banner: None,
        owner_id: Some(Snowflake::new(7)),
        roles: vec![
            Role {
                id: Snowflake::new(id),
                name: "@everyone".into(),
                position: 0,
                permissions: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                color: 0,
                hoist: false,
            },
            Role {
                id: Snowflake::new(id + 1),
                name: "Mods".into(),
                position: 3,
                permissions: Permissions::ADMINISTRATOR,
                color: 0x00ff_8800,
                hoist: true,
            },
        ]
        .into(),
        member_count: Some(1234),
        large: true,
        default_message_notifications: crate::state::NotificationLevel::OnlyMentions,
        community: id == 100,
        emojis: if id == 100 {
            [
                GuildEmoji {
                    id: Snowflake::new(7001),
                    name: "wave".into(),
                    animated: false,
                    available: true,
                    managed: false,
                    roles: Box::new([]),
                },
                GuildEmoji {
                    id: Snowflake::new(7002),
                    name: "dance".into(),
                    animated: true,
                    available: false,
                    managed: true,
                    roles: [Snowflake::new(id + 1)].into(),
                },
            ]
            .into()
        } else {
            Arc::new([])
        },
        age_restricted: id == 100,
    }
}

pub(crate) fn member(guild: u64) -> Member {
    Member {
        guild_id: Snowflake::new(guild),
        nick: Some("nick".into()),
        avatar: None,
        roles: vec![Snowflake::new(guild + 1)].into(),
        joined_at: Some(time(1_600_000_000_123_456_000)),
        communication_disabled_until: None,
        flags: 2,
        pending: false,
    }
}

pub(crate) fn channel(id: u64, guild: Option<u64>, name: &str) -> Channel {
    Channel {
        id: Snowflake::new(id),
        kind: if guild.is_some() {
            ChannelType::GuildText
        } else {
            ChannelType::Dm
        },
        guild_id: guild.map(Snowflake::new),
        parent_id: guild.map(|_| Snowflake::new(900)),
        name: guild.map(|_| name.into()),
        position: 4,
        topic: Some("a topic".into()),
        nsfw: false,
        rate_limit_per_user: 30,
        default_auto_archive_duration: Some(10080),
        last_message_id: Some(Snowflake::new(id * 1000)),
        last_pin_timestamp: Some(time(1_700_000_300_000_123_000)),
        permission_overwrites: vec![PermissionOverwrite {
            id: Snowflake::new(guild.unwrap_or(0) + 1),
            kind: OverwriteType::Role,
            allow: Permissions::SEND_MESSAGES,
            deny: Permissions::MENTION_EVERYONE,
        }]
        .into(),
        recipients: if guild.is_none() {
            vec![Snowflake::new(20)].into()
        } else {
            Box::new([])
        },
        icon: None,
        owner_id: None,
        thread: None,
        forum: None,
        flags: 0,
        message_request: guild.is_none(),
        spam: false,
    }
}

pub(crate) fn thread(id: u64, guild: u64, parent: u64) -> Channel {
    Channel {
        kind: ChannelType::PublicThread,
        parent_id: Some(Snowflake::new(parent)),
        owner_id: Some(Snowflake::new(ME)),
        thread: Some(Box::new(ThreadInfo {
            member: Some(ThreadMembership::default()),
            archived: false,
            locked: true,
            auto_archive_duration: 1440,
            archive_timestamp: time(1_700_000_000_000_000_000),
            create_timestamp: Some(time(1_690_000_000_000_001_000)),
            message_count: Some(12),
            member_count: Some(3),
            member_ids_preview: Box::default(),
            applied_tags: Box::default(),
            total_message_sent: None,
        })),
        ..channel(id, Some(guild), "a thread")
    }
}

// Every forum setting set, none at its default.
pub(crate) fn forum(id: u64, guild: u64) -> Channel {
    Channel {
        kind: ChannelType::GuildForum,
        forum: Some(Box::new(ForumSettings {
            tags: [
                ForumTag {
                    id: Snowflake::new(500),
                    name: "Bug".into(),
                    moderated: true,
                    emoji: Some(TagEmoji::Custom(Snowflake::new(600))),
                },
                ForumTag {
                    id: Snowflake::new(501),
                    name: "Idea".into(),
                    moderated: false,
                    emoji: Some(TagEmoji::Unicode("💡".into())),
                },
                ForumTag {
                    id: Snowflake::new(502),
                    name: "Plain".into(),
                    moderated: false,
                    emoji: None,
                },
            ]
            .into(),
            default_reaction: Some(TagEmoji::Unicode("👍".into())),
            sort: ForumSort::CreationDate,
            layout: ForumLayout::Gallery,
            tag_matching: TagMatching::All,
            post_slowmode: 30,
            template: Some("Steps:".into()),
        })),
        ..channel(id, Some(guild), "a forum")
    }
}

pub(crate) fn post(id: u64, guild: u64, forum: u64) -> Channel {
    let mut post = thread(id, guild, forum);
    if let Some(info) = post.thread.as_deref_mut() {
        info.applied_tags = [Snowflake::new(500), Snowflake::new(502)].into();
        info.total_message_sent = Some(14);
    }
    post
}

pub(crate) fn entities() -> Entities {
    Entities {
        current_user: Some(Arc::new(current_user())),
        users: [(Snowflake::new(20), Arc::new(user(20, "Mira")))].into(),
        guilds: [guild(100, "One"), guild(200, "Two")]
            .map(|guild| (guild.id, Arc::new(guild)))
            .into(),
        unavailable: [Snowflake::new(300)].into(),
        members: [(Snowflake::new(100), Arc::new(member(100)))].into(),
        channels: [
            channel(10, Some(100), "general"),
            channel(11, Some(200), "random"),
            thread(12, 100, 10),
            channel(13, None, ""),
            forum(15, 100),
            post(16, 100, 15),
        ]
        .map(|channel| (channel.id, Arc::new(channel)))
        .into(),
        settings: Default::default(),
        read_states: Default::default(),
        memberless: Default::default(),
        kept_threads: Default::default(),
        scan_version: None,
    }
}

pub(crate) fn message(channel: u64, id: u64, content: &str) -> Message {
    Message {
        id: Snowflake::new(id),
        channel_id: Snowflake::new(channel),
        kind: MessageType::Default,
        author: Arc::new(user(20, "Mira")),
        webhook_id: None,
        content: content.into(),
        timestamp: time(
            1_700_000_000_000_000_000 + i64::try_from(id % 1_000_000).unwrap() * 1_000_000,
        ),
        edited_timestamp: None,
        flags: 0,
        pinned: false,
        tts: false,
        mention_everyone: false,
        mentions: Box::new([]),
        mention_roles: Box::new([]),
        attachments: Box::new([]),
        embeds: Box::new([]),
        stickers: Box::new([]),
        reactions: None,
        reference: None,
        delivery: Delivery::Sent,
        system: None,
    }
}

// No two neighbouring fields alike, so a row that swaps or drops one reads back differently.
fn preview() -> Arc<ReplyPreview> {
    Arc::new(ReplyPreview {
        kind: MessageType::ChatInputCommand,
        author: Arc::new(user(21, "Noa")),
        webhook: true,
        content: "the original".into(),
        edited: true,
        flags: Message::IS_VOICE_MESSAGE,
        has_attachments: true,
        has_embeds: false,
        has_sticker: true,
        forwarded: true,
    })
}

fn full_message() -> Message {
    Message {
        kind: MessageType::Reply,
        webhook_id: Some(Snowflake::new(55)),
        edited_timestamp: Some(time(1_700_000_100_000_123_000)),
        flags: 4,
        pinned: true,
        tts: true,
        mention_everyone: true,
        mentions: vec![Arc::new(user(21, "Noa"))].into(),
        mention_roles: vec![Snowflake::new(101)].into(),
        attachments: vec![Attachment {
            id: Snowflake::new(77),
            filename: "photo.png".into(),
            title: Some("photo".into()),
            description: Some("alt text".into()),
            content_type: Some("image/png".into()),
            size: 2_000_000,
            url: "https://cdn.example/photo.png".into(),
            proxy_url: "https://media.example/photo.png".into(),
            width: Some(640),
            height: Some(480),
            flags: 8,
            placeholder: Some("3PcNNYSFeXh/d3eld0iHZoZgVwh2".into()),
            content_scan_version: Some(2),
        }]
        .into(),
        embeds: vec![Embed {
            kind: Some("rich".into()),
            title: Some("Title".into()),
            description: Some("Description".into()),
            url: Some("https://example.com".into()),
            timestamp: Some(time(1_699_000_000_000_000_000)),
            color: Some(0x0011_2233),
            author: Some(EmbedAuthor {
                name: "Author".into(),
                url: Some("https://example.com/a".into()),
                proxy_icon_url: None,
            }),
            provider: Some(EmbedProvider {
                name: Some("Provider".into()),
                url: None,
            }),
            footer: Some(EmbedFooter {
                text: "Footer".into(),
                proxy_icon_url: Some("https://media.example/f.png".into()),
            }),
            image: Some(EmbedMedia {
                url: "https://example.com/i.png".into(),
                proxy_url: Some("https://media.example/i.png".into()),
                width: Some(10),
                height: Some(20),
                flags: 32,
                placeholder: Some("3PcNNYSFeXh/d3eld0iHZoZgVwh2".into()),
            }),
            thumbnail: None,
            video: None,
            fields: vec![
                EmbedField {
                    name: "One".into(),
                    value: "1".into(),
                    inline: true,
                },
                EmbedField {
                    name: "Two".into(),
                    value: "2".into(),
                    inline: false,
                },
            ]
            .into(),
            flags: 16,
            content_scan_version: Some(4),
        }]
        .into(),
        stickers: vec![Sticker {
            id: Snowflake::new(88),
            name: "wave".into(),
            format: StickerFormatType::Apng,
        }]
        .into(),
        reactions: Some(
            vec![
                Reaction {
                    emoji: ReactionEmoji {
                        id: None,
                        name: Some("👍".into()),
                        animated: false,
                    },
                    normal: 3,
                    burst: 1,
                    me: true,
                    me_burst: false,
                },
                Reaction {
                    emoji: ReactionEmoji {
                        id: Some(Snowflake::new(700)),
                        name: None,
                        animated: true,
                    },
                    normal: 0,
                    burst: 2,
                    me: false,
                    me_burst: true,
                },
            ]
            .into(),
        ),
        reference: Some(Box::new(MessageReference {
            kind: MessageReferenceType::Default,
            message_id: Some(Snowflake::new(499)),
            channel_id: Some(Snowflake::new(10)),
            guild_id: Some(Snowflake::new(100)),
        })),
        system: Some(Box::new(SystemData {
            call: Some(Call {
                participants: vec![Snowflake::new(20), Snowflake::new(21)].into(),
                ended_timestamp: Some(time(1_700_000_200_000_000_000)),
            }),
            role_subscription: Some(RoleSubscription {
                tier_name: "Gold".into(),
                total_months_subscribed: 3,
                is_renewal: true,
            }),
            purchased_product: Some("Badge".into()),
            actor: Some(Arc::new(user(22, "Ray"))),
            application_name: Some("Akari Bot".into()),
        })),
        ..message(10, 500, "hello there")
    }
}

fn open(dir: &TempDir) -> Cache {
    Cache::open(&dir.file(ME), UserId::new(ME)).unwrap()
}

fn write_entities(cache: &mut Cache, entities: &Entities) {
    cache
        .write(|writer| {
            if let Some(current) = &entities.current_user {
                writer.put_current_user(current)?;
            }
            for user in entities.users.values() {
                writer.put_user(user)?;
            }
            for guild in entities.guilds.values() {
                writer.put_guild(guild)?;
            }
            for id in &entities.unavailable {
                writer.put_unavailable(*id)?;
            }
            for member in entities.members.values() {
                writer.put_member(member)?;
            }
            for channel in entities.channels.values() {
                writer.put_channel(channel)?;
            }
            for (guild, settings) in &entities.settings.guilds {
                writer.put_guild_settings(*guild, settings)?;
            }
            for (channel, acked) in entities.read_states.pin_acks() {
                writer.put_pin_ack(*channel, *acked)?;
            }
            writer.put_folders(entities.settings.folders.as_deref())?;
            writer.put_notification_flags(entities.settings.notification_flags)?;
            writer.put_display_settings(&entities.settings.display)?;
            writer.put_skin_tone(entities.settings.skin_tone)?;
            writer.put_age_agreements(&entities.settings.age_agreements)?;
            writer.put_reaction_uses(&entities.settings.reaction_uses)?;
            Ok(())
        })
        .unwrap();
}

// Folders, guild settings with overrides and a timed mute, the DM settings and the flags.
pub(crate) fn with_settings(mut entities: Entities) -> Entities {
    let channels = [
        (
            Snowflake::new(10),
            ChannelSettings {
                muted: true,
                mute_ends: Some(time(1_790_856_000_000_000_000)),
                level: Some(NotificationLevel::Nothing),
                unreads: Some(Unreads::OnlyMentions),
                opted_in: true,
                new_forum_threads: None,
            },
        ),
        (Snowflake::new(11), ChannelSettings::default()),
    ];
    let dm = ChannelSettings {
        muted: true,
        ..ChannelSettings::default()
    };
    entities.settings = UserSettings {
        display: DisplaySettings {
            gif_auto_play: false,
            render_reactions: false,
            animate_stickers: StickerAnimation::OnInteraction,
            render_spoilers: SpoilerSetting::Always,
            explicit_content: ExplicitContentSettings {
                guilds: Redaction::Show,
                friend_dm: Redaction::Blur,
                non_friend_dm: Redaction::Block,
            },
            ..DisplaySettings::default()
        },
        folders: Some(Arc::from(vec![
            FolderEntry {
                id: Some(7),
                name: Some("Games".into()),
                color: Some(0x5865f2),
                guilds: [Snowflake::new(200), Snowflake::new(100)].into(),
            },
            FolderEntry {
                id: None,
                name: None,
                color: None,
                guilds: [Snowflake::new(300)].into(),
            },
        ])),
        guilds: [
            (
                Some(Snowflake::new(100)),
                Arc::new(GuildSettings {
                    muted: true,
                    mute_ends: Some(time(1_790_859_600_000_000_000)),
                    level: Some(NotificationLevel::OnlyMentions),
                    unreads: Some(Unreads::AllMessages),
                    suppress_everyone: true,
                    suppress_roles: true,
                    hide_muted_channels: true,
                    opt_in: true,
                    channels: Arc::new(channels.into()),
                }),
            ),
            (
                None,
                Arc::new(GuildSettings {
                    channels: Arc::new([(Snowflake::new(13), dm)].into()),
                    ..GuildSettings::default()
                }),
            ),
        ]
        .into(),
        notification_flags: 16,
        unreadable: false,
        skin_tone: SkinTone::MediumDark,
        text_and_images: None,
        status: Default::default(),
        quiet: Default::default(),
        age_agreements: Arc::new([Snowflake::new(100), Snowflake::new(200)].into()),
        reaction_uses: Arc::new(ReactionUses::from_uses(vec![
            ReactionUse {
                emoji: ReactionEmoji::unicode("👍"),
                count: 7,
                last_used: 1_790_000_000_000,
            },
            ReactionUse {
                emoji: ReactionEmoji::custom(Snowflake::new(7002), Some("dance"), true),
                count: 1,
                last_used: 1_790_000_100_000,
            },
            ReactionUse {
                emoji: ReactionEmoji::custom(Snowflake::new(7003), None, false),
                count: 2,
                last_used: 1_780_000_000_000,
            },
        ])),
    };
    entities
}

fn raw(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}

#[test]
fn every_state_type_round_trips_through_its_row() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let entities = entities();
    let sent = full_message();
    let targets = [(sent.replied_to().unwrap(), ReplyTarget::Loaded(preview()))].into();

    write_entities(&mut cache, &entities);
    cache
        .write(|writer| {
            writer.put_window(Snowflake::new(10), 42, &[Arc::new(sent.clone())], &targets)
        })
        .unwrap();
    drop(cache);
    let cache = open(&dir);

    let read = cache.read_entities().unwrap();
    assert_eq!(read.skipped, 0);
    assert!(read.value == entities);
    let window = cache.read_window(Snowflake::new(10)).unwrap();
    assert_eq!(window.skipped, 0);
    assert_eq!(window.value.messages, vec![Arc::new(sent)]);
    assert_eq!(window.value.targets, targets);
}

#[test]
fn a_threads_membership_round_trips() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let mut muted = thread(12, 100, 10);
    if let Some(info) = muted.thread.as_deref_mut() {
        info.member = Some(ThreadMembership {
            muted: true,
            mute_ends: Some(time(1_700_000_000_123_456_000)),
            level: Some(NotificationLevel::OnlyMentions),
            joined_at: Some(time(1_699_000_000_654_321_000)),
        });
    }
    let mut unjoined = thread(14, 100, 10);
    if let Some(info) = unjoined.thread.as_deref_mut() {
        info.member = None;
    }
    cache
        .write(|writer| {
            writer.put_channel(&muted)?;
            writer.put_channel(&unjoined)
        })
        .unwrap();
    drop(cache);

    let read = open(&dir).read_entities().unwrap();

    assert_eq!(read.skipped, 0);
    assert_eq!(*read.value.channels[&Snowflake::new(12)], muted);
    assert_eq!(*read.value.channels[&Snowflake::new(14)], unjoined);
}

#[test]
fn a_window_reads_oldest_first_and_shares_its_authors() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let messages: Vec<_> = [503, 501, 502]
        .map(|id| Arc::new(message(10, id, "text")))
        .into();

    cache
        .write(|writer| writer.put_window(Snowflake::new(10), 42, &messages, &Default::default()))
        .unwrap();

    let read = cache
        .read_window(Snowflake::new(10))
        .unwrap()
        .value
        .messages;
    let ids: Vec<u64> = read.iter().map(|message| message.id.get()).collect();
    assert_eq!(ids, [501, 502, 503]);
    assert!(Arc::ptr_eq(&read[0].author, &read[2].author));
    assert!(
        cache
            .read_window(Snowflake::new(11))
            .unwrap()
            .value
            .messages
            .is_empty()
    );
}

#[test]
fn the_file_uses_wal_incremental_vacuum_and_secure_delete() {
    let dir = TempDir::new();
    let cache = open(&dir);

    let pragma = |name: &str| -> String {
        cache
            .conn
            .query_row(&format!("PRAGMA {name}"), [], |row| {
                row.get::<_, rusqlite::types::Value>(0)
            })
            .map(|value| match value {
                rusqlite::types::Value::Integer(n) => n.to_string(),
                rusqlite::types::Value::Text(text) => text,
                other => format!("{other:?}"),
            })
            .unwrap()
    };
    assert_eq!(pragma("journal_mode"), "wal");
    assert_eq!(pragma("auto_vacuum"), "2");
    assert_eq!(pragma("secure_delete"), "1");
    assert_eq!(pragma("user_version"), schema::CURRENT.to_string());
}

#[test]
fn a_corrupt_file_is_discarded_and_rebuilt() {
    let dir = TempDir::new();
    let path = dir.file(ME);
    fs::write(&path, b"garbage!".repeat(512)).unwrap();

    let opened = Cache::open_or_rebuild(&path, UserId::new(ME)).unwrap();

    assert_eq!(opened.discarded, Some(Discarded::Corrupt));
    let read = opened.cache.read_entities().unwrap().value;
    assert!(read == Entities::default());
    drop(opened);
    let bytes = fs::read(&path).unwrap();
    assert!(!bytes.windows(8).any(|window| window == b"garbage!"));
}

#[test]
fn settings_survive_a_restart() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let entities = with_settings(entities());

    write_entities(&mut cache, &entities);
    drop(cache);
    let read = open(&dir).read_entities().unwrap();

    assert_eq!(read.skipped, 0);
    assert_eq!(read.value.settings, entities.settings);
}

// Discord's tone is kept; the bytes a write keeps are this session's only.
#[test]
fn the_skin_tone_survives_a_restart_without_its_settings_bytes() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let mut entities = with_settings(entities());
    entities.settings.text_and_images = Some(Arc::from([0x0a, 0x00].as_slice()));

    write_entities(&mut cache, &entities);
    drop(cache);
    let read = open(&dir).read_entities().unwrap().value.settings;

    assert_eq!(read.skin_tone, SkinTone::MediumDark);
    assert_eq!(read.text_and_images, None);
}

#[test]
fn a_file_without_the_skin_tone_reads_the_default() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &with_settings(entities()));
    drop(cache);
    raw(&dir.file(ME))
        .execute("DELETE FROM user_settings WHERE key = 'skin_tone'", [])
        .unwrap();

    let read = open(&dir).read_entities().unwrap();

    assert_eq!(read.skipped, 0);
    assert_eq!(read.value.settings.skin_tone, SkinTone::Default);
}

#[test]
fn an_unknown_skin_tone_is_skipped() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &with_settings(entities()));
    drop(cache);
    raw(&dir.file(ME))
        .execute(
            "UPDATE user_settings SET data = '\"x\"' WHERE key = 'skin_tone'",
            [],
        )
        .unwrap();

    let read = open(&dir).read_entities().unwrap();

    assert_eq!(read.skipped, 1);
    assert_eq!(read.value.settings.skin_tone, SkinTone::Default);
}

#[test]
fn no_folders_and_an_empty_list_stay_apart() {
    for folders in [None, Some(Arc::from(Vec::new()))] {
        let dir = TempDir::new();
        let mut cache = open(&dir);
        let mut entities = with_settings(entities());
        entities.settings.folders = folders.clone();

        write_entities(&mut cache, &entities);
        drop(cache);

        assert_eq!(
            open(&dir).read_entities().unwrap().value.settings.folders,
            folders
        );
    }
}

#[test]
fn settings_rows_hold_no_wire_types() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &with_settings(entities()));
    drop(cache);
    let conn = raw(&dir.file(ME));
    let rows: Vec<String> = [
        "SELECT data FROM guild_settings",
        "SELECT data FROM user_settings",
    ]
    .iter()
    .flat_map(|sql| {
        let mut statement = conn.prepare(sql).unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    })
    .collect();

    let text = rows.join("\n");
    assert!(text.contains("\"level\""), "{text}");
    assert!(text.contains("\"channels\""), "{text}");
    for wire in [
        "message_notifications",
        "channel_overrides",
        "mute_config",
        "end_time",
        "guild_ids",
        "flags",
        "collapsed",
    ] {
        assert!(!text.contains(wire), "{wire} in {text}");
    }
}

#[test]
fn the_settings_tables_exist() {
    let dir = TempDir::new();
    drop(open(&dir));

    let tables = stored_names(&dir.file(ME));
    for table in ["guild_settings", "user_settings", "read_states", "pin_acks"] {
        assert!(tables.contains(&table.to_owned()), "{tables:?}");
    }
}

// Before 6 attachments and before 7 embeds have no scan version (their media would wait as
// pending scans), before 8 replies no line and messages no reactions, before 9 emoji no names.
#[test]
fn files_from_before_media_kept_their_scans_are_discarded() {
    for version in [4, 5, 6, 7, 8] {
        let dir = TempDir::new();
        let mut cache = open(&dir);
        write_entities(&mut cache, &entities());
        drop(cache);
        raw(&dir.file(ME))
            .pragma_update(None, "user_version", version)
            .unwrap();

        let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(ME)).unwrap();

        assert_eq!(opened.discarded, Some(Discarded::OtherSchema), "{version}");
    }
}

#[test]
fn any_other_schema_version_is_discarded() {
    for version in [3, schema::CURRENT + 1, 0] {
        let dir = TempDir::new();
        let mut cache = open(&dir);
        write_entities(&mut cache, &entities());
        drop(cache);
        raw(&dir.file(ME))
            .pragma_update(None, "user_version", version)
            .unwrap();

        let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(ME)).unwrap();

        assert_eq!(opened.discarded, Some(Discarded::OtherSchema), "{version}");
        assert!(opened.cache.read_entities().unwrap().value == Entities::default());
    }
}

#[test]
fn an_unwritable_directory_runs_without_a_cache() {
    let dir = TempDir::new();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    // Root ignores the permissions, so there is nothing to test.
    if fs::write(dir.path().join("probe"), b"").is_ok() {
        return;
    }

    let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(ME));

    assert!(matches!(opened, Err(Unavailable::Io)));
    assert!(!dir.file(ME).exists());
}

#[test]
fn a_file_sqlite_cant_read_is_discarded_and_rebuilt() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &entities());
    drop(cache);
    raw(&dir.file(ME)).execute_batch("DROP TABLE meta").unwrap();

    let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(ME)).unwrap();

    assert_eq!(opened.discarded, Some(Discarded::Unreadable));
    assert!(opened.cache.read_entities().unwrap().value == Entities::default());
}

#[tokio::test]
async fn a_cache_thread_that_cant_open_answers_nothing() {
    let dir = TempDir::new();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    // Root ignores the permissions, so there is nothing to test.
    if fs::write(dir.path().join("probe"), b"").is_ok() {
        return;
    }

    let thread = CacheThread::start(dir.file(ME), UserId::new(ME));

    let read = tokio::time::timeout(std::time::Duration::from_secs(5), thread.read_entities())
        .await
        .expect("the cache thread never answered");
    assert!(read.is_none());
}

#[test]
fn a_busy_file_is_left_alone() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &entities());
    drop(cache);
    let holder = raw(&dir.file(ME));
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();

    let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(ME));

    assert!(matches!(opened, Err(Unavailable::Busy)));
    holder.execute_batch("COMMIT").unwrap();
    drop(holder);
    assert!(open(&dir).read_entities().unwrap().value == entities());
}

#[test]
fn another_users_file_is_discarded() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &entities());
    drop(cache);

    let opened = Cache::open_or_rebuild(&dir.file(ME), UserId::new(2)).unwrap();

    assert_eq!(opened.discarded, Some(Discarded::OtherUser));
    assert!(opened.cache.read_entities().unwrap().value == Entities::default());
    drop(opened);
    assert!(Cache::open(&dir.file(ME), UserId::new(2)).is_ok());
}

#[test]
fn a_row_that_does_not_decode_is_skipped() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    write_entities(&mut cache, &entities());
    cache
        .conn
        .execute("UPDATE channels SET data = '{' WHERE id = 11", [])
        .unwrap();

    let read = cache.read_entities().unwrap();

    assert_eq!(read.skipped, 1);
    assert!(read.value.channels.contains_key(&Snowflake::new(10)));
    assert!(!read.value.channels.contains_key(&Snowflake::new(11)));
}

#[test]
fn old_rows_read_with_new_fields_defaulted() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let mut stored = channel(10, Some(100), "general");
    stored.flags = 16;
    cache.write(|writer| writer.put_channel(&stored)).unwrap();
    let data: String = cache
        .conn
        .query_row("SELECT data FROM channels WHERE id = 10", [], |row| {
            row.get(0)
        })
        .unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&data).unwrap();
    json.as_object_mut().unwrap().remove("flags").unwrap();
    cache
        .conn
        .execute(
            "UPDATE channels SET data = ?1 WHERE id = 10",
            [json.to_string()],
        )
        .unwrap();

    let read = cache.read_entities().unwrap();

    assert_eq!(read.skipped, 0);
    let channel = &read.value.channels[&Snowflake::new(10)];
    assert_eq!(channel.flags, 0);
    assert_eq!(**channel, Channel { flags: 0, ..stored });
}

#[test]
fn snowflakes_round_trip_as_integers() {
    let dir = TempDir::new();
    let mut cache = open(&dir);
    let big = u64::MAX >> 1;
    let stored = guild(big - 1, "Big");
    let sent = Arc::new(message(big, big, "big"));

    cache
        .write(|writer| {
            writer.put_guild(&stored)?;
            writer.put_window(
                Snowflake::new(big),
                1,
                std::slice::from_ref(&sent),
                &Default::default(),
            )
        })
        .unwrap();

    let kind: String = cache
        .conn
        .query_row("SELECT typeof(id) FROM guilds", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kind, "integer");
    let read = cache.read_entities().unwrap().value;
    assert_eq!(*read.guilds[&Snowflake::new(big - 1)], stored);
    assert_eq!(
        cache
            .read_window(Snowflake::new(big))
            .unwrap()
            .value
            .messages,
        vec![sent]
    );
}

fn window(viewed_at: i64, messages: Vec<Arc<Message>>) -> CachedWindow {
    CachedWindow {
        viewed_at,
        messages,
        targets: Default::default(),
    }
}

fn messages(channel: u64, ids: std::ops::Range<u64>, content: &str) -> Vec<Arc<Message>> {
    let template = message(channel, 0, content);
    ids.map(|id| {
        Arc::new(Message {
            id: Snowflake::new(id),
            timestamp: time(
                1_700_000_000_000_000_000 + i64::try_from(id % 1_000_000).unwrap() * 1_000_000,
            ),
            ..template.clone()
        })
    })
    .collect()
}

// Each window's channel exists, or the flush drops the window as gone.
fn snapshot(windows: impl IntoIterator<Item = (u64, CachedWindow)>) -> Snapshot {
    let mut entities = entities();
    let windows: std::collections::HashMap<_, _> = windows
        .into_iter()
        .map(|(channel, cached)| (Snowflake::new(channel), cached))
        .collect();
    for id in windows.keys() {
        entities
            .channels
            .entry(*id)
            .or_insert_with(|| Arc::new(channel(id.get(), Some(100), "cached")));
    }
    Snapshot {
        entities,
        windows,
        ..Snapshot::default()
    }
}

// Every Arc rebuilt with equal values, as a later READY makes them.
fn rebuilt(entities: &Entities) -> Entities {
    fn copy<K: Copy + Eq + std::hash::Hash, T: Clone>(
        map: &std::collections::HashMap<K, Arc<T>>,
    ) -> std::collections::HashMap<K, Arc<T>> {
        map.iter()
            .map(|(key, value)| (*key, Arc::new((**value).clone())))
            .collect()
    }
    Entities {
        current_user: entities
            .current_user
            .as_ref()
            .map(|current| Arc::new((**current).clone())),
        users: copy(&entities.users),
        guilds: copy(&entities.guilds),
        unavailable: entities.unavailable.clone(),
        members: copy(&entities.members),
        channels: copy(&entities.channels),
        settings: UserSettings {
            folders: entities
                .settings
                .folders
                .as_deref()
                .map(|folders| Arc::from(folders.to_vec())),
            guilds: entities
                .settings
                .guilds
                .iter()
                .map(|(guild, settings)| {
                    let channels = Arc::new((*settings.channels).clone());
                    let settings = GuildSettings {
                        channels,
                        ..(**settings).clone()
                    };
                    (*guild, Arc::new(settings))
                })
                .collect(),
            ..entities.settings.clone()
        },
        read_states: entities.read_states.clone(),
        memberless: entities.memberless.clone(),
        kept_threads: entities.kept_threads.clone(),
        scan_version: entities.scan_version,
    }
}

fn stored_names(path: &Path) -> Vec<String> {
    let conn = raw(path);
    let mut statement = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn stored_ids(path: &Path, sql: &str) -> Vec<u64> {
    let conn = raw(path);
    let mut statement = conn.prepare(sql).unwrap();
    statement
        .query_map([], |row| row.get::<_, i64>(0))
        .unwrap()
        .map(|id| id.unwrap().cast_unsigned())
        .collect()
}

fn files_size(path: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            fs::metadata(PathBuf::from(name)).ok()
        })
        .map(|metadata| metadata.len())
        .sum()
}

fn files_contain(path: &Path, needle: &[u8]) -> bool {
    ["", "-wal"].iter().any(|suffix| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        fs::read(PathBuf::from(name))
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
    })
}

async fn started(dir: &TempDir) -> CacheThread {
    let thread = CacheThread::start(dir.file(ME), UserId::new(ME));
    thread.read_entities().await.unwrap();
    thread
}

#[tokio::test]
async fn a_restart_with_the_same_settings_writes_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_settings(entities());
    thread
        .flush(Snapshot {
            entities: state.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    drop(thread);

    let thread = started(&dir).await;
    let flushed = thread
        .flush(Snapshot {
            entities: rebuilt(&state),
            ..Snapshot::default()
        })
        .await
        .unwrap();

    assert_eq!(flushed, Flushed::default());
}

// The forums' "New Posts Created" choice isn't cached: the file never holds it.
#[tokio::test]
async fn a_restart_with_a_forums_new_posts_choice_writes_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let mut state = with_settings(entities());
    let guild = Some(Snowflake::new(100));
    let mut settings = (*state.settings.guilds[&guild]).clone();
    let mut channels = (*settings.channels).clone();
    for (channel, posts) in [(10, true), (11, false)] {
        let channel = channels.get_mut(&Snowflake::new(channel)).unwrap();
        channel.new_forum_threads = Some(posts);
    }
    settings.channels = Arc::new(channels);
    state.settings.guilds.insert(guild, Arc::new(settings));
    thread
        .flush(Snapshot {
            entities: state.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    drop(thread);

    let thread = started(&dir).await;
    let flushed = thread
        .flush(Snapshot {
            entities: rebuilt(&state),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    assert_eq!(flushed, Flushed::default());

    let mut next = rebuilt(&state);
    let mut settings = (*next.settings.guilds[&guild]).clone();
    let mut channels = (*settings.channels).clone();
    channels.get_mut(&Snowflake::new(11)).unwrap().muted = true;
    settings.channels = Arc::new(channels);
    next.settings.guilds.insert(guild, Arc::new(settings));
    let flushed = thread
        .flush(Snapshot {
            entities: next,
            ..Snapshot::default()
        })
        .await
        .unwrap();
    assert_eq!(
        flushed,
        Flushed {
            other: 1,
            ..Flushed::default()
        },
        "a channel's mute beside it"
    );
}

#[tokio::test]
async fn a_changed_setting_writes_only_its_row() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_settings(entities());
    thread
        .flush(Snapshot {
            entities: state.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    let mut next = rebuilt(&state);
    let guild = Some(Snowflake::new(100));
    let changed = GuildSettings {
        suppress_roles: false,
        ..(*next.settings.guilds[&guild]).clone()
    };
    next.settings.guilds.insert(guild, Arc::new(changed));
    next.settings.guilds.remove(&None);
    next.settings.notification_flags = 48;

    let flushed = thread
        .flush(Snapshot {
            entities: next.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    drop(thread);

    assert_eq!(
        flushed,
        Flushed {
            other: 2,
            deleted: 1,
            ..Flushed::default()
        }
    );
    let read = started(&dir).await.read_entities().await.unwrap();
    assert_eq!(read.settings, next.settings);
}

#[tokio::test]
async fn sqlite_runs_on_its_own_thread() {
    let dir = TempDir::new();
    let thread = started(&dir).await;

    assert_eq!(thread.thread_name().await.as_deref(), Some("akari-cache"));
}

#[tokio::test]
async fn the_cache_keeps_the_newest_fifty_of_the_fifty_latest_channels() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let windows = (1..=60).map(|channel| {
        let first = channel * 1000;
        (
            channel,
            window(
                i64::try_from(channel).unwrap(),
                messages(channel, first..first + 80, "text"),
            ),
        )
    });

    thread.flush(snapshot(windows)).await.unwrap();

    let channels = stored_ids(
        &dir.file(ME),
        "SELECT DISTINCT channel_id FROM messages ORDER BY channel_id",
    );
    assert_eq!(channels, (11..=60).collect::<Vec<_>>());
    let windows = stored_ids(
        &dir.file(ME),
        "SELECT channel_id FROM windows ORDER BY channel_id",
    );
    assert_eq!(windows, (11..=60).collect::<Vec<_>>());
    let ids: Vec<u64> = thread
        .read_window(Snowflake::new(60))
        .await
        .unwrap()
        .messages
        .iter()
        .map(|message| message.id.get())
        .collect();
    assert_eq!(ids, (60_030..60_080).collect::<Vec<_>>());
}

#[tokio::test]
async fn an_equal_state_writes_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = snapshot([(10, window(5, messages(10, 1..4, "text")))]);
    let again = Snapshot {
        entities: state.entities.clone(),
        windows: state.windows.clone(),
        ..Snapshot::default()
    };

    let first = thread.flush(state).await.unwrap();
    let second = thread.flush(again).await.unwrap();

    assert!(first.rows() > 0);
    assert_eq!(second, Flushed::default());
}

#[tokio::test]
async fn a_ready_with_equal_values_rewrites_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = snapshot([]);
    let after_ready = Snapshot {
        entities: rebuilt(&state.entities),
        windows: std::collections::HashMap::new(),
        ..Snapshot::default()
    };

    thread.flush(state).await.unwrap();
    let flushed = thread.flush(after_ready).await.unwrap();

    assert_eq!(flushed, Flushed::default());
}

#[tokio::test]
async fn a_restart_with_the_same_state_writes_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread.flush(snapshot([])).await.unwrap();
    drop(thread);

    let thread = started(&dir).await;
    let flushed = thread
        .flush(Snapshot {
            entities: rebuilt(&entities()),
            windows: std::collections::HashMap::new(),
            ..Snapshot::default()
        })
        .await
        .unwrap();

    assert_eq!(flushed, Flushed::default());
}

#[tokio::test]
async fn entities_gone_since_the_last_write_are_deleted() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread.flush(snapshot([])).await.unwrap();
    let mut fewer = entities();
    fewer.guilds.remove(&Snowflake::new(200));
    fewer.channels.remove(&Snowflake::new(11));
    fewer.users.clear();

    let flushed = thread
        .flush(Snapshot {
            entities: fewer,
            windows: std::collections::HashMap::new(),
            ..Snapshot::default()
        })
        .await
        .unwrap();

    assert_eq!(flushed.deleted, 3);
    let read = thread.read_entities().await.unwrap();
    assert!(!read.guilds.contains_key(&Snowflake::new(200)));
    assert!(!read.channels.contains_key(&Snowflake::new(11)));
    assert!(read.users.is_empty());
}

#[tokio::test]
async fn a_window_left_out_of_a_snapshot_keeps_its_rows() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread
        .flush(snapshot([(10, window(5, messages(10, 1..4, "text")))]))
        .await
        .unwrap();

    thread.flush(snapshot([])).await.unwrap();

    assert_eq!(
        thread
            .read_window(Snowflake::new(10))
            .await
            .unwrap()
            .messages
            .len(),
        3
    );
}

#[tokio::test]
async fn pending_and_failed_messages_are_never_written() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let mut unsent = messages(10, 1..4, "text");
    for (index, delivery) in [(1, Delivery::Pending), (2, Delivery::Failed)] {
        let mut message = (*unsent[index]).clone();
        message.delivery = delivery;
        unsent[index] = Arc::new(message);
    }

    thread
        .flush(snapshot([(10, window(5, unsent))]))
        .await
        .unwrap();

    let ids: Vec<u64> = thread
        .read_window(Snowflake::new(10))
        .await
        .unwrap()
        .messages
        .iter()
        .map(|message| message.id.get())
        .collect();
    assert_eq!(ids, [1]);
}

#[tokio::test]
async fn a_removed_channel_loses_its_messages() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread
        .flush(snapshot([(10, window(5, messages(10, 1..4, "text")))]))
        .await
        .unwrap();
    let mut without = entities();
    without.channels.remove(&Snowflake::new(10));

    thread
        .flush(Snapshot {
            entities: without,
            windows: std::collections::HashMap::new(),
            ..Snapshot::default()
        })
        .await
        .unwrap();

    assert!(
        thread
            .read_window(Snowflake::new(10))
            .await
            .unwrap()
            .messages
            .is_empty()
    );
    assert!(stored_ids(&dir.file(ME), "SELECT channel_id FROM windows").is_empty());
}

#[tokio::test]
async fn the_file_stays_bounded_after_many_flushes() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let body = "text ".repeat(40);
    let windows = |round: u64| {
        let body = &body;
        (1..=10).map(move |channel| {
            let first = round * 1_000_000 + channel * 1000;
            (
                channel,
                window(5, messages(channel, first..first + 50, body)),
            )
        })
    };
    let initial = snapshot(windows(0));
    let entities = initial.entities.clone();
    thread.flush(initial).await.unwrap();
    let first = files_size(&dir.file(ME));

    for n in 1..=200 {
        let next = Snapshot {
            entities: entities.clone(),
            windows: windows(n)
                .map(|(channel, cached)| (Snowflake::new(channel), cached))
                .collect(),
            ..Snapshot::default()
        };
        thread.flush(next).await.unwrap();
    }

    let after = files_size(&dir.file(ME));
    assert!(
        after < 2 * first,
        "{after} after 200 flushes, {first} after the first"
    );
}

#[tokio::test]
async fn evicted_messages_leave_no_text_in_the_file() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let mut windows: Vec<(u64, CachedWindow)> = (1..=50)
        .map(|channel| {
            (
                channel,
                window(
                    100 + i64::try_from(channel).unwrap(),
                    messages(channel, 1..3, "text"),
                ),
            )
        })
        .collect();
    windows[0].1 = window(1, messages(1, 1..3, "evict-me-77"));
    thread.flush(snapshot(windows.clone())).await.unwrap();
    assert!(files_contain(&dir.file(ME), b"evict-me-77"));

    windows.push((51, window(1000, messages(51, 1..3, "text"))));
    thread.flush(snapshot(windows)).await.unwrap();
    thread.checkpoint().await;

    assert!(!files_contain(&dir.file(ME), b"evict-me-77"));
}

#[tokio::test]
async fn a_failed_write_keeps_the_account_running() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread.flush(snapshot([])).await.unwrap();
    let mut renamed = entities();
    let mut guild = (*renamed.guilds[&Snowflake::new(100)]).clone();
    guild.name = "Renamed".into();
    renamed.guilds.insert(guild.id, Arc::new(guild));
    let next = || Snapshot {
        entities: Entities {
            guilds: renamed.guilds.clone(),
            ..entities()
        },
        windows: std::collections::HashMap::new(),
        ..Snapshot::default()
    };

    thread.fail_next_write();
    assert!(thread.flush(next()).await.is_none());
    let retried = thread.flush(next()).await.unwrap();

    assert_eq!(retried.guilds, 1);
    let read = thread.read_entities().await.unwrap();
    assert_eq!(&*read.guilds[&Snowflake::new(100)].name, "Renamed");
}

#[tokio::test]
async fn a_held_thread_queues_its_commands() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let release = thread.hold();

    let flush = tokio::spawn({
        let thread = thread.clone();
        async move { thread.flush(snapshot([])).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!flush.is_finished());

    release.send(()).unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(5), flush)
            .await
            .expect("held flush never finished after release")
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn replaced_messages_leave_no_text_after_a_flush() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread
        .flush(snapshot([(
            10,
            window(5, messages(10, 1..4, "deleted-secret-42")),
        )]))
        .await
        .unwrap();

    thread
        .flush(snapshot([(10, window(6, messages(10, 5..8, "text")))]))
        .await
        .unwrap();

    assert!(!files_contain(&dir.file(ME), b"deleted-secret-42"));
}

#[tokio::test]
async fn a_failed_checkpoint_is_retried_until_it_succeeds() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread
        .flush(snapshot([(
            10,
            window(5, messages(10, 1..4, "deleted-secret-43")),
        )]))
        .await
        .unwrap();
    let replaced = || snapshot([(10, window(6, messages(10, 5..8, "text")))]);

    thread.fail_next_checkpoint();
    assert!(thread.flush(replaced()).await.is_none());
    assert!(files_contain(&dir.file(ME), b"deleted-secret-43"));

    assert!(thread.flush(replaced()).await.is_some());
    assert!(!files_contain(&dir.file(ME), b"deleted-secret-43"));
}

#[tokio::test]
async fn a_forgotten_account_is_not_recreated_by_its_session() {
    let dir = TempDir::new();
    let caches = Arc::new(Caches::default());
    caches.set(dir.path().to_owned(), std::time::Duration::from_secs(3600));
    caches
        .thread(UserId::new(ME))
        .unwrap()
        .read_entities()
        .await
        .unwrap();
    assert!(dir.file(ME).exists());

    caches.forget(UserId::new(ME)).await;

    assert!(caches.thread(UserId::new(ME)).is_none());
    assert!(!dir.file(ME).exists());
    assert!(caches.account(UserId::new(ME)).is_some());
}

fn with_read_states(mut entities: Entities) -> Entities {
    entities.read_states.insert(
        Snowflake::new(10),
        ReadState {
            acked: Some(Snowflake::new(1_000)),
            mentions: 2,
            estimated: false,
            low_importance: true,
        },
    );
    entities.read_states.insert(
        Snowflake::new(13),
        ReadState {
            acked: None,
            mentions: 1,
            estimated: true,
            low_importance: false,
        },
    );
    entities
}

fn snapshot_of(entities: Entities) -> Snapshot {
    Snapshot {
        entities,
        ..Snapshot::default()
    }
}

#[tokio::test]
async fn read_states_survive_a_restart() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_read_states(entities());
    thread.flush(snapshot_of(state.clone())).await.unwrap();
    drop(thread);

    let read = open(&dir).read_entities().unwrap();

    assert_eq!(read.skipped, 0);
    assert_eq!(read.value.read_states, state.read_states);
}

#[tokio::test]
async fn read_state_rows_hold_no_wire_types() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread
        .flush(snapshot_of(with_read_states(entities())))
        .await
        .unwrap();
    drop(thread);
    let conn = raw(&dir.file(ME));
    let mut statement = conn.prepare("SELECT data FROM read_states").unwrap();
    let rows: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();

    let text = rows.join("\n");
    assert_eq!(rows.len(), 2, "{text}");
    assert!(text.contains("\"mentions\""), "{text}");
    for wire in ["last_message_id", "mention_count", "read_state_type"] {
        assert!(!text.contains(wire), "{wire} in {text}");
    }
}

#[tokio::test]
async fn a_restart_with_the_same_read_states_writes_nothing() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_read_states(entities());
    thread.flush(snapshot_of(state.clone())).await.unwrap();
    drop(thread);

    let thread = started(&dir).await;
    let flushed = thread.flush(snapshot_of(rebuilt(&state))).await.unwrap();

    assert_eq!(flushed, Flushed::default());
}

#[tokio::test]
async fn a_changed_read_state_writes_only_its_row() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_read_states(entities());
    thread.flush(snapshot_of(state.clone())).await.unwrap();
    let mut read = state.clone();
    read.read_states.insert(
        Snowflake::new(10),
        ReadState {
            acked: Some(Snowflake::new(1_001)),
            mentions: 0,
            estimated: false,
            low_importance: false,
        },
    );
    let mut gone = read.clone();

    let changed = thread.flush(snapshot_of(read)).await.unwrap();
    gone.read_states = crate::state::ReadStates::default();
    let deleted = thread.flush(snapshot_of(gone)).await.unwrap();

    assert_eq!(
        changed,
        Flushed {
            other: 1,
            ..Flushed::default()
        }
    );
    assert_eq!(
        deleted,
        Flushed {
            deleted: 2,
            ..Flushed::default()
        }
    );
}

#[tokio::test]
async fn pin_acks_survive_a_restart_and_write_only_their_rows() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let mut state = entities();
    let acked = time(1_700_000_400_000_123_000);
    state.read_states.ack_pins(Snowflake::new(10), acked);
    state.read_states.ack_pins(Snowflake::new(13), acked);
    thread.flush(snapshot_of(state.clone())).await.unwrap();

    let mut later = state.clone();
    later
        .read_states
        .ack_pins(Snowflake::new(10), time(1_700_000_500_000_000_000));
    let changed = thread.flush(snapshot_of(later.clone())).await.unwrap();
    let mut gone = later.clone();
    gone.read_states = crate::state::ReadStates::default();
    gone.read_states
        .ack_pins(Snowflake::new(10), time(1_700_000_500_000_000_000));
    let deleted = thread.flush(snapshot_of(gone.clone())).await.unwrap();
    drop(thread);

    assert_eq!(
        changed,
        Flushed {
            other: 1,
            ..Flushed::default()
        }
    );
    assert_eq!(
        deleted,
        Flushed {
            deleted: 1,
            ..Flushed::default()
        }
    );
    let read = open(&dir).read_entities().unwrap();
    assert_eq!(read.skipped, 0);
    assert_eq!(read.value.read_states, gone.read_states);
    assert_eq!(
        read.value.read_states.pins_acked(Snowflake::new(10)),
        Some(time(1_700_000_500_000_000_000))
    );
}

fn reply(channel: u64, id: u64, target: u64) -> Arc<Message> {
    Arc::new(Message {
        kind: MessageType::Reply,
        reference: Some(Box::new(MessageReference {
            kind: MessageReferenceType::Default,
            message_id: Some(Snowflake::new(target)),
            channel_id: Some(Snowflake::new(channel)),
            guild_id: None,
        })),
        ..message(channel, id, "a reply")
    })
}

// A cached reply shows its line before any page comes: the row keeps what the store knew of
// the message it answers.
#[tokio::test]
async fn a_cached_reply_keeps_what_it_answers() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let key = |target: u64| (Snowflake::new(10), Snowflake::new(target));
    let cached = CachedWindow {
        viewed_at: 5,
        messages: vec![
            reply(10, 501, 401),
            reply(10, 502, 402),
            reply(10, 503, 403),
        ],
        targets: [
            (key(401), ReplyTarget::Loaded(preview())),
            (key(402), ReplyTarget::Deleted),
        ]
        .into(),
    };

    thread
        .flush(snapshot([(10, cached.clone())]))
        .await
        .unwrap();
    let read = thread.read_window(Snowflake::new(10)).await.unwrap();

    assert_eq!(read.messages, cached.messages);
    assert_eq!(
        read.targets, cached.targets,
        "a target not loaded has no row"
    );
    let ReplyTarget::Loaded(restored) = &read.targets[&key(401)] else {
        panic!("expected the preview");
    };
    assert_eq!(&*restored.content, "the original");
}

// The target's edit or deletion changes no message, only what the reply's row keeps.
#[tokio::test]
async fn a_changed_target_rewrites_its_window() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let key = (Snowflake::new(10), Snowflake::new(401));
    let cached = |target: ReplyTarget| CachedWindow {
        viewed_at: 5,
        messages: vec![reply(10, 501, 401)],
        targets: [(key, target)].into(),
    };
    let loaded = cached(ReplyTarget::Loaded(preview()));
    thread
        .flush(snapshot([(10, loaded.clone())]))
        .await
        .unwrap();

    let same = thread.flush(snapshot([(10, loaded)])).await.unwrap();
    let deleted = thread
        .flush(snapshot([(10, cached(ReplyTarget::Deleted))]))
        .await
        .unwrap();

    assert_eq!(same.windows, 0);
    assert_eq!(deleted.windows, 1);
    let read = thread.read_window(Snowflake::new(10)).await.unwrap();
    assert_eq!(read.targets[&key], ReplyTarget::Deleted);
}

// Rows hold the cache's own types: no wire names, and nothing a message without them pays for.
#[tokio::test]
async fn message_rows_keep_reactions_and_targets_only_when_there_are_some() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let plain = Arc::new(message(10, 500, "plain"));
    let full = Arc::new(Message {
        id: Snowflake::new(501),
        ..full_message()
    });
    let cached = CachedWindow {
        viewed_at: 5,
        messages: vec![plain, full.clone()],
        targets: [(full.replied_to().unwrap(), ReplyTarget::Loaded(preview()))].into(),
    };
    thread.flush(snapshot([(10, cached)])).await.unwrap();
    drop(thread);

    let conn = raw(&dir.file(ME));
    let mut statement = conn
        .prepare("SELECT data FROM messages ORDER BY id")
        .unwrap();
    let rows: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();

    assert!(
        !rows[0].contains("reactions") && !rows[0].contains("target"),
        "{}",
        rows[0]
    );
    assert!(rows[1].contains(r#""reactions":[{"name":"👍","normal":3,"burst":1,"me":true}"#));
    assert!(rows[1].contains(r#""target":{"Loaded":{"#), "{}", rows[1]);
    for wire in ["count_details", "referenced_message", "me_burst\":false"] {
        assert!(!rows[1].contains(wire), "{wire}");
    }
}

fn fixture_entities(edit: impl FnOnce(&mut serde_json::Value)) -> (Entities, DispatchEvent) {
    let mut payload: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/ready.json")).unwrap();
    edit(&mut payload["d"]);
    let ready = || match crate::gateway::decode(payload.to_string().as_bytes()) {
        Ok(crate::gateway::GatewayEvent::Dispatch { event, .. }) => event,
        other => panic!("not a dispatch: {other:?}"),
    };
    let DispatchEvent::Ready(decoded) = ready() else {
        panic!("not READY");
    };
    (Entities::from_ready(*decoded), ready())
}

const FIXTURE_GENERAL: u64 = 300_000_000_000_000_002;
const FIXTURE_GUILD: u64 = 200_000_000_000_000_001;

async fn restored_from_the_cache(entities: Entities) -> Store {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    thread.flush(snapshot_of(entities)).await.unwrap();
    drop(thread);
    let store = Store::new(DEFAULT_LIMITS);
    assert!(store.restore(open(&dir).read_entities().unwrap().value));
    store
}

#[tokio::test]
async fn a_restored_store_shows_badges_before_ready() {
    let (entities, _) = fixture_entities(|_| {});

    let store = restored_from_the_cache(entities).await;

    let badge = store.channel_badge(Snowflake::new(FIXTURE_GENERAL));
    assert_eq!((badge.unread, badge.mentions), (true, 2));
    let badge = store.guild_badge(Snowflake::new(FIXTURE_GUILD));
    assert_eq!((badge.unread, badge.mentions), (true, 2));
}

#[tokio::test]
async fn ready_reports_only_badges_that_changed_since_the_cache() {
    let (entities, _) = fixture_entities(|_| {});
    let store = restored_from_the_cache(entities).await;
    let subscription = store.subscribe();
    let (_, ready) = fixture_entities(|data| {
        data["read_state"]["entries"][0]["last_message_id"] = "400000000000000003".into();
        data["read_state"]["entries"][0]["mention_count"] = 0.into();
    });

    store.apply(ready);

    let mut badges = Vec::new();
    while let Some(event) = futures_util::FutureExt::now_or_never(subscription.next()).flatten() {
        match event {
            StoreEvent::BadgeChanged { channel_id, .. } => {
                badges.push(format!("BadgeChanged({})", channel_id.get()));
            }
            StoreEvent::GuildBadgeChanged { guild_id } => {
                badges.push(format!("GuildBadgeChanged({})", guild_id.get()));
            }
            StoreEvent::Ready => break,
            _ => {}
        }
    }
    assert_eq!(
        badges,
        [
            format!("BadgeChanged({FIXTURE_GENERAL})"),
            format!("GuildBadgeChanged({FIXTURE_GUILD})")
        ]
    );
}

#[tokio::test]
async fn a_reaction_used_writes_only_its_row() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let state = with_settings(entities());
    thread
        .flush(Snapshot {
            entities: state.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    let mut next = rebuilt(&state);
    Arc::make_mut(&mut next.settings.reaction_uses)
        .note(&ReactionEmoji::unicode("🔥"), 1_790_000_200_000);

    let flushed = thread
        .flush(Snapshot {
            entities: next.clone(),
            ..Snapshot::default()
        })
        .await
        .unwrap();
    drop(thread);

    assert_eq!(
        flushed,
        Flushed {
            other: 1,
            ..Flushed::default()
        }
    );
    let read = open(&dir).read_entities().unwrap().value;
    assert_eq!(read.settings.reaction_uses, next.settings.reaction_uses);
}

#[tokio::test]
async fn cached_guild_emojis_are_sorted_and_deduplicated_on_read() {
    let dir = TempDir::new();
    let thread = started(&dir).await;
    let mut state = entities();
    let guild = Arc::make_mut(state.guilds.get_mut(&Snowflake::new(100)).unwrap());
    guild.emojis = [
        GuildEmoji {
            id: Snowflake::new(7003),
            name: "third".into(),
            animated: false,
            available: true,
            managed: false,
            roles: Box::new([]),
        },
        GuildEmoji {
            id: Snowflake::new(7001),
            name: "first".into(),
            animated: false,
            available: true,
            managed: false,
            roles: Box::new([]),
        },
        GuildEmoji {
            id: Snowflake::new(7003),
            name: "dup".into(),
            animated: true,
            available: true,
            managed: false,
            roles: Box::new([]),
        },
    ]
    .into();
    thread.flush(snapshot_of(state)).await.unwrap();
    drop(thread);

    let read = open(&dir).read_entities().unwrap().value;
    let restored = &read.guilds[&Snowflake::new(100)].emojis;
    let ids: Vec<u64> = restored.iter().map(|e| e.id.get()).collect();
    assert_eq!(ids, [7001, 7003]);
    assert!(
        restored
            .binary_search_by_key(&Snowflake::new(7001), |e| e.id)
            .is_ok()
    );
    assert!(
        restored
            .binary_search_by_key(&Snowflake::new(7003), |e| e.id)
            .is_ok()
    );
}
