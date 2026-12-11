# The emoji picker's data

What akari-core gives the emoji picker for reacting: Unicode's emoji and their names, the user's
servers' emoji and which of them may be used where, the recently used reactions, the hover
bar's quick reactions and search. The rules are Discord's client's as read in canary 671549
(the reactions read, §2.1, §3.8 and §5), not observed. Departures are marked *Akari:*. How the
picker looks and behaves is in [../ui](../ui).

## Unicode emoji

`akari_core::emoji` takes Unicode's emoji from the `emojis` crate (0.9.1): Unicode 18.0's
`emoji-test.txt` order and groups, CLDR's English names, GitHub's gemoji short codes, skin tones
and emoji versions. Further short names come from iamcal/emoji-data (master at e77759c2, Emoji
17.0): `crates/akari-core/src/emoji/names.rs` is generated from its `emoji.json` with
`cargo run -p akari-core --example emoji_names -- emoji.json "master at e77759c2"` and holds each
listed emoji's short names in iamcal's order, hyphens written as underscores (`man-frowning` is
`man_frowning`); it has 1,914 of the 1,923 emoji, all but the nine of Emoji 18.0, and a test
says when that changes. `crates/akari-core/src/emoji/aliases.rs` is Akari's own short list of
names Discord's users commonly type that none of the data holds, or holds only inside a longer
name (`slight_smile`, `hugging`, `first_place`). The notices are in
[THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md).

- `unicode_groups(newest)` lists 1,923 emoji in the nine CLDR groups (Smileys & Emotion through
  Flags), each group in Unicode's order, without skin-toned variants and without components.
- **Names.** `UnicodeEmoji::name` is the name an emoji is shown by: gemoji's first short code
  that is a word (`thumbsup`, not `+1`; `thinking`, not iamcal's `thinking_face`), a flag as
  `flag_de`, skin tones as `_tone1` to `_tone5` (two for a pair); without a gemoji word iamcal's
  first (`t_rex`, `phoenix`), else Unicode's name with underscores (`cracking_face`).
  `emoji::shortcode`, which names an emoji in the hover card, gives the same name to what the
  message parser counts as one emoji, and none to ©, ® and ™, which Discord leaves as text in a
  message; the picker calls them `copyright`, `registered` and `tm`. `emoji::reaction_shortcode`,
  which names a Unicode reaction in tooltips, menus and the reactions window, also accepts
  unqualified forms (`⚧`, `👁‍🗨`, `❤`). *Akari:* it gives ©, ® and ™ no name either, so such a
  reaction is named by the glyph itself; the official client names them `:copyright:`,
  `:registered:` and `:tm:` there. `shortcodes()` are the further names search reads: iamcal's
  short names, Akari's aliases and gemoji's other codes (`thinking_face`, `slight_smile`, `+1`),
  each once and without the shown name; `cldr_name()` is Unicode's name (`thumbs up`). *Akari:*
  the official client names emoji from a table of its own, which Akari doesn't carry: some shown
  names differ (🙂 is `slight_smile` there, `slightly_smiling_face` here), and some of its names
  find nothing here (the family forms such as `family_mwg`).
- **What the host draws.** Every read that returns Unicode emoji takes `newest`, the newest emoji
  version the host's emoji font draws, and leaves out newer ones. *Akari:* Discord draws its own
  images (Twemoji) and lists every emoji; Akari draws the system's font, so the app decides the
  version for the system it runs on.
- **Skin tones.** `UnicodeEmoji::takes_skin_tone` is true for the 313 emoji of one person, which
  come in six forms; `with_skin_tone(tone)` gives such an emoji's form in a `SkinTone` (the
  default, then light to dark) and any other emoji as it is. The 19 two-person emoji (🤝, 👫, 💏,
  …), which the crate has in 26 forms, never take the tone: Discord's data marks them apart, and
  its picker shows and sends their default form whatever the tone. Older emoji got their toned
  forms by Emoji 4.0 at the latest, so a font that draws the base draws its tones. The ffi's
  `UnicodeEmoji.skin_tones` are the five toned forms, light to dark, empty for the others.
- **What a pick sends** (`PickerEmoji::reaction`): the emoji itself, fully qualified, but ©, ®,
  ™, ⚧ and 👁‍🗨 without U+FE0F. The official client reacts with an emoji as its own list writes
  it, and its list (desktop 0.0.425) writes these five without the selector; Discord tells
  reactions apart by the exact string, so a pick sent the same way joins its users' reaction.
  An emoji of one person goes in the user's skin tone (`PickerEmoji::with_skin_tone` first; the
  ffi's `picker_reaction(emoji, tone)`), as the official client sends it from the picker, the
  hover bar and the menu ([user-settings.md](user-settings.md#the-skin-tone)).

## The user's servers' emoji

The store keeps each server's custom emoji (name, animated, available, managed, the roles that
may use it; [models.md](models.md)), sorted by ID, from READY, GUILD_CREATE and
GUILD_EMOJIS_UPDATE, with `GuildEmojisChanged` when a server's list changes
([dispatches.md](dispatches.md)). They are in the disk cache's guild row ([cache.md](cache.md)).

`Store::emoji_access(channel, emoji)` says whether the user may react with one in a channel, by
the REACTION intention of Discord's emoji filter:

| `EmojiAccess` | When |
|---|---|
| `External` | In a server's channel, another server's emoji, and the user lacks Use External Emojis there (a timeout takes it away too) |
| `RoleLocked` | The emoji is for some roles, and the user's member in its server has none of them |
| `Unavailable` | `available` is false: the server lost the boosts the emoji needs |
| `NitroLocked` | Without Nitro (any tier): an animated emoji, or another server's unless it is an integration's (`managed`). In a DM or group DM every server's emoji is another's, and no permission applies |
| `Usable` | Otherwise |

*Akari:* the order the reasons are checked in isn't from the read. Akari checks the reasons the
picker hides first, so an unavailable emoji of another server in a channel without external
emoji is hidden, not dimmed.

`Store::custom_emoji_sections(channel)` is the picker's list of servers: the channel's own server
first, then the rail's order (folders in their place). As in the official picker (read in desktop
0.0.425), a server's section leaves out `External` and `RoleLocked` emoji and lists `Unavailable`
and `NitroLocked` ones with their reason for the app to dim; the emoji the user may use come
first, then the dimmed ones, each part by name in character code order (capitals before small
letters). A server left without any is left out. An unknown channel has none.

## Recently used reactions

*Akari:* Discord keeps the emoji a user reacts with in the frecency of the
FRECENCY_AND_FAVORITES_SETTINGS proto, synced across devices, with up to ten recent uses per
emoji, beside the favourites. Akari doesn't read or write that proto: it counts on its own, per
account, from its first reaction on, and has no favourites.

- A use is counted when `Account::react` adds the user's reaction (the store showed it as not
  theirs), wherever the click was: a pill, a quick reaction, the picker. Taking one back, a
  click on what is the user's already and a click the message's actions refuse count nothing; a
  reaction Discord refuses afterwards stays counted.
- Each emoji keeps its count and its last use: a Unicode emoji by its fully qualified form
  without a skin tone (❤ and ❤️ count as one, 👍🏽 counts as 👍), a custom one by ID with the name
  it last came with. At most 42 (`RECENT_REACTIONS`, the official client's 42 frequently used); a
  new emoji in a full list takes the place of the weakest other one, so a use always shows. What
  shows matches the official client (desktop 0.0.425), which shows a toned emoji as its base
  emoji too. *Akari:* that client counts each tone on its own and shows the base emoji at the
  place of its best-ranked tone; Akari sums the tones' counts, so a toned use takes no place of
  its own.
- **Rank:** the count times a weight for the last use's age, Discord's frecency weights: 100
  within 3 days, 70 within 15, 50 within 30, 30 within 45, 10 within 80, and 1 after that (Discord
  drops to 0); at the same score the later use first.
- They are kept in the disk cache (`user_settings`, key `reaction_uses`). READY doesn't carry
  them; a READY before the restore adds its session's uses to the cached ones.

`Store::recent_reactions(channel, newest)` is the picker's Frequently Used there: the ones the
user may use there, then the locked ones, each part best first, by the servers' lists' filter but
without `Unavailable` ones (the official client's Frequently Used leaves out what nobody can
use), without custom emoji none of the user's servers has and without Unicode emoji newer than
`newest`. While no use is counted it is the official client's starter list (read in desktop
0.0.425), which that client ranks as frequently used until the user's first reaction: 💯, 👍, 👎,
❤️, ☝️, 👀, 😩, 😆, ✅ and ❌ (`100`, `thumbsup`, `thumbsdown`, `heart`, `point_up`, `eyes`, `weary`,
`laughing`, `white_check_mark`, `x`), in memory only, never in the cache; the first use takes its
place. No event: the picker reads it when it opens.

## Quick reactions

`Store::quick_reactions(channel, newest)` are the hover bar's three: the recently used reactions
the user may use there (`Usable`), filled from 💯, 😆 and 💖 (`100`, `laughing`,
`sparkling_heart`), each emoji once, none newer than `newest`; before the user's first reaction
the starter list's first three, 💯, 👍 and 👎. *Akari:* Discord leaves out what its filter
rejects; Akari keeps only what a click can add, so a locked emoji never fills a place. No event:
the bar reads them when it shows.

## Search

`Store::search_emoji(channel, query, newest, limit)`:

- **The query:** spaces and colons around it are left out (`:smile:`), case doesn't matter, and
  it is compared both as typed (`+1`) and with its words joined by underscores and other
  punctuation dropped (`flag: germany` is `flag_germany`, as Unicode's names are compared). `+`,
  and a `-` at the start, stay as they are: `+1` and `-1` find 👍 and 👎 by gemoji's codes, not
  every name with a `1`. Spaces and underscores don't count on either side, as in the official
  search: `hearteyes` and `heart eyes` find `heart_eyes`, `blob_wave` finds a server's `BlobWave`.
  A word's start is still told by the underscores. *Akari:* a hyphen after the start counts as a
  space, so `man-frowning` finds `man_frowning`; the official search keeps it and finds nothing.
- **What it finds:** a Unicode emoji by its short name, its other short names (iamcal's, Akari's
  aliases, gemoji's) or Unicode's name; a custom emoji by its name, among those the servers'
  lists show there except unavailable (boost-lost) ones.
- **Order:** those the user may use first; then how well the best name matches: the whole name,
  its start, a word's start (after `_`), anywhere; then the channel's own server, Unicode, the
  other servers; then the picker's own order.
- **Speed:** in a release build, with Unicode's 1,923 emoji and 2,000 custom emoji, on a Mac
  under load: 0.16 ms (`e`) to 0.54 ms (`thumbs up`) a search, 0.27 ms over ten typical queries
  (measured 9 December 2026). The first search also works out every catalog emoji's names and
  their forms without separators, once, in about 0.9 ms, and keeps them while the app runs: 4,328
  names and 2,815 forms, 256 KB in all (87 KB of it text). Only the results up to the limit are
  sorted. The store's lock is held only while the custom emoji are matched;
  akari-ffi's `search_emoji` runs on Akari's runtime.
- *Akari:* no CLDR keywords (Discord finds 😀 by "happy"; neither the `emojis` crate nor iamcal
  has keywords), no boost for frequently used emoji, and Discord's own ranking wasn't read.

## Not done

Favourites, Discord's frecency proto, CLDR keywords, the picker in the composer (where the official
client inserts `:thumbsup::skin-tone-3:`) and `+:name:` are in the backlog.
