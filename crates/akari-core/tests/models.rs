use std::collections::{BTreeSet, HashSet};

use akari_core::model::{
    Channel, ChannelMarker, ChannelType, CurrentUser, GenericMarker, Guild, GuildMarker,
    GuildMember, Message, MessageNotificationLevel, MessageReferenceType, MessageType, Nonce,
    NsfwLevel, OverwriteType, PartialEmoji, PermissionOverwrite, Permissions, PremiumTier,
    PremiumType, ReactionCountDetails, Role, RoleColors, RoleMarker, Snowflake, StickerFormatType,
    ThreadSearchResults, Timestamp, User, UserMarker,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[track_caller]
fn parse<T: DeserializeOwned>(json: &str) -> T {
    serde_json::from_str(json).unwrap_or_else(|err| panic!("failed to parse: {err}"))
}

#[test]
fn ids_parse_from_strings_and_integers() {
    assert_eq!(
        parse::<Snowflake<UserMarker>>(r#""100000000000000001""#),
        Snowflake::new(100_000_000_000_000_001)
    );
    assert_eq!(parse::<Snowflake<GuildMarker>>("373").get(), 373);
    assert_eq!(
        parse::<Snowflake<ChannelMarker>>(r#""18446744073709551615""#).get(),
        u64::MAX
    );
}

#[test]
fn values_that_are_not_ids_are_rejected() {
    for json in [r#""abc""#, r#""""#, "-1", "1.5", "null"] {
        assert!(
            serde_json::from_str::<Snowflake<UserMarker>>(json).is_err(),
            "{json} parsed"
        );
    }
}

#[test]
fn ids_are_ordered_hashable_and_castable() {
    let guild: Snowflake<GuildMarker> = Snowflake::new(200_000_000_000_000_001);
    let everyone: Snowflake<RoleMarker> = guild.cast();
    assert_eq!(everyone.get(), guild.get());

    let sorted: BTreeSet<Snowflake<UserMarker>> =
        [Snowflake::new(3), Snowflake::new(1), Snowflake::new(2)].into();
    assert_eq!(
        sorted.into_iter().map(Snowflake::get).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let unique: HashSet<Snowflake<UserMarker>> = [Snowflake::new(1), Snowflake::new(1)].into();
    assert_eq!(unique.len(), 1);
}

#[test]
fn timestamps_parse_with_and_without_fraction() {
    let precise: Timestamp = parse(r#""2023-02-17T19:52:19.184000+00:00""#);
    let whole: Timestamp = parse(r#""2023-02-17T09:22:28+00:00""#);

    assert_eq!(precise.unix_millis(), 1_676_663_539_184);
    assert_eq!(whole.unix_millis(), 1_676_625_748_000);
}

#[test]
fn values_that_are_not_timestamps_are_rejected() {
    for json in [r#""yesterday""#, r#""2023-02-17""#, "1676625748"] {
        assert!(
            serde_json::from_str::<Timestamp>(json).is_err(),
            "{json} parsed"
        );
    }
}

#[test]
fn permissions_parse_from_strings() {
    assert_eq!(
        parse::<Permissions>(r#""110917634608832""#),
        Permissions(110_917_634_608_832)
    );
}

#[test]
fn user_parses() {
    let user: User = parse(include_str!("fixtures/user.json"));

    assert_eq!(user.id, Snowflake::new(100_000_000_000_000_002));
    assert_eq!(user.username, "mira");
    assert_eq!(user.discriminator, "0");
    assert_eq!(user.global_name.as_deref(), Some("Mira"));
    assert_eq!(
        user.avatar.as_deref(),
        Some("0123456789abcdef0123456789abcdef")
    );
    assert_eq!(user.accent_color, Some(5_793_266));
    assert_eq!(user.public_flags, 64);
    assert!(!user.bot);
    let decoration = user.avatar_decoration_data.unwrap();
    assert_eq!(decoration.sku_id, Snowflake::new(900_000_000_000_000_001));
    assert_eq!(decoration.expires_at, None);
    let tag = user.primary_guild.unwrap();
    assert_eq!(
        tag.identity_guild_id,
        Some(Snowflake::new(200_000_000_000_000_001))
    );
    assert_eq!(tag.tag.as_deref(), Some("AKRI"));
}

#[test]
fn webhook_author_without_optional_fields_parses() {
    let user: User = parse(
        r#"{"id": "100000000000000099", "username": "Release Bot", "avatar": null,
            "discriminator": "0000", "bot": true}"#,
    );

    assert_eq!(user.global_name, None);
    assert_eq!(user.avatar, None);
    assert_eq!(user.primary_guild, None);
    assert_eq!(user.public_flags, 0);
    assert!(user.bot);
}

#[test]
fn current_user_parses() {
    let me: CurrentUser = parse(include_str!("fixtures/current_user.json"));

    assert_eq!(me.user.id, Snowflake::new(100_000_000_000_000_001));
    assert_eq!(me.user.username, "akari_tester");
    assert_eq!(me.premium_type, PremiumType::Tier2);
    assert_eq!(me.nsfw_allowed, Some(true));
    assert!(me.mfa_enabled);
    assert!(me.verified);
    assert_eq!(me.flags, 96);
}

#[test]
fn current_user_with_only_required_fields_parses() {
    let me: CurrentUser = parse(r#"{"id": "100000000000000001", "username": "akari_tester"}"#);

    assert_eq!(me.premium_type, PremiumType::None);
    assert_eq!(me.nsfw_allowed, None);
    assert!(!me.verified);
    assert_eq!(me.flags, 0);
}

#[test]
fn guild_text_channel_parses() {
    let channel: Channel = parse(include_str!("fixtures/channel_guild_text.json"));

    assert_eq!(channel.id, Snowflake::new(300_000_000_000_000_002));
    assert_eq!(channel.kind, ChannelType::GuildText);
    assert_eq!(
        channel.guild_id,
        Some(Snowflake::new(200_000_000_000_000_001))
    );
    assert_eq!(
        channel.parent_id,
        Some(Snowflake::new(300_000_000_000_000_001))
    );
    assert_eq!(channel.name.as_deref(), Some("general"));
    assert_eq!(channel.topic.as_deref(), Some("Anything goes"));
    assert_eq!(channel.position, Some(1));
    assert_eq!(channel.rate_limit_per_user, Some(2));
    assert_eq!(
        channel.last_pin_timestamp.map(Timestamp::unix_millis),
        Some(1_676_625_748_000)
    );
    assert_eq!(
        channel.permission_overwrites,
        [
            PermissionOverwrite {
                id: Snowflake::new(200_000_000_000_000_001),
                kind: OverwriteType::Role,
                allow: Permissions(0),
                deny: Permissions(2048),
            },
            PermissionOverwrite {
                id: Snowflake::new(100_000_000_000_000_002),
                kind: OverwriteType::Member,
                allow: Permissions(2048),
                deny: Permissions(0),
            },
        ]
    );
    assert_eq!(channel.default_auto_archive_duration, Some(10080));
}

#[test]
fn a_default_archive_duration_in_another_shape_is_dropped() {
    let mut value: Value =
        serde_json::from_str(include_str!("fixtures/channel_guild_text.json")).unwrap();
    value["default_auto_archive_duration"] = json!("a week");

    let channel: Channel = parse(&value.to_string());

    assert_eq!(channel.default_auto_archive_duration, None);
    assert_eq!(channel.name.as_deref(), Some("general"));
}

#[test]
fn dm_channel_parses() {
    let channel: Channel = parse(include_str!("fixtures/channel_dm.json"));

    assert_eq!(channel.kind, ChannelType::Dm);
    assert_eq!(channel.guild_id, None);
    assert_eq!(channel.name, None);
    assert_eq!(channel.position, None);
    assert_eq!(channel.recipients.len(), 1);
    assert_eq!(channel.recipients[0].username, "mira");
    assert!(channel.recipient_ids.is_empty());
    assert!(!channel.is_message_request);
}

#[test]
fn thread_parses() {
    let channel: Channel = parse(include_str!("fixtures/channel_thread.json"));

    assert_eq!(channel.kind, ChannelType::PublicThread);
    assert_eq!(
        channel.parent_id,
        Some(Snowflake::new(300_000_000_000_000_002))
    );
    assert_eq!(
        channel.owner_id,
        Some(Snowflake::new(100_000_000_000_000_002))
    );
    assert_eq!(channel.message_count, Some(12));
    let metadata = channel.thread_metadata.unwrap();
    assert!(!metadata.archived);
    assert_eq!(metadata.auto_archive_duration, 1440);
    assert_eq!(metadata.archive_timestamp.unix_millis(), 1_709_281_800_250);
    assert_eq!(metadata.invitable, None);
}

#[test]
fn forum_last_message_id_holds_a_thread_id() {
    let forum: Channel = parse(
        r#"{"id": "300000000000000030", "type": 15, "last_message_id": "300000000000000031"}"#,
    );
    let last: Option<Snowflake<GenericMarker>> = forum.last_message_id;

    assert_eq!(forum.kind, ChannelType::GuildForum);
    assert_eq!(
        last.map(Snowflake::cast::<ChannelMarker>),
        Some(Snowflake::new(300_000_000_000_000_031))
    );
}

#[test]
fn unknown_channel_type_is_kept() {
    let channel: Channel = parse(r#"{"id": "300000000000000099", "type": 99}"#);

    assert_eq!(channel.kind, ChannelType::Unknown(99));
}

#[test]
fn guild_properties_parse() {
    let guild: Guild = parse(include_str!("fixtures/guild.json"));

    assert_eq!(guild.id, Snowflake::new(200_000_000_000_000_001));
    assert_eq!(guild.name, "Akari Lab");
    assert_eq!(
        guild.owner_id,
        Some(Snowflake::new(100_000_000_000_000_001))
    );
    assert_eq!(
        guild.features,
        [
            "COMMUNITY",
            "NEWS",
            "THREADS_ENABLED",
            "SOME_FUTURE_FEATURE"
        ]
    );
    assert_eq!(guild.afk_timeout, Some(300));
    assert_eq!(
        guild.system_channel_id,
        Some(Snowflake::new(300_000_000_000_000_002))
    );
    assert_eq!(guild.preferred_locale, "en-US");
    assert_eq!(
        guild.default_message_notifications,
        MessageNotificationLevel::OnlyMentions
    );
    assert_eq!(guild.nsfw_level, NsfwLevel::Default);
    assert_eq!(guild.premium_tier, PremiumTier::Tier1);
}

#[test]
fn guild_with_only_required_fields_parses() {
    let guild: Guild = parse(r#"{"id": "200000000000000001", "name": "Akari Lab"}"#);

    assert_eq!(guild.owner_id, None);
    assert_eq!(guild.afk_timeout, None);
    assert_eq!(guild.preferred_locale, "en-US");
    assert_eq!(
        guild.default_message_notifications,
        MessageNotificationLevel::AllMessages
    );
    assert_eq!(guild.nsfw_level, NsfwLevel::Default);
    assert_eq!(guild.premium_tier, PremiumTier::None);
    assert!(guild.features.is_empty());
}

#[test]
fn role_parses() {
    let role: Role = parse(include_str!("fixtures/role.json"));

    assert_eq!(role.id, Snowflake::new(500_000_000_000_000_002));
    assert_eq!(role.name, "Moderators");
    assert_eq!(role.permissions, Permissions(1_099_511_627_775));
    assert_eq!(role.position, 3);
    assert!(role.hoist);
    assert_eq!(role.unicode_emoji.as_deref(), Some("\u{2B50}"));
    assert_eq!(
        role.colors,
        Some(RoleColors {
            primary_color: 3_447_003,
            secondary_color: Some(16_759_788),
            tertiary_color: None,
        })
    );
}

#[test]
fn role_with_only_required_fields_parses() {
    let role: Role =
        parse(r#"{"id": "200000000000000001", "position": 0, "permissions": "104324673"}"#);

    assert_eq!(role.name, "");
    assert_eq!(role.colors, None);
    assert!(!role.hoist);
    assert!(!role.managed);
    assert!(!role.mentionable);
    assert_eq!(role.permissions, Permissions(104_324_673));
}

#[test]
fn guild_member_parses() {
    let member: GuildMember = parse(include_str!("fixtures/guild_member.json"));

    assert_eq!(
        member.user.map(|user| user.id),
        Some(Snowflake::new(100_000_000_000_000_002))
    );
    assert_eq!(member.user_id, None);
    assert_eq!(member.nick.as_deref(), Some("Mimi"));
    assert_eq!(member.roles, [Snowflake::new(500_000_000_000_000_002)]);
    assert_eq!(
        member.joined_at.map(Timestamp::unix_millis),
        Some(1_704_110_400_000)
    );
    assert_eq!(
        member.premium_since.map(Timestamp::unix_millis),
        Some(1_709_281_800_250)
    );
    assert_eq!(member.communication_disabled_until, None);
    assert_eq!(member.flags, 2);
}

#[test]
fn deduplicated_member_parses() {
    let member: GuildMember = parse(
        r#"{"user_id": "100000000000000001", "roles": [],
            "joined_at": "2024-01-01T12:00:00.000000+00:00", "flags": 0}"#,
    );

    assert_eq!(member.user, None);
    assert_eq!(
        member.user_id,
        Some(Snowflake::new(100_000_000_000_000_001))
    );
}

#[test]
fn message_parses() {
    let message: Message = parse(include_str!("fixtures/message.json"));

    assert_eq!(message.id, Snowflake::new(400_000_000_000_000_001));
    assert_eq!(message.channel_id, Snowflake::new(300_000_000_000_000_002));
    assert_eq!(message.kind, MessageType::Default);
    assert_eq!(message.author.username, "mira");
    assert_eq!(
        message.content,
        "Release notes are up <@100000000000000001> \u{1F389}\nSee the embed."
    );
    assert_eq!(message.timestamp.unix_millis(), 1_709_281_800_250);
    assert_eq!(message.edited_timestamp, None);
    assert_eq!(
        message.mentions[0].id,
        Snowflake::new(100_000_000_000_000_001)
    );
    assert_eq!(message.guild_id, None);
    assert_eq!(message.member, None);
    assert_eq!(message.referenced_message, None);

    let attachment = &message.attachments[0];
    assert_eq!(attachment.filename, "screenshot.png");
    assert_eq!(attachment.size, 48_213);
    assert_eq!(
        (attachment.width, attachment.height),
        (Some(1280), Some(720))
    );
    assert_eq!(attachment.content_type.as_deref(), Some("image/png"));

    let embed = &message.embeds[0];
    assert_eq!(embed.kind.as_deref(), Some("rich"));
    assert_eq!(embed.color, Some(5_793_266));
    assert_eq!(
        embed.footer.as_ref().map(|footer| footer.text.as_str()),
        Some("Akari")
    );
    assert_eq!(
        embed.thumbnail.as_ref().and_then(|media| media.width),
        Some(128)
    );
    assert_eq!(embed.fields.len(), 2);
    assert!(embed.fields[0].inline);
    assert!(!embed.fields[1].inline);

    let [thumbs_up, custom] = &message.reactions[..] else {
        panic!("expected two reactions, got {:?}", message.reactions);
    };
    assert_eq!(
        thumbs_up.emoji,
        PartialEmoji {
            id: None,
            name: Some("\u{1F44D}".to_owned()),
            animated: false,
        }
    );
    assert_eq!(
        thumbs_up.count_details,
        Some(ReactionCountDetails {
            normal: 2,
            burst: 1
        })
    );
    assert!(thumbs_up.me);
    assert_eq!(
        custom.emoji.id,
        Some(Snowflake::new(800_000_000_000_000_001))
    );
    assert!(custom.emoji.animated);

    assert_eq!(message.sticker_items[0].format_type, StickerFormatType::Png);
}

#[test]
fn reply_parses() {
    let message: Message = parse(include_str!("fixtures/message_reply.json"));

    assert_eq!(message.kind, MessageType::Reply);
    assert_eq!(
        message.edited_timestamp.map(Timestamp::unix_millis),
        Some(1_709_281_920_000)
    );
    let reference = message.message_reference.unwrap();
    assert_eq!(reference.kind, MessageReferenceType::Default);
    assert_eq!(
        reference.message_id,
        Some(Snowflake::new(400_000_000_000_000_001))
    );
    let replied_to = message.referenced_message.unwrap().unwrap();
    assert_eq!(replied_to.content, "Release notes are up");
}

#[test]
fn reply_to_deleted_message_parses() {
    let mut value: Value = parse(include_str!("fixtures/message_reply.json"));
    value["referenced_message"] = Value::Null;
    let message: Message = parse(&value.to_string());

    assert_eq!(message.referenced_message, Some(None));
}

#[test]
fn reply_without_referenced_message_parses() {
    let mut value: Value = parse(include_str!("fixtures/message_reply.json"));
    value.as_object_mut().unwrap().remove("referenced_message");
    let message: Message = parse(&value.to_string());

    assert_eq!(message.referenced_message, None);
    assert!(message.message_reference.is_some());
}

#[test]
fn gateway_message_parses() {
    let message: Message = parse(include_str!("fixtures/message_create.json"));

    assert_eq!(
        message.guild_id,
        Some(Snowflake::new(200_000_000_000_000_001))
    );
    let member = message.member.unwrap();
    assert_eq!(member.user, None);
    assert_eq!(member.nick.as_deref(), Some("Mimi"));
    assert_eq!(
        message.mentions[0].id,
        Snowflake::new(100_000_000_000_000_001)
    );
}

#[test]
fn unknown_message_type_is_kept() {
    let mut value: Value = parse(include_str!("fixtures/message.json"));
    value["type"] = 999.into();
    let message: Message = parse(&value.to_string());

    assert_eq!(message.kind, MessageType::Unknown(999));
}

#[test]
fn broken_list_entries_drop_only_themselves() {
    let mut value: Value = parse(include_str!("fixtures/message.json"));
    value["embeds"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"type": "rich", "color": "red"}));
    value["attachments"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": "600000000000000002"}));
    value["mentions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": "100000000000000009"}));
    value["mention_roles"] = serde_json::json!(["500000000000000002", "not-an-id"]);
    value["sticker_items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": "1"}));
    value["reactions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"emoji": 7}));

    let message: Message = parse(&value.to_string());

    assert_eq!(message.embeds.len(), 1);
    assert_eq!(message.embeds[0].title.as_deref(), Some("Akari 0.1"));
    assert_eq!(message.attachments.len(), 1);
    assert_eq!(message.mentions.len(), 1);
    assert_eq!(
        message.mention_roles,
        [Snowflake::new(500_000_000_000_000_002)]
    );
    assert_eq!(message.sticker_items.len(), 1);
    assert_eq!(message.reactions.len(), 2);
}

#[test]
fn an_odd_nonce_doesnt_drop_the_message() {
    for nonce in [
        json!(-5),
        json!(1.5),
        json!(true),
        json!({"a": 1}),
        json!([1]),
    ] {
        let mut value: Value = parse(include_str!("fixtures/message.json"));
        value["nonce"] = nonce.clone();

        let message = serde_json::from_str::<Message>(&value.to_string());

        assert!(
            matches!(&message, Ok(message) if message.nonce.is_none()),
            "{nonce}: {message:?}"
        );
    }
}

#[test]
fn nonces_parse_from_strings_and_integers() {
    let with = |nonce: Value| {
        let mut value: Value = parse(include_str!("fixtures/message.json"));
        value["nonce"] = nonce;
        parse::<Message>(&value.to_string()).nonce
    };

    assert_eq!(
        with("1213141516171819200".into()),
        Some(Nonce::Text("1213141516171819200".to_owned()))
    );
    assert_eq!(with(42.into()), Some(Nonce::Integer(42)));
    assert_eq!(with(Value::Null), None);
    assert_eq!(
        parse::<Message>(include_str!("fixtures/message.json")).nonce,
        None
    );
    assert_eq!(
        Nonce::Text("1213141516171819200".to_owned()).as_u64(),
        Some(1_213_141_516_171_819_200)
    );
    assert_eq!(Nonce::Integer(42).as_u64(), Some(42));
    assert_eq!(Nonce::Text("not-a-snowflake".to_owned()).as_u64(), None);
}

#[test]
fn a_page_of_messages_decodes() {
    let page: Vec<Message> = parse(include_str!("fixtures/messages_page.json"));

    assert_eq!(
        page.iter()
            .map(|message| message.id.get())
            .collect::<Vec<_>>(),
        [
            400_000_000_000_000_012,
            400_000_000_000_000_011,
            400_000_000_000_000_010
        ]
    );
}

fn system_message(kind: u8, field: &str, data: Value) -> Message {
    let mut value: Value = parse(include_str!("fixtures/message.json"));
    value["type"] = kind.into();
    value[field] = data;
    parse(&value.to_string())
}

#[test]
fn a_call_parses_its_participants_and_end() {
    let message = system_message(
        3,
        "call",
        json!({
            "participants": ["100000000000000001", "100000000000000002"],
            "ended_timestamp": "2024-03-01T08:40:00.250000+00:00"
        }),
    );

    let call = message.call.unwrap();
    assert_eq!(
        call.participants,
        [
            Snowflake::<UserMarker>::new(100_000_000_000_000_001),
            Snowflake::new(100_000_000_000_000_002)
        ]
    );
    assert_eq!(
        call.ended_timestamp.map(Timestamp::unix_millis),
        Some(1_709_282_400_250)
    );
}

#[test]
fn a_call_still_running_has_no_end() {
    let message = system_message(
        3,
        "call",
        json!({"participants": ["100000000000000001"], "ended_timestamp": null}),
    );

    assert_eq!(message.call.unwrap().ended_timestamp, None);
}

// A system message's extra data is only for its line; the message stays readable without it.
#[test]
fn malformed_system_data_leaves_the_message() {
    let call = system_message(3, "call", json!({"participants": 5}));
    let subscription = system_message(25, "role_subscription_data", json!("gold"));
    let purchase = system_message(44, "purchase_notification", json!([1]));

    assert_eq!(call.call, None);
    assert_eq!(call.kind, MessageType::Call);
    assert_eq!(subscription.role_subscription_data, None);
    assert_eq!(purchase.purchase_notification, None);
}

#[test]
fn a_poll_parses_its_question_and_a_malformed_one_leaves_the_message() {
    let poll = system_message(
        0,
        "poll",
        json!({"question": {"text": "Lunch?"}, "answers": [], "allow_multiselect": false}),
    );
    let textless = system_message(0, "poll", json!({"question": {"emoji": null}}));
    let malformed = system_message(0, "poll", json!(5));

    assert_eq!(
        poll.poll.and_then(|poll| poll.question.text).as_deref(),
        Some("Lunch?")
    );
    assert_eq!(textless.poll.map(|poll| poll.question.text), Some(None));
    assert_eq!(malformed.poll, None);
    assert_eq!(malformed.kind, MessageType::Default);
}

#[test]
fn an_apps_message_says_who_ran_it_and_a_malformed_one_leaves_the_message() {
    let ran = system_message(
        20,
        "interaction_metadata",
        json!({
            "id": "900000000000000001",
            "type": 2,
            "user": {"id": "100000000000000004", "username": "jun", "avatar": null},
            "authorizing_integration_owners": {"0": "200000000000000001"},
            "name": "roll"
        }),
    );
    let malformed = system_message(20, "interaction_metadata", json!({"user": 5}));

    assert_eq!(
        ran.interaction_metadata
            .map(|metadata| metadata.user.id.get()),
        Some(100_000_000_000_000_004)
    );
    assert_eq!(malformed.interaction_metadata, None);
    assert_eq!(malformed.kind, MessageType::ChatInputCommand);
}

#[test]
fn a_role_subscription_parses() {
    let message = system_message(
        25,
        "role_subscription_data",
        json!({
            "role_subscription_listing_id": "1",
            "tier_name": "Gold",
            "total_months_subscribed": 3,
            "is_renewal": true
        }),
    );

    let data = message.role_subscription_data.unwrap();
    assert_eq!(data.tier_name, "Gold");
    assert_eq!(data.total_months_subscribed, 3);
    assert!(data.is_renewal);
}

#[test]
fn a_purchase_names_its_product() {
    let message = system_message(
        44,
        "purchase_notification",
        json!({"type": 0, "guild_product_purchase": {"listing_id": "1", "product_name": "Badge"}}),
    );

    let purchase = message.purchase_notification.unwrap();
    assert_eq!(
        purchase.guild_product_purchase.unwrap().product_name,
        "Badge"
    );
}

// Undocumented: the official client names who added a bot from a USER_JOIN's `actor`.
#[test]
fn a_bot_joins_actor_parses() {
    let message = system_message(
        7,
        "actor",
        json!({"id": "100000000000000003", "username": "ray", "discriminator": "0"}),
    );

    assert_eq!(message.actor.unwrap().username, "ray");
}

#[test]
fn a_messages_application_parses_its_name() {
    let message = system_message(32, "application", json!({"id": "1", "name": "Akari Bot"}));
    let malformed = system_message(32, "application", json!(5));

    assert_eq!(message.application.unwrap().name, "Akari Bot");
    assert_eq!(malformed.application, None);
}

const MIRA: u64 = 100_000_000_000_000_002;
const JUN: u64 = 100_000_000_000_000_003;

fn search_fixture(edit: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = parse(include_str!("fixtures/thread_search.json"));
    edit(&mut value);
    value.to_string()
}

#[test]
fn thread_search_results_decode() {
    let results: ThreadSearchResults = parse(include_str!("fixtures/thread_search.json"));

    let threads = results.threads.expect("an indexed answer has threads");
    assert_eq!(threads.len(), 2);
    assert_eq!(
        threads[0].member_ids_preview,
        vec![Snowflake::new(MIRA), Snowflake::new(JUN)]
    );
    let owner = threads[0]
        .owner
        .as_ref()
        .and_then(|owner| owner.user.as_ref())
        .expect("the owner's user");
    assert_eq!(owner.id, Snowflake::new(MIRA));
    assert!(threads[1].owner.is_none());
    assert!(threads[1].member_ids_preview.is_empty());
    assert_eq!(results.members.len(), 1);
    assert!(results.has_more);
    assert_eq!(results.total_results, Some(30));
    assert_eq!(results.most_recent_messages.len(), 1);
}

#[test]
fn a_search_body_without_threads_is_not_indexed() {
    let results: ThreadSearchResults = parse(
        r#"{"message":"Index not yet available. Try again later","code":110000,"documents_indexed":0,"retry_after":2}"#,
    );

    assert!(results.threads.is_none());
    assert!(!results.has_more);
    assert!(results.members.is_empty());
}

#[test]
fn a_search_in_another_shape_still_decodes() {
    let drifted = search_fixture(|value| {
        let thread = value["threads"][0].clone();
        let message = value["most_recent_messages"][0].clone();
        value["threads"] = json!([{"id": "bad"}, thread]);
        value["threads"][1]["member_ids_preview"] = json!({"changed": "shape"});
        value["threads"][1]["owner"] = json!("someone");
        value["members"] = json!([3, value["members"][0].clone()]);
        value["most_recent_messages"] = json!([{"content": 3}, message]);
        value["total_results"] = json!("many");
    });
    let results: ThreadSearchResults = parse(&drifted);

    let threads = results.threads.expect("threads");
    assert_eq!(threads.len(), 1);
    assert!(threads[0].member_ids_preview.is_empty());
    assert!(threads[0].owner.is_none());
    assert_eq!(results.members.len(), 1);
    assert_eq!(results.most_recent_messages.len(), 1);
    assert_eq!(results.total_results, None);
}

// Whether every source of messages sends the counts' details and the flags isn't known.
#[test]
fn a_sparse_reaction_keeps_its_message() {
    let mut value: Value = parse(include_str!("fixtures/message.json"));
    value["reactions"] = json!([
        {"emoji": {"id": null, "name": "🔥"}, "count": 3},
        {"emoji": {"id": null, "name": "👍"}, "count": 2, "count_details": "none", "me": true},
        {"emoji": {"id": null, "name": "🎉"}, "count_details": {"normal": 1}, "me_burst": true}
    ]);

    let message: Message = parse(&value.to_string());

    let [fire, thumbs_up, party] = &message.reactions[..] else {
        panic!("expected three reactions, got {:?}", message.reactions);
    };
    assert_eq!((fire.count, fire.count_details), (3, None));
    assert!(!fire.me && !fire.me_burst);
    assert_eq!((thumbs_up.count, thumbs_up.count_details), (2, None));
    assert!(thumbs_up.me);
    assert_eq!(
        party.count_details,
        Some(ReactionCountDetails {
            normal: 1,
            burst: 0
        })
    );
    assert!(party.me_burst);
}

#[test]
fn an_emoji_with_a_broken_animated_flag_keeps_its_reaction() {
    let mut value: Value = parse(include_str!("fixtures/message.json"));
    value["reactions"] = json!([
        {"emoji": {"id": "41771983429993937", "name": "wave", "animated": null}, "count": 1},
        {"emoji": {"id": null, "name": "🔥", "animated": "no"}, "count": 2}
    ]);

    let message: Message = parse(&value.to_string());

    let [wave, fire] = &message.reactions[..] else {
        panic!("expected two reactions, got {:?}", message.reactions);
    };
    assert!(!wave.emoji.animated && !fire.emoji.animated);
    assert_eq!((wave.count, fire.count), (1, 2));
}
