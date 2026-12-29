use serde::Deserialize;

use crate::model::{RelationshipType, UserId};

/// An entry of READY's `relationships`, and RELATIONSHIP_ADD, which also announces a change
/// of type (blocking a friend).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Relationship {
    /// The other user.
    pub id: UserId,
    #[serde(rename = "type")]
    pub kind: RelationshipType,
    /// The user ignores the other user.
    #[serde(default)]
    pub user_ignored: bool,
    /// Discord flagged an incoming request as spam.
    #[serde(default)]
    pub is_spam_request: bool,
}

/// RELATIONSHIP_UPDATE: a relationship changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct RelationshipUpdate {
    pub id: UserId,
    /// `None` when absent; when present, replaces the relationship's type (module 994500).
    #[serde(default, rename = "type")]
    pub kind: Option<RelationshipType>,
    /// `None` when absent, which the official client reads as not ignored.
    pub user_ignored: Option<bool>,
    /// `None` when absent, which the official client reads as not spam.
    pub is_spam_request: Option<bool>,
}

/// RELATIONSHIP_REMOVE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct RelationshipRemove {
    pub id: UserId,
    /// Kept when the user remains ignored after the relationship ends (module 994500).
    #[serde(default)]
    pub user_ignored: bool,
}
