use super::types::{Channel, Guild, Member};
use crate::model::{ChannelType, Permissions, UserId};

#[cfg(test)]
thread_local! {
    static COMPUTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Permission computations on this thread so far.
#[cfg(test)]
pub(crate) fn computed() -> usize {
    COMPUTED.with(std::cell::Cell::get)
}

// AUTOMOD_QUARANTINED_NAME and AUTOMOD_QUARANTINED_GUILD_TAG.
const QUARANTINED: u64 = (1 << 7) | (1 << 10);
const SEND_EXTRAS: Permissions = Permissions(
    Permissions::MENTION_EVERYONE.0
        | Permissions::SEND_TTS_MESSAGES.0
        | Permissions::ATTACH_FILES.0
        | Permissions::EMBED_LINKS.0,
);

// A DM or group DM: Discord's client asks no permission there to reply, react or pin, and
// lets nobody delete another's message.
pub(crate) const PRIVATE: Permissions = Permissions(
    Permissions::VIEW_CHANNEL.0
        | Permissions::SEND_MESSAGES.0
        | Permissions::READ_MESSAGE_HISTORY.0
        | Permissions::ADD_REACTIONS.0
        | Permissions::USE_EXTERNAL_EMOJIS.0
        | Permissions::PIN_MESSAGES.0,
);

fn granted(guild: &Guild, member: &Member) -> Permissions {
    let role = |id| guild.roles.iter().find(|role| role.id == id);
    let mut permissions = role(guild.id.cast()).map_or(Permissions::NONE, |role| role.permissions);
    for id in &member.roles {
        if let Some(role) = role(*id) {
            permissions |= role.permissions;
        }
    }
    permissions
}

fn timed_out(member: &Member, now_millis: i64) -> bool {
    member
        .communication_disabled_until
        .is_some_and(|until| until.unix_millis() > now_millis)
}

// A timeout or AutoMod's quarantine, which the owner and administrators are exempt from.
pub(crate) fn silenced(guild: &Guild, user: UserId, member: &Member, now_millis: i64) -> bool {
    (member.flags & QUARANTINED != 0 || timed_out(member, now_millis))
        && guild.owner_id != Some(user)
        && !granted(guild, member).contains(Permissions::ADMINISTRATOR)
}

// A thread passes its parent, whose overwrites it inherits. In a thread, SEND_MESSAGES
// stands for SEND_MESSAGES_IN_THREADS, so callers check one bit everywhere.
pub(crate) fn compute(
    guild: &Guild,
    user: UserId,
    member: &Member,
    channel: &Channel,
    parent: Option<&Channel>,
    now_millis: i64,
) -> Permissions {
    #[cfg(test)]
    COMPUTED.with(|count| count.set(count.get() + 1));
    if guild.owner_id == Some(user) {
        return Permissions::ALL;
    }
    let mut permissions = granted(guild, member);
    if permissions.contains(Permissions::ADMINISTRATOR) {
        return Permissions::ALL;
    }

    let overwrites = &parent.unwrap_or(channel).permission_overwrites;
    let overwrite = |id: u64| overwrites.iter().find(|overwrite| overwrite.id.get() == id);
    if let Some(everyone) = overwrite(guild.id.get()) {
        permissions &= !everyone.deny;
        permissions |= everyone.allow;
    }
    let (mut allow, mut deny) = (Permissions::NONE, Permissions::NONE);
    for id in &member.roles {
        if let Some(role) = overwrite(id.get()) {
            allow |= role.allow;
            deny |= role.deny;
        }
    }
    permissions &= !deny;
    permissions |= allow;
    if let Some(own) = overwrite(user.get()) {
        permissions &= !own.deny;
        permissions |= own.allow;
    }

    if member.flags & QUARANTINED != 0 {
        permissions &= Permissions::VIEW_CHANNEL
            | Permissions::READ_MESSAGE_HISTORY
            | Permissions::CHANGE_NICKNAME;
    } else if timed_out(member, now_millis) {
        permissions &= Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY;
    }

    if channel.is_thread() {
        if channel.kind == ChannelType::PrivateThread
            && !channel.thread.as_deref().is_some_and(|info| info.joined())
            && !permissions.contains(Permissions::MANAGE_THREADS)
        {
            return Permissions::NONE;
        }
        permissions &= !Permissions::SEND_MESSAGES;
        let locked = channel.thread.as_deref().is_some_and(|info| info.locked)
            && !permissions.contains(Permissions::MANAGE_THREADS);
        if permissions.contains(Permissions::SEND_MESSAGES_IN_THREADS) && !locked {
            permissions |= Permissions::SEND_MESSAGES;
        }
    }
    if !permissions.contains(Permissions::VIEW_CHANNEL) {
        return Permissions::NONE;
    }
    if !permissions.contains(Permissions::SEND_MESSAGES) {
        permissions &= !SEND_EXTRAS;
    }
    permissions
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::model::{ChannelType, OverwriteType, Snowflake, Timestamp};
    use crate::state::types::{
        Channel, Guild, Member, PermissionOverwrite, Role, ThreadInfo, ThreadMembership,
    };

    const GUILD: u64 = 1;
    const USER: u64 = 10;
    const ROLE_A: u64 = 2;
    const ROLE_B: u64 = 3;
    const NOON: &str = "\"2026-10-08T12:00:00+00:00\"";
    const HOUR: i64 = 3_600_000;

    const VIEW: Permissions = Permissions::VIEW_CHANNEL;
    const SEND: Permissions = Permissions::SEND_MESSAGES;
    const HISTORY: Permissions = Permissions::READ_MESSAGE_HISTORY;

    fn noon() -> Timestamp {
        serde_json::from_str(NOON).unwrap()
    }

    fn role(id: u64, permissions: Permissions) -> Role {
        Role {
            id: Snowflake::new(id),
            name: "role".into(),
            position: 0,
            permissions,
            color: 0,
            hoist: false,
        }
    }

    fn guild(everyone: Permissions, roles: &[(u64, Permissions)]) -> Guild {
        let mut all = vec![role(GUILD, everyone)];
        all.extend(roles.iter().map(|&(id, permissions)| role(id, permissions)));
        Guild {
            id: Snowflake::new(GUILD),
            name: "guild".into(),
            icon: None,
            banner: None,
            owner_id: Some(Snowflake::new(99)),
            roles: Arc::from(all),
            member_count: None,
            large: false,
            default_message_notifications: crate::state::NotificationLevel::AllMessages,
            community: false,
            emojis: Arc::new([]),
            age_restricted: false,
        }
    }

    fn member(roles: &[u64]) -> Member {
        Member {
            guild_id: Snowflake::new(GUILD),
            nick: None,
            avatar: None,
            roles: roles.iter().copied().map(Snowflake::new).collect(),
            joined_at: None,
            communication_disabled_until: None,
            flags: 0,
            pending: false,
        }
    }

    fn overwrite(
        id: u64,
        kind: OverwriteType,
        allow: Permissions,
        deny: Permissions,
    ) -> PermissionOverwrite {
        PermissionOverwrite {
            id: Snowflake::new(id),
            kind,
            allow,
            deny,
        }
    }

    fn channel(overwrites: Vec<PermissionOverwrite>) -> Channel {
        Channel {
            id: Snowflake::new(100),
            kind: ChannelType::GuildText,
            guild_id: Some(Snowflake::new(GUILD)),
            parent_id: None,
            name: Some("general".into()),
            position: 0,
            topic: None,
            nsfw: false,
            rate_limit_per_user: 0,
            default_auto_archive_duration: None,
            last_message_id: None,
            last_pin_timestamp: None,
            permission_overwrites: overwrites.into_boxed_slice(),
            recipients: Box::new([]),
            icon: None,
            owner_id: None,
            thread: None,
            forum: None,
            flags: 0,
            message_request: false,
            spam: false,
        }
    }

    fn thread() -> Channel {
        Channel {
            id: Snowflake::new(101),
            kind: ChannelType::PublicThread,
            parent_id: Some(Snowflake::new(100)),
            thread: Some(Box::new(ThreadInfo {
                member: Some(ThreadMembership::default()),
                archived: false,
                locked: false,
                auto_archive_duration: 60,
                archive_timestamp: noon(),
                create_timestamp: None,
                message_count: None,
                member_count: None,
                member_ids_preview: Box::default(),
                applied_tags: Box::default(),
                total_message_sent: None,
            })),
            forum: None,
            ..channel(Vec::new())
        }
    }

    fn of(guild: &Guild, member: &Member, channel: &Channel) -> Permissions {
        compute(
            guild,
            Snowflake::new(USER),
            member,
            channel,
            None,
            noon().unix_millis(),
        )
    }

    #[test]
    fn the_owner_gets_everything() {
        let mut guild = guild(Permissions::NONE, &[]);
        guild.owner_id = Some(Snowflake::new(USER));
        let denied = channel(vec![overwrite(
            GUILD,
            OverwriteType::Role,
            Permissions::NONE,
            VIEW,
        )]);

        assert_eq!(of(&guild, &member(&[]), &denied), Permissions::ALL);
    }

    #[test]
    fn administrator_bypasses_overwrites() {
        let guild = guild(VIEW, &[(ROLE_A, Permissions::ADMINISTRATOR)]);
        let denied = channel(vec![
            overwrite(GUILD, OverwriteType::Role, Permissions::NONE, VIEW),
            overwrite(USER, OverwriteType::Member, Permissions::NONE, VIEW),
        ]);

        assert_eq!(of(&guild, &member(&[ROLE_A]), &denied), Permissions::ALL);
    }

    #[test]
    fn everyone_and_member_roles_combine() {
        let guild = guild(VIEW, &[(ROLE_A, SEND), (ROLE_B, HISTORY)]);

        assert_eq!(
            of(&guild, &member(&[ROLE_A]), &channel(Vec::new())),
            VIEW | SEND
        );
        assert_eq!(
            of(&guild, &member(&[ROLE_A, ROLE_B]), &channel(Vec::new())),
            VIEW | SEND | HISTORY
        );
    }

    #[test]
    fn overwrites_apply_everyone_then_roles_then_member() {
        let guild = guild(
            VIEW | SEND,
            &[(ROLE_A, Permissions::NONE), (ROLE_B, Permissions::NONE)],
        );
        let roles_disagree = vec![
            overwrite(GUILD, OverwriteType::Role, Permissions::NONE, VIEW),
            overwrite(ROLE_A, OverwriteType::Role, Permissions::NONE, VIEW),
            overwrite(ROLE_B, OverwriteType::Role, VIEW, Permissions::NONE),
        ];
        let mut member_denies = roles_disagree.clone();
        member_denies.push(overwrite(
            USER,
            OverwriteType::Member,
            Permissions::NONE,
            VIEW,
        ));
        let role_beats_everyone = vec![
            overwrite(GUILD, OverwriteType::Role, HISTORY, Permissions::NONE),
            overwrite(
                ROLE_A,
                OverwriteType::Role,
                Permissions::NONE,
                HISTORY | SEND,
            ),
        ];

        let both = member(&[ROLE_A, ROLE_B]);
        assert_eq!(of(&guild, &both, &channel(roles_disagree)), VIEW | SEND);
        assert_eq!(
            of(&guild, &both, &channel(member_denies)),
            Permissions::NONE
        );
        assert_eq!(
            of(&guild, &member(&[ROLE_A]), &channel(role_beats_everyone)),
            VIEW
        );
    }

    #[test]
    fn overwrites_of_other_roles_and_members_dont_apply() {
        let guild = guild(VIEW, &[(ROLE_A, Permissions::NONE)]);
        let others = channel(vec![
            overwrite(ROLE_A, OverwriteType::Role, Permissions::NONE, VIEW),
            overwrite(USER + 1, OverwriteType::Member, Permissions::NONE, VIEW),
        ]);

        assert_eq!(of(&guild, &member(&[]), &others), VIEW);
    }

    #[test]
    fn no_view_channel_means_nothing() {
        let guild = guild(SEND | HISTORY, &[]);

        assert_eq!(
            of(&guild, &member(&[]), &channel(Vec::new())),
            Permissions::NONE
        );
    }

    #[test]
    fn no_send_messages_drops_the_send_extras() {
        let extras = Permissions::EMBED_LINKS
            | Permissions::ATTACH_FILES
            | Permissions::MENTION_EVERYONE
            | Permissions::SEND_TTS_MESSAGES;
        let guild = guild(VIEW | HISTORY | extras, &[]);

        assert_eq!(
            of(&guild, &member(&[]), &channel(Vec::new())),
            VIEW | HISTORY
        );
    }

    #[test]
    fn threads_use_the_parent_and_send_in_threads() {
        let in_threads = Permissions::SEND_MESSAGES_IN_THREADS;
        let parent = channel(Vec::new());
        let hidden_parent = channel(vec![overwrite(
            GUILD,
            OverwriteType::Role,
            Permissions::NONE,
            VIEW,
        )]);
        let thread_of = |guild: &Guild, parent: &Channel| {
            compute(
                guild,
                Snowflake::new(USER),
                &member(&[]),
                &thread(),
                Some(parent),
                noon().unix_millis(),
            )
        };

        assert_eq!(thread_of(&guild(VIEW | SEND, &[]), &parent), VIEW);
        assert_eq!(
            thread_of(&guild(VIEW | in_threads, &[]), &parent),
            VIEW | SEND | in_threads
        );
        assert_eq!(
            thread_of(&guild(VIEW | in_threads, &[]), &hidden_parent),
            Permissions::NONE
        );
    }

    fn locked(archived: bool, locked: bool) -> Channel {
        let mut thread = thread();
        if let Some(info) = thread.thread.as_deref_mut() {
            info.archived = archived;
            info.locked = locked;
        }
        thread
    }

    fn in_thread(guild: &Guild, thread: &Channel) -> Permissions {
        compute(
            guild,
            Snowflake::new(USER),
            &member(&[]),
            thread,
            Some(&channel(Vec::new())),
            noon().unix_millis(),
        )
    }

    // Only moderators send in a locked thread; Discord's composer says the user may not.
    #[test]
    fn a_locked_thread_lacks_send_without_manage_threads() {
        let guild = guild(VIEW | Permissions::SEND_MESSAGES_IN_THREADS, &[]);

        assert!(!in_thread(&guild, &locked(false, true)).contains(SEND));
        assert!(!in_thread(&guild, &locked(true, true)).contains(SEND));
        assert!(in_thread(&guild, &locked(false, true)).contains(VIEW));
    }

    #[test]
    fn a_locked_thread_keeps_send_with_manage_threads() {
        let guild = guild(
            VIEW | Permissions::SEND_MESSAGES_IN_THREADS | Permissions::MANAGE_THREADS,
            &[],
        );

        assert!(in_thread(&guild, &locked(false, true)).contains(SEND));
    }

    // Sending reopens a closed thread.
    #[test]
    fn an_archived_thread_keeps_send() {
        let guild = guild(VIEW | Permissions::SEND_MESSAGES_IN_THREADS, &[]);

        assert!(in_thread(&guild, &locked(true, false)).contains(SEND));
    }

    #[test]
    fn a_timeout_leaves_view_and_history() {
        let guild = guild(VIEW | SEND | HISTORY | Permissions::CHANGE_NICKNAME, &[]);
        let mut timed_out = member(&[]);
        timed_out.communication_disabled_until = Some(noon());

        let during = compute(
            &guild,
            Snowflake::new(USER),
            &timed_out,
            &channel(Vec::new()),
            None,
            noon().unix_millis() - HOUR,
        );
        let after = compute(
            &guild,
            Snowflake::new(USER),
            &timed_out,
            &channel(Vec::new()),
            None,
            noon().unix_millis() + HOUR,
        );

        assert_eq!(during, VIEW | HISTORY);
        assert_eq!(after, VIEW | SEND | HISTORY | Permissions::CHANGE_NICKNAME);
    }

    #[test]
    fn admins_ignore_timeouts() {
        let guild = guild(VIEW, &[(ROLE_A, Permissions::ADMINISTRATOR)]);
        let mut timed_out = member(&[ROLE_A]);
        timed_out.communication_disabled_until = Some(noon());

        let permissions = compute(
            &guild,
            Snowflake::new(USER),
            &timed_out,
            &channel(Vec::new()),
            None,
            noon().unix_millis() - HOUR,
        );

        assert_eq!(permissions, Permissions::ALL);
    }

    #[test]
    fn a_timeout_or_quarantine_silences_all_but_the_owner_and_administrators() {
        let now = noon().unix_millis() - HOUR;
        let me = Snowflake::new(USER);
        let plain = guild(VIEW, &[(ROLE_A, Permissions::ADMINISTRATOR)]);
        let mut owned = guild(VIEW, &[]);
        owned.owner_id = Some(me);
        let mut timed_out = member(&[]);
        timed_out.communication_disabled_until = Some(noon());
        let mut quarantined = member(&[]);
        quarantined.flags = 1 << 7;
        let mut administrator = member(&[ROLE_A]);
        administrator.communication_disabled_until = Some(noon());

        assert!(!silenced(&plain, me, &member(&[]), now));
        assert!(silenced(&plain, me, &timed_out, now));
        assert!(!silenced(&plain, me, &timed_out, now + 2 * HOUR));
        assert!(silenced(&plain, me, &quarantined, now));
        assert!(!silenced(&plain, me, &administrator, now));
        assert!(!silenced(&owned, me, &timed_out, now));
    }

    #[test]
    fn a_private_channel_grants_what_messages_ask_and_no_moderation() {
        for granted in [
            VIEW,
            SEND,
            HISTORY,
            Permissions::ADD_REACTIONS,
            Permissions::USE_EXTERNAL_EMOJIS,
            Permissions::PIN_MESSAGES,
        ] {
            assert!(PRIVATE.contains(granted), "{granted:?}");
        }
        for withheld in [Permissions::MANAGE_MESSAGES, Permissions::MANAGE_THREADS] {
            assert!(!PRIVATE.contains(withheld), "{withheld:?}");
        }
    }

    #[test]
    fn quarantine_also_keeps_change_nickname() {
        let guild = guild(VIEW | SEND | HISTORY | Permissions::CHANGE_NICKNAME, &[]);
        for flag in [1 << 7, 1 << 10] {
            let mut quarantined = member(&[]);
            quarantined.flags = flag;

            assert_eq!(
                of(&guild, &quarantined, &channel(Vec::new())),
                VIEW | HISTORY | Permissions::CHANGE_NICKNAME
            );
        }
    }

    #[test]
    fn a_missing_everyone_role_counts_as_no_permissions() {
        let mut guild = guild(VIEW, &[(ROLE_A, SEND)]);
        guild.roles = Arc::from(vec![role(ROLE_A, VIEW | SEND)]);

        assert_eq!(
            of(&guild, &member(&[]), &channel(Vec::new())),
            Permissions::NONE
        );
        assert_eq!(
            of(&guild, &member(&[ROLE_A]), &channel(Vec::new())),
            VIEW | SEND
        );
    }

    #[test]
    fn an_unjoined_private_thread_grants_no_permissions_without_manage_threads() {
        let parent = channel(Vec::new());
        let mut private = thread();
        private.kind = ChannelType::PrivateThread;
        private.thread.as_mut().unwrap().member = None;

        let guild_plain = guild(
            VIEW | HISTORY | Permissions::SEND_MESSAGES_IN_THREADS,
            &[(ROLE_A, Permissions::MANAGE_THREADS)],
        );
        // Plain unjoined member: NONE.
        assert_eq!(
            compute(
                &guild_plain,
                Snowflake::new(USER),
                &member(&[]),
                &private,
                Some(&parent),
                0
            ),
            Permissions::NONE
        );
        // Unjoined moderator with MANAGE_THREADS: can view and send.
        assert!(
            compute(
                &guild_plain,
                Snowflake::new(USER),
                &member(&[ROLE_A]),
                &private,
                Some(&parent),
                0
            )
            .contains(VIEW | SEND)
        );
        // Timed-out moderator loses MANAGE_THREADS and therefore loses access to unjoined private thread.
        let mut timed_out_mod = member(&[ROLE_A]);
        timed_out_mod.communication_disabled_until = Some(noon());
        assert_eq!(
            compute(
                &guild_plain,
                Snowflake::new(USER),
                &timed_out_mod,
                &private,
                Some(&parent),
                noon().unix_millis() - HOUR
            ),
            Permissions::NONE
        );
        // Joined plain member keeps normal thread permissions.
        private.thread.as_mut().unwrap().member = Some(ThreadMembership::default());
        assert!(
            compute(
                &guild_plain,
                Snowflake::new(USER),
                &member(&[]),
                &private,
                Some(&parent),
                0
            )
            .contains(VIEW | SEND)
        );
    }
}
