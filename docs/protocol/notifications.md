# Notifications

Which messages Akari tells the user about, in which words, the number on the app's icon, and the
inbox's recent mentions.
The core decides all of it and keeps what it decided as records; a host only presents them
([ui/notifications.md](../ui/notifications.md)).
The rules are the official desktop client's, read from its code (desktop 0.0.427, web build
693686; every module below is that build's). None of it has been compared with real banners
yet: it is **unverified** against traffic unless a line says otherwise.

## What a message is to the user

Every live MESSAGE_CREATE gets one classification (`concern`), which the badges and the
notifications both read, so the red counts and the banners can't drift apart:

- **Mentions** as the official client tests them before any suppression (module 451919): a
  direct mention (also a reply to the user's own message with its ping on, kept as `reply`),
  @everyone or @here, a role of the user's (only with their member). A reply whose answered
  message is missing isn't a reply to the user.
- **The place:** a DM or a group DM (each with whether it is a message request or spam), a
  channel, a voice or stage chat, or a thread (joined or not, with the member's own level).
- **Mutes:** the guild's, the parent's (a channel's category, a thread's channel), the
  channel's own, the thread member's, and for a thread its channel's category.
- **Levels:** the badges' (`Store::notification_level`: own, the nearest parent's, a
  thread's channel's then its category's, the guild's, its default), which a thread without a
  level of its own also inherits (module 607508), and the gate's, the official client's
  `resolvedMessageNotifications` (module 543465): own, the direct parent's, the guild's, its
  default. For a thread the gate skips the category.
- The guild's suppress settings, whether the author, or the user who ran the command an app's
  message answers (`interaction_metadata.user`), is blocked or ignored (module 994500), whether
  the author has Discord's SPAMMER flag, whether the user may view the channel, and whether it
  is an opt-in channel the user didn't pick. For that the user's `OPT_IN_CHANNELS_ON` alone
  counts, also in a server without the `COMMUNITY` feature (module 543465:252-265,287-292); the
  client's unread rule needs both (module 395504:15-25), and so do Akari's badges.

The badges keep their own rules on top of it ([read-states.md](read-states.md#mentions)); a
THREAD_STARTER_MESSAGE is classified again by its parent for the rule.

## When a message notifies

Only a live MESSAGE_CREATE does, and only one that is new to the user: past the read position,
the first time the store sees it, and not the user's own, except a result of the user's own
poll, which the official client judges as anyone's (module 448761). READY carries no messages,
and history pages and the disk cache never notify.

Then the official client's rule `$` over its gate `K` (module 411238) decides, in this order;
the first "no" ends it:

| No notification for | Client |
|---|---|
| A message sent with @silent (`SUPPRESS_NOTIFICATIONS`, 1 << 12) | `$` |
| A thread's starter message whose parent the store lacks; one whose parent it has is judged and titled by the parent | `$` |
| An author with the SPAMMER flag | `K` |
| A channel behind the age gate the user hasn't agreed to ([attachments.md](../ui/attachments.md#the-age-gate)) | `K` |
| Do Not Disturb, or quiet mode ([below](#status-and-quiet-mode)) | `K` |
| A muted guild, a muted parent, a muted channel or DM, a level of "nothing", or an opt-in channel the user didn't pick | `K`, `allowNoMessages` (module 543465) |
| A blocked or ignored author, or an app's message such a user ran | `$` |
| The channel open in the window while the window has focus ([below](#window-focus)) | `$` |
| A CHANGELOG message (type 47): the official client notifies only its latest changelog, which Akari doesn't know | module 534765 |
| A message request or a spam DM, one-to-one or a group (module 380335 checks every private channel); a group's "recipient removed" line | `$` |
| A system message the client has no line for (module 779014): a call the user is in, a recipient added or removed without the user it names, a purchase without its product | module 411238 throws and posts nothing |

What passes then notifies:

- **A channel, a DM or a group DM:** every message where all messages notify (no mute, the
  rule's level all messages, not an unpicked opt-in channel), else a mention that the guild's
  suppress settings let through. A DM's level is the DM settings' and its own override, so a DM
  set to mentions notifies only mentions, as in the client.
- **A voice or stage chat:** only a mention. The official client notifies every message there
  only while connected to the call, which Akari never is. *Akari:* the apps don't open voice
  chats yet, so a click on such a notification opens the channel's server on macOS, where the
  client opens the chat (module 534765), and only an ack from another session clears it.
- **A thread:** only a joined one, never one whose member is muted. Its own level (the member's
  flags `ALL_MESSAGES` 2, `ONLY_MENTIONS` 4, `NO_MESSAGES` 8, read in that order as the client
  does, module 607508) decides; without one it inherits "nothing" when its channel isn't in the
  store or its channel's category is muted, else the badges' level. Inside a thread the guild's suppress settings don't apply:
  @everyone and roles count whatever the guild says (module 411238). A mention in a thread the
  user hasn't joined adds to the badge ([read-states.md](read-states.md#mentions)) and makes no
  notification.

Not applicable to Akari, so left out: Family Center's restricted hours, required actions,
managed (app) channels, RPC's suppression, activity instances, lurking, the game overlay,
activity invites, the premium referral line, checkpoint cards and the DM quirk that drops
three characters of a message starting with `> -# *` (module 411238).

*Akari:* a spam DM or group DM never notifies; the official client lets one through, since to it
a DM that is spam isn't a message request (module 380335).

## New forum and media posts

A THREAD_CREATE with `newly_created` in a forum or media channel is judged by the official
client's post rule (`q1` over `K`, module 411238): not the user's own post, not a blocked or
ignored owner's, not in a forum behind the age gate, not under Do Not Disturb or quiet mode,
not in a muted guild, category or forum, not in the forum open while the window has focus;
then the forum's "New Posts Created" override (`NEW_FORUM_THREADS_ON` 1 << 14 before
`NEW_FORUM_THREADS_OFF` 1 << 13, [user-settings.md](user-settings.md#user-guild-settings)),
else only where all messages notify (module 543465).

*Akari:* the official client names the post by its owner from its user store and shows nothing
without one (module 534765); Akari's store rarely has the owner, so a post that passes waits up
to 30 s for its first message (the message with the post's ID), whose author names it, and is
judged again then, so Do Not Disturb, quiet mode, focus or a mute that came meanwhile holds it
back. No first message in that time, no notification. A first message by a SPAMMER-flagged author shows none.
What clears a channel's notifications ends the post's wait too: an ack of the post from any
session, the post opened, focus regained with it open. A new session forgets the waiting posts.

*Akari:* a first message sent with @silent (`SUPPRESS_NOTIFICATIONS`) shows none either. The
client notifies the post at THREAD_CREATE, whatever its first message says; Akari names the post
by that message and honours its @silent.

The post's first message can also pass the message rule (the user joined the post). *Akari:*
one notification: the post's record is kept, with the same IDs, where the client could show
two.

## Title and body

The core words the title; the body is a rule (`NotificationBody`) whose words a host supplies,
so each host uses its own language's strings. The English below is the client's.

**Title** (`Z` in module 411238, channel names from module 47167), each part in Unicode
isolates (U+2068 … U+2069) as the client's `az` wraps them (module 551639):

- a text, announcement or voice channel: `Name (#channel, Category)`, `Name (#channel)`
  without a category, a voice channel without the `#`;
- a thread: `Name ("thread", channel)`;
- a thread's starter message: `Name (#parent, Category)`;
- a group DM: `Name (Group)`, or for a group without a name its recipients' names joined by
  ", ";
- a DM, a stage chat, a forum or a media channel: `Name`;
- a new post: `Server (#forum)` (`2IGVl5`, without isolates).

A channel or category Discord sent obfuscated (`OBFUSCATED`, 1 << 17, without a name) is
named "No Access" (`/YzI63`, module 47167) in these titles, without `#`. *Akari:* it is the one
word of the client's that the core writes into a title, in English, where the client writes the
user's language.

`Name` is the author's display name (the global name, else the username); server nicknames
wait for a member cache. *Akari:* group recipients are named by display name (the store has no
friend nicknames), and a nameless group whose recipients the store doesn't know gets the bare
`Name` (the client's fallback is the localized "{name}'s Group"). *Akari:* a system message
always gets its place; the client checks that its guild is known, which a stored channel's
always is.

**Body**, the first that applies (module 411238):

| Rule | Words (key) |
|---|---|
| A forward | "Forwarded a message" (`9ddYKt`) |
| A sticker | "Sent a sticker: {name}", the first sticker (`zY4v1B`) |
| A poll | "[poll] {question}" (`ImizdM`) |
| A poll's result | "The poll {question} has closed", the question from the result's embed (`9WrecI`) |
| A system message | The client's own text for it, not the message list's line (`SystemMessageUtils.stringify`, module 779014); none where it has none. Worded by the host from the record's message (`System`); [ui/notifications.md](../ui/notifications.md#a-banner) has the words |
| Content | The content by the notification rules ([below](#the-content)) |
| An embed, without content | The first embed's "title description", its description, its title, or its first field's "name value" |
| A voice message | "Sent a voice message" (`slFYgi`) |
| An attachment | "Uploaded {name}": the first attachment's title with its file's extension, else its file name (`51OkwL`, module 465856) |
| Nothing | No body |
| A new post | "{post} - Posted by {name}" (en-US; en-GB has an en dash), the author's server nickname from the message, else the username (`jPhTvT`, module 534765) |

### The content

The core stores the content raw; the FFI parses it when a host reads the record, with
akari-markdown's notification rules (`parse_notification`), the set the client's
`unparseWithMeta` applies for a notification (module 451909). The host joins the spans as the
client writes them:

- text and line breaks as written: bold, italics, quotes, headings, lists, links, @everyone,
  @here, slash commands and backslashes stay literal;
- code (inline and blocks) with its backticks, in isolates;
- a user as "@" and their name, in isolates; one the store doesn't know as written, in isolates
  too;
- a role as "@" and its name, a channel as `#name` (`#"name"` for threads, voice channels and
  categories, "@name" for a DM, a group DM's name bare), both in isolates; unknown ones as
  written, in isolates too, but a DM whose recipient the store doesn't have as "???" (module
  47167); a channel the user can't view by its name too, as the client doesn't ask, and one
  Discord sent obfuscated (`OBFUSCATED`, 1 << 17) as "No Access" (`/YzI63`, module 47167);
- a custom emoji as `:name:`; a timestamp formatted, style `f` when it has none;
- `<id:…>` with its name only (a linked role's ID goes);
- each spoiler, whatever is inside, as "<spoiler>" (`F+x38C` lowercased).

The client first turns CRLF into LF, tabs into four spaces and drops form feeds (module
478676); *Akari:* the content is parsed as it is. akari-markdown's README lists the corners
where the parse differs.

## Records, events and clearing

The core keeps each notification as a `NotificationRecord`: the message's and channel's IDs (a
post's are the post's), the guild, the kind (`Message` or `ForumPost`), the title, the body's
rule, the author (whose avatar is the icon) and the message as it arrived.

- **Twenty per channel**, the oldest dropped, as the client keeps them (module 534765).
  `NotificationAdded { channel_id, message_id }` says one arrived; the event doesn't say which
  one the cap dropped, so a host reads `Store::notification_ids(channel)` on either event and
  withdraws what it shows that isn't listed.
- **Cleared** with `NotificationsCleared { channel_id }`, only when the channel had some, when
  the channel enters the open channels, when a MESSAGE_ACK of type 0 for it comes from any
  session (whether or not it moves the read state; Akari's own ack clears when Discord's echo
  arrives, as in the client), when the window regains focus with it open, or when a new
  session's read states (READY, not a resume) have the channel read at or past every record it
  keeps. Nothing clears on an edit, a delete or the channel's removal; the client's banners stay
  too.
- The records live in memory only; a host removes what it showed at launch, as the client does.

*Akari:* the official client keeps the banners of what the user read on another device while it
was away: READY (its CONNECTION_OPEN) clears none (module 534765). Akari takes them back by the
new read states, a post's record by the post's own. The event clears a whole channel, so a
channel read only partway keeps all its records.

## Window focus

`Account::set_window_focused` is whether the main window has focus, as the client tracks its
main window (module 534765), not the app's activation. Until the host says otherwise, it is what
the client's properties say in `client_app_state` (focused unless built otherwise), so the rule
and Discord start from the same value.
While it has focus, the open channels (`set_open_channels`: the channel and the thread beside
it) don't notify, wherever their lists are scrolled. Focus regained clears their notifications.
*Akari:* both open channels are cleared, where the client clears its one selected channel.

It also sets `client_app_state`: every later request says "focused" or "unfocused", and so does
the next Identify ([client-properties.md](client-properties.md#fields)).

## Status and quiet mode

Do Not Disturb and quiet mode silence every notification. `Store::status` is the status the
user chose: one set with `Account::set_status` counts at once, until the synced settings name
another, and the account then stops sending it after a new session; else the synced one until
it expires; else online. `Store::quiet_mode` is quiet mode
(Focus mode) until its end. Both come from the settings proto
([user-settings.md](user-settings.md#status-and-quiet-mode)).

*Akari:* the ends are read when a message arrives; nothing writes an expired status back to the
settings, as the client does at the end (module 562518), and no event says the status changed.

## A resume's replay

*Akari:* the official client has no guard against a resume's replay. Akari doesn't want a wake
after a short sleep to fire a stack of banners, so from the connection's loss to RESUMED it
holds what would notify, up to twenty per channel, and at RESUMED delivers at most one per
channel: the newest held one that still passes the rule as things are then (Do Not Disturb,
quiet mode, focus, mutes; a post by the post rule) and is past the channel's read position. The
older ones go, and so does every one at or before the read position, so the user's own later
message, or any read past them, ends them. In between, a delete drops that message's; an ack,
an opened channel or focus regained drops the channel's; a new session (READY) drops them all.
A new post's notification is held under the post, as a thread's message is under the thread, so
new posts in one forum each get theirs; the client, with no replay of its own, shows every one.

## The app badge

`Store::app_badge` is the official client's Dock number (module 747310):

- `count`: every guild's mentions as the rail shows them, muted ones included and active joined
  threads with them, but none of low importance: a count that only "mention on all messages"
  made, which the client's `getTotalMentionCount` leaves out (module 458294;
  [read-states.md](read-states.md#mentions)); the DMs' and group DMs' unread messages (every
  message of an unmuted one counts); pending incoming friend requests that are neither spam nor
  ignored, each tested as the client's `isUnfilteredPendingIncoming` does (module 994500).
- `dot`: only when `count` is 0, an unmuted guild that shows unread. A DM never makes it. A host
  hides the dot when the user turned the unread badge off; the count always shows.

`AppBadgeChanged` comes at most once per write, after the write's other events, when the badge
moved: dispatches, READY, the cache's restore, mute ends and local acks all reach it.

*Akari:* message requests and spam DMs add nothing (a stranger's message shouldn't badge the
Dock), and a muted channel that its guild hides with "hide muted channels" adds nothing, as on
the rail, where the client's number would count it. Requests aren't cached, so before READY the
restored badge has none.

*Akari:* the client's Dock takes its requests from `getPendingCount` (module 994500): all
pending incoming requests less every spam-flagged one and every ignored pending one, at least 0,
so a request that is both spam and ignored counts once less there; it also adds pending game
friend requests (module 800828), which Akari doesn't keep. Akari counts each pending incoming
request that is neither.

## Recent mentions

The inbox's Mentions tab, as the official client keeps it (`RecentMentionsStore`, module 849171,
and its actions, module 378939). `Store::mentions` is the list, the newest first;
`MentionsChanged` says to read it again. The host keeps the filter on the device, as the client
keeps `recentMentionFilterSettings` in its local storage, and sets it with
`Account::set_mentions_filter`.

- **A page:** `GET /users/@me/mentions?before={message}&limit=25&guild_id={guild}&roles={bool}&everyone={bool}`,
  the client's query in its order: `before`, the oldest message the pages listed, only for a
  later page (*Akari:* also one a page left out, which the client's list keeps);
  `guild_id` only with "Include all servers" off; `roles` and `everyone` false when "Include
  @role mentions" or "Include @everyone mentions" is off. The client's request library writes
  the booleans as `true` and `false`, as read in its code and not seen on the wire: module
  378939 puts them in the query (lines 24 and 29), module 620632 drops the null values and hands
  it to superagent (lines 133-141), whose module 333405 writes each with `encodeURIComponent`
  (line 119). The answer is a list of messages, the newest first. One that doesn't decode is
  skipped and still counts: 25 entries mean more (the client's `length >= 25`). *Akari:* a later
  page that goes back no further ends the list, so it never asks for the same rows again.
- **Pages:** `Account::load_mentions` asks for the first page when the list reads `NotLoaded` or
  its first page failed, and returns at once otherwise; the first page replaces the list.
  `load_more_mentions` asks for the next one while the inbox is open and `has_more` says so,
  also after a failed one, and merges it in by ID, each message once; while closed it asks
  nothing, since closing keeps 25 rows. A failed first page reads `Failed` and keeps the rows
  the list showed (those a new session or a wider filter left); without rows it isn't an empty
  list. A failed later page keeps the rows and `has_more`.
- **The ✓:** `DELETE /users/@me/mentions/{message}` (`Account::remove_mention`). The row goes at
  once and nothing comes back on a refusal, as in the client; the call returns Discord's answer.
  Nothing is acked.
- **RECENT_MENTION_DELETE** (`message_id`) takes the row out, whether this device's ✓ or another's
  removed it.
- **Live mentions** join once per message where their ID puts them (*Akari:* the client puts each
  on top, though the gateway's order across channels isn't the IDs'), from the first page the host
  asks for on (*Akari:* the client keeps them from the session's start, but its first page replaces
  them anyway), by the client's rule `G`: a MESSAGE_CREATE in a channel the store has that mentions
  the user directly, by @everyone or @here unless that filter is off, or by one of their roles
  unless that one is off. The guild's suppress settings and mutes play no part. Left out: 1:1 DMs
  (group DMs stay), another server's while the filter names one, the user's own messages, system
  messages (a poll's result stays, even the user's own poll's), and a blocked or ignored author's
  or an app's message such a user ran.
- **Copies:** edits, reactions and deletes reach the rows as they reach every copy of a message;
  a reply's row keeps the message it answers known, a message that started a thread brings the
  thread into the store as a history page's does (*Akari:* the client's ChannelStore, module
  734057, takes no channel from a mentions page), and a row's media that waits for its
  explicit content scan is asked for ([cdn.md](cdn.md)). A row's reactions and actions are read
  by its IDs, and reacting works on it as on any copy, also where only the list has the message:
  the client's inbox draws its reactions live (module 713024 renders module 636922, whose 699352
  leaves them interactive).
- **Rows go** with the ✓, RECENT_MENTION_DELETE, MESSAGE_DELETE and MESSAGE_DELETE_BULK, the
  deletion of their channel or thread, leaving their guild, and a block or an ignore of their
  author: every RELATIONSHIP_ADD, RELATIONSHIP_UPDATE and RELATIONSHIP_REMOVE takes the rows of
  the users blocked or ignored then, as the client filters its list on each. *Akari:* a guild's
  outage only hides its rows until it is back, where the client drops them; but GUILD_CREATE
  lists only the threads the user joined, so the rows of the others go when it comes back.
  *Akari:* a row keeps no app command's runner, so a block and a narrower filter check its
  author only, where the client's `isBlockedOrIgnoredForMessage` checks the runner too; live
  mentions and pages check both.
- **Only rows the client draws:** the client draws no row for a channel it doesn't know, nor for
  an age-restricted channel (a thread by its parent) or one of an age-restricted server while the
  user's `nsfw_allowed` isn't true (module 874850's `$v`). Akari keeps such a row hidden, so it
  shows once the channel is known or the user may see it (`MentionsChanged` says so, as when a
  server's outage hides its rows and its return shows them), and the next page still goes on
  from it. A row it draws behind the age gate the user hasn't agreed to for that server shows
  only its text, without its attachments, embeds, stickers and reactions (`hideAccessories`),
  which the host decides by `Store::age_gate`. *Akari:* the client also hides every
  age-restricted row from a user it hasn't verified or inferred to be an adult (module 323073's
  `Jm`, by `ageVerificationStatus`), which Akari doesn't keep.
- **Only channels the user may view:** a server channel's rows hide, and its live mentions stay
  out, while the user lacks `VIEW_CHANNEL` there; DMs and groups always show. *Akari:* the
  client's row (module 713024's `sS`) checks no permission.
- **A new filter:** narrowing it (@everyone or roles off, a server named or changed) takes out
  the rows it refuses; widening keeps them (*Akari:* the client empties the list). Either way
  the list reads `NotLoaded` until the next first page, and a page on its way is dropped.
- **The inbox closed** (`Account::set_inbox_open`): closing keeps the newest 25 rows and, when it
  cut rows, says more (the client's `truncateMentions(25)`, module 849171's TRUNCATE_MENTIONS);
  while closed, live mentions keep it at 25 (*Akari:* the client's list grows), and a later page
  on its way when closing cut rows is dropped.
- **A new session** reads `NotLoaded` and keeps the rows until the first page replaces them,
  with the threads they're in that READY doesn't list (an archived one the user never joined),
  but for those of authors READY names as blocked or ignored (*Akari:* the client empties the
  list at CONNECTION_OPEN); an answer to a page asked before it is dropped.
- **While a page loads**, the edits, reactions, deletes and ✓ heard meanwhile reach its rows, a
  channel deleted, a server left and an author blocked or ignored meanwhile keep theirs out of
  it, and live mentions newer than a first page stay above it. Past 65,536 such changes the page
  fails rather than hold them all. A page also leaves out the messages of authors blocked or
  ignored before it, and they still count toward a full page (*Akari:* the client keeps them
  until the next relationship dispatch).
- The list isn't cached, as the client's isn't. *Akari:* no new first page when a row's
  attachment link is about to expire, as the client asks on opening; Akari renews signed links
  itself ([cdn.md](cdn.md)).

## Checking with akari-cli

`akari-cli notifications [--focused] [--open <channel_id>]...` connects as `tail` does, after
telling the account whether the window has focus (not unless `--focused`, so Identify already
says "unfocused") and which channels are open (`--open`, once each for a channel and the thread
beside it). It prints the status and quiet mode at READY, the Dock badge at start and on every
change, and until Ctrl+C (which also ends it while it connects) a line per notification and per
cleared channel:

```text
status: online, quiet mode: off
dock: 2
-- notifications, Ctrl+C to stop --
+ 300000000000000002/1580000000000000001  Mira (#general, Text Channels): hey @Akari Tester, @Moderators in #"Voice" <spoiler>
dock: 3
+ 300000000000000011/1580000000000000002  Mira (Weekend plans): Sent a sticker: wave
dock: 4
- 300000000000000002 cleared
dock: 1
```

The body is the client's English (a system message shows its type, since the CLI words no
system lines), titles lose their isolates, times are UTC and a line break shows as `\n`. It
never prints the token.

`akari-cli mentions list [--no-everyone] [--no-roles] [--guild <guild_id>] [--before <message_id>]`
asks for the first page with the filter as the inbox would and prints a line per row: the
message's ID, its channel's ID and where the channel is (`DM`, `group DM`, `message request`,
`spam`, `channel in <guild_id>`, `thread in <guild_id>`), then how many and whether more come.
With `--before` it asks for the newer pages first, as the inbox pages, until a full page lies
before that message or the list ends, and prints that page. IDs and counts only: no names, no
content. Rows of channels the store lacks or behind the age gate aren't counted, as the inbox
doesn't draw them; `RUST_LOG=akari_core::load=debug` logs each page's entries (`mentions`) and how
many carry a `guild_id` (`with_guild`). `akari-cli mentions remove <message_id>` takes a mention
off the list and says whether Discord took it.

```text
400000000000000299  300000000000000002  channel in 200000000000000001
400000000000000298  300000000000000020  thread in 200000000000000001
400000000000000297  300000000000000011  group DM
3 mentions, more: no
```

## Open points

- **A category at "nothing" or muted, with a thread at "all messages":** the thread notifies,
  following the client's code as read (its gate skips the category for a thread); not observed
  (**unverified**).
- **Mentions in threads the user never joined:** no notification, by the client's rule. Whether
  the client joins the user to such a thread first, and then notifies, is to be observed.
- **The recent mentions' answer:** whether its messages carry `guild_id`, whether it lists 1:1 DMs
  and message requests, and whether the ✓ changes the channel's badge (**unverified**).
