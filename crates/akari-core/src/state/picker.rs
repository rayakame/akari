//! What the emoji picker lists for reacting in a channel: the user's servers' custom emoji with
//! whether each may be used there, the user's recently used reactions, and search.

use std::borrow::Cow;

use super::reactions::ReactionEmoji;
use super::types::GuildEmoji;
use crate::emoji::{EmojiVersion, Match, Query, SkinTone, UnicodeEmoji, searchable};
use crate::model::{EmojiId, GuildId};

/// The most recently used reactions the account keeps, as Discord's client keeps 42 frequently
/// used emoji.
pub const RECENT_REACTIONS: usize = 42;

// Discord's client reacts with these five without U+FE0F, as its emoji list writes them; sent the
// same way, a pick joins its users' reaction.
const SENT_WITHOUT_SELECTOR: [&str; 5] = [
    "\u{a9}\u{fe0f}",
    "\u{ae}\u{fe0f}",
    "\u{2122}\u{fe0f}",
    "\u{26a7}\u{fe0f}",
    "\u{1f441}\u{fe0f}\u{200d}\u{1f5e8}\u{fe0f}",
];

/// Whether the user may react with a custom emoji in a channel, and why not, as Discord's client
/// tells it apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmojiAccess {
    Usable,
    /// The server lost the boosts the emoji needs: nobody can use it.
    Unavailable,
    /// Only some roles may use it, and the user has none of them.
    RoleLocked,
    /// Another server's emoji, where the channel doesn't allow external emoji.
    External,
    /// Needs Nitro: an animated emoji, or another server's (in a DM any server's) unless an
    /// integration's.
    NitroLocked,
}

impl EmojiAccess {
    pub fn usable(self) -> bool {
        self == Self::Usable
    }

    // Discord's picker leaves these out where they apply, and shows the rest dimmed.
    pub(crate) fn listed(self) -> bool {
        !matches!(self, Self::External | Self::RoleLocked)
    }

    // Frequently Used and search also omit unavailable emoji.
    pub(crate) fn offered(self) -> bool {
        matches!(self, Self::Usable | Self::NitroLocked)
    }
}

/// One of the user's servers' custom emoji, and whether the user may react with it here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CustomEmoji {
    pub guild_id: GuildId,
    pub emoji: GuildEmoji,
    pub access: EmojiAccess,
}

/// A server's emoji as the picker lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EmojiSection {
    pub guild_id: GuildId,
    pub emojis: Vec<CustomEmoji>,
}

/// An emoji the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEmoji {
    Unicode(UnicodeEmoji),
    Custom(CustomEmoji),
}

impl PickerEmoji {
    /// The name its tooltip shows between colons.
    pub fn name(&self) -> Cow<'_, str> {
        match self {
            Self::Unicode(emoji) => emoji.name(),
            Self::Custom(custom) => Cow::Borrowed(&custom.emoji.name),
        }
    }

    pub fn access(&self) -> EmojiAccess {
        match self {
            Self::Unicode(_) => EmojiAccess::Usable,
            Self::Custom(custom) => custom.access,
        }
    }

    /// The emoji in the user's skin tone: a Unicode emoji of one person in `tone`, anything
    /// else as it is.
    pub fn with_skin_tone(&self, tone: SkinTone) -> Self {
        match self {
            Self::Unicode(emoji) => Self::Unicode(emoji.with_skin_tone(tone)),
            Self::Custom(_) => self.clone(),
        }
    }

    /// The emoji [`Account::react`](crate::Account::react) takes for it: a Unicode emoji as it
    /// is (in the user's tone after [`with_skin_tone`](Self::with_skin_tone)), ©, ®, ™, ⚧ and
    /// 👁‍🗨 without U+FE0F as Discord's client sends them, a custom one by its ID with its name.
    pub fn reaction(&self) -> ReactionEmoji {
        match self {
            Self::Unicode(emoji) if SENT_WITHOUT_SELECTOR.contains(&emoji.as_str()) => {
                ReactionEmoji::unicode(&emoji.as_str().replace('\u{fe0f}', ""))
            }
            Self::Unicode(emoji) => ReactionEmoji::unicode(emoji.as_str()),
            Self::Custom(custom) => ReactionEmoji::custom(
                custom.emoji.id,
                Some(&custom.emoji.name),
                custom.emoji.animated,
            ),
        }
    }
}

// The user's skin tone pick until Discord has it, and the one on its way. Never cached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ToneWish {
    pub(crate) wanted: Option<SkinTone>,
    pub(crate) sending: Option<SkinTone>,
}

// A skin tone write: the tone, and the settings proto that carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToneAsk {
    pub(crate) tone: SkinTone,
    pub(crate) settings: String,
}

// Where a match comes from: the channel's server, Unicode, then the user's other servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Here,
    Unicode,
    Elsewhere,
}

pub(crate) struct Found {
    pub(crate) emoji: PickerEmoji,
    pub(crate) rank: Match,
    pub(crate) source: Source,
    // Its place in the picker's own order: a Unicode emoji's in the catalog, a custom one's
    // server's among the sections (its emoji by name).
    pub(crate) place: usize,
}

// One server's emoji share a place: by name, then by ID.
fn tie(found: &Found) -> Option<(&str, EmojiId)> {
    match &found.emoji {
        PickerEmoji::Custom(custom) => Some((&custom.emoji.name, custom.emoji.id)),
        PickerEmoji::Unicode(_) => None,
    }
}

pub(crate) fn unicode_matches(query: &Query, newest: EmojiVersion) -> Vec<Found> {
    searchable()
        .enumerate()
        .filter(|(_, (emoji, _))| emoji.version() <= newest)
        .filter_map(|(place, (emoji, names))| {
            Some(Found {
                rank: query.rank_unicode(names)?,
                emoji: PickerEmoji::Unicode(emoji),
                source: Source::Unicode,
                place,
            })
        })
        .collect()
}

pub(crate) fn ranked(mut found: Vec<Found>, limit: usize) -> Vec<PickerEmoji> {
    if limit == 0 {
        return Vec::new();
    }
    // A total order, so the first `limit` can be chosen before only they are sorted.
    let order = |a: &Found, b: &Found| {
        let key = |found: &Found| {
            (
                !found.emoji.access().usable(),
                found.rank,
                found.source,
                found.place,
            )
        };
        key(a).cmp(&key(b)).then_with(|| tie(a).cmp(&tie(b)))
    };
    if found.len() > limit {
        found.select_nth_unstable_by(limit - 1, order);
        found.truncate(limit);
    }
    found.sort_by(order);
    found.into_iter().map(|found| found.emoji).collect()
}
