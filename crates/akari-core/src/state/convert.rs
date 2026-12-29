use std::sync::Arc;

use super::edits::Admitted;
use super::settings::NotificationLevel;
use super::types::{
    Attachment, Call, Channel, CurrentUser, Delivery, Discriminator, Embed, EmbedAuthor,
    EmbedField, EmbedFooter, EmbedMedia, EmbedProvider, ForumLayout, ForumSettings, ForumSort,
    ForumTag, Guild, GuildEmoji, ImageHash, Member, Message, MessageReference, PermissionOverwrite,
    Role, RoleSubscription, Sticker, SystemData, TagEmoji, TagMatching, ThreadInfo,
    ThreadMembership, User,
};
use crate::gateway::{
    AvailableGuild, ChannelUpdate, GuildMemberUpdate, GuildUpdate, MessageUpdate, UserUpdate,
};
use crate::model::{
    self, ChannelId, ChannelType, EmojiId, GenericMarker, GuildId, MessageId, Snowflake, TagId,
    Timestamp, UserId,
};

fn text(value: String) -> Box<str> {
    value.into_boxed_str()
}

fn optional_text(value: Option<String>) -> Option<Box<str>> {
    value.map(String::into_boxed_str)
}

fn image(hash: Option<String>) -> Option<ImageHash> {
    hash.as_deref().map(ImageHash::parse)
}

fn list<T, U>(values: Vec<T>, convert: impl FnMut(T) -> U) -> Box<[U]> {
    values.into_iter().map(convert).collect()
}

impl User {
    pub(crate) fn from_wire(user: model::User) -> Self {
        Self {
            id: user.id,
            username: text(user.username),
            global_name: optional_text(user.global_name),
            discriminator: Discriminator::parse(&user.discriminator),
            avatar: image(user.avatar),
            bot: user.bot,
            system: user.system,
            public_flags: user.public_flags,
        }
    }
}

impl CurrentUser {
    pub(crate) fn from_wire(current: model::CurrentUser) -> Self {
        Self {
            user: User::from_wire(current.user),
            premium_type: current.premium_type,
            mfa_enabled: current.mfa_enabled,
            verified: current.verified,
            nsfw_allowed: current.nsfw_allowed,
        }
    }

    pub(crate) fn patch(&self, update: UserUpdate) -> Self {
        let mut next = self.clone();
        let user = &mut next.user;
        if let Some(username) = update.username {
            user.username = text(username);
        }
        if let Some(global_name) = update.global_name {
            user.global_name = optional_text(global_name);
        }
        if let Some(discriminator) = update.discriminator {
            user.discriminator = Discriminator::parse(&discriminator);
        }
        if let Some(avatar) = update.avatar {
            user.avatar = image(avatar);
        }
        user.bot = update.bot.unwrap_or(user.bot);
        user.system = update.system.unwrap_or(user.system);
        user.public_flags = update.public_flags.unwrap_or(user.public_flags);
        next.premium_type = update.premium_type.unwrap_or(next.premium_type);
        next.mfa_enabled = update.mfa_enabled.unwrap_or(next.mfa_enabled);
        next.verified = update.verified.unwrap_or(next.verified);
        if let Some(allowed) = update.nsfw_allowed {
            next.nsfw_allowed = allowed;
        }
        next
    }
}

impl Guild {
    pub(crate) fn from_wire(guild: AvailableGuild) -> Self {
        let properties = guild.properties;
        Self {
            id: properties.id,
            name: text(properties.name),
            icon: image(properties.icon),
            banner: image(properties.banner),
            owner_id: properties.owner_id,
            roles: guild.roles.into_iter().map(Role::from_wire).collect(),
            member_count: guild.member_count,
            large: guild.large,
            default_message_notifications: default_level(properties.default_message_notifications),
            community: community(&properties.features),
            emojis: guild_emojis(guild.emojis),
            age_restricted: age_restricted(properties.owner_configured_content_level),
        }
    }

    pub(crate) fn patch(&self, update: GuildUpdate) -> Self {
        let mut next = self.clone();
        if let Some(name) = update.name {
            next.name = text(name);
        }
        if let Some(icon) = update.icon {
            next.icon = image(icon);
        }
        if let Some(banner) = update.banner {
            next.banner = image(banner);
        }
        next.owner_id = update.owner_id.or(next.owner_id);
        if let Some(roles) = update.roles {
            next.roles = roles.into_iter().map(Role::from_wire).collect();
        }
        if let Some(level) = update.default_message_notifications {
            next.default_message_notifications = default_level(level);
        }
        if let Some(features) = update.features {
            next.community = community(&features);
        }
        if let Some(level) = update.owner_configured_content_level {
            next.age_restricted = age_restricted(level);
        }
        next
    }
}

// A deleted emoji has no name, and nothing to show.
pub(crate) fn guild_emojis(emojis: Vec<model::GuildEmoji>) -> Arc<[GuildEmoji]> {
    let mut kept: Vec<GuildEmoji> = emojis
        .into_iter()
        .filter_map(|emoji| {
            Some(GuildEmoji {
                id: emoji.id,
                name: emoji.name?.into(),
                animated: emoji.animated,
                available: emoji.available,
                managed: emoji.managed,
                roles: emoji.roles.into(),
            })
        })
        .collect();
    kept.sort_unstable_by_key(|emoji| emoji.id);
    kept.dedup_by_key(|emoji| emoji.id);
    kept.into()
}

fn age_restricted(level: Option<model::NsfwLevel>) -> bool {
    matches!(
        level,
        Some(model::NsfwLevel::Explicit | model::NsfwLevel::AgeRestricted)
    )
}

fn community(features: &[String]) -> bool {
    features.iter().any(|feature| feature == "COMMUNITY")
}

// Discord's default when a guild sends none Akari knows.
fn default_level(level: model::MessageNotificationLevel) -> NotificationLevel {
    NotificationLevel::from_wire(level).unwrap_or(NotificationLevel::AllMessages)
}

impl Role {
    pub(crate) fn from_wire(role: model::Role) -> Self {
        Self {
            id: role.id,
            name: text(role.name),
            position: role.position,
            permissions: role.permissions,
            color: role
                .colors
                .map_or(role.color, |colors| colors.primary_color),
            hoist: role.hoist,
        }
    }
}

impl Member {
    pub(crate) fn from_wire(guild_id: GuildId, member: model::GuildMember) -> Self {
        Self {
            guild_id,
            nick: optional_text(member.nick),
            avatar: image(member.avatar),
            roles: member.roles.into_boxed_slice(),
            joined_at: member.joined_at,
            communication_disabled_until: member.communication_disabled_until,
            flags: member.flags,
            pending: member.pending,
        }
    }

    pub(crate) fn patch(&self, update: GuildMemberUpdate) -> Self {
        let mut next = self.clone();
        if let Some(nick) = update.nick {
            next.nick = optional_text(nick);
        }
        if let Some(avatar) = update.avatar {
            next.avatar = image(avatar);
        }
        if let Some(roles) = update.roles {
            next.roles = roles.into_boxed_slice();
        }
        next.joined_at = update.joined_at.or(next.joined_at);
        if let Some(until) = update.communication_disabled_until {
            next.communication_disabled_until = until;
        }
        next.flags = update.flags.unwrap_or(next.flags);
        next.pending = update.pending.unwrap_or(next.pending);
        next
    }
}

impl Channel {
    // READY's guild channels don't carry their own `guild_id`.
    pub(crate) fn from_wire(channel: model::Channel, guild_id: Option<GuildId>) -> Self {
        let recipients = if channel.recipient_ids.is_empty() {
            channel.recipients.iter().map(|user| user.id).collect()
        } else {
            channel.recipient_ids.into_boxed_slice()
        };
        let member = channel.member.map(ThreadMembership::from_wire);
        let preview = channel.member_ids_preview.into_boxed_slice();
        let tags = channel.applied_tags.into_boxed_slice();
        let thread = channel.thread_metadata.map(|metadata| {
            Box::new(thread_info(
                metadata,
                Counts {
                    messages: channel.message_count,
                    members: channel.member_count,
                    total: channel.total_message_sent,
                },
                member,
                preview,
                tags,
            ))
        });
        let forum = is_forum(channel.kind).then(|| {
            Box::new(ForumSettings {
                tags: list(channel.available_tags, forum_tag),
                default_reaction: channel
                    .default_reaction_emoji
                    .and_then(|emoji| tag_emoji(emoji.emoji_id, emoji.emoji_name)),
                sort: forum_sort(channel.default_sort_order),
                layout: forum_layout(channel.default_forum_layout),
                tag_matching: tag_matching(channel.default_tag_setting.as_deref()),
                post_slowmode: channel.default_thread_rate_limit_per_user.unwrap_or(0),
                template: optional_text(channel.template),
            })
        });
        Self {
            id: channel.id,
            kind: channel.kind,
            guild_id: channel.guild_id.or(guild_id),
            parent_id: channel.parent_id,
            name: optional_text(channel.name),
            position: channel.position.unwrap_or(0),
            topic: optional_text(channel.topic),
            nsfw: channel.nsfw,
            rate_limit_per_user: channel.rate_limit_per_user.unwrap_or(0),
            default_auto_archive_duration: channel.default_auto_archive_duration,
            last_message_id: channel.last_message_id,
            last_pin_timestamp: channel.last_pin_timestamp,
            permission_overwrites: list(channel.permission_overwrites, overwrite),
            recipients,
            icon: image(channel.icon),
            owner_id: channel.owner_id,
            thread,
            forum,
            flags: channel.flags,
            message_request: channel.is_message_request,
            spam: channel.is_spam,
        }
    }

    pub(crate) fn note_message(&mut self, id: Snowflake<GenericMarker>) -> bool {
        if self.last_message_id.is_some_and(|last| last >= id) {
            return false;
        }
        self.last_message_id = Some(id);
        true
    }

    pub(crate) fn same_apart_from_activity(&self, other: &Channel) -> bool {
        Channel {
            last_message_id: other.last_message_id,
            last_pin_timestamp: other.last_pin_timestamp,
            ..self.clone()
        } == *other
    }

    pub(crate) fn patch(&self, update: ChannelUpdate) -> Self {
        let mut next = self.clone();
        next.kind = update.kind.unwrap_or(next.kind);
        next.guild_id = update.guild_id.or(next.guild_id);
        if let Some(parent_id) = update.parent_id {
            next.parent_id = parent_id;
        }
        if let Some(name) = update.name {
            next.name = optional_text(name);
        }
        next.position = update.position.unwrap_or(next.position);
        if let Some(topic) = update.topic {
            next.topic = optional_text(topic);
        }
        next.nsfw = update.nsfw.unwrap_or(next.nsfw);
        next.rate_limit_per_user = update
            .rate_limit_per_user
            .unwrap_or(next.rate_limit_per_user);
        next.default_auto_archive_duration = update
            .default_auto_archive_duration
            .or(next.default_auto_archive_duration);
        if let Some(Some(id)) = update.last_message_id {
            next.note_message(id);
        }
        if let Some(pinned) = update.last_pin_timestamp {
            next.last_pin_timestamp = pinned;
        }
        if let Some(overwrites) = update.permission_overwrites {
            next.permission_overwrites = list(overwrites, overwrite);
        }
        if let Some(recipients) = update.recipients {
            next.recipients = recipients.iter().map(|user| user.id).collect();
        }
        if let Some(icon) = update.icon {
            next.icon = image(icon);
        }
        next.owner_id = update.owner_id.or(next.owner_id);
        next.flags = update.flags.unwrap_or(next.flags);
        next.message_request = update.is_message_request.unwrap_or(next.message_request);
        next.spam = update.is_spam.unwrap_or(next.spam);
        let counts = |info: Option<&ThreadInfo>| Counts {
            messages: update
                .message_count
                .or(info.and_then(|info| info.message_count)),
            members: update
                .member_count
                .or(info.and_then(|info| info.member_count)),
            total: update
                .total_message_sent
                .or(info.and_then(|info| info.total_message_sent)),
        };
        let tags = update
            .applied_tags
            .map(Vec::into_boxed_slice)
            .or_else(|| next.thread.as_deref().map(|info| info.applied_tags.clone()));
        let preview = update
            .member_ids_preview
            .map(Vec::into_boxed_slice)
            .or_else(|| {
                next.thread
                    .as_deref()
                    .map(|info| info.member_ids_preview.clone())
            });
        if let Some(metadata) = update.thread_metadata {
            let counts = counts(next.thread.as_deref());
            let member = next.thread.as_deref().and_then(|info| info.member);
            next.thread = Some(Box::new(thread_info(
                metadata,
                counts,
                member,
                preview.unwrap_or_default(),
                tags.unwrap_or_default(),
            )));
        } else if let Some(info) = next.thread.as_deref_mut() {
            let counts = counts(Some(info));
            (
                info.message_count,
                info.member_count,
                info.total_message_sent,
            ) = (counts.messages, counts.members, counts.total);
            if let Some(preview) = preview {
                info.member_ids_preview = preview;
            }
            if let Some(tags) = tags {
                info.applied_tags = tags;
            }
        }
        next.forum = is_forum(next.kind).then(|| {
            let mut settings = next
                .forum
                .take()
                .map(|settings| *settings)
                .unwrap_or_default();
            if let Some(tags) = update.available_tags {
                settings.tags = list(tags, forum_tag);
            }
            if let Some(emoji) = update.default_reaction_emoji {
                settings.default_reaction =
                    emoji.and_then(|emoji| tag_emoji(emoji.emoji_id, emoji.emoji_name));
            }
            if let Some(sort) = update.default_sort_order {
                settings.sort = forum_sort(sort);
            }
            if let Some(layout) = update.default_forum_layout {
                settings.layout = forum_layout(layout);
            }
            if let Some(setting) = update.default_tag_setting {
                settings.tag_matching = tag_matching(setting.as_deref());
            }
            if let Some(slowmode) = update.default_thread_rate_limit_per_user {
                settings.post_slowmode = slowmode;
            }
            if let Some(template) = update.template {
                settings.template = optional_text(template);
            }
            Box::new(settings)
        });
        next
    }
}

struct Counts {
    messages: Option<u32>,
    members: Option<u32>,
    total: Option<u32>,
}

fn thread_info(
    metadata: model::ThreadMetadata,
    counts: Counts,
    member: Option<ThreadMembership>,
    member_ids_preview: Box<[UserId]>,
    applied_tags: Box<[TagId]>,
) -> ThreadInfo {
    ThreadInfo {
        member,
        archived: metadata.archived,
        locked: metadata.locked,
        auto_archive_duration: metadata.auto_archive_duration,
        archive_timestamp: metadata.archive_timestamp,
        create_timestamp: metadata.create_timestamp,
        message_count: counts.messages,
        member_count: counts.members,
        member_ids_preview,
        applied_tags,
        total_message_sent: counts.total,
    }
}

fn is_forum(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia)
}

fn forum_tag(tag: model::ForumTag) -> ForumTag {
    ForumTag {
        id: tag.id,
        name: text(tag.name),
        moderated: tag.moderated,
        emoji: tag_emoji(tag.emoji_id, tag.emoji_name),
    }
}

fn tag_emoji(id: Option<EmojiId>, name: Option<String>) -> Option<TagEmoji> {
    id.map(TagEmoji::Custom)
        .or_else(|| optional_text(name).map(TagEmoji::Unicode))
}

// Discord's codes; anything else is its default.
fn forum_sort(code: Option<u8>) -> ForumSort {
    match code {
        Some(1) => ForumSort::CreationDate,
        _ => ForumSort::LatestActivity,
    }
}

fn forum_layout(code: Option<u8>) -> ForumLayout {
    match code {
        Some(2) => ForumLayout::Gallery,
        _ => ForumLayout::List,
    }
}

fn tag_matching(setting: Option<&str>) -> TagMatching {
    match setting {
        Some("match_all") => TagMatching::All,
        _ => TagMatching::Some,
    }
}

// A thread member's flags: `HAS_INTERACTED` (1) isn't a level.
const ALL_MESSAGES: u64 = 1 << 1;
const ONLY_MENTIONS: u64 = 1 << 2;
const NO_MESSAGES: u64 = 1 << 3;

impl ThreadMembership {
    // The official client's order (module 607508).
    pub(crate) fn from_wire(member: model::ThreadMember) -> Self {
        let level = if member.flags & ALL_MESSAGES != 0 {
            Some(NotificationLevel::AllMessages)
        } else if member.flags & ONLY_MENTIONS != 0 {
            Some(NotificationLevel::OnlyMentions)
        } else if member.flags & NO_MESSAGES != 0 {
            Some(NotificationLevel::Nothing)
        } else {
            None
        };
        Self {
            muted: member.muted,
            mute_ends: member.mute_config.and_then(|mute| mute.end_time),
            level,
            joined_at: member.join_timestamp,
        }
    }
}

fn overwrite(overwrite: model::PermissionOverwrite) -> PermissionOverwrite {
    PermissionOverwrite {
        id: overwrite.id,
        kind: overwrite.kind,
        allow: overwrite.allow,
        deny: overwrite.deny,
    }
}

pub(crate) type Intern<'a> = &'a mut dyn FnMut(model::User) -> Arc<User>;

impl Message {
    pub(crate) fn from_wire(message: Admitted, intern: Intern<'_>) -> Self {
        Self::converted(message.into_inner(), intern)
    }

    // The preparer's copy is converted outside the store and never kept: nothing admits it.
    pub(crate) fn for_preparer(message: model::Message, intern: Intern<'_>) -> Self {
        Self::converted(message, intern)
    }

    // Without the message it refers to, which the windows keep apart.
    fn converted(message: model::Message, intern: Intern<'_>) -> Self {
        Self {
            id: message.id,
            channel_id: message.channel_id,
            kind: message.kind,
            author: intern(message.author),
            webhook_id: message.webhook_id,
            content: text(message.content),
            timestamp: message.timestamp,
            edited_timestamp: message.edited_timestamp,
            flags: message.flags,
            pinned: message.pinned,
            tts: message.tts,
            mention_everyone: message.mention_everyone,
            mentions: list(message.mentions, &mut *intern),
            mention_roles: message.mention_roles.into_boxed_slice(),
            attachments: list(message.attachments, attachment),
            embeds: list(message.embeds, embed),
            stickers: list(message.sticker_items, sticker),
            reactions: super::reactions::reactions(message.reactions),
            reference: message.message_reference.map(|reference| {
                Box::new(MessageReference {
                    kind: reference.kind,
                    message_id: reference.message_id,
                    channel_id: reference.channel_id,
                    guild_id: reference.guild_id,
                })
            }),
            delivery: Delivery::Sent,
            system: SystemData {
                call: message.call.map(call),
                role_subscription: message.role_subscription_data.map(|data| RoleSubscription {
                    tier_name: text(data.tier_name),
                    total_months_subscribed: data.total_months_subscribed,
                    is_renewal: data.is_renewal,
                }),
                purchased_product: message
                    .purchase_notification
                    .and_then(|notification| notification.guild_product_purchase)
                    .map(|purchase| text(purchase.product_name)),
                actor: message.actor.map(&mut *intern),
                application_name: message
                    .application
                    .map(|application| text(application.name)),
            }
            .boxed(),
        }
    }

    pub(crate) fn pending(
        id: MessageId,
        channel_id: ChannelId,
        author: Arc<User>,
        content: String,
        unix_millis: i64,
    ) -> Self {
        Self {
            id,
            channel_id,
            kind: model::MessageType::Default,
            author,
            webhook_id: None,
            content: text(content),
            timestamp: Timestamp::from_unix_millis(unix_millis),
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
            delivery: Delivery::Pending,
            system: None,
        }
    }

    // Shaped as the official client's optimistic reply; `pinged` is the target's author.
    pub(crate) fn answering(
        mut self,
        target: MessageId,
        pinged: Option<Arc<User>>,
        guild: Option<model::GuildId>,
    ) -> Self {
        self.kind = model::MessageType::Reply;
        self.reference = Some(Box::new(MessageReference {
            kind: model::MessageReferenceType::Default,
            message_id: Some(target),
            channel_id: Some(self.channel_id),
            guild_id: guild,
        }));
        self.mentions = pinged.into_iter().collect();
        self
    }

    pub(crate) fn patch(&self, update: MessageUpdate, intern: Intern<'_>) -> Self {
        let mut next = self.clone();
        next.kind = update.kind.unwrap_or(next.kind);
        if let Some(author) = update.author {
            next.author = intern(author);
        }
        next.webhook_id = update.webhook_id.or(next.webhook_id);
        if let Some(content) = update.content {
            next.content = text(content);
        }
        if let Some(edited) = update.edited_timestamp {
            next.edited_timestamp = edited;
        }
        next.mention_everyone = update.mention_everyone.unwrap_or(next.mention_everyone);
        if let Some(mentions) = update.mentions {
            next.mentions = list(mentions, &mut *intern);
        }
        if let Some(roles) = update.mention_roles {
            next.mention_roles = roles.into_boxed_slice();
        }
        if let Some(attachments) = update.attachments {
            next.attachments = list(attachments, attachment);
        }
        if let Some(embeds) = update.embeds {
            next.embeds = list(embeds, embed);
        }
        if let Some(stickers) = update.sticker_items {
            next.stickers = list(stickers, sticker);
        }
        next.pinned = update.pinned.unwrap_or(next.pinned);
        next.flags = update.flags.unwrap_or(next.flags);
        if let Some(ended) = update.call {
            let mut system = next.system.take().map(|system| *system).unwrap_or_default();
            system.call = Some(call(ended));
            next.system = system.boxed();
        }
        next
    }
}

fn call(call: model::MessageCall) -> Call {
    Call {
        participants: call.participants.into_boxed_slice(),
        ended_timestamp: call.ended_timestamp,
    }
}

fn attachment(attachment: model::Attachment) -> Attachment {
    Attachment {
        id: attachment.id,
        filename: text(attachment.filename),
        title: optional_text(attachment.title),
        description: optional_text(attachment.description),
        content_type: optional_text(attachment.content_type),
        size: attachment.size,
        url: text(attachment.url),
        proxy_url: text(attachment.proxy_url),
        width: attachment.width,
        height: attachment.height,
        flags: attachment.flags,
        placeholder: attachment
            .placeholder
            .filter(|_| attachment.placeholder_version == Some(1))
            .map(text),
        content_scan_version: attachment.content_scan_version,
    }
}

fn embed(embed: model::Embed) -> Embed {
    let media = |media: model::EmbedMedia| EmbedMedia {
        url: text(media.url),
        proxy_url: optional_text(media.proxy_url),
        width: media.width,
        height: media.height,
        flags: media.flags,
        placeholder: media
            .placeholder
            .filter(|_| media.placeholder_version == Some(1))
            .map(text),
    };
    Embed {
        kind: optional_text(embed.kind),
        title: optional_text(embed.title),
        description: optional_text(embed.description),
        url: optional_text(embed.url),
        timestamp: embed.timestamp,
        color: embed.color,
        author: embed.author.map(|author| EmbedAuthor {
            name: text(author.name),
            url: optional_text(author.url),
            proxy_icon_url: optional_text(author.proxy_icon_url),
        }),
        provider: embed.provider.map(|provider| EmbedProvider {
            name: optional_text(provider.name),
            url: optional_text(provider.url),
        }),
        footer: embed.footer.map(|footer| EmbedFooter {
            text: text(footer.text),
            proxy_icon_url: optional_text(footer.proxy_icon_url),
        }),
        image: embed.image.map(media),
        thumbnail: embed.thumbnail.map(media),
        video: embed.video.map(media),
        fields: list(embed.fields, |field| EmbedField {
            name: text(field.name),
            value: text(field.value),
            inline: field.inline,
        }),
        flags: embed.flags,
        content_scan_version: embed.content_scan_version,
    }
}

fn sticker(sticker: model::StickerItem) -> Sticker {
    Sticker {
        id: sticker.id,
        name: text(sticker.name),
        format: sticker.format_type,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde::de::DeserializeOwned;
    use serde_json::Value;

    use super::*;
    use crate::gateway::{GatewayGuild, Ready};
    use crate::model::{self, ChannelType, MessageType, Permissions, PremiumType, Snowflake};
    use crate::state::types::{Channel, CurrentUser, Guild, ImageHash, Member, Message, User};

    #[track_caller]
    fn parse<T: DeserializeOwned>(json: &str) -> T {
        serde_json::from_str(json).unwrap_or_else(|err| panic!("failed to parse: {err}"))
    }

    #[track_caller]
    fn edited<T: DeserializeOwned>(json: &str, edit: impl FnOnce(&mut Value)) -> T {
        let mut value: Value = parse(json);
        edit(&mut value);
        parse(&value.to_string())
    }

    fn ready() -> Ready {
        let value: Value = parse(include_str!("../../tests/fixtures/ready.json"));
        parse(&value["d"].to_string())
    }

    fn new_arc(user: model::User) -> Arc<User> {
        Arc::new(User::from_wire(user))
    }

    #[test]
    fn discriminators_parse() {
        let user = |discriminator: &str| {
            User::from_wire(edited(
                include_str!("../../tests/fixtures/user.json"),
                |value| value["discriminator"] = discriminator.into(),
            ))
        };

        assert_eq!(user("0").discriminator, Discriminator::Migrated);
        assert_eq!(user("0000").discriminator, Discriminator::Zeros);
        assert_eq!(user("1234").discriminator, Discriminator::Tag(1234));
        assert_eq!(user("0005").discriminator, Discriminator::Tag(5));
        assert_eq!(user("abc").discriminator, Discriminator::Migrated);
        assert_eq!(user("10000").discriminator, Discriminator::Migrated);
        assert_eq!(user("").discriminator, Discriminator::Migrated);
    }

    #[test]
    fn the_current_user_converts() {
        let current = CurrentUser::from_wire(ready().user);

        assert_eq!(current.user.id, Snowflake::new(100_000_000_000_000_001));
        assert_eq!(&*current.user.username, "akari_tester");
        assert_eq!(current.premium_type, PremiumType::None);
        assert!(current.verified);
    }

    #[test]
    fn a_ready_guild_converts() {
        let GatewayGuild::Available(wire) = ready().guilds.remove(0) else {
            panic!("expected an available guild");
        };

        let guild = Guild::from_wire(*wire);

        assert_eq!(guild.id, Snowflake::new(200_000_000_000_000_001));
        assert_eq!(&*guild.name, "Akari ✨ Lab");
        assert_eq!(
            guild.owner_id,
            Some(Snowflake::new(100_000_000_000_000_001))
        );
        assert_eq!(guild.roles.len(), 2);
        assert_eq!(guild.roles[0].id, Snowflake::new(200_000_000_000_000_001));
        assert_eq!(guild.roles[0].permissions, Permissions(104_324_673));
        assert_eq!(&*guild.roles[1].name, "Moderators");
    }

    #[test]
    fn roles_take_their_color_from_colors_first() {
        let role: model::Role = parse(
            r#"{"id": "1", "position": 1, "permissions": "0", "color": 5, "colors": {"primary_color": 7}}"#,
        );
        let legacy: model::Role =
            parse(r#"{"id": "1", "position": 1, "permissions": "0", "color": 5}"#);

        assert_eq!(Role::from_wire(role).color, 7);
        assert_eq!(Role::from_wire(legacy).color, 5);
    }

    #[test]
    fn guild_channels_get_their_guild_id() {
        let wire: model::Channel =
            parse(include_str!("../../tests/fixtures/channel_guild_text.json"));
        let mut without = wire.clone();
        without.guild_id = None;

        let guild = Snowflake::new(200_000_000_000_000_009);
        assert_eq!(
            Channel::from_wire(without, Some(guild)).guild_id,
            Some(guild)
        );
        assert_eq!(
            Channel::from_wire(wire, Some(guild)).guild_id,
            Some(Snowflake::new(200_000_000_000_000_001))
        );
    }

    #[test]
    fn a_thread_converts_with_its_metadata() {
        let thread = Channel::from_wire(
            parse(include_str!("../../tests/fixtures/channel_thread.json")),
            None,
        );

        assert_eq!(thread.kind, ChannelType::PublicThread);
        assert_eq!(
            thread.parent_id,
            Some(Snowflake::new(300_000_000_000_000_002))
        );
        let info = thread.thread.unwrap();
        assert_eq!(info.auto_archive_duration, 1440);
        assert_eq!(info.message_count, Some(12));
        assert!(!info.archived);
    }

    #[test]
    fn a_dm_keeps_recipient_ids() {
        let dm = Channel::from_wire(
            parse(include_str!("../../tests/fixtures/channel_dm.json")),
            None,
        );
        let ready_dm = Channel::from_wire(ready().private_channels.remove(1), None);

        assert_eq!(dm.kind, ChannelType::Dm);
        assert_eq!(dm.recipients.len(), 1);
        assert_eq!(
            &*ready_dm.recipients,
            [
                Snowflake::new(100_000_000_000_000_002),
                Snowflake::new(100_000_000_000_000_003)
            ]
        );
        assert_eq!(ready_dm.name.as_deref(), Some("Weekend plans"));
    }

    #[test]
    fn a_member_converts() {
        let wire = ready().merged_members.remove(0).remove(0);
        let guild = Snowflake::new(200_000_000_000_000_001);

        let member = Member::from_wire(guild, wire);

        assert_eq!(member.guild_id, guild);
        assert_eq!(member.nick.as_deref(), Some("Tester"));
        assert_eq!(&*member.roles, [Snowflake::new(500_000_000_000_000_002)]);
    }

    #[test]
    fn a_message_converts_with_its_reference_alone() {
        let fixture = include_str!("../../tests/fixtures/message_reply.json");

        let reply = Message::from_wire(parse::<model::Message>(fixture).into(), &mut new_arc);

        assert_eq!(reply.kind, MessageType::Reply);
        assert_eq!(
            reply.replied_to(),
            Some((
                Snowflake::new(300_000_000_000_000_002),
                Snowflake::new(400_000_000_000_000_001)
            ))
        );
    }

    #[test]
    fn a_message_converts_its_parts() {
        let message = Message::from_wire(
            parse::<model::Message>(include_str!("../../tests/fixtures/message.json")).into(),
            &mut new_arc,
        );

        assert_eq!(&*message.author.username, "mira");
        assert_eq!(
            message.author.avatar,
            Some(ImageHash::parse("0123456789abcdef0123456789abcdef"))
        );
        assert_eq!(&*message.attachments[0].filename, "screenshot.png");
        assert_eq!(message.embeds[0].title.as_deref(), Some("Akari 0.1"));
        assert_eq!(message.mentions.len(), 1);
        assert_eq!(message.stickers.len(), 1);
    }

    // An embed's cover needs its flags and scan; its media boxes their placeholders.
    #[test]
    fn an_embed_keeps_its_flags_scan_and_placeholders() {
        let embed = |edit: fn(&mut Value)| {
            let message = Message::from_wire(
                edited::<model::Message>(
                    include_str!("../../tests/fixtures/message.json"),
                    |value| {
                        edit(&mut value["embeds"][0]);
                    },
                )
                .into(),
                &mut new_arc,
            );
            message.embeds[0].clone()
        };

        let shown = embed(|value| {
            value["flags"] = 16.into();
            value["thumbnail"]["flags"] = 32.into();
            value["thumbnail"]["placeholder"] = "3PcNNYSFeXh/d3eld0iHZoZgVwh2".into();
            value["thumbnail"]["placeholder_version"] = 1.into();
        });
        assert_eq!(shown.flags, 16);
        assert_eq!(shown.content_scan_version, Some(2));
        let thumbnail = shown.thumbnail.unwrap();
        assert_eq!(thumbnail.flags, 32);
        assert_eq!(
            thumbnail.placeholder.as_deref(),
            Some("3PcNNYSFeXh/d3eld0iHZoZgVwh2")
        );
        let newer = embed(|value| {
            value["thumbnail"]["placeholder"] = "x".into();
            value["thumbnail"]["placeholder_version"] = 2.into();
        });
        assert_eq!(newer.thumbnail.unwrap().placeholder, None);
        let unscanned = embed(|value| {
            value
                .as_object_mut()
                .unwrap()
                .remove("content_scan_version");
        });
        assert_eq!(unscanned.content_scan_version, None);
    }

    // Its box needs the placeholder before the file and the scan's version for its cover.
    #[test]
    fn an_attachment_keeps_its_placeholder_title_and_scan() {
        let attachment = |edit: fn(&mut Value)| {
            let message = Message::from_wire(
                edited::<model::Message>(
                    include_str!("../../tests/fixtures/message.json"),
                    |value| {
                        edit(&mut value["attachments"][0]);
                    },
                )
                .into(),
                &mut new_arc,
            );
            message.attachments[0].clone()
        };

        let shown = attachment(|value| value["title"] = "screenshot".into());
        assert_eq!(
            shown.placeholder.as_deref(),
            Some("3PcNNYSFeXh/d3eld0iHZoZgVwh2")
        );
        assert_eq!(shown.title.as_deref(), Some("screenshot"));
        assert_eq!(shown.content_scan_version, Some(2));
        // Only version 1 is a thumbhash Akari decodes.
        let newer = attachment(|value| value["placeholder_version"] = 2.into());
        assert_eq!(newer.placeholder, None);
        let unversioned = attachment(|value| {
            value.as_object_mut().unwrap().remove("placeholder_version");
        });
        assert_eq!(unversioned.placeholder, None);
        let unscanned = attachment(|value| {
            value
                .as_object_mut()
                .unwrap()
                .remove("content_scan_version");
        });
        assert_eq!(unscanned.content_scan_version, None);
    }

    #[test]
    fn authors_and_mentions_go_through_the_interner() {
        let mut seen = Vec::new();
        Message::from_wire(
            parse::<model::Message>(include_str!("../../tests/fixtures/message.json")).into(),
            &mut |user: model::User| {
                seen.push(user.id);
                new_arc(user)
            },
        );

        assert_eq!(
            seen,
            [
                Snowflake::new(100_000_000_000_000_002),
                Snowflake::new(100_000_000_000_000_001)
            ]
        );
    }

    fn general() -> Channel {
        Channel::from_wire(
            parse(include_str!("../../tests/fixtures/channel_guild_text.json")),
            None,
        )
    }

    #[test]
    fn a_channel_patch_keeps_missing_fields_and_clears_null_ones() {
        let channel = general();
        assert!(channel.topic.is_some());

        let kept = channel.patch(parse(r#"{"id": "300000000000000002", "name": "renamed"}"#));
        let cleared = channel.patch(parse(
            r#"{"id": "300000000000000002", "topic": null, "permission_overwrites": []}"#,
        ));

        assert_eq!(kept.name.as_deref(), Some("renamed"));
        assert_eq!(kept.topic, channel.topic);
        assert_eq!(kept.permission_overwrites, channel.permission_overwrites);
        assert_eq!(cleared.topic, None);
        assert!(cleared.permission_overwrites.is_empty());
        assert_eq!(cleared.name, channel.name);
    }

    #[test]
    fn a_thread_patch_updates_its_metadata() {
        let thread = Channel::from_wire(
            parse(include_str!("../../tests/fixtures/channel_thread.json")),
            None,
        );

        let archived = thread.patch(parse(
            r#"{"id": "300000000000000020", "thread_metadata": {"archived": true, "auto_archive_duration": 60, "archive_timestamp": "2024-03-02T08:30:00.000000+00:00", "locked": true}}"#,
        ));
        let counted = thread.patch(parse(
            r#"{"id": "300000000000000020", "message_count": 13}"#,
        ));

        let info = archived.thread.unwrap();
        assert!(info.archived && info.locked);
        assert_eq!(info.message_count, Some(12));
        assert_eq!(counted.thread.unwrap().message_count, Some(13));
    }

    // The age gate's "not old enough" variant hangs on an explicit false only.
    #[test]
    fn the_current_user_keeps_whether_age_restricted_content_is_allowed() {
        let current = |allowed: Value| {
            let mut user = ready().user;
            user.nsfw_allowed = serde_json::from_value(allowed).unwrap();
            CurrentUser::from_wire(user)
        };

        assert_eq!(current(Value::Bool(true)).nsfw_allowed, Some(true));
        assert_eq!(current(Value::Bool(false)).nsfw_allowed, Some(false));
        assert_eq!(current(Value::Null).nsfw_allowed, None);
        let known = current(Value::Bool(true));
        let changed = known.patch(parse(r#"{"id": "1", "nsfw_allowed": false}"#));
        assert_eq!(changed.nsfw_allowed, Some(false));
        let cleared = known.patch(parse(r#"{"id": "1", "nsfw_allowed": null}"#));
        assert_eq!(cleared.nsfw_allowed, None);
        let kept = known.patch(parse(r#"{"id": "1", "username": "x"}"#));
        assert_eq!(kept.nsfw_allowed, Some(true));
    }

    // The owner's content level gates every channel (module 260509): explicit (1) and
    // age-restricted (3); `nsfw_level` only behind an experiment that's off.
    #[test]
    fn a_guild_is_age_restricted_by_its_owners_content_level() {
        let guild = |level: Value| {
            let GatewayGuild::Available(wire) = edited::<Ready>(
                &parse::<Value>(include_str!("../../tests/fixtures/ready.json"))["d"].to_string(),
                |value| value["guilds"][0]["properties"]["owner_configured_content_level"] = level,
            )
            .guilds
            .remove(0) else {
                panic!("expected an available guild");
            };
            Guild::from_wire(*wire)
        };

        assert!(guild(1.into()).age_restricted);
        assert!(guild(3.into()).age_restricted);
        assert!(!guild(0.into()).age_restricted);
        assert!(!guild(2.into()).age_restricted);
        assert!(!guild(Value::Null).age_restricted);
        let open = guild(0.into());
        let restricted = open.patch(parse(
            r#"{"id": "200000000000000001", "owner_configured_content_level": 3}"#,
        ));
        assert!(restricted.age_restricted);
        let renamed = restricted.patch(parse(r#"{"id": "200000000000000001", "name": "R"}"#));
        assert!(renamed.age_restricted);
        assert!(!restricted.shows_the_same(&open));
    }

    #[test]
    fn a_guild_patch_keeps_roles_unless_sent() {
        let GatewayGuild::Available(wire) = ready().guilds.remove(0) else {
            panic!("expected an available guild");
        };
        let guild = Guild::from_wire(*wire);

        let renamed = guild.patch(parse(
            r#"{"id": "200000000000000001", "name": "Renamed", "icon": null}"#,
        ));
        let reroled = guild.patch(parse(
            r#"{"id": "200000000000000001", "roles": [{"id": "200000000000000001", "position": 0, "permissions": "0"}]}"#,
        ));

        assert_eq!(&*renamed.name, "Renamed");
        assert_eq!(renamed.icon, None);
        assert!(Arc::ptr_eq(&renamed.roles, &guild.roles));
        assert_eq!(renamed.member_count, guild.member_count);
        assert_eq!(reroled.roles.len(), 1);
        assert_eq!(reroled.name, guild.name);
    }

    #[test]
    fn a_member_patch_keeps_missing_fields_and_clears_null_ones() {
        let member = Member::from_wire(
            Snowflake::new(200_000_000_000_000_001),
            ready().merged_members.remove(0).remove(0),
        );
        let fixture = include_str!("../../tests/fixtures/guild_member_update.json");

        let timed_out = member.patch(parse(fixture));
        let cleared = member.patch(edited(fixture, |value| value["nick"] = Value::Null));

        assert_eq!(timed_out.nick, member.nick);
        assert!(timed_out.communication_disabled_until.is_some());
        assert_eq!(cleared.nick, None);
    }

    #[test]
    fn a_user_patch_updates_the_current_user() {
        let current = CurrentUser::from_wire(ready().user);

        let updated = current.patch(parse(include_str!("../../tests/fixtures/user_update.json")));
        let renamed = current.patch(parse(
            r#"{"id": "100000000000000001", "username": "new_name"}"#,
        ));

        assert_eq!(updated.user.global_name.as_deref(), Some("Akari"));
        assert!(
            updated
                .user
                .avatar
                .as_ref()
                .is_some_and(ImageHash::is_animated)
        );
        assert_eq!(updated.premium_type, PremiumType::Tier2);
        assert_eq!(&*renamed.user.username, "new_name");
        assert_eq!(renamed.user.global_name, current.user.global_name);
    }

    #[test]
    fn an_embeds_only_message_patch_keeps_the_content() {
        let message = Message::from_wire(
            parse::<model::Message>(include_str!("../../tests/fixtures/message.json")).into(),
            &mut new_arc,
        );

        let unfurled = message.patch(
            parse(
                r#"{"id": "400000000000000001", "channel_id": "300000000000000002", "embeds": []}"#,
            ),
            &mut new_arc,
        );
        let edited_message = message.patch(
            parse(include_str!("../../tests/fixtures/message_update.json")),
            &mut new_arc,
        );

        assert_eq!(unfurled.content, message.content);
        assert!(unfurled.embeds.is_empty());
        assert!(Arc::ptr_eq(&unfurled.author, &message.author));
        assert!(edited_message.content.ends_with("(fixed link)"));
        assert!(edited_message.edited_timestamp.is_some());
    }

    // A message's rare system data costs a plain message one pointer.
    #[test]
    fn a_plain_message_carries_no_system_data() {
        let plain = Message::from_wire(
            parse::<model::Message>(include_str!("../../tests/fixtures/message.json")).into(),
            &mut new_arc,
        );

        assert_eq!(plain.system, None);
    }

    fn system_message(kind: u8, field: &str, data: Value) -> Message {
        Message::from_wire(
            edited::<model::Message>(include_str!("../../tests/fixtures/message.json"), |value| {
                value["type"] = kind.into();
                value[field] = data;
            })
            .into(),
            &mut new_arc,
        )
    }

    #[test]
    fn a_call_message_keeps_its_call() {
        let message = system_message(
            3,
            "call",
            serde_json::json!({"participants": ["100000000000000001"], "ended_timestamp": null}),
        );

        let call = message
            .system
            .as_deref()
            .and_then(|s| s.call.as_ref())
            .unwrap();
        assert_eq!(
            &*call.participants,
            [Snowflake::new(100_000_000_000_000_001)]
        );
        assert_eq!(call.ended_timestamp, None);
    }

    // Discord edits the CALL message when the call ends.
    #[test]
    fn an_update_brings_the_calls_end() {
        let running = system_message(
            3,
            "call",
            serde_json::json!({"participants": ["100000000000000001"]}),
        );

        let ended = running.patch(
            parse(
                r#"{"id": "400000000000000001", "channel_id": "300000000000000002",
                    "call": {"participants": ["100000000000000001", "100000000000000002"],
                             "ended_timestamp": "2024-03-01T08:40:00.250000+00:00"}}"#,
            ),
            &mut new_arc,
        );
        let untouched = ended.patch(
            parse(r#"{"id": "400000000000000001", "channel_id": "300000000000000002"}"#),
            &mut new_arc,
        );

        let call = ended
            .system
            .as_deref()
            .and_then(|s| s.call.as_ref())
            .unwrap();
        assert_eq!(call.participants.len(), 2);
        assert_eq!(
            call.ended_timestamp.map(Timestamp::unix_millis),
            Some(1_709_282_400_250)
        );
        assert_eq!(untouched.system, ended.system);
    }

    #[test]
    fn a_subscription_and_a_purchase_convert() {
        let subscription = system_message(
            25,
            "role_subscription_data",
            serde_json::json!({"tier_name": "Gold", "total_months_subscribed": 3, "is_renewal": true}),
        );
        let purchase = system_message(
            44,
            "purchase_notification",
            serde_json::json!({"type": 0, "guild_product_purchase": {"listing_id": "1", "product_name": "Badge"}}),
        );

        let data = subscription
            .system
            .as_deref()
            .and_then(|s| s.role_subscription.as_ref())
            .unwrap();
        assert_eq!(&*data.tier_name, "Gold");
        assert_eq!(data.total_months_subscribed, 3);
        assert!(data.is_renewal);
        let product = purchase
            .system
            .as_deref()
            .and_then(|s| s.purchased_product.as_deref());
        assert_eq!(product, Some("Badge"));
        assert_eq!(
            subscription.system.as_deref().and_then(|s| s.call.as_ref()),
            None
        );
    }

    #[test]
    fn a_bot_joins_actor_and_an_apps_name_convert() {
        let mut seen = Vec::new();
        let join = Message::from_wire(
            edited::<model::Message>(include_str!("../../tests/fixtures/message.json"), |value| {
                value["type"] = 7.into();
                value["actor"] = serde_json::json!(
                    {"id": "100000000000000003", "username": "ray", "discriminator": "0"}
                );
            })
            .into(),
            &mut |user: model::User| {
                seen.push(user.id);
                new_arc(user)
            },
        );
        let upgrade = system_message(
            32,
            "application",
            serde_json::json!({"id": "1", "name": "Akari Bot"}),
        );

        assert_eq!(
            join.system
                .as_deref()
                .and_then(|s| s.actor.as_deref())
                .map(|user| &*user.username),
            Some("ray")
        );
        assert!(seen.contains(&Snowflake::new(100_000_000_000_000_003)));
        assert_eq!(
            upgrade
                .system
                .as_deref()
                .and_then(|s| s.application_name.as_deref()),
            Some("Akari Bot")
        );
    }
}
