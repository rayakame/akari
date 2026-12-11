//! Unicode's emoji as the picker lists them: groups in CLDR order from the `emojis` crate
//! (Unicode's emoji data and gemoji's short codes), each emoji with the short name it is shown by
//! and the further names search finds it by (iamcal/emoji-data's, Akari's aliases).

use std::borrow::Cow;
use std::fmt;
use std::sync::OnceLock;

mod aliases;
mod names;

/// An emoji version (UTS #51): when an emoji came. A host leaves out emoji newer than its font
/// draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmojiVersion {
    pub major: u16,
    pub minor: u16,
}

impl EmojiVersion {
    /// The newest version the catalog has.
    pub const NEWEST: Self = Self::new(18, 0);

    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
}

/// A CLDR emoji group, the picker's categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmojiGroup {
    SmileysAndEmotion,
    PeopleAndBody,
    AnimalsAndNature,
    FoodAndDrink,
    TravelAndPlaces,
    Activities,
    Objects,
    Symbols,
    Flags,
}

impl EmojiGroup {
    /// Every group, in CLDR's order.
    pub const ALL: [Self; 9] = [
        Self::SmileysAndEmotion,
        Self::PeopleAndBody,
        Self::AnimalsAndNature,
        Self::FoodAndDrink,
        Self::TravelAndPlaces,
        Self::Activities,
        Self::Objects,
        Self::Symbols,
        Self::Flags,
    ];
}

/// The skin tone the user picks for emoji of one person, Discord's five and the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SkinTone {
    /// Yellow: no modifier.
    #[default]
    Default,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl SkinTone {
    /// The default, then light to dark.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Light,
        Self::MediumLight,
        Self::Medium,
        Self::MediumDark,
        Self::Dark,
    ];

    /// Its modifier (U+1F3FB to U+1F3FF), as Discord's settings keep it; empty for the default.
    pub fn modifier(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Light => "\u{1f3fb}",
            Self::MediumLight => "\u{1f3fc}",
            Self::Medium => "\u{1f3fd}",
            Self::MediumDark => "\u{1f3fe}",
            Self::Dark => "\u{1f3ff}",
        }
    }

    /// The tone whose [`modifier`](Self::modifier) `text` is.
    pub fn from_modifier(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tone| tone.modifier() == text)
    }

    fn form(self) -> emojis::SkinTone {
        match self {
            Self::Default => emojis::SkinTone::Default,
            Self::Light => emojis::SkinTone::Light,
            Self::MediumLight => emojis::SkinTone::MediumLight,
            Self::Medium => emojis::SkinTone::Medium,
            Self::MediumDark => emojis::SkinTone::MediumDark,
            Self::Dark => emojis::SkinTone::Dark,
        }
    }
}

/// A Unicode emoji the catalog knows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnicodeEmoji(&'static emojis::Emoji);

impl fmt::Debug for UnicodeEmoji {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("UnicodeEmoji").field(&self.as_str()).finish()
    }
}

impl UnicodeEmoji {
    /// The emoji `emoji` is, skin-toned ones too; an unqualified form (❤ without its variation
    /// selector) gives the fully qualified one.
    pub fn get(emoji: &str) -> Option<Self> {
        emojis::get(emoji).map(Self)
    }

    /// The emoji itself, fully qualified.
    pub fn as_str(self) -> &'static str {
        self.0.as_str()
    }

    /// The short name it is shown by, without colons: gemoji's first that is a word (`thumbsup`,
    /// not `+1`), a flag as `flag_de`, skin tones as `_tone1`–`_tone5`, else iamcal/emoji-data's
    /// first word (`phoenix`), else Unicode's name with underscores (`cracking_face`).
    /// [`shortcode`] names it the same.
    pub fn name(self) -> Cow<'static, str> {
        if let Some(flag) = flag(self.as_str()) {
            return Cow::Owned(flag);
        }
        let tone = self
            .0
            .skin_tone()
            .filter(|&tone| tone != emojis::SkinTone::Default);
        let base = match tone {
            Some(_) => self
                .0
                .with_skin_tone(emojis::SkinTone::Default)
                .unwrap_or(self.0),
            None => self.0,
        };
        let name = word(base.shortcodes())
            .or_else(|| word(short_names(base.as_str()).iter().copied()))
            .map_or_else(|| Cow::Owned(unicode_name(base.name())), Cow::Borrowed);
        match tone.map(tones) {
            Some((first, Some(second))) => Cow::Owned(format!("{name}_tone{first}_tone{second}")),
            Some((first, None)) => Cow::Owned(format!("{name}_tone{first}")),
            None => name,
        }
    }

    /// Its other short names, which search reads: iamcal's, Akari's aliases for names Discord's
    /// users commonly type and gemoji's codes, each once and without the shown one (`+1` for 👍,
    /// `thinking_face` for 🤔, `slight_smile` for 🙂); none for a skin-toned variant.
    pub fn shortcodes(self) -> impl Iterator<Item = &'static str> {
        let name = self.name();
        let iamcal = short_names(self.as_str());
        let aliases = aliases::of(self.as_str());
        iamcal
            .iter()
            .copied()
            .chain(
                aliases
                    .iter()
                    .copied()
                    .filter(move |alias| !iamcal.contains(alias)),
            )
            .chain(
                self.0
                    .shortcodes()
                    .filter(move |code| !iamcal.contains(code) && !aliases.contains(code)),
            )
            .filter(move |&code| code != name)
    }

    /// Unicode's English name (`thumbs up`, `flag: Germany`).
    pub fn cldr_name(self) -> &'static str {
        self.0.name()
    }

    pub fn group(self) -> EmojiGroup {
        match self.0.group() {
            emojis::Group::SmileysAndEmotion => EmojiGroup::SmileysAndEmotion,
            emojis::Group::PeopleAndBody => EmojiGroup::PeopleAndBody,
            emojis::Group::AnimalsAndNature => EmojiGroup::AnimalsAndNature,
            emojis::Group::FoodAndDrink => EmojiGroup::FoodAndDrink,
            emojis::Group::TravelAndPlaces => EmojiGroup::TravelAndPlaces,
            emojis::Group::Activities => EmojiGroup::Activities,
            emojis::Group::Objects => EmojiGroup::Objects,
            emojis::Group::Symbols => EmojiGroup::Symbols,
            emojis::Group::Flags => EmojiGroup::Flags,
        }
    }

    /// Whether the user's skin tone applies to it: an emoji of one person. Two-person emoji (🤝,
    /// 👫) never take it, as in Discord's picker.
    pub fn takes_skin_tone(self) -> bool {
        self.0.skin_tones().is_some_and(|forms| forms.count() == 6)
    }

    /// Its form in `tone` when it [takes one](Self::takes_skin_tone), else itself.
    pub fn with_skin_tone(self, tone: SkinTone) -> Self {
        if !self.takes_skin_tone() {
            return self;
        }
        self.0.with_skin_tone(tone.form()).map_or(self, Self)
    }

    /// Its default (yellow) skin-tone form, or itself if it has no skin tones.
    pub fn default_tone(self) -> Self {
        self.0
            .with_skin_tone(emojis::SkinTone::Default)
            .map_or(self, Self)
    }

    pub fn version(self) -> EmojiVersion {
        let version = self.0.emoji_version();
        EmojiVersion::new(
            u16::try_from(version.major()).unwrap_or(u16::MAX),
            u16::try_from(version.minor()).unwrap_or(u16::MAX),
        )
    }
}

/// A Unicode emoji's name as Discord's hover card and popout show it, without colons, as
/// [`UnicodeEmoji::name`] gives it (`grinning`, `thumbsup_tone3`, `flag_de`), a lone regional
/// indicator as `regional_indicator_a`. `None` for anything Discord's message parser doesn't count
/// as exactly one emoji (akari-markdown's rule): text-presentation symbols without their variation
/// selector, and ©, ® and ™, which it leaves as text.
pub fn shortcode(text: &str) -> Option<String> {
    shortcode_lookup(text, true)
}

/// A Unicode reaction's name as tooltips, menus and the reactions window show it, without colons
/// (`grinning`, `thumbsup_tone3`, `flag_de`), a lone regional indicator as `regional_indicator_a`.
/// Unlike [`shortcode`], accepts unqualified forms (such as `⚧`, `👁‍🗨` and `❤`) that Discord
/// sends in reactions without U+FE0F; ©, ® and ™ still return `None`.
pub fn reaction_shortcode(text: &str) -> Option<String> {
    shortcode_lookup(text, false)
}

fn shortcode_lookup(text: &str, exact: bool) -> Option<String> {
    let mut chars = text.chars();
    if let (Some(first), None) = (chars.next(), chars.next())
        && let Some(letter) = regional_letter(first)
    {
        return Some(format!("regional_indicator_{letter}"));
    }
    if matches!(text.trim_end_matches('\u{fe0f}'), "©" | "®" | "™") {
        return None;
    }
    UnicodeEmoji::get(text)
        .filter(|emoji| !exact || emoji.as_str() == text)
        .map(|emoji| emoji.name().into_owned())
}

fn flag(emoji: &str) -> Option<String> {
    let mut letters = emoji.chars().filter(|&c| c != '\u{fe0f}');
    let (Some(first), Some(second), None) = (letters.next(), letters.next(), letters.next()) else {
        return None;
    };
    Some(format!(
        "flag_{}{}",
        regional_letter(first)?,
        regional_letter(second)?
    ))
}

fn short_names(emoji: &str) -> &'static [&'static str] {
    names::SHORT_NAMES
        .binary_search_by(|(listed, _)| (*listed).cmp(emoji))
        .map_or(&[], |index| names::SHORT_NAMES[index].1)
}

// iamcal and gemoji list `+1` before `thumbsup`; Discord's names are words.
fn word<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    names.find(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

// Light 1 … dark 5; a pair (light and medium-light, …) in the crate's order, each first tone with
// the four others.
fn tones(tone: emojis::SkinTone) -> (u8, Option<u8>) {
    let index = tone as u8;
    if index <= 5 {
        return (index, None);
    }
    let pair = index - 6;
    let first = pair / 4 + 1;
    let others: Vec<u8> = (1..=5).filter(|&tone| tone != first).collect();
    (first, others.get(usize::from(pair % 4)).copied())
}

fn unicode_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| match c {
            ' ' | '-' => Some('_'),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

fn regional_letter(c: char) -> Option<char> {
    let offset = u32::from(c).checked_sub(0x1F1E6)?;
    (offset < 26).then(|| char::from(b'a' + offset as u8))
}

/// A group's emoji as the picker lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnicodeGroup {
    pub group: EmojiGroup,
    pub emojis: Vec<UnicodeEmoji>,
}

/// The picker's Unicode emoji: groups in CLDR's order, each group's emoji in Unicode's order,
/// without skin-toned variants and without emoji newer than `newest`; a group left empty is left
/// out.
pub fn unicode_groups(newest: EmojiVersion) -> Vec<UnicodeGroup> {
    let mut groups: Vec<UnicodeGroup> = Vec::with_capacity(EmojiGroup::ALL.len());
    for emoji in listed() {
        if emoji.version() > newest {
            continue;
        }
        match groups.last_mut() {
            Some(last) if last.group == emoji.group() => last.emojis.push(emoji),
            _ => groups.push(UnicodeGroup {
                group: emoji.group(),
                emojis: vec![emoji],
            }),
        }
    }
    groups
}

// Best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Match {
    Exact,
    Prefix,
    WordPrefix,
    Contains,
}

pub(crate) struct Query {
    // As typed, for codes such as `+1`.
    raw: String,
    // As names are compared: words joined by underscores.
    words: String,
    // Without separators, as the official search compares names (`hearteyes`, `blob wave`).
    bare: String,
    // The query had separators: `bare` finds what the other two don't in a name without them.
    separated: bool,
}

// `flag: Germany` is `flag_germany`. `+` and a leading `-` stay literal so `+`, `+1`, `-` and `-1`
// search by those codes instead of becoming empty or a word separator.
pub(crate) fn search_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (idx, c) in name.char_indices() {
        match c {
            ' ' | '_' => out.push('_'),
            '-' if idx > 0 => out.push('_'),
            '-' | '+' => out.push(c),
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

fn is_separator_at(at: usize, c: char) -> bool {
    matches!(c, ' ' | '_') || (c == '-' && at > 0)
}

fn has_separators(text: &str) -> bool {
    text.char_indices().any(|(at, c)| is_separator_at(at, c))
}

fn bare(text: &str) -> Cow<'_, str> {
    if has_separators(text) {
        Cow::Owned(
            text.char_indices()
                .filter_map(|(at, c)| (!is_separator_at(at, c)).then_some(c))
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

impl Query {
    // Colons around a name are left out (`:smile:`).
    pub(crate) fn new(text: &str) -> Option<Self> {
        let raw = text.trim().trim_matches(':').trim().to_lowercase();
        let words = search_key(&raw);
        let bare = bare(&words).into_owned();
        let separated = bare != raw && bare != words;
        (!raw.is_empty() && !words.is_empty()).then_some(Self {
            raw,
            words,
            bare,
            separated,
        })
    }

    // `key` is lowercase. The underscored forms alone decide a word's start.
    #[cfg(test)]
    pub(crate) fn rank(&self, key: &str) -> Option<Match> {
        let mut bare_buf = String::new();
        self.rank_into(key, &mut bare_buf)
    }

    // `key` is lowercase.
    pub(crate) fn rank_into(&self, key: &str, bare_buf: &mut String) -> Option<Match> {
        self.rank_with(key, has_separators(key), |query| {
            fill_bare(key, bare_buf);
            rank_plain(bare_buf, query)
        })
    }

    pub(crate) fn rank_unicode(&self, names: &SearchNames) -> Option<Match> {
        names
            .0
            .iter()
            .filter_map(|SearchName { name, bare }| {
                self.rank_with(name, bare.is_some(), |query| {
                    rank_plain(bare.as_deref()?, query)
                })
            })
            .min()
    }

    // `bare_rank` ranks the key's form without separators, which only a key with them has.
    fn rank_with(
        &self,
        key: &str,
        separators: bool,
        bare_rank: impl FnOnce(&str) -> Option<Match>,
    ) -> Option<Match> {
        let mut found = rank(key, &self.raw);
        if self.words != self.raw {
            found = found.into_iter().chain(rank(key, &self.words)).min();
        }
        if found == Some(Match::Exact) || self.bare.is_empty() {
            return found;
        }
        let bare = if separators {
            bare_rank(&self.bare)
        } else if self.separated {
            rank(key, &self.bare)
        } else {
            None
        };
        found.into_iter().chain(bare).min()
    }
}

// Every name search compares for a catalog emoji: worked out once, as each keystroke compares
// them all.
pub(crate) struct SearchNames(Box<[SearchName]>);

struct SearchName {
    name: Box<str>,
    // Without separators, for a name that has any.
    bare: Option<Box<str>>,
}

impl SearchNames {
    fn of(emoji: UnicodeEmoji) -> Self {
        let mut names: Vec<String> = vec![emoji.name().into_owned(), search_key(emoji.cldr_name())];
        for name in emoji.shortcodes() {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        Self(
            names
                .into_iter()
                .map(|name| {
                    let bare =
                        has_separators(&name).then(|| bare(&name).into_owned().into_boxed_str());
                    SearchName {
                        name: name.into_boxed_str(),
                        bare,
                    }
                })
                .collect(),
        )
    }
}

// The catalog with the names search compares, in the catalog's order.
pub(crate) fn searchable() -> impl Iterator<Item = (UnicodeEmoji, &'static SearchNames)> {
    static NAMES: OnceLock<Vec<SearchNames>> = OnceLock::new();
    listed().zip(NAMES.get_or_init(|| listed().map(SearchNames::of).collect()))
}

fn fill_bare(key: &str, buf: &mut String) {
    buf.clear();
    buf.extend(
        key.char_indices()
            .filter_map(|(at, c)| (!is_separator_at(at, c)).then_some(c)),
    );
}

// `key` has no separators, so word prefixes do not apply and linear substring search suffices.
fn rank_plain(key: &str, query: &str) -> Option<Match> {
    if key == query {
        Some(Match::Exact)
    } else if key.starts_with(query) {
        Some(Match::Prefix)
    } else if key.contains(query) {
        Some(Match::Contains)
    } else {
        None
    }
}

fn rank(key: &str, query: &str) -> Option<Match> {
    if key == query {
        return Some(Match::Exact);
    }
    if key.starts_with(query) {
        return Some(Match::Prefix);
    }
    let mut found = None;
    for (at, _) in key.match_indices(query) {
        if key[..at].ends_with('_') {
            return Some(Match::WordPrefix);
        }
        found = Some(Match::Contains);
    }
    found
}

pub(crate) fn listed() -> impl Iterator<Item = UnicodeEmoji> {
    emojis::iter().map(UnicodeEmoji)
}

#[cfg(test)]
mod tests;
