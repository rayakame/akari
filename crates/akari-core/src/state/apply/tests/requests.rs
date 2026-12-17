use super::*;

const ASKS: u64 = 100_000_000_000_000_011;
const SPAMS: u64 = 100_000_000_000_000_012;
const IGNORED: u64 = 100_000_000_000_000_013;
const LATER: u64 = 100_000_000_000_000_014;

fn relationship(user: u64, kind: u8) -> Value {
    json!({"id": user.to_string(), "type": kind, "nickname": null, "user_ignored": false})
}

fn pending(state: &State) -> u32 {
    state.entities.read_states.pending_requests()
}

#[test]
fn incoming_requests_count_without_spam_or_ignored_ones() {
    let mut state = ready_where(|ready| {
        let mut spam = relationship(SPAMS, 3);
        spam["is_spam_request"] = true.into();
        let mut ignored = relationship(IGNORED, 3);
        ignored["user_ignored"] = true.into();
        let relationships = ready["relationships"].as_array_mut().unwrap();
        relationships.extend([
            relationship(ASKS, 3),
            spam,
            ignored,
            relationship(100_000_000_000_000_015, 4),
        ]);
    });
    assert_eq!(pending(&state), 1, "READY");

    apply(&mut state, "RELATIONSHIP_ADD", relationship(LATER, 3));
    assert_eq!(pending(&state), 2, "a fourth");

    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": ASKS.to_string(), "type": 3, "is_spam_request": true}),
    );
    assert_eq!(pending(&state), 1, "marked spam");

    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": SPAMS.to_string(), "type": 3, "nickname": "pal"}),
    );
    assert_eq!(
        pending(&state),
        2,
        "an update without the flag, read as not spam as the official client does"
    );

    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": SPAMS.to_string(), "type": 3, "is_spam_request": true}),
    );
    assert_eq!(pending(&state), 1, "spam again");
    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": SPAMS.to_string(), "type": 3, "is_spam_request": false}),
    );
    assert_eq!(pending(&state), 2, "no longer spam");

    apply(&mut state, "RELATIONSHIP_ADD", relationship(LATER, 1));
    assert_eq!(pending(&state), 1, "now a friend");

    apply(
        &mut state,
        "RELATIONSHIP_REMOVE",
        json!({"id": SPAMS.to_string(), "type": 3}),
    );
    assert_eq!(pending(&state), 0, "removed");

    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": IGNORED.to_string(), "type": 3, "user_ignored": false}),
    );
    assert_eq!(pending(&state), 1, "no longer ignored");
}

// The official client reads an update as the whole relationship: no `user_ignored`, not ignored.
#[test]
fn an_update_without_the_ignored_flag_ends_the_ignore() {
    let mut state = ready_where(|ready| {
        let mut ignored = relationship(IGNORED, 3);
        ignored["user_ignored"] = true.into();
        ready["relationships"].as_array_mut().unwrap().push(ignored);
    });
    assert_eq!(pending(&state), 0);

    apply(
        &mut state,
        "RELATIONSHIP_UPDATE",
        json!({"id": IGNORED.to_string(), "type": 3}),
    );

    assert_eq!(pending(&state), 1);
}

#[test]
fn removing_a_relationship_with_user_ignored_keeps_the_user_ignored() {
    let mut state = super::notify::notifying(|ready| {
        let mut ignored = relationship(IGNORED, 3);
        ignored["user_ignored"] = true.into();
        ready["relationships"].as_array_mut().unwrap().push(ignored);
    });
    assert_eq!(pending(&state), 0);

    apply(
        &mut state,
        "RELATIONSHIP_REMOVE",
        json!({"id": IGNORED.to_string(), "type": 3, "user_ignored": true}),
    );

    let mut ping = super::notify::mention(1, GENERAL);
    ping["author"]["id"] = IGNORED.to_string().into();
    assert!(
        super::notify::notified(&mut state, "MESSAGE_CREATE", ping).is_empty(),
        "still ignored after RELATIONSHIP_REMOVE with user_ignored: true"
    );
    assert!(state.entities.read_states.ignores(Snowflake::new(IGNORED)));
}
