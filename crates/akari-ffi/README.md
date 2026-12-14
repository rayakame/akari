# akari-ffi

UniFFI bindings over `akari-core` and `akari-markdown` for Swift (macOS now, iOS later) and
Kotlin (Android, later). This crate holds bindings only: logic belongs in `akari-core` and
`akari-markdown`, and Apple-specific view-model behavior in AkariKit (`apps/apple/AkariKit`).

## How state crosses the boundary

- **Objects** (UniFFI objects, Swift classes holding an `Arc` handle) are the things with
  identity and behavior: `DiscordClient`, `Token`, `PasswordLogin`, `QrLogin`, `Account`,
  `Store`, `StoreSubscription`. Every method call costs a handle clone and two FFI calls.
- **Records** (Swift structs) are single items, copied once per read: `User`, `Guild`,
  `Channel`, `Message`, `MessageWindow`. The host keeps its copy until an event says the
  item changed, so views render from Swift values and never call into Rust per render.
  Messages and channels are deliberately not objects: a table cell reading three fields
  would cross the boundary three times on every configure.
- **Events carry IDs only**, plus the IDs needed to route them (a channel's guild, a
  message's channel). A subscriber pays only for what it shows, repeated changes to one
  item in a batch collapse into one read, and a view model always converges to the store's
  state at batch time.
- **Reads by ID** come in single and batch form (`channel(id)`, `channels(ids)`,
  `messages(channel_id, ids)`, `muted_channels(ids)`, `channel_badges(ids)`,
  `reactions(channel_id, message_id)` and `message_reactions(channel_id, message_ids)`,
  `reply_target(channel_id, target_id)` and `reply_targets(channel_id, target_ids)`); lists cross as
  ID lists (`guild_ids`, `channel_list`, `window`), or as `server_list`'s entries (a guild ID,
  or a folder with its guild IDs).

## Settings

`server_list()` is the rail in the user's order, with their folders (`ServerListItem`:
`Guild` or `Folder`, whose `name` is `None` when the user gave none). `guild_ids()` is the same
list with every folder's guilds in its place. `guild_settings(guild_id)` (`None`: the DM
settings) says whether the guild is muted now, when that ends, and its suppress and "hide
muted channels" settings. `muted_channels(ids)` returns the channels among `ids` that their
own settings mute now, in one read, and the threads muted by the user's membership; a muted
category or guild doesn't mute its channels, nor a muted channel its threads.
`ServerListChanged` says to read `server_list` again, `GuildSettingsChanged` to reread a
guild's settings and mutes; it also comes when a timed mute ends. Category collapse isn't
here: Discord's clients don't sync it, so each app keeps its own.

`display_settings()` is how media shows and animates (`DisplaySettings`: spoilers, inline
media, GIF autoplay, embeds, emoji and sticker animation, the explicit content filter and
redactions, and `render_reactions`: off, a host shows no reactions under messages, no quick
reactions and no Add Reaction, and keeps View Reactions, the remove items and a forum's cards and
post bar), with Discord's defaults where the user set nothing;
`DisplaySettingsChanged` says to read it again ([user-settings.md](../../docs/protocol/user-settings.md)).

## Badges and read states

`channel_badges(ids)` and `guild_badges(ids)` return a `Badge` (`unread`, `mentions`) per ID,
in the order given, in one read: what a channel row, a server icon or (added up by the host)
a folder shows. The core keeps them current, so reads compute nothing. A channel the user
can't view, or a category, has `Badge { unread: false, mentions: 0 }`; a muted guild's
`unread` is false and its mentions stay. `read_state(channel_id)` is where the user stopped
reading (`acked`, `mentions`), `None` while there is none; one Akari started because Discord
sent none is `estimated`, and its `acked` isn't a message the user read.
`unread_private_channels()` lists the DMs and group DMs with mentions, newest message first,
for the rail. `BadgeChanged { channel_id, guild_id }` says to reread that channel's badge or
read state, and `GuildBadgeChanged { guild_id }` that guild's badge and its folder's.

## Notifications and the app badge

The core decides which messages notify and words them as the official client does
([notifications.md](../../docs/protocol/notifications.md)); a host presents them.
`NotificationAdded { channel_id, message_id }` says one arrived: `Store.notification(channel_id,
message_id)` reads it as a `NotificationRecord` (`None` once its channel was cleared), with the
channel's, message's and guild's IDs (a new post's are the post's), its `kind` (`Message` or
`ForumPost`), the `title` (its parts in Unicode isolates), the `body`, the `author` (whose
`avatar` is the icon) and the `message` as a list's row has it. A channel keeps twenty, the oldest
dropped: on `NotificationAdded` and on `NotificationsCleared { channel_id }` (opened, read here or
elsewhere, focus regained with it open) a host reads `notification_ids(channel_id)`, oldest first,
and withdraws what it shows that isn't listed. The records last for the session.

`NotificationBody` is the client's rule; the host supplies the words: `Forwarded` ("Forwarded a
message"), `Sticker { name }` ("Sent a sticker: {name}"), `Poll { question }` ("[poll]
{question}"), `PollResult { question }` ("The poll {question} has closed"), `System` (the line the
message list shows for `message`), `Content { text }`, `Embed { text }` (as is), `VoiceMessage`
("Sent a voice message"), `Upload { file_name }` ("Uploaded {file_name}"), `Empty` (no body) and
`ForumPost { post_name, author_name }` ("{post_name} - Posted by {author_name}", the client's en-US string).

`Content`'s `text` is a `RichText` of the content parsed by the notification rules
(akari-markdown's `parse_notification`) on each read, its names resolved as a list's are. It is
one paragraph at most, without styles or links; the host joins its spans into the body as the
client writes them:

- `Text` and `Break` as `text[start..end]`: markdown other than the spans below stays literal;
- `Code` as the span's own `start..end`, which keeps the backticks (the kind's range is the code
  alone), in isolates (U+2068 … U+2069);
- `User` as "@" and the `Known` name, `Role` as "@" and its name, `Channel` as `#name` (`#"name"`
  for threads, voice channels and categories, with `\` and `"` escaped; "@name" for a DM, a group
  DM's name bare); one whose name isn't `Known` as its source, but a `Channel` of `NoAccess` as
  "No Access" (`/YzI63`); each in isolates, known or not, as the client wraps every mention. Here
  a channel the user can't view is `Known` as the client names it; only one Discord sent
  obfuscated is `NoAccess`;
- `Emoji` as `:name:`, `Timestamp` formatted (`LongDateShortTime` when the source has no style),
  `Navigation` as `<id:name>` read from the source (a linked role's ID left out);
- the spans of one spoiler as one "<spoiler>".

`app_badge()` is the official client's Dock number as an `AppBadge`: `count` (the rail's
mentions, muted ones included, but not those that count only because every message does, the
DMs' unread messages and pending friend requests) and `dot`
(no count, and an unmuted server is unread); `AppBadgeChanged` says to read it again.
`status()` (`PresenceStatus`: one this session chose until the synced settings name another,
else the synced one until it ends, else `Online`) and `quiet_mode()` are what silence
notifications; no event reports them. `Account.set_window_focused(focused)` is whether the main
window has focus (focused until the host says otherwise): the open channels
(`set_open_channels`) don't notify while it has, regaining it clears their notifications, and
Discord hears `client_app_state` in every later request and the next Identify.

## Threads

`channel_list(guild_id)` puts each channel's listed threads right after it, the last joined
first: those the user joined that aren't archived and are inside their "Hide After Inactivity"
window, unread, or with a mention. A thread's `Channel` carries `thread: ThreadInfo` (joined,
archived, locked, private, its message count, owner, newest message ID, creation time, member
count, a preview of its member IDs and when it was last archived). The
count moves with every message in the thread without `ChannelUpdated`: `MessageUpdated` for
the row that shows the thread's box (the message with `has_thread` and the thread's ID) says
when to read it again, and so does a change of the thread's newest message,
`Store.latest_message(thread_id)` (from THREAD_LIST_SYNC, live messages and the thread's
newest page, for the session; `None` while none is known). `ThreadListingChanged { guild_id,
thread_id }` says to read the list again when a thread left or rejoined it without changing
itself (its window ended, it was read past it, a message came after it); joining, leaving and
closing come as `ChannelUpdated`. Which listed threads a list hides (under a collapsed
category, a muted parent, "hide muted channels") is the host's rule.

A `Message` carries its `reference` (what a reply, pin, forward or thread notice points at; a
"started a thread" message's `channel_id` is its thread) and `has_thread`, set when a thread was
started from it. For system lines it also carries its `mentions`, a call's `call` (participants,
end), `role_subscription`, `purchased_product`, a bot join's `actor`, `application_name`, and the
first embed's `embed_fields` (a poll result's and an AutoMod alert's data). `starter_message(thread_id)` reads a thread's first message when it started
from a message in its channel: `Loaded { message }` with the parent's `Message`, `Loading`
while the core fetches it (Discord sometimes leaves it out), or `Unavailable` when it was
deleted or can't be read; `None` until the thread's window holds its first message. When it
settles, `MessageUpdated` names that first message.

`Account.fetch_thread(parent_id, thread_id)` fetches a thread a "started a thread" line in
`parent_id` names when the store doesn't have it (archived, or never synced) and returns whether
the store has it now. When Discord refuses it or it is gone, `Store.thread_unavailable(thread_id)`
says so for the session, and `StoreEvent::ThreadUnavailable { guild_id, thread_id }` tells the
lists of the parent's guild to read the lines that name it again. A later READY keeps a thread
fetched this session, and every thread the user hasn't joined. `Account.check_thread(parent_id,
thread_id)` asks even when the store has the thread (a split view remembered from an earlier
session, which the cache may have kept after it was deleted); when Discord refuses it or it is
gone, the store also drops it, with `ChannelRemoved`.

`Account.join_thread(thread_id, location)` and `leave_thread(thread_id, location)` join and
leave, telling Discord where the user chose it (`ThreadLocation`: `SidebarOverflow`,
`ToolbarOverflow`, `ContextMenu`); the store has it joined or left once Discord says yes, which
comes as `ChannelUpdated`. An archived thread, or one the store doesn't have, fails with
`InvalidRequest` before asking.

`Account.create_thread(parent_id, message_id, name, is_private, location)` creates a thread as
the official client does, from the message when one is given (never private then), telling
Discord where the user started it (`CreateThreadLocation`: `Message`, `ThreadBrowserToolbar`,
`ThreadBrowserEmptyState`, `KeyboardShortcut`), and returns its ID once the store has it from
Discord's answer (`ChannelAdded`); the first message is an ordinary send in the thread. What may
be created, and from which messages, are `Store.thread_creation(parent_id)` (`ThreadCreation {
public, private }`) and `Store.can_start_thread(channel_id, message_id)`; anything else fails
with `CreateThreadError::Request { error: InvalidRequest }` before asking, as does a name that is
empty or over 100 characters once trimmed. Creating threads has its own slowmode in the parent,
`Store.thread_slowmode(parent_id)`: each created thread starts it, Discord's slowmode answer
holds it, and while it runs `create_thread` fails with `Slowmode` without asking. Discord's other
refusals are `TooManyThreads { announcement }`, `NameBlocked { reason }` (AutoMod) and
`NameRequired`; `MaybeCreated` says the answer was lost after the request left (the thread may
exist; the slowmode starts as if it did). Creating needs Send Messages in Threads too.

`Store.thread_browser(parent_id)` is what a channel's Threads browser lists: the active threads
the user joined and those it hasn't (only ones this connection's gateway, or a request, brought:
a thread kept across a READY may have been archived or left meanwhile), and the archived ones
the loaded pages reach, each the newest message first, with `older: OlderThreads` (`NotLoaded`,
`Loading`, `More`, `All`, `Failed`). `Account.load_older_threads(parent_id)` loads the next page
of 25 as Discord's client asks for it; nothing while one loads, after the last, or after a
failure or Discord's "not indexed yet" until the next connection. `Account.search_threads(parent_id,
name)` returns Discord's first 25 matches by name, active and archived, in its order (`None`
while Discord hasn't indexed the channel), and keeps them in the store. `ThreadActivity {
guild_id, parent_id, thread_id }` comes when a thread's newest or latest message changes, so a
browser reorders, `OlderThreadsChanged { parent_id }` when its archived pages move on (began,
came, failed, given up); its threads' `ChannelAdded`, `ChannelUpdated` and `ChannelRemoved` say
the rest. `Account.set_browsing(parent_id)` names the channel whose browser is open (`None` once
it closes): a new connection lets go of the unjoined archived threads nothing shows (no window,
box or "started a thread" line), but not the open browser's. A page or search asked before a
READY confirms and joins nothing.

Acks: `set_reading(channel_ids)` names the channels the user is reading at their newest
messages: none, one, or two in the split view (a channel and the thread beside it; further ones
are ignored). `mark_read(channel_id)` and `mark_guilds_read(guild_ids)` mark read on request
(Escape, context menus). All three return at once, and the core sends the acks in the
background. `mark_read` and `mark_guilds_read` clear the badges at once: the events fire before
Discord answers. `set_reading` clears a channel's only when its list, at the present and not
stale, shows messages past the read position (or the channel has mentions), and only up to the
newest message it shows; it reads again as that list grows. An empty list clears nothing. The
core stops reading on its own when the connection drops, on `disconnect()` and when the account
closes: set the channels again once the session is online and their lists are refreshed. An ack
Discord refuses can bring a channel's badge back (`BadgeChanged`). The host
decides when the user is reading; the core never infers it
([read-states.md](../../docs/protocol/read-states.md#how-akari-acks)).

`mark_unread(channel_id, message_id)` (async) marks a channel unread from a message on, where
`MessageActions.mark_unread` allows it (`InvalidRequest` otherwise, before asking). The badge
and the read position move at once (`BadgeChanged`), and the call resolves on Discord's answer,
which can take as long as Discord is unreachable: a host doesn't wait on it. An error means the
read state already went back. `MarkOutcome.Replaced` instead of `Marked` means something later
took the mark's place (an ack, another mark, the user's own message, another device, a READY):
the store shows that,
nothing failed, and the host takes back what it showed for the mark without an alert. `set_open_channels(channel_ids)` names the channels whose lists
the host shows (the open channel and the thread beside it, read or not): a channel marked
unread while it is open isn't read again, whatever `set_reading` names, until it leaves them,
the user marks it read or writes there, or it is read on another device. Name every open list
on each call, and none once the last one closes.

## Formatted messages

`Message.formatted` is the content as Discord formats it (`FormattedText`), flat so it maps
onto an attributed string: blocks (paragraph, heading, subtext, code block) inside their
quotes and list items, each with spans that carry their styles, spoiler and link, and the
links (masked or not, the title, the embed flag, and for Discord channel and message URLs
the typed IDs and the channel's name). Offsets are UTF-16 code units into `content`, so Swift
cuts it with `NSString` ranges. `Message.mentions_me` says whether the message mentions the
current user (akari-core's rule; suppress settings don't change it, as in the official client,
which drops only the badge).

Mention names come from the message's own users, else the store, at read time, so a rename
needs no invalidation: `Known`, `NoAccess` (a channel the user can't view), `Missing` (the
store has the list but not the item) or `NotLoaded` (before READY, a pending message's users,
a guild not in the store). `formatted_text(content)` parses without a store, for tests and
previews. A custom emoji span (`SpanKind::Emoji`) carries its `ImageKey`, so the text's layer
asks for it like any image; `Message.stickers` are `Sticker` records (ID, name, format and the
sticker's key). `FormattedText.jumbo` follows Discord's limit of 30 emoji. For their popouts,
`Account.emoji_source`, `sticker`, `sticker_guild` and `sticker_pack` ask Discord where an emoji or
sticker is from (`EmojiSource`, `StickerDetails`, `SourceGuild`, `StickerPack`), `Store.emoji_guild`
names the user's own server an emoji is from, `Store.nitro()` the user's tier, and
`emoji_shortcode` a Unicode emoji's name.

`Message.attachments` are in the order they show (the mosaic's images and videos, then the
files; thumbnails left out), each an `Attachment` with its `kind`, pixel size (0 unknown),
`placeholder` thumbhash, `spoiler` and `animated` flags, alt text, the `key` its image (a video's
poster) is asked by, its `display` (`Media` or `File`) and its `cover` (`Sensitive`, `Pending`,
`Spoiler`), decided by the core from the user's settings, the conversation and Discord's scan;
`Message.spoilers_shown` says the channel's spoilers show without a click. Covers can change
without a message event: a host rereads its messages after `DisplaySettingsChanged` and `Ready`,
and the core sends `MessageUpdated` when a scan's wait ends. `Store.age_gate(channel)` says
whether a channel waits behind the age gate; `Account.agree_to_age_restricted(guild)` is
Continue, and `AgeGateChanged` follows it.

`Message.embeds` are the embeds as they show, after Discord's merge by URL (later embeds of one
link give their image to a gallery), promotion and filters: each an `Embed` with its `index`
among the message's embeds (its images' keys carry it), `kind`, `inline` (the media alone, no
card), the bar's `color`, `url`, provider, author (with its icon's key), `title`, `description`
and `fields` as `RichText` (the text and its `FormattedText`: Discord's embed rules for a rich
embed, the plain string for others; spoilers numbered after the content's, so one reveal set
covers both), `media` (an image, or two to four of a gallery), `video` (its poster, size,
whether Discord's proxy has a copy that plays, and the key whose original that copy is),
`thumbnail`, `footer` (text, icon, time), `tall` (TikTok and portrait YouTube fit 400 × 450)
and `cover`. `Message.hides_content` says the content is one link shown alone as an image or GIF
by the one embed (Discord hides it).

Names and `mentions_me` can change without a message event, so a host rereads the messages it
shows after `GuildUpdated` (role names and colors), `ChannelUpdated` (channel names, access),
`UserUpdated`, `CurrentUserUpdated` and `CurrentMemberUpdated` (the user's roles: their
mentions and channel access).

Each account keeps up to 4,096 parsed documents, keyed by message ID and edit time, with a
hash of the content as a guard (SipHash under a random key per process), since an update can
change the content without an edit time. `Store.content_stats()` counts them: parsed, `misses` (parsed
when read though a load had parsed them, because the cache dropped them since) and
`event_parses` (parsed when read because no load did: live messages and edits, also those the
store held back while a page loaded).

## Reactions, replies, pins and what a message allows

`Store.reactions(channel_id, message_id)` are a message's reactions in Discord's order, new
emoji at the end: each a `Reaction` with its `emoji` (`ReactionEmoji`: a custom one's `id`,
the `name`, which is the emoji itself for a Unicode one and `None` for a deleted custom one,
`animated`, and for a custom one the `key` its image is asked by, as an emoji span's), the
`normal` and `burst` counts and whether the user is in each (`me`, `me_burst`). Empty for a
message without any or one the store doesn't have. `message_reactions(channel_id, message_ids)`
reads a page's worth at once and returns only the messages that have some. They aren't on the
`Message` record: `MessageReactionsChanged { channel_id, message_id }` says to read them again
and nothing else of the message, so a click rebuilds a row's pills, not its text; a message
that arrives whole again (`MessageUpdated`, a load) may bring other reactions, so read them
with it. A thread's starter row shows none: asked with the thread's ID and the row's, both read
nothing ([dispatches.md](../../docs/protocol/dispatches.md#reactions)).

A reply's `Message.replied_to` (`RepliedTo`; also a context-menu command's result, `None` for
every other kind) names the message it answers: `channel_id` and `message_id` are what
`Store.reply_target(channel_id, target_id)` takes, and `reply_targets(channel_id, target_ids)`
for a page of replies, in the order given. The answer is a `ReplyTarget`: `Loaded { preview }`,
`Deleted` or `NotLoaded` (also for a message no loaded reply names). A `ReplyPreview` is what
the one-line preview needs and no more: `kind`, the `author` as a `User` (the name and color a
host shows are found as for a message's author; `from_webhook` says it isn't a real user), the
raw `content`, `edited`, `voice_message`, `components_v2` (the message is laid out by its
components and has no content), `has_attachments`, `has_embeds`, `has_sticker`,
`forwarded` and `formatted`: the content on one line by Discord's inline-reply rules
(akari-markdown's `parse_inline_reply`), as a `RichText`, `None` without content. Its `text`
is the content with each line break as a space, and its `formatted` offsets are into that
text: one paragraph at most, no `Break` spans, no containers, a quote as text, a code block as
`Code` spans with the block's source (one, or for an `ansi` block one per part left between the
color codes Discord's rules drop), headings, subtext and list items as plain text, emoji never
jumbo. A host shows the spans in a row; adjacent `Code` spans with the same source and styles
are one piece of code, which the macOS app draws as one pill. The document is cached per target
and parsed again when the content changes, on the thread that reads the target; a mentioned user's name comes from the target's
message while the window has it, else from the store's users. `ReplyTargetChanged { channel_id, target_id }` says the answer changed (the target
was loaded, edited or deleted); the IDs are the target's, and every reply to it reads the same
answer. `RepliedTo.mentions_author` is the preview's "@": akari-core's
`Store::reply_mentions_author`, the reply's mentions naming the loaded target's author, so it
is false while the target isn't loaded: read the replies' messages again with their target
([messages.md](../../docs/protocol/messages.md#replies)).

`Store.pins_unread(channel_id)` is the dot on the header's pins button; `PinsUnreadChanged {
channel_id }` says to read it again, and so do a mute (`GuildSettingsChanged`) and a thread's
join (`ChannelUpdated`) ([read-states.md](../../docs/protocol/read-states.md#pins)). The pins
list itself is in [Pins](#pins).

`Store.message_actions(channel_id, message_id)` is what the user may do with a message, as
`MessageActions`: `reply`, `reply_pings`, `mention_toggle`, `edit`, `delete`, `pin`, `unpin`,
`react`, `toggle_reaction`, `remove_reactions`, `mark_unread`, `copy_link`, `create_thread`
and `view_thread`, all false for a message the store doesn't have. A message only the pins list
or the recent mentions have is asked about with its own IDs, and one the pins list has is pinned
there whatever an older copy says. The rules are akari-core's
([message-actions.md](../../docs/ui/message-actions.md)); a host asks when its bar or menu
opens and decides nothing itself. No event of its own reports a change: the answer moves with
the message, its channel, the user's roles, the end of a timeout and, for `reply`, the
channel's `ReplyTargetChanged` (Discord refused a reply to the message as deleted).
`Store.message_link(channel_id, message_id)` is the link Copy Message Link copies
(`https://discord.com/channels/{guild}/{channel}/{message}`, `@me` outside a guild), asked with
the row's own IDs like the actions.

A thread's starter row offers nothing, as in the official client: asked with the thread's ID
and the row's, `message_actions` is all false, whether `starter_message(thread_id)` is
`Loaded` or not ([message-actions.md](../../docs/ui/message-actions.md#a-threads-starter-row)).
Its one control, Jump, goes to the `channel_id` and `id` of `starter_message`'s message.

## Events

Subscribe before the first read: `store.subscribe()`, then the reads, then apply each
batch. `StoreSubscription.next()` returns everything buffered, at most 256 events, or waits
for the next one. A host runs one loop per session: on Apple a `@MainActor` task that
awaits `next()` and applies each batch synchronously before asking for the next, which
keeps the order. Nothing is dropped: the store buffers unread events, and `next()` is polled
directly, so it only takes events in the poll that returns them.

`next()` returns `nil` after `close()`, or once the account is closed and every event was
read.

## Threads and the runtime

- akari-ffi owns one multi-threaded tokio runtime (2 workers named `akari`), started by the
  first `DiscordClient` and never shut down: accounts and running requests can outlive any
  one client, and a runtime can't be dropped from its own threads. UniFFI's own
  `async_runtime = "tokio"` isn't used; it polls inside async-compat's single-threaded
  runtime, where akari-core's background tasks would land.
- Request-style async methods (`submit`, `load_messages`, `send_message`, `save_token`, …)
  spawn onto the runtime and await the result. Pull-style ones (`QrLogin.next`,
  `StoreSubscription.next`) are polled directly.
- Sync methods are cheap. A store read takes one read lock, and akari-core warns when a
  write holds the lock for more than 4 ms. `connect`, `disconnect`, `close` and
  `view_channel`, `set_open_channels`, `set_window_focused`, `set_reading`, `set_browsing`,
  `mark_read` and `mark_guilds_read` only signal.
- The host's `TokenStore` runs on a blocking thread, never on the main thread or a runtime
  worker, so it may block or show a dialog.
- Markdown is parsed on the runtime where it can be: each account registers its documents as
  akari-core's message preparer, so history pages and the disk cache's fill are parsed on a
  blocking thread before they enter a window, and `messages` only looks them up. Live
  changes (new, edited, confirmed messages) are parsed when read, on the reader's thread: a
  typical message takes microseconds. Those count as event parses; a parse on read of something
  a load had parsed is a miss and logs one debug line at `akari_ffi::content` (the channel ID
  and the count). A reply target's one-line preview has no preparer: `reply_target` and
  `reply_targets` parse it on the reader's thread the first time and after each change of its
  content, about a millisecond for the longest message, then read it from a cache of its own
  (message documents, embed texts and reply previews are three caches of 4096 entries each).
  A notification's content comes from the gateway, which no preparer sees: `notification`
  parses it with the notification rules on the reader's thread on every read, uncached, since
  a host reads each record about once.
- **Swift task cancellation doesn't reach Rust** (UniFFI 0.32's Swift glue awaits without a
  cancellation handler and never cancels the Rust future). A request runs to completion; a
  send that the host stopped waiting for still resolves through the store. Waits end through
  explicit calls: `PasswordLogin.cancel()`, `QrLogin.cancel()`, `StoreSubscription.close()`,
  `Account.close()`, and for images `PendingImage.cancel()` and `PendingSave.cancel()`
  (below), which AkariKit's wrappers call from the task's cancellation handler.

## IDs, errors and tokens

- IDs cross as `u64` custom types. Swift lifts them into typed `Snowflake<Marker>` values
  (`UserId`, `GuildId`, `ChannelId`, …; see `uniffi.toml` and
  `apps/apple/AkariKit/Sources/AkariFFI/Snowflake.swift`), so one kind of ID can't be passed
  for another.
- Each akari-core error has a mirror here with the variants and data the UI needs: Discord's
  code and message, `retry_after`, the captcha challenge. Network errors keep only their
  kind. Display texts are akari-core's safe-to-show wording; Swift gets them as
  `localizedDescription`. A Rust panic reaches the host as UniFFI's internal error.
- A token is an opaque `Token` object; the host can only hand it back (`save_token`,
  `account`, `end_session`). `end_session` ends that token's session on Discord without
  touching the token store, so an app can delete the stored token first and end the session
  afterwards, in the background. Only the host's `TokenStore` sees the string, to put it into the platform's
  secret store. Swift's default printing of a struct includes every field, so a string in a
  login result would end up in logs.

## Send rules

The length limit and slowmode are akari-core's rules, so every app applies them the same way:
`message_length(content)` counts code points as Discord does, `Store::message_length_limit()`
gives the current user's limit, and `Store::slowmode(channel_id)` says whether the channel has
slowmode, whether the user is exempt and when they may send again. `send_message` refuses a
message over the limit with `RequestError::TooLong` before anything is queued, and Discord's own
refusal for length maps to the same error. No event reports a cooldown; re-read `slowmode` on
the open channel's window events and after a send.

## Sending a reply

`send_message` and `queue_message` take a last, optional `reply: ReplyTo { message_id, mention }`
(`nil` by default in Swift, so calls without it stay as they are). The target is a message of
the channel the reply goes to whose `message_actions` has `reply`; anything else is refused
with `InvalidRequest` before a row exists. `mention` is the host's pending reply:
`MessageActions.reply_pings` when the reply starts, off with Shift or the bar's toggle. A reply
to the user's own message never pings, whatever `mention` says.

The target must be loaded when the reply is queued, or held. `hold_reply(channel_id,
message_id)` is the host's call when the user starts a reply: the core keeps the message's
preview outside the window (its `reply_target` stays `Loaded`, past the bound of 100, edited
and deleted as Discord says), so the reply can be sent after a long scroll, a jump or a reload
took the message out of the loaded ones. One message is held per channel; another call
replaces it, and a call for a message that takes no reply answers false and leaves any existing
hold intact.
The hold ends when a reply is queued in the channel (the row names the target from then on),
with `release_reply(channel_id)` (the user cancelled, or the host ended the reply because the
message was deleted), when the channel goes (deleted, its server left, missing from a new
session) and with `close`. Calls for a channel without a hold do nothing. A held message that
is deleted reads `Deleted` and takes no reply; one whose channel no longer lets the user send
is refused when queued, as a loaded one is. The hold lasts for the session and isn't in the
disk cache.

The pending row is a reply at once: `kind` is `Reply`, `replied_to` names the target with
`mentions_author` true when it pings, and `reply_target` answers `Loaded` from the window's
message, so the row has its preview line before Discord answers. `deliver_message` and
`retry_message` take nothing more: the core keeps the target and the ping with the row.
`MessageReplaced` brings the confirmed reply as for any send.

`RequestError.ReplyTargetDeleted` is Discord's refusal of a reply whose target is gone. The row
stays failed with its text and its reference, and its target reads `Deleted`
(`ReplyTargetChanged`). Whether the pending reply is cleared when its target is deleted before
the send is the host's ([messages.md](../../docs/protocol/messages.md#sending-a-reply)).

## Reacting

`react(channel_id, message_id, emoji, location)` adds the user's reaction and `unreact(…)` takes
it back. `emoji` is a `ReactionEmoji` as `Store.reactions` gives it, or one a host builds: the
`id` for a custom emoji (with its `name`, which the request's path carries; for an emoji the
message already has, the message's own name is used, and without any, the name the user's
server has it under, as for a forum's default reaction), else the `name`, which is the Unicode
emoji itself, exactly as picked (`❤️` with its variation selector is another reaction than
`❤`); `key` isn't read. `location` is where the user clicked, which the official client tells
Discord (`ReactionLocation`: `InlineButton` for a pill or the row's add button, `HoverBar`,
`ContextMenu`, `Picker`, `ForumToolbar`, `Message`).

Both are optimistic. The store has the change at once, before Discord is asked, on
every copy of the message, with `MessageReactionsChanged` (and `PostPreviewChanged` for a
post's first message). While requests for a reaction run, the store shows the user's wish:
Discord's echoes for it change nothing, however late they come, and when the requests are
over the store is set to what Discord has. A refusal puts back what Discord has and is the
error, so a host shows its alert and reads nothing again by hand. The calls can wait as long
as a rate limit's one retry lasts: don't block a click on them.

One request runs per message and emoji. A call made while one runs changes what is asked
next and answers the call before it with success (its wish was replaced; nothing failed), so
quick toggles end with what the user chose last in at most the requests that takes. A call
for what the store already shows (react on a reaction that is the user's, also as a super
reaction; unreact on one that isn't) asks nothing and succeeds.

Akari never adds a super reaction. A pill is the user's when `me` or `me_burst` is set
(D158), and `unreact` on one that is theirs only through `me_burst` removes the super
reaction.

`InvalidRequest` (as `ReactionError.Request`), before anything changes, where
`message_actions` says no: `react` for an emoji the message doesn't have, `toggle_reaction`
for one it has, and for a message the store doesn't have. `ReactionError` tells apart what a
host shows: `TooMany` (the official client's alert "We appreciate the enthusiasm, but..."),
`Blocked` (it shakes its window), `Forbidden`, `UnknownEmoji`, `RateLimited { retry_after }`
and `Request { error }` for the rest.

`remove_reaction(channel_id, message_id, emoji, kind, user_id)` is the reactions window's ✕:
`kind` is the tab's (`Normal` or `Burst`). The user's own row goes as `unreact` does, at once,
taking that kind only (a kind that isn't theirs asks nothing); anyone else's needs
`MessageActions.remove_reactions`, and the store changes when the gateway says so, as for
`remove_reactions(channel_id, message_id, emoji)`, which removes every reaction with one emoji,
or all of them with `nil`.

`reactors(channel_id, message_id, emoji, kind, after, limit)` asks Discord for the users who
reacted: a `ReactorsPage` with `users` (`User` records, with the avatar key) in Discord's order
and `has_more` when Discord filled the page; the next page is asked with the last user's ID as
`after`. A thread's starter row, which shows no reactions, is `InvalidRequest` without a request.
`limit` is 1 to 100: the official client asks 100 for its window and 3 for a pill's
tooltip. Nothing is cached in the core and no event keeps a page current: a host that keeps
the tooltip's three names drops them on `MessageReactionsChanged` for that message, and when the
message leaves its list: no event tells of a reaction to a message no window holds. A member's
nickname isn't in the answer; names are found as for a message's author
([reactions.md](../../docs/protocol/reactions.md)).

## Editing and deleting

`edit_message(channel_id, message_id, content)` saves the new text of the message a row shows
and `delete_message(channel_id, message_id)` deletes it. Offer them by `MessageActions.edit` and
`.delete`, which a thread's starter row never has; without, they refuse before anything changes
(`InvalidRequest`).

An edit shows at once. Every place that shows the message (its row, a thread's box, a forum
card, a reply's line, a starter row) has the saved text with `MessageUpdated` (and the events
those places already have), and `Message.edit` is `Pending`: dim the text as for a message
being sent. Discord's answer or the gateway's echo, whichever comes first, makes it `nil`
(`MessageUpdated`). A refusal puts Discord's text back and leaves `Message.edit` `Failed {
content, error }`: `content` is what the user saved, for the editor to open with again and say
what `error` says (D162); the call throws the same `EditError`. It stays until the next
`edit_message` of that message, `dismiss_edit(channel_id, message_id)` or the message's
deletion. One request runs per message: a save while one runs replaces it and the earlier call
returns without an error. Text the message shows already sends nothing, also when it is blank
or past the limit. Any other blank text on a message without attachments or stickers is refused
(`InvalidRequest`): ask to delete instead. Any other text past `message_length_limit` is
`Request { TooLong }`. `EditError` tells apart
`MessageBlocked { reason }` (AutoMod; `reason` is Discord's message), `TooManyEdits {
retry_after }` (a published announcement, three edits an hour), `Forbidden`, `Deleted`,
`RateLimited { retry_after }` and `Request { error }`.

A delete of a failed send drops it at once (`MessageDeleted`), with no request. Any other sets
`Message.deleting` (`MessageUpdated`; dim the row) until Discord answers: then the message goes
everywhere (`MessageDeleted`, the box's and card's events, the reply lines' `ReplyTargetChanged`),
or a refusal clears `deleting` and throws a `RequestError`. While it is deleting,
`MessageActions` offers neither Edit nor Delete for it.

`Store.newest_editable_message(channel_id)` is the message Up arrow in an empty composer edits:
the newest loaded one that `MessageActions.edit` allows, wherever the list is, never a thread's
starter row ([messages.md](../../docs/protocol/messages.md#editing-and-deleting)).

## Pins

`Store.pins(channel_id)` is the channel's pins list as loaded: a `PinsPage` with `items` (each a
`PinnedMessage`: the `message` as a `Message` record, formatted like a list's, and `pinned_at`),
the newest pin first; `has_more`; and `state`, a `PinsState`: `NotLoaded` (not asked for in this
connection, items an earlier connection's; or Discord named a pin the list couldn't place),
`Loading`, `Loaded` or `Failed` (without items a page failed with nothing to show, which isn't
an empty list). `PinsChanged { channel_id }` says to read it again: a page began, came or failed, a pin
came or went, a pinned message changed (its text, its reactions, the user's edit or delete on its
way), a new session or a pin the list couldn't place left it `NotLoaded`, or the list was let go
(10 lists are kept).

- `Account.load_pins(channel_id)` asks for the first page (25 pins) when the list is `NotLoaded`,
  a first page or a reload failed without `has_more` (with it, `load_more_pins` asks again), or
  Discord named a newer pin than it has; otherwise it returns at once.
  Call it whenever the list shows and reads `NotLoaded`: on opening and after `PinsChanged`.
  `load_more_pins(channel_id)` asks for the next page while `has_more`, also after a failed one
  (the first page again when no pin of this connection is left to go on from); a host asks near
  the list's end and from its button. Both throw a `RequestError` and leave the list `Failed`.
- `pin(channel_id, message_id)` and `unpin(…)` take the row's IDs or a pinned message's own, by
  `MessageActions.pin` and `.unpin` (a thread's starter row has neither); an archived thread is
  opened first. Nothing changes until the gateway's update (D162): keep the button busy while the
  call runs. `PinError` tells apart `TooMany { limit }`, `Archived`, `SystemMessage`,
  `WrongChannel`, `Forbidden`, `Gone` and `Request { error }`; an unpin of a message that is gone
  succeeds.
- `ack_pins(channel_id)` while the pins show, again on `PinsUnreadChanged`: the core acks only
  while the dot shows, and `pins_unread` turns false at once.
- A pinned message's reactions, actions, edit and delete are read and changed by its IDs, as a
  list's row's ([messages.md](../../docs/protocol/messages.md#pins)).

## Recent mentions

`Store.mentions()` is the inbox's list as loaded: a `MentionsPage` with `items` (each a `Message`
record, formatted like a list's, the newest first, only of channels the store has and none behind
the age gate unless the user may see NSFW content), `has_more`,
`state` (a `MentionsState`: `NotLoaded`, `Loading`, `Loaded` or `Failed`, as the pins list's, so
`Failed` without items isn't an empty list) and the `filter` it was asked or kept with.
`MentionsChanged` (no IDs: there is one list, and one event per change) says to read it again: a
page began, came or failed, a mention came or went, a listed message changed (its text, its
reactions, a delete on its way), a row showed or hid (its channel became known or went with a
server's outage, or the age gate's inputs changed), the filter changed, the inbox closed with more
than a page, or a new session began
([notifications.md](../../docs/protocol/notifications.md#recent-mentions)).

- `Account.load_mentions()` asks for the first page (25) when the list reads `NotLoaded` or its
  first page failed, and returns at once otherwise: call it whenever the inbox shows the list
  `NotLoaded`, on opening and after `MentionsChanged`. `load_more_mentions()` asks for the next
  page while the inbox is open and `has_more`, also after a failed one, and returns at once
  while it is closed, which would cut the page away; a host calls `set_inbox_open(true)` first,
  then asks near the list's end and from its button. Both throw a `RequestError` on failure:
  Discord's refusal or a broken connection leaves the list `Failed`, but a closed account throws
  `Closed` without changing it, and a request a new filter or session made stale throws while
  the list reads what they left (`NotLoaded`, or `Loading` for the next one). A host takes the
  phase from the page, never from the error.
- `remove_mention(message_id)` is the ✓: the row goes as soon as the call runs, and the call
  returns Discord's answer; a refusal brings nothing back, and the request goes on if the host
  stops waiting.
- `set_mentions_filter(filter)` takes a `MentionsFilter` (`everyone`, `roles`, and `guild_id`,
  `None` for all servers), which the host keeps on the device and sets before the first load.
  A change reads `NotLoaded` until the next first page; narrowing takes out the rows it refuses
  at once, widening keeps them.
- `set_inbox_open(open)` when the inbox opens and closes: closing keeps the newest 25 rows and,
  when it cut rows, says `has_more`; while closed, live mentions keep it at 25.
- A row whose channel `age_gate(channel_id)` reads `Ask` (the user may see NSFW content but hasn't
  agreed for that server) shows only its text, without what goes under it (attachments, embeds,
  stickers, reactions), as the official client's inbox draws it; the host leaves them out, and
  `AgeGateChanged` says to look again.
- The list takes live mentions only once a page was asked for. A row's reactions, actions, edit
  and delete are read and changed by its IDs, also where only the list has the message (the
  official client's inbox reacts there), and its images by its record's keys, as a list's row's,
  also where only the list has the message.

## The emoji picker

What the picker shows is the core's ([emoji-picker.md](../../docs/protocol/emoji-picker.md));
a host lays it out and decides nothing about which emoji may be used. Every read that returns
Unicode emoji takes `newest`, an `EmojiVersion`: the newest the host's emoji font draws, which the
app decides for the system it runs on (`newest_emoji_version()` is the catalog's own, 18.0).

- `unicode_emoji(newest)` is the catalog: `UnicodeEmojiGroup`s in CLDR's order, each with its
  `UnicodeEmoji`s (`emoji`, the short `name` without colons, other `shortcodes`, `cldr_name`,
  `group`, `skin_tones`, `version`). It never changes while the app runs, so a host reads it once.
  `skin_tones` are an emoji's five toned forms, light to dark, and empty where the tone doesn't
  apply (no person, or two).
- `Store.skin_tone()` is the `SkinTone` (`Default`, `Light` … `Dark`) emoji of one person show
  and react in; `SkinToneChanged` says to read it again (a pick, a refusal, another device, a new
  session). `Account.set_skin_tone(tone)` is the user's choice: the store has it at once, and it
  goes to Discord's settings 10 s later with any later pick, once this session's READY came, one
  write at a time ([user-settings.md](../../docs/protocol/user-settings.md#the-skin-tone)).
  `Account.flush_settings()` saves a pick still waiting now; a host calls it before it quits,
  beside `flush_cache`. A host draws a toned emoji as its `skin_tones` entry and reacts with what
  `picker_reaction` gives.
- `Store.custom_emoji_sections(channel_id)` are the user's servers' emoji for reacting in a
  channel (`EmojiSection`: `guild_id` and its `CustomEmoji`s with `id`, `name`, `animated`, the
  image `key` and `access`), the channel's own server first, each server's emoji by name with the
  usable ones first. `EmojiAccess` is `Usable`, or why not: `Unavailable` and `NitroLocked` are
  listed (to dim), `RoleLocked` and `External` never are, but
  `Store.emoji_access(channel_id, emoji_id)` names them for any of the user's servers' emoji.
  `GuildEmojisChanged { guild_id }` says to read the sections again while the picker shows.
- `Store.recent_reactions(channel_id, newest)` is Frequently Used, best first (Akari's own count
  of the user's reactions, at most 42; Discord's starter list of ten before the first; the usable
  ones first, no unavailable one), and `Store.quick_reactions(channel_id, newest)` the hover bar's
  three. Both are `PickerEmoji`s (`Unicode { emoji }` or `Custom { emoji }`) and have no event:
  read them when the picker or the bar opens.
- `Store.search_emoji(channel_id, query, newest, limit)` is async and runs on Akari's runtime, so
  a call per keystroke from the main actor only waits; an older answer can arrive after a newer
  one's call, so a host keeps the latest query's.
- `picker_reaction(emoji, tone)` is the `ReactionEmoji` that `Account.react` takes for a picked
  emoji (location `Picker`), in `tone` when it is of one person; reacting through `react` is what
  counts an emoji as used. A catalog emoji is picked as `PickerEmoji.Unicode { emoji }`.

A reaction's Unicode emoji is named by `emoji_reaction_shortcode` (akari-core's
`emoji::reaction_shortcode`, the names the picker shows, skin tones and unqualified forms
included): the tooltip's `:thumbsup:`, the reactions window's tabs and VoiceOver.

## Jumps

`Latest` and `Around` loads place a channel's list: at the present, or around a message. When
such requests for one channel overlap, the one the host made last wins. `reserve_placing()`
returns the next number in that order; a host takes it where the user acts and passes it to
`load_messages(…, placing)`, since the load itself begins later, on Akari's runtime (`None`
takes a number when the load begins). `supersede_around_loads(channel_id)` takes one without
loading, for Escape, a mark as read, a send, leaving the channel or opening it again during a
jump; both return at once. The core drops an `Around` page when a newer request came after it,
and a `Latest` page that would replace the window while a newer `Around` load is the channel's
last request (the page still raises the channel's newest message). `LoadReport.outcome` says what
became of a page: `Applied`, `Overtaken` (a newer request came first) or `Outdated` (the window
was replaced, or the end the page continues from changed, meanwhile). A jump has happened only
once its page is `Applied`. The rules are in
[messages.md](../../docs/protocol/messages.md#loading-history).

## Measuring loads

`load_messages` returns a `LoadReport` (or `None` when there was nothing to load): what became
of the page (`outcome`, above), the time behind earlier requests and waiting for rate limits,
until the headers, for the body, decoding, parsing (`parse`, `parsed`: the page's new messages
and, on a first page, the disk cache's) and storing, whether a new connection was opened, and
Discord's rate-limit headers. The apps log them. `DiscordClient::warm_up()` opens a REST
connection ahead of the first request (an unauthenticated `GET /gateway`) and returns at once.

## The disk cache

`DiscordClient`'s constructors take a `cache_directory`; without one nothing is written. In it
akari-core keeps one SQLite file per account ([cache.md](../../docs/protocol/cache.md)).

- `preload(user_id)` starts reading an account's file in the background, e.g. beside the token
  read; it returns at once.
- `account(token, user_id)` restores that account's cached state as soon as it's read, before
  the gateway connects: `StoreEvent::Restored`, after which the host reads everything as after
  `Ready`. It never waits for the disk.
- `Account::flush_cache()` writes what changed now, e.g. before the app quits; the core also
  writes every 10 s while the state changes, and on `disconnect()` and `close()`.
- `forget_account(user_id)` deletes the stored token, then the account's cache, also while the
  account is open; `logout` deletes it too. `clear_caches()` deletes the files of every account
  that isn't open, e.g. at a login screen.

All SQLite work runs on the cache's own thread, never on the runtime's workers or the caller's.

## Images

`DiscordClient`'s constructors take an `image_directory` too (on Apple, a folder in the caches
directory); without one accounts have no images. akari-core keeps each account's images in a
directory of its own there, downloads them without the token, renews signed attachment links
and evicts past 256 MB ([cdn.md](../../docs/protocol/cdn.md)). No decoded image crosses the
boundary: a file's path does. The one image that crosses as bytes is a placeholder's few RGBA
pixels.

- An image is named by an `ImageKey` (Discord's IDs; hashes as Discord sends them).
  `ImageRequest` adds the box's pixels (points times the backing scale, rounded up) and
  `animated` (`None` for the still, else the `AnimatedFormat` the host's decoder shows right).
- Records carry their keys, so every view asks the same way: `User.avatar` is the avatar, or
  one of Discord's default avatars for a user without one (the client's index rule: a bot
  with "0000" and no avatar is 0, a legacy tag is `tag % 5`, else `(id >> 22) % 6`; a hash
  that isn't the CDN's counts as none); `Guild.icon` and `Channel.icon` (group DMs) are
  `None` without one. Hosts draw no default of their own.
- `Account.request_image(request)` returns a `PendingImage` at once. `result()` waits for the
  `ImageFile` (path, the file's pixels, `animated`, `from_disk`); every call, also a second or
  a concurrent one, gets the same answer. `cancel()` stops a request that hasn't answered:
  `result()` is then `Cancelled`, and the download stops when nobody else waits for it; an
  answer that has arrived is still returned. Releasing the object cancels only a request nobody
  is waiting for: a running `result()` holds the object (UniFFI moves the `Arc` into the call),
  so a Swift task's cancellation must call `cancel()` itself. AkariKit's `Account.image(_:)`
  does that with `withTaskCancellationHandler`; use it rather than `result()`.
- A file stays at least a minute after it's handed out; one gone at decode (the system purged
  it) is asked for again.
- `ImageError` says why there's none: `NotFound` (remembered for the session), `Unavailable`
  (offline or failing: ask again online), `TooLarge`, `NotAnImage`, `UnknownKey` (the store
  doesn't have the message), `Unsupported` (Lottie stickers, other hosts), `Io`, `Closed`,
  `Cancelled`, and `Failed` (the request panicked inside Akari: a bug, never a cancel).
- `Account.original_url(key)` gives a link for Open in Browser and Copy Link (attachments'
  renewed when due). It is the one signed link that leaves the core, for the user's own action:
  the host hands it to the browser or the clipboard at once and never logs or keeps it.
  `Account.save_original(key, destination)` returns a `PendingSave` (`result()` is the bytes
  written, `cancel()` as above) that streams the original into the account's image directory
  (the system's temporary folder without one), never beside `destination`, which a save panel's
  sandbox grant wouldn't allow, and moves it into place once it's whole; on another volume it's
  copied over `destination`, and a copy that fails partway leaves no file there. A failure or a
  `cancel()` before the original is whole leaves what was there; after that the save finishes.
  Saves have slots of their own (two), so a large original never holds up a row's images.
  `Account.clear_images()` empties the account's directory. Logout, `forget_account` and
  `clear_caches` delete images as they delete the cache.
- `placeholder_image(thumbhash)` decodes an attachment's placeholder as Discord's client
  does, into at most 32 × 32 RGBA.
- Layout from sizes alone (points), so a row's height is final before anything loads:
  `media_contain`, `media_cover`, `media_box`, `media_mosaic`, `media_fit_width`,
  `sticker_size`, `embed_image_size`, `embed_media_size`, `embed_video_size`,
  `embed_thumbnail_size`, `gallery_columns`,
  `gallery_card_height`.

## Changing the API

- A read: a `Store` method that returns a record built with `From<&state::X>`; never a core
  type.
- An event: a `StoreEvent` variant with IDs, converted in `StoreEvent::new`.
- An error: mirror the core variant with its Display text, and keep the conversion
  exhaustive where the core enum allows it.
- Then run `apps/apple/build-ffi.sh`: the generated Swift isn't checked in.

## Building for Apple

`apps/apple/build-ffi.sh` builds `-p akari-ffi` (never the workspace, which would turn on
akari-cli's dev features) for `aarch64-apple-darwin` and `x86_64-apple-darwin`, generates
the bindings with `akari-bindgen` (UniFFI's generator at the workspace's version), and packs
`apps/apple/AkariKit/Frameworks/akari_ffiFFI.xcframework`. `--host-only` builds only this
Mac's architecture; `--debug` builds the library without optimizations.

The crate's only crate type is `staticlib`: with an rlib among a crate's outputs, Cargo skips
LTO, so the release profile's fat LTO wouldn't reach the library the apps link.

## Building for Android (later)

The Android app will need a `cdylib`. Build it as a separate crate type at that time, e.g.
`cargo rustc -p akari-ffi --release --crate-type cdylib`, instead of adding `cdylib` to the
crate's crate types, so the Apple staticlib keeps its own LTO build.
