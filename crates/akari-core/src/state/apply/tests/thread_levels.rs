use super::*;

fn level_for_flags(flags: u64) -> Option<NotificationLevel> {
    let state = ready_where(|ready| {
        ready["guilds"][0]["threads"][0]["member"]["flags"] = flags.into();
    });
    state
        .channel(Snowflake::new(THREAD))
        .and_then(|thread| thread.thread.as_deref()?.member?.level)
}

#[test]
fn thread_member_flags_resolve_all_then_mentions_then_nothing() {
    assert_eq!(level_for_flags(2 | 8), Some(NotificationLevel::AllMessages));
    assert_eq!(
        level_for_flags(4 | 8),
        Some(NotificationLevel::OnlyMentions)
    );
    assert_eq!(
        level_for_flags(1 | 2 | 4 | 8),
        Some(NotificationLevel::AllMessages)
    );
    assert_eq!(level_for_flags(1 | 8), Some(NotificationLevel::Nothing));
    assert_eq!(level_for_flags(1), None);
}
