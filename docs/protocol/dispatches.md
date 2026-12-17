# Dispatches

What `akari_core::gateway::decode` makes of the dispatches after READY, and what the state
store (`akari_core::state`) does with each. Sources:
[Gateway Events](https://docs.discord.food/gateway/gateway-events) and the resource pages
linked below. READY itself is in [ready.md](ready.md).

Everything here is **unverified** against real traffic unless it says otherwise. The
fixtures in `crates/akari-core/tests/fixtures/` are built from the reference's tables with
fake IDs.

## Decoding

- A dispatch Akari doesn't decode stays `DispatchEvent::Other(name)`; the store ignores it.
- A dispatch whose data fails to decode is skipped. The gateway still counts its `s`, so a
  resume doesn't replay it, and logs a warning with the event name and `s` only. serde's
  error text can quote values from the payload, so it is never logged.
- A message's `attachments`, `embeds`, `mentions`, `mention_roles`, `sticker_items` and
  `reactions` skip entries that fail to parse, so one odd embed doesn't drop a message. A
  `nonce` that is neither a string nor a non-negative integer becomes `None`.
- Discord may send an event more than once
  ([consistency](https://docs.discord.food/reference#consistency)). The store applies every
  dispatch idempotently: a repeated MESSAGE_CREATE, CHANNEL_CREATE or GUILD_CREATE replaces
  what it created the first time (a message keeps the user's own reactions:
  [Reactions](#reactions)).

## Partial updates

GUILD_UPDATE, CHANNEL_UPDATE, THREAD_UPDATE, MESSAGE_UPDATE, GUILD_MEMBER_UPDATE and
USER_UPDATE decode into their own models (`GuildUpdate`, `ChannelUpdate`, `MessageUpdate`,
`GuildMemberUpdate`, `UserUpdate`), not into the full ones:

- Every field is optional except the keys (`id`; `channel_id` for messages; `guild_id` and
  `user` for members). A missing field means "unchanged".
- Nullable fields are `Option<Option<T>>`: `Some(None)` means Discord sent `null`, which
  clears the value.
- A list that is present replaces the whole list.

The reference documents most of these as full objects: GUILD_UPDATE is "a guild
object", CHANNEL_UPDATE and THREAD_UPDATE "a channel object", USER_UPDATE "a user object".
MESSAGE_UPDATE has been documented as a full message object since 2024-07 (the reference's
commit "Message updates are no longer partial" removed the note that updates "may contain
only a subset").
GUILD_MEMBER_UPDATE includes its optional fields "only if changed"
([guild member update](https://docs.discord.food/gateway/gateway-events#guild-member-update)).
Merging is correct either way. The one risk is a full object that leaves out a nullable key
to mean `null`; the store would then keep the old value.

Two details:

- GUILD_UPDATE is read flat, as documented, and also from a `properties` object, in case
  `CLIENT_STATE_V2` nests the guild's fields there as it does in READY and GUILD_CREATE.
- MESSAGE_UPDATE's `tts` isn't read: "The value for `tts` will always be `false` in message
  updates."
- MESSAGE_UPDATE's `call` replaces the CALL message's call: Discord edits the message when the
  call ends, with its participants and `ended_timestamp`. A missing `call` keeps the old one.

## What each dispatch does

| Dispatch | Model | Store |
|---|---|---|
| READY_SUPPLEMENTAL | `ReadySupplemental` | See [below](#ready_supplemental) |
| GUILD_CREATE | `GatewayGuild` | A new or returning guild: `GuildAdded` with its channels, threads and the current user's member. A known guild is replaced: `GuildUpdated`, `CurrentMemberUpdated` and channel events for what changed, and `PinsUnreadChanged` for a known channel whose pins dot its pin time moved; a known channel keeps its `last_message_id` if that is newer. An unavailable guild: `GuildUnavailable` |
| GUILD_UPDATE | `GuildUpdate` | `GuildUpdated` if something changed (including `default_message_notifications`). Roles are replaced only if the update carries them |
| GUILD_DELETE | `GuildDelete` | With `unavailable`: an outage, `GuildUnavailable`. Without: the user left or was removed, `GuildRemoved`, and the guild's recent mentions go (`MentionsChanged`); an outage only hides them, and its GUILD_CREATE shows them again, each with `MentionsChanged`, but for those of threads the user hasn't joined, which it doesn't list. Both drop the guild's channels, threads, member and message windows |
| GUILD_ROLE_CREATE, GUILD_ROLE_UPDATE | `GuildRoleEvent` | The role is added or replaced: `GuildUpdated` |
| GUILD_EMOJIS_UPDATE | `GuildEmojisUpdate` | The guild's whole list of custom emoji replaces the store's: `GuildEmojisChanged` if it differs (an emoji added, removed, renamed, or its availability or roles changed). One without `emojis` doesn't decode, so it never empties the list. A GUILD_CREATE or READY that brings another list sends `GuildEmojisChanged` too; `GuildUpdated` ignores the list. From the reference and the code read, not observed |
| GUILD_ROLE_DELETE | `GuildRoleDelete` | `GuildUpdated` |
| GUILD_MEMBER_UPDATE | `GuildMemberUpdate` | Only for the current user: `CurrentMemberUpdated`. Users also get it for friends and DM partners; those are skipped |
| CHANNEL_CREATE, THREAD_CREATE | `Channel` | `ChannelAdded`, or `ChannelUpdated` for a known channel. A THREAD_CREATE with `newly_created` in a forum or media channel is judged by the post rule and waits for its first message ([notifications.md](notifications.md#new-forum-and-media-posts)). A thread with the user's `member` is joined ([Threads](#threads)). DM recipients go to the user directory (`UserUpdated` if a known one changed). A channel in a guild the store doesn't know is skipped. A known channel keeps its `last_message_id` if that is newer, and its `last_pin_timestamp` if the object has none; `PinsUnreadChanged` if the object's moved the pins dot. A thread in a forum or media channel also raises its parent's `last_message_id` to the thread's ID, without an event: a new post is the forum's newest "message" |
| CHANNEL_UPDATE, THREAD_UPDATE | `ChannelUpdate` | `ChannelUpdated` if something changed. `last_message_id` only moves forward; an older ID or `null` leaves it. `PinsUnreadChanged` if its `last_pin_timestamp` moved the pins dot |
| CHANNEL_DELETE, THREAD_DELETE | `ChannelDelete` | `ChannelRemoved`, also for the threads of a deleted channel; their recent mentions go: `MentionsChanged`. CHANNEL_DELETE "will be partial" for private channels and THREAD_DELETE has only `id`, `guild_id`, `parent_id` and `type`, so only those are read |
| THREAD_MEMBER_UPDATE | `ThreadMemberUpdate` | The user's own thread member: the thread's membership, mute and level are replaced, `ChannelUpdated` ([Threads](#threads)) |
| THREAD_MEMBERS_UPDATE | `ThreadMembersUpdate` | The user's ID in `added_members` joins the thread, in `removed_member_ids` leaves it: `ChannelUpdated`. Other members and `member_count` are ignored |
| MESSAGE_CREATE | `Message` | Classified once for the badges and the notification rule; a new one may notify: `NotificationAdded` ([notifications.md](notifications.md#when-a-message-notifies)), also as the first message of a post that waits for it. Counts toward the channel's read state first: a message of the current user reads the channel up to it (not a poll result), and others can raise its mention count ([read-states.md](read-states.md)). Added to the channel's window if the channel is viewed and its window reaches the newest message: `MessageInserted`. One whose nonce matches a pending message of ours replaces it: `MessageReplaced` ([messages.md](messages.md#sending)). Then it raises the channel's `last_message_id`: a DM or group DM gets `ChannelUpdated`, after the window's events; a guild channel or thread changes without an event. A message of the current user that isn't the echo of a send that started the channel's slowmode cooldown (one from another device) starts that cooldown ([messages.md](messages.md#slowmode)). A mention the inbox's filter takes joins the recent mentions list once a page of it was asked for: `MentionsChanged` ([notifications.md](notifications.md#recent-mentions)) |
| MESSAGE_UPDATE | `MessageUpdate` | Patches a loaded message: `MessageUpdated`. Patches a reply's target, loaded or not: `ReplyTargetChanged` ([messages.md](messages.md#replies)). Patches a viewed thread's starter, and tells the starter rows that show the message. Not with an edit older than the one shown ([messages.md](messages.md#live-messages)). Patches the channel's pins list: `pinned: false` takes the message out, `pinned: true` may put it at the front ([messages.md](messages.md#the-pins-list)), `PinsChanged`. Reactions stay. While the user's own edit of the message is on its way, its text is noted as Discord's and the copies keep the saved text ([messages.md](messages.md#an-edit-on-its-way)). Patches the recent mentions' copy: `MentionsChanged` |
| MESSAGE_DELETE, MESSAGE_DELETE_BULK | `MessageDelete`, `MessageDeleteBulk` | `MessageDeleted` for each loaded message; a reply's target becomes deleted: `ReplyTargetChanged`; a viewed thread's starter becomes unavailable: `MessageUpdated` for its row; a pin leaves the pins list: `PinsChanged`; a recent mention leaves its list: `MentionsChanged`. The message's edit and delete on their way are forgotten, a bulk delete's too; a pending reply's target reads as deleted in both, also without a window |
| MESSAGE_REACTION_ADD, MESSAGE_REACTION_REMOVE | `MessageReaction` | One user's reaction counts up or down on every copy of the message: `MessageReactionsChanged` for a loaded one ([Reactions](#reactions)) |
| MESSAGE_REACTION_REMOVE_ALL, MESSAGE_REACTION_REMOVE_EMOJI | `MessageReactionRemoveAll`, `MessageReactionRemoveEmoji` | The message's reactions, or one emoji's, go: `MessageReactionsChanged` |
| MESSAGE_REACTION_ADD_MANY | `MessageReactionAddMany` | Each listed user's reaction counts as an ADD; one `MessageReactionsChanged` |
| CHANNEL_PINS_UPDATE, CHANNEL_PINS_ACK | `ChannelPinsUpdate`, `ChannelPinsAck` | The channel's newest pin's time, and the pin time the user acknowledged: `PinsUnreadChanged` when the pins dot changed ([read-states.md](read-states.md#pins)). A newer pin time names the oldest pin the gateway put in the channel's pins list without one, or leaves the list `NotLoaded` for `load_pins` to ask again ([messages.md](messages.md#the-pins-list)) |
| USER_UPDATE | `UserUpdate` | `CurrentUserUpdated` |
| USER_GUILD_SETTINGS_UPDATE | `UserGuildSettings` | A full settings object for one guild (`guild_id: null` for DMs) replaces that entry: `GuildSettingsChanged` if a value changed. `collapsed` isn't read ([user-settings.md](user-settings.md#user-guild-settings)) |
| USER_SETTINGS_PROTO_UPDATE | `SettingsProtoUpdate` | Type 1 only: the folders, the display settings and the skin tone change as [user-settings.md](user-settings.md#the-settings-proto) describes, `ServerListChanged` if the server list did, `DisplaySettingsChanged` and `SkinToneChanged` if they did (the tone shown stays while the user's pick is on its way). A proto that doesn't decode changes nothing |
| NOTIFICATION_SETTINGS_UPDATE | `NotificationSettings` | Replaces the account's notification flags; only the badges that change send events |
| MESSAGE_ACK | `MessageAck` | Moves the channel's read state ([read-states.md](read-states.md)): `BadgeChanged`, and `GuildBadgeChanged` if the guild's badge changed. Type 0, from any session and whether or not it moves the read state, clears the channel's notifications: `NotificationsCleared` if it had some. Acks of other read state types are ignored |
| CHANNEL_UNREAD_UPDATE, PASSIVE_UPDATE_V2 | `ChannelUnreadUpdate`, `PassiveUpdateV2` | Raise each listed channel's `last_message_id`, forward only, without a channel event; a channel that turns unread sends `BadgeChanged` ([read-states.md](read-states.md#badges)). A channel the store doesn't know, or one of another guild, is skipped ([Large guilds](#large-guilds)) |
| FORUM_UNREADS | `ForumUnreads` | The answer to op 28: each listed post's count of new messages, `PostCountsChanged` for the forum ([Forums](#forums)) |
| RELATIONSHIP_ADD, RELATIONSHIP_UPDATE, RELATIONSHIP_REMOVE | `Relationship`, `RelationshipUpdate`, `RelationshipRemove` | Keep the blocked and ignored users, whose messages never count as mentions, and the incoming friend requests with `is_spam_request` (ADD and UPDATE carry it; an UPDATE is the whole relationship, as the official client reads it, module 35425: without `is_spam_request` it isn't spam, without `user_ignored` not ignored), which the app badge counts. ADD and UPDATE both set the type they carry, such as a friend becoming blocked or a request accepted (module 994500; an UPDATE without one keeps the type). REMOVE ends the relationship, and an ignored user stays ignored when it says `user_ignored`. A user who becomes or stops being a friend changes their DM media's covers ([messages.md](messages.md#attachments-and-discords-content-scan)): `MessageUpdated` for each loaded message of theirs with media, `PinsChanged` for a DM whose pins list has one. Each, REMOVE too, takes the recent mentions of the users blocked or ignored then, as the official client filters its list on each: `MentionsChanged` |
| RECENT_MENTION_DELETE | `RecentMentionDelete` | `message_id`: a mention the user took off the inbox here or on another device leaves the recent mentions list: `MentionsChanged` ([notifications.md](notifications.md#recent-mentions)). From the client's code, not observed |
| RESUMED | — | Ends a resume's replay: of the notifications held back since the connection's loss, each channel's newest that still passes the rule and is past the read position is delivered ([notifications.md](notifications.md#a-resumes-replay)) |

An update or deletion for something the store doesn't know changes nothing and is logged at
`debug` level with its IDs. A change that moves a badge (a message, an ack, settings, roles,
the member, a channel's overwrites) also sends `BadgeChanged` and `GuildBadgeChanged` after its
own events ([read-states.md](read-states.md#badges)), and a write that moved the app badge ends
with one `AppBadgeChanged` ([notifications.md](notifications.md#the-app-badge)).

GUILD_CREATE and GUILD_DELETE (and READY's diff) also send `ServerListChanged` after their own
events when the server list changed: a guild joined, left, went down or came back.

## READY_SUPPLEMENTAL

[READY_SUPPLEMENTAL](https://docs.discord.food/gateway/gateway-events#ready-supplemental)
follows READY when Identify requests `PRIORITIZED_READY_PAYLOAD`. Akari decodes:

- `guilds`: only the IDs. The supplemental guilds carry voice states and activity
  instances, which Akari doesn't model yet.
- `merged_members`: one list per guild, in the order of `guilds`. These are other users'
  members (voice users, friends, DM partners); the current user's member is in READY. They
  are decoded so a captured payload can be checked, but the store keeps only the current
  user's member. Whether they carry `user` or `user_id` isn't documented; READY_SUPPLEMENTAL
  has no `users` list.
- `lazy_private_channels`: DMs "omitted from Ready because they were already in client
  state cache". They only come when Identify names a `private_channels_version`, which
  Akari doesn't send, so this should stay empty. If they come, the store adds them
  (`ChannelAdded`).

Presences, `disclose` and `game_invites` aren't modeled. `akari-cli connect --capture` only
captures READY.

## Threads

User accounts "are only synced threads they have been added to"
([gateway guild](https://docs.discord.food/gateway/gateway-events#gateway-guild-object)).
The store keeps the joined threads from READY, whatever THREAD_CREATE brings, the active
threads THREAD_LIST_SYNC brings, the threads messages carry (a message's `thread`, on history
and pins pages, MESSAGE_CREATE and the MESSAGE_UPDATE that starts one), and the threads the account
fetched because a line named them (below). Threads the user hasn't joined are never listed or
counted, and cached only for a cached message's box; a READY or GUILD_CREATE, which lists only
joined ones, keeps them while their guild and parent stay. A thread a page brings before the
store knows its guild (the last channel loads while the gateway connects) waits for the guild:
a cache restore, READY or GUILD_CREATE places it.

**Membership.** `ThreadInfo::member` is the user's membership: its mute (`muted`,
`mute_config.end_time`) and its notification level from the member's `flags`
([read-states.md](read-states.md#threads)). It changes live:
- READY's and GUILD_CREATE's threads are joined, with their `member`'s mute and level, or a
  default membership without one.
- THREAD_CREATE with `member` joins; the docs say Discord sends it also when the user is
  added to a thread. A mention that added the user listed the thread at once in the official
  client (observed 2026-10-17; which event brought it wasn't captured). Without `member`, a
  known thread keeps its membership.
- THREAD_MEMBER_UPDATE replaces the membership. THREAD_MEMBERS_UPDATE joins when it adds the
  user and leaves when it removes them; everything else in it is ignored. THREAD_MEMBER_LIST_UPDATE
  (op 37's member lists) never changes membership.
- A join or leave for a thread the store doesn't know yet is kept until the thread arrives
  (THREAD_CREATE or GUILD_CREATE), and a direct mention of the user there is counted for it
  then, so the mention that adds the user isn't lost whichever comes first. READY drops what
  is still waiting. No request fetches such a thread: the official client made none (observed
  2026-10-17).

Members decode leniently: a field in another shape falls back to its default, and a broken
entry in `added_members` is skipped, so payload drift doesn't drop the dispatch.

**What the channel list shows.** `Store::channel_list` puts a thread right after its parent,
the last joined first (the member's `join_timestamp`, kept like the rest of the membership when
a payload leaves the member out, and kept on its own when a member comes without it, on every
path; only a leave clears it; equal or unknown times by thread ID, newest first), when the user joined it, it isn't archived, its parent is viewable, and
it is inside its "Hide After Inactivity" window, unread, or has a mention. The window ends
`auto_archive_duration` minutes after the later of its newest message and its
`archive_timestamp` (the [threads](https://docs.discord.food/topics/threads) topic); pinned
forum posts (channel flag `PINNED`, 1 << 1) have none. The official client keeps an unread
thread past its window (observed 2026-10-17: a thread with an unread mention and one with a
plain unread message stayed listed past their hour, also after a reload, and went once read).
The guild's badge counts exactly the listed threads, so every dot and count has a row to clear
it from: a mention that adds the user to a thread counts once the members event lists the
thread, and leaving one takes its mentions off the badge. Neither the parent's mute nor "hide muted
channels" changes what's listed; which listed threads a list shows under a collapsed category
or a muted parent is the apps' rule ([channel-list.md](../ui/channel-list.md#threads)).

The account's deadline task wakes at the earliest window end, as it does for the mute ends.
The badge index keeps the threads' window and mute ends in order, so finding the next one or
those that passed scans no thread, and a write that brings an end before the ones ahead wakes
the task; a burst of events (a READY's diff, a server marked read) costs it one recomputation.
Badge time and the deadlines read one clock, which never steps back when the wall clock does.
`ThreadListingChanged { guild_id, thread_id }` reports a thread whose listing changed while the
thread itself didn't: its window ended, it was read past it, or a message came after it.

**A thread the store doesn't have.** A "started a thread" line can name a thread the store
doesn't have: archived before the session, or never synced. When the user opens it from the
line, `Account::fetch_thread` asks
[Get Channel](https://docs.discord.food/resources/channel#get-channel), `GET /channels/{thread}`,
through the rate limiter. User accounts may call it, and for a thread it includes the user's
thread member when they joined it. The store keeps the answer as THREAD_CREATE would, so the
thread is unjoined unless the member came along. A 403 or 404, or a channel that isn't a thread,
makes it `Store::thread_unavailable` for the session, with
`ThreadUnavailable { guild_id, thread_id }` when the store has the parent, and it isn't asked for
again; another failure, or a guild the store doesn't have (down, or not restored yet), is asked
again on the next click. An answer for a thread the gateway brought meanwhile changes nothing.
The request is logged at `akari_core::load` (the thread's ID and the outcome). Whether the
official client fetches such a thread this way isn't observed. READY lists only joined threads,
so a later READY keeps a thread fetched this session while its guild and parent are there, also
one fetched while the READY was prepared. `Account::check_thread` asks the same even when the
store has the thread: for a split view remembered from an earlier session, which the cache may
have kept after the thread was deleted or hidden. A 403 or 404 then also drops the thread from
the store, with `ChannelRemoved`, as THREAD_DELETE would.

**Joining and leaving** (observed 2026-10-17): `Account::join_thread` sends
`POST /channels/{thread}/thread-members/@me?location=…` (the docs say PUT; the official client
sends POST) and `Account::leave_thread` `DELETE` on the same path, without a body, answered
204, through the rate limiter. `location` names where the user chose it: `Sidebar Overflow`
(the "…" of a thread beside its parent), `Toolbar Overflow` (the "…" of a thread opened full
width), `Context Menu` (a thread's menu). The official client uses `Notifications Bell`,
`Forum Toolbar`, `Join Voice`, `Change Notification Settings` and `Mark Unread` too (read in its
code 2026-10-21), for parts Akari doesn't have. An archived thread, or one the store doesn't
have, is refused before asking. On 204 the store has the thread joined (by the server's clock,
so it goes to the top) or left, unless the gateway said so first; the members event that
follows changes nothing visible. The official client waits for that event, except for forum
posts.

**Creating threads** (the official client's code, canary 649224, and Chris's payloads, 2026-10-23):
`Account::create_thread` sends what the official client sends, on both routes the same four keys in
this order: `{"name", "type", "auto_archive_duration", "location"}`. `POST
/channels/{parent}/messages/{message}/threads` starts a thread from a message (the thread gets the
message's ID; Discord also sends the message's MESSAGE_UPDATE with HAS_THREAD), and `POST
/channels/{parent}/threads` one without ([Create
Thread](https://docs.discord.food/resources/channel#create-thread)). `type` is 12 for a private
thread, else 10 under an announcement channel and 11 under a text channel, on the message route
too; `auto_archive_duration` is the parent's `default_auto_archive_duration`, else 4320; `location`
names the entry point (`Message`, `Thread Browser Toolbar`, `Thread Browser Empty State`, `Keyboard
Shortcut`; the official client also sends `Message Shortcut`, `Plus Button`, `Reply Chain Nudge`
and `Slash Command`). It never sends `invitable`, `rate_limit_per_user`, `applied_tags` or
`message`. Akari sends the name trimmed (the official client sends it as typed). What may be
created is `Store::thread_creation(parent)`: only in text and announcement channels; public threads
with Create Public Threads and Read Message History, private ones with Create Private Threads and
only in text channels; both only with Send Messages in Threads (Akari's: the first message is
required); a timeout takes both, as every permission but View Channel and Read Message History.
`Store::can_start_thread(channel, message)` is whether a message may start one: a sent user message
(types 0, 19, 20, 23, 26, 41, 45, 47, 68), not ephemeral, without HAS_THREAD and without a thread
of its ID in the store, and the public permission. Anything else, and a name that is empty or over
100 code points once trimmed, is refused before asking; a message the window let go of since (a
jump, a trim) needs only the permission, and Discord decides. A create is never asked again after a
502 or 504 (it may have happened); other requests are, once. A create whose answer was lost or
didn't read as the thread (a 2xx body that doesn't decode or isn't a thread, a timeout or broken
connection after the request left, a 5xx) is `MaybeCreated`, and the slowmode for new threads
starts as if it happened.

Discord's answer is the thread; the store keeps it as THREAD_CREATE would (joined when it carries
the user's `member`), unless the gateway's THREAD_CREATE came first; a copy that came first without
the member (the message's MESSAGE_UPDATE `thread`, a new thread's THREAD_CREATE) takes the answer's
membership, so the thread is joined and listed in either order. The official client waits for that
THREAD_CREATE instead, then loads 30 messages, opens the thread and sends the first message as an
ordinary message. The parent's slowmode also limits creating threads, apart from sending messages
(`Store::thread_slowmode(parent)`, the official client's `CreateThread` cooldown): a created thread
starts it for the interval and 100 ms, unless Bypass Slowmode exempts the user; Discord's slowmode
answer (code 20016) holds it for its `retry_after` and 100 ms and isn't retried (other rate limits are waited
out as usual), and while it runs Akari asks nothing (the official client posts and gets 20016).
Refusals: 160006 (the server's active threads) and 160007 (its announcement threads) are
`TooManyThreads`, 200001 (AutoMod on the name) and 200000 (AutoMod; the official client shows
nothing for it) `NameBlocked` with Discord's message, 50035 with an error on `name` `NameRequired`;
everything else, a captcha too, is a `RequestError`. The request is logged with the parent's ID,
whether it came from a message, the kind, the location and the outcome, never the name.

The full thread list comes through THREAD_LIST_SYNC once the client subscribes to a guild with
`threads: true`. Akari's guild subscriptions ask for it. The store reads it as the official
client does (its code, read 2026-10-21): the threads are added or updated as THREAD_CREATE
would, those it doesn't list stay (no scoped replace), its `members` are the user's own
memberships and join their threads, and `most_recent_messages` (undocumented; discord.py-self
reads it too) gives each thread its newest message. Losing access to a channel doesn't send THREAD_DELETE for its
threads ([threads](https://docs.discord.food/topics/threads)); they stay in the store, no longer
listed, until the next session.

**A channel's Threads browser** ([thread-browser.md](../ui/thread-browser.md)) reads
`Store::thread_browser(parent)`: the channel's active threads the user can see, joined and not,
and its archived threads down to the oldest the loaded pages brought, each newest message first.
Active means this connection's gateway (READY, THREAD_CREATE, THREAD_UPDATE, THREAD_LIST_SYNC)
or a request brought it unarchived: the official client keeps its active threads per connection,
while Akari's store keeps threads across a READY that it didn't list (unjoined ones, joined ones
Get Channel brought, the cache's), and one of those may have been archived or left meanwhile, so
such a thread is in no active section until something brings it again. GUILD_CREATE does the
same for its guild (a guild back from an outage, or sent again): what it lists is confirmed, what
the store kept besides waits, and the guild's channels' pages start over. A new connection also
lets go of unjoined archived threads nothing shows: no window of its own, no box or "started a
thread" line in its parent's window, not its parent's open browser (`Account::set_browsing`), not
fetched by Get Channel this session. A private thread needs the user's membership or Manage Threads. Threads keep Discord's
`member_ids_preview` (not cached); a THREAD_UPDATE without it keeps the known one.
`ThreadActivity { guild_id, parent_id, thread_id }` reports a thread's newest or latest message
changing, so an open browser reorders.

`Account::load_older_threads(parent)` asks for archived threads as the official client's
browser does (its code, canary 646904):
`GET /channels/{parent}/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag_setting=match_some&offset={n}`
([Search Threads](https://docs.discord.food/resources/channel#search-threads)), `n` 25 for
each page loaded, never while one loads, after the last (`has_more` false), or after a failure
or a 202 ("Index not yet available", a body without `threads`) until the next READY, which
forgets every channel's pages. `Account::search_threads(parent, name)` sends
`?name={encodeURIComponent(name)}&tag_setting=match_some`: the server's defaults, active and
archived threads, at most 25, in its order; `None` for a 202. Both go through the rate limiter
(route `channels/{id}/threads/search`) and keep what they bring: a thread the store lacks, or
holds unconfirmed, as Discord sends it (else the gateway's copy stays), the response's
`members` as the user's memberships of the threads it brought, each thread's `owner.user` as a
user, and the undocumented `most_recent_messages` as threads' newest messages. An answer to a
request asked before the last READY confirms nothing and joins nothing, and one whose channel was
deleted meanwhile keeps nothing. Offset paging can skip a thread unarchived between two pages (the
rest move up by one); the official client pages the same way. They're logged at `akari_core::load` with
IDs and counts only. The official client doesn't use the archived-threads routes
(`threads/archived/public`, `…/private`, `users/@me/threads/archived/private`) for its browser.

### Forums

A forum or media channel ([forum.md](../ui/forum.md)) keeps `available_tags` (a tag with a
malformed ID is left out), `default_reaction_emoji`, `default_sort_order`,
`default_forum_layout`, `default_tag_setting`, `default_thread_rate_limit_per_user` and
`template`, missing or unknown values as Discord's defaults (Recently Active, List, Match
Some); its posts keep `applied_tags` and `total_message_sent`. CHANNEL_UPDATE and THREAD_UPDATE
replace what they carry and keep what they leave out.

`Account::open_forum(forum)` names the forum whose page shows (`None` closes it). Its list,
`Store::forum_posts(forum, view)`, is the official client's ForumActivePostStore [207777]:
the forum's active posts the store has, pinned first, by the view's sort, filtered by its tags
on the client, frozen between refreshes (opening, `Account::refresh_forum`, a THREAD_LIST_SYNC of
its guild): a deletion or an archive drops a post, a pin change re-sorts and adds a newly pinned
post, a tag change filters at once, new activity moves nothing, and a post unarchived meanwhile
waits for the next refresh. A new connection keeps the list: the store keeps unjoined posts
across READY, unconfirmed, and the guild's THREAD_LIST_SYNC that follows the subscription
refreshes it (a refresh at READY would show the joined posts alone until then); a GUILD_CREATE
starts the guild's forums' pages again. THREAD_CREATE with `newly_created` by someone else counts toward `new_posts` (the
pill); the user's own post joins. `ForumPostsChanged { forum_id }` says to read it again.

`Account::load_older_posts(forum, view)` asks for a page of archived posts as the official
client's [472456]:
`GET /channels/{forum}/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag={a}%2C{b}&tag_setting={match_some|match_all}&offset={n}`,
the tags comma-joined in one value (left out without a filter), the newest message first whatever
the sort. Each (tags, matching) pages on its own, at most 50 such keys (the oldest dropped);
Match All counts only with tags. A failure or a 202 fails that key until the next connection.
The archived section is every archived post of the forum the store has that passes the filter
(not one a READY or GUILD_CREATE kept unconfirmed), down to the loaded pages' oldest. `Account::search_posts(forum, name, view)` sends
`?name={name}[&tag=…]&tag_setting=…`: active and archived posts, at most 25, in Discord's order;
`None` for a 202. Both keep what they bring as the Threads browser's requests do, and the
answers' `first_messages` as the posts' first messages.

**First messages** ([module 473503]): `Account::request_post_previews(forum, posts)` queues
posts whose cards show without their first message; one worker per account sends
`POST /channels/{forum}/post-data` with `{"thread_ids": ["…"]}`, at most 10 of one forum a
request, one request at a time. The answer `{"threads": {id: {"first_message", "owner"}}}`
fills `Store::post_preview(post)` (`Deleted` when Discord says the message is gone) and the
owners as users; `PostPreviewChanged { post_id }` says when. They're kept for the open forum's
posts (and those known already): opening another forum lets the others go, and a deleted post's
goes with it. Opening a forum asks for its first 10 posts by its default sort. A post asked
already isn't asked again, and one Discord didn't answer for (or a failed request's) not for 30 s (the official
client asks again on the card's next render, without a pause). MESSAGE_CREATE, MESSAGE_UPDATE
and MESSAGE_DELETE of a post's first message (its ID is the post's) and the window's message
with the post's ID keep it current, and MESSAGE_DELETE_BULK.

A page of the post's own messages that has its first message replaces the kept copy with the
window's (`PostPreviewChanged` if it differs), as the official client's store does [969043]. A
new session brings nothing of what happened to a first message meanwhile: at a READY the open
forum's copies stay on their cards and the store asks post-data for them again by itself, the
newest post first; each answer replaces its copy (`PostPreviewChanged` if it differs). A copy
whose request fails stays, and is asked for again when its forum asks for it (`open_forum`'s
first 10), after the 30 s. The copies of a forum that isn't open go at that READY, and a first
message Discord said is gone isn't asked for again. *Akari:* the official client empties its
store when a connection opens and its cards load from nothing. While a first message is asked
for, without a copy or with one from before the session, an edit makes an answer older than it
be asked for again, and a reaction is kept and put over the answer as over a page
([Reactions](#reactions)), with the same one too many when Discord built the answer after it.

**Creating a post** (from the client's code, canary 671387, modules 55294, 971389, 406704 and
691060; not observed: neither the body nor Discord's answer to it has been seen on the wire):
`Account::create_post(forum, name, tags, content)` sends the official client's one request,
`POST /channels/{forum}/threads?use_nested_fields=true` with
`{"name", "auto_archive_duration", "applied_tags": ["…"], "message": {"content"}}` in this
order: `auto_archive_duration` is the forum's `default_auto_archive_duration`, else 4320;
`applied_tags` holds the tag IDs in the order chosen and is always present (`[]` without tags);
the official client's value is a set, so Akari sends a tag given twice once, at its first
place, and counts the five after that; no `type`, `location` or nonce. The official client also sends `message.sticker_ids`,
`message.attachments` and `message.flags` (4096 after a leading `@silent`), none of which Akari
has. Akari sends the name and the message trimmed, and the name's line breaks as spaces
(each run of CR and LF one space, as the official client's title field makes them while typing;
`create_thread` does the same). What may be posted is
`Store::post_creation(forum)`: `allowed` in a forum or media channel with Send Messages (a
timeout takes it); `tags`, the forum's `available_tags` the user may apply, in its order, a
`moderated` one only with Manage Threads; `requires_tag` for the channel flag REQUIRE_TAG
(1 << 4). Refused before asking with `InvalidRequest`: a forum the user may not post in, a
name empty or over 100 code points once trimmed, a message empty once trimmed or over the
account's length limit, more than 5 different tags, a tag not in `tags`; with `TagRequired`: no tag where
one is required. Discord's own limits behind these (how it counts the name, its codes for too
many or moderated tags) aren't known.

The forum's `rate_limit_per_user` is the cooldown between the user's posts, the same
`CreateThread` cooldown as for threads, keyed by the forum (`Store::thread_slowmode(forum)`): a
created post starts it for the interval and 100 ms, 20016 holds it for its `retry_after` and
100 ms (threads too, as the official client's), and
while it runs `create_post` answers `Slowmode` without asking. Refusals: 160006 is
`TooManyThreads`, 200001 (AutoMod on the title) `NameBlocked` and 200000 (AutoMod on the
message) `MessageBlocked`, each with Discord's message, 50035 with an error on `name`
`NameRequired`; everything else is a `RequestError`, and an answer that was lost or doesn't read
as the post `MaybeCreated`, as for threads. The request is logged with the forum's ID, the
number of tags and the outcome, never the name or the message.

Discord's answer is taken to be the post, with its first message as `message` (the nested
fields). Since the answer isn't observed, it is read leniently: the post is the body itself or
its `thread` or `channel` (the first that reads as a thread), the first message is `message`
beside the post or inside it, and a post without one is still the post; only a body no thread
can be read from is `MaybeCreated`. The store
keeps the post as its THREAD_CREATE with `newly_created` would, whichever comes first and only
once: joined, in the open forum's frozen list at once, opened, the forum acked up to it locally
([read-states.md](read-states.md#forums)); the `message`, when it reads as one, is the post's
first message (`Store::post_preview`), so its card asks no post-data. The official client waits
for the THREAD_CREATE instead, loads 30 messages, opens the post and refreshes the list.

**New-message counts** (op 28, [gateway.md](gateway.md#forum-unreads); from the client's code,
modules 435470, 767581 and 474399; not observed): a card's "(N New)" is for an active post that
is unread, opened (a read state of the user's own, not one Akari estimated) and acked.
`Store::post_new_counts(posts)` lists those of `posts` with `count`: the messages past the ack,
never more than the post's `message_count`, or `None` when no count above 0 is known (the card
then says "1+"). The account asks for the open forum's qualifying posts, each once a connection,
when the forum opens, when its list refreshes (`Account::refresh_forum`, a THREAD_LIST_SYNC of
its guild) and after READY and RESUMED while it is open; a frame that never left is asked again.
The official client asks the list as the tag filter leaves it and again on every filter change;
Akari asks the whole active list. FORUM_UNREADS
`{channel_id, threads: [{thread_id, missing?, count?}], permission_denied?}` answers: an answer
with `permission_denied` is dropped, a thread without a `count` stays asked and uncounted,
`missing` is read by nothing. Akari takes the gateway to answer each frame once, a refusal
included, in the order asked, and keeps the unanswered frames: an answer is for the forum's
oldest frame that names its posts (the forum's frames before that one count as never answered),
and a post's count is taken only if that frame is the post's newest ask and names the ack the
post still has. So a post asked again with a newer ack takes only the answer to its newest ask,
an answer that refuses or leaves a post out holds up no later one, and an answer no waiting
frame names the posts of is dropped: one that comes twice never resets a count that messages
raised since. A frame unanswered after 30 s is given up (a debug line), as is one an answer
passes over, and its posts are asked again, by the account itself once the 30 s are over; a
post given up twice is left for the connection, or until its ack moves. An answer that comes
after its frame was given up is dropped while no other frame names its posts. *Not closed:* if
the post's ack moved and its new ask is waiting by then, the late answer takes that frame and
its count (for the older ack, so too high) stays until the ack moves again. Akari also takes an
answer to come whole, never in parts: a second part would be nobody's.
Nothing in the answer says which frame it is for (no ack, no nonce), only the order does, and
a resume's replay breaks the order: from the connection's loss to RESUMED no answer is taken,
and the frames unanswered at RESUMED are asked again. Afterwards a
MESSAGE_CREATE in a post with a count adds 1 (one replayed by a resume adds nothing), and a
post created while its forum is open (THREAD_CREATE with `newly_created`) starts at 0. Where the
official client's count only follows another session's MESSAGE_ACK (so it drifts upward after
the post was read here), Akari's follows every change of the post's ack: with nothing unread
left the count is 0 and counts up from there, else it is forgotten and the post is asked again
with its new ack; an answer for an ack the post has moved on from is dropped. The counts go
with each READY, and a post's with the post, however it leaves the store. `PostCountsChanged
{ forum_id }` says to read them again: when a count changed, or a read post the user opened
before got a message and now shows "1+".

## Reactions

The shapes are from the code read of canary 671549, not observed; everything but the IDs and
the emoji falls back to a default when it is missing or in another shape.

- MESSAGE_REACTION_ADD and MESSAGE_REACTION_REMOVE
  ([reference](https://docs.discord.food/gateway/gateway-events#message-reaction-add)):
  `channel_id`, `message_id`, `guild_id` (missing in DMs), `user_id`, `emoji` (`id`, `name`,
  `animated`), `type` (0 normal, 1 burst: a super reaction; missing counts as 0) and the
  older `burst` flag. The official client reads `type` and never `burst`; Akari takes either
  to mean a burst reaction. `member`, `message_author_id` and `burst_colors` aren't read.
  Types 2 (a poll vote), 3 (a sound) and later ones change nothing, as no pill shows them: the
  official client drops a sound and every type it doesn't know [225123], and a vote changes
  only its vote count [383233]. It drops a dispatch without `type` too; *Akari:* that one
  counts as 0.
- MESSAGE_REACTION_REMOVE_ALL: `channel_id`, `message_id`, `guild_id`.
- MESSAGE_REACTION_REMOVE_EMOJI: the same and `emoji`; it takes the emoji's normal and burst
  reactions at once.
- MESSAGE_REACTION_ADD_MANY: `channel_id`, `message_id`, `guild_id` and `reactions`, each
  `{users: [user id], emoji}`; a broken entry or user ID is skipped. It replaces
  MESSAGE_REACTION_ADD on busy messages for sessions whose Identify names
  `DEBOUNCE_MESSAGE_REACTIONS` (capability bit 13). Akari's doesn't, so it shouldn't come.
  Nothing in an item names a type, and the official client applies each as a normal reaction.

An emoji is the same as another when both have the same `id`, or neither has one and the
`name`s are the same string; the official client compares no other way (no variation selector
or skin tone is normalized).

**In the store.** A message keeps its reactions (`state::Message::reactions`) as Discord
listed them: per emoji the normal and the burst count and whether the user is in each (`me`,
`me_burst`), from `count_details` (without it `count` is the normal count); an entry that counts
nothing, such as a poll's answers (`count_details.vote`), is left out. `burst_colors` aren't
kept. The dispatches change them as the official client's message record does [383233]:

- An add for an emoji the message has counts up in place; a new emoji goes to the end.
- The user's own add changes nothing when their flag is set, their own removal nothing when
  it is clear: the echo of a click Akari already applied counts once. Other users' events
  never change the user's flags.
- A removal never takes a count below zero, and *Akari:* another user's removal never takes it
  below the user's own reaction (the official client's would, and drops the entry).
- An emoji whose two counts are both 0 leaves the list; when it comes back it is at the end.
- In a DM (not a group DM) the other user's add for an emoji they are already counted for
  changes nothing: they react once.
- MESSAGE_UPDATE never changes reactions (the official client keeps the record's on every
  update); a message that arrives whole again (a page, a refresh) replaces them, with
  `MessageUpdated`.
- A MESSAGE_CREATE or a send's answer for a message the store already holds (a page was ahead
  of the gateway, or the answer came before the echo) has no reactions: the copy it replaces
  (the window's row, a held message, a post's first message) keeps only the user's own, each
  counted once. The gateway sends everyone else's after the create, and the user's own add
  finds its flag set. *Akari:* the official client takes the create whole [596344].

They reach every copy of the message the store holds: the window's row, a live message held
back until its window is refreshed, a thread box's newest message, a forum post's first
message (`Store::post_preview`), the message a viewed thread started from, a pinned message
of the channel's pins list and a row of the recent mentions. Events only for what shows them:
`MessageReactionsChanged { channel_id, message_id }` for the window's row, `PostPreviewChanged`
for a post's first message, `PinsChanged` for the pins list, `MentionsChanged` for the recent
mentions; nothing for a thread box, whose preview shows no reactions, nor
for the starter row of a thread started from the message, which shows none
([message-actions.md](../ui/message-actions.md#a-threads-starter-row)).
`Store::reactions(channel, message)` reads them alone, so a click doesn't read the message
again; a starter row's IDs read none.

A reaction that comes while a page of its channel loads is kept and put over the page, like
edits and deletes. Nothing says whether Discord built the page before or after the reaction,
and a count, unlike an edit, would be wrong applied twice: where the window already had a copy
of the message from this session (a row one of this session's pages brought, or a message that
arrived live, also one held back beside a stale window), that copy counted every reaction since
and the page's copy takes its reactions; else the reaction is applied to the page's copy, which
is right when the page was built first and counts one too many, or one too few for a removal,
when Discord built the page after it: accepted, until the message arrives whole again. The same
holds for a copy from before the session that no page has read again: a stale window's row, a
row above the pages that brought a window back to the present or above a refresh's page, and a
row the disk cache filled in. Each
kept change is put only over the pages whose load was running when it came, so two loads that
overlap never apply it twice. A reaction to the message a thread started from, while the thread's page
loads, isn't replayed onto the copy that page brings.

The user's own click changes the store through these same rules before Discord is asked, and a
refusal undoes it ([reactions.md](reactions.md#the-users-own-reaction)).

`akari-cli read` and `tail` print each message's reactions under it (emoji, count, `*` for
the user's own, the super reactions among them) and what a reply answers, and `tail` prints
every `MessageReactionsChanged` and `ReplyTargetChanged` of its channel as a line of its own.

## Pins

From the code read of canary 671549, not observed:

- CHANNEL_PINS_UPDATE: `channel_id`, `guild_id` and `last_pin_timestamp`, the channel's newest
  pin's time (`null`, missing or anything that isn't a timestamp: none). What Discord sends
  after an unpin isn't known.
- CHANNEL_PINS_ACK: `channel_id`, `timestamp` (the pin time the user acknowledged) and
  `version` (the read states' version). Whether the acking session gets it too isn't known.
- CHANNEL_UPDATE and THREAD_UPDATE carry `last_pin_timestamp` like the channel object: missing
  is unchanged, `null` none.
- Neither changes the pins list itself; the official client's pins store doesn't listen to
  CHANNEL_PINS_UPDATE at all. Akari's list takes its newest pin time for the pin the gateway put
  at the front ([messages.md](messages.md#the-pins-list)).

## Large guilds

The reference says the gateway stops "sending non-stateful events for guilds without a
subscription" once a guild has more members than `large_threshold`, 250 by default
([Identify](https://docs.discord.food/gateway/gateway-events#identify-structure)). Gateway
guilds over the threshold are marked `large`, and `state::Guild::large` exposes the flag. In
practice the line is higher: guilds of up to 75,000 members are subscribed automatically on
connect (discord.py-self), and an observation on 2026-10-15 agrees
([gateway.md](gateway.md#guild-subscriptions)). Akari subscribes every guild with a viewed
channel, like the official client, so live messages arrive in the biggest ones too.

Identify sends `PASSIVE_GUILD_UPDATE_V2` (bit 14), so guilds without a subscription send
[PASSIVE_UPDATE_V2](https://docs.discord.food/gateway/gateway-events#passive-update-v2)
"periodically" instead of CHANNEL_UNREAD_UPDATE, which then comes only for directory
channels. It carries only what changed: `updated_channels` (each channel's `id`,
`last_message_id` and `last_pin_timestamp`), voice states and their members. Akari decodes
`guild_id` and each channel's `id`, `last_message_id` and `last_pin_timestamp` (a broken pin
time is none), skipping a channel entry that doesn't parse, and the store raises those
channels' `last_message_id` and takes a pin time that is there ([read-states.md](read-states.md#pins)).

Observed on 2026-10-15 with akari-cli on a test account:

- Only the account's server over 75,000 members sent PASSIVE_UPDATE_V2, also when Akari had
  sent no op 37 at all. The servers of 250 to 75,000 members sent none.
- With that server's channels marked read just before, it came 4 times in 20 minutes, 4 to 6
  minutes apart, and once in a second run. In an earlier run, with all its channels already
  unread, none came in 10 minutes. So it most likely comes when a channel goes from read to
  unread, not for every message (**unverified**). A channel then gets no further update until
  it has been read again, so the update must never be undone by anything but an ack or READY.
- CHANNEL_UNREAD_UPDATE came twice in a 10-minute run with bit 14 set and not at all in a
  20-minute one, although the account has no directory channels. Where it came from is
  **unverified**.

## Read states

The store keeps READY's channel read states and changes them with MESSAGE_ACK, MESSAGE_CREATE
and the unread updates, and keeps every channel's and guild's badge as it goes; the rules are
in [read-states.md](read-states.md).

## The state store

`akari_core::state::Store` holds an account's state in its own types, and
`akari_core::Account` keeps it current: one background task per account reads the gateway
and applies each event.

- **Reads** are synchronous from any thread and return `Arc` snapshots that later changes
  never touch. The state sits behind a `RwLock`, and UIs read it from their main thread, so
  writes stay short. A READY is converted on a blocking thread and compared with the old
  state under a read lock before the write lock is taken; the old state is dropped after
  the lock is released. A GUILD_CREATE converts its guild before taking the lock. A write
  that holds the lock for more than 4 ms logs a warning with the event's name (never
  payload values); on the test fixtures the longest hold is well under 0.1 ms.
- **Events** (`StoreEvent`) carry the new value for added and updated things, and IDs for
  removed ones; never lists. They are sent while the write lock is held, so they arrive in
  the order of the changes. Each subscriber has an unbounded queue: a subscriber that stops
  reading never holds up the store, and a warning is logged at 10,000 unread events and
  every doubling. Subscribe first, then read: an event may describe a change the read
  already shows, and applying it again is harmless. `Subscription::next_batch` takes up to
  a given number of buffered events at once, so a host across an FFI boundary pays one
  round trip per batch.
- **The account's task** ends the store's subscriptions however it stops. After
  `close()` or a fatal gateway error the connection state is `Closed` with that error; if
  the task panics or the Tokio runtime shuts down first, it is `Closed` with
  `GatewayError::Stopped` and the gateway is closed too.
- **A new session** (READY after a failed resume) is compared with the old state, and only
  the differences become events, followed by `Ready`. A guild that is added, removed or
  goes down implies its channels. RESUMED changes nothing in the state; it only delivers a
  resume's held-back notifications.
- **The disk cache** can fill the store before the first READY (`StoreEvent::Restored`;
  read everything, as after READY). The first READY after that is compared with the
  restored state like a new session, so only real changes become events, but it doesn't
  mark windows stale: windows loaded since the restore are as fresh as READY. A READY that
  arrives before the cache was read wins, and the cached state isn't used. See
  [cache.md](cache.md).
- **Members:** only the current user's, for permissions. **Users:** the DM and group DM
  recipients; message authors are copies sent with each message, and equal copies share
  one allocation.
- **Permissions** for a guild channel or thread follow
  [Permissions](https://docs.discord.food/topics/permissions): owner and `ADMINISTRATOR`
  get everything; otherwise `@everyone` and the member's roles, then the `@everyone`, role
  and member overwrites. Threads use their parent's overwrites, and there `SEND_MESSAGES`
  stands for `SEND_MESSAGES_IN_THREADS`. A timeout leaves only `VIEW_CHANNEL` and
  `READ_MESSAGE_HISTORY`, AutoMod quarantine also `CHANGE_NICKNAME`. Without `VIEW_CHANNEL`
  nothing is left. READY sends channels the user can't see, and the official client hides
  them. DMs and group DMs have no computed permissions; what a message's actions take them to
  grant is in [message-actions.md](../ui/message-actions.md#the-terms).

### Message windows

- `Account::view_channel` gives a channel a window: one contiguous run of messages, at most
  200. At most 10 channels keep one; viewing an eleventh drops the least recently viewed
  window (`MessagesCleared`). Messages for channels without a window aren't kept.
- `latest` means the window ends with the channel's newest message, and only then are live
  messages appended. `oldest` means it starts with the channel's first message.
- Trimming never removes what the user is reading. A live append past the limit drops the
  oldest messages. A batch of older history past the limit drops the newest and sets
  `latest` to false, like Discord's "jump to present"; live messages then wait until newer
  history brings the window back to the present. Every trim emits `MessagesTrimmed`.
- A new session marks every window stale (`MessagesStale`) instead of clearing it, so a UI
  keeps its scroll position, and leaves every pins list and the recent mentions shown but
  `NotLoaded` (`PinsChanged`, `MentionsChanged`), without the rows of authors READY names as
  blocked or ignored.
  Edits and deletes still apply, but new messages are held back until the window is refreshed
  and reconciled, because appending them could leave a gap. `Account` refreshes stale windows
  right after READY; a window that is current again sends `MessagesRefreshed`, also when the
  refresh found nothing new. See [messages.md](messages.md#after-a-new-session).
- A channel's first page can show the cache's copy of the channel while it loads: if the
  copy is read before the page arrives (or the page fails), it fills the empty window as
  stale (`MessagesLoaded`, then `MessagesStale`), and the page then reconciles it like a
  refresh or, when it doesn't reach it, replaces it with the present. A page never waits
  for the disk.
- `MessagesLoaded { first, last }` announces messages added within that ID range: history
  at either end, or messages a refresh filled in between loaded ones. The UI reads the
  window for the range.
- Our own pending and failed messages sit in the window's outbox, after its messages, and
  are never trimmed ([messages.md](messages.md#sending)). A window with an outbox is never
  evicted; the next least recently viewed one goes instead. When its channel goes away
  (deleted, left, or its guild down), the window loses its messages but keeps the outbox,
  so the text can still be retried, discarded or offered to the user again.

### Lists for display

Three reads give lists in the order a UI shows them. They are display rules every app needs,
so they live in the core.

- **`Store::guild_list`**: the server list. The user's own order and folders are in the
  settings proto, which Akari doesn't read yet ([user-settings.md](user-settings.md)).
  Until then the most recently joined guild comes first, where the official client puts a
  newly joined server, then guilds without a known join date, by ID. **Unverified**: where
  the official client puts guilds missing from the user's saved order.
- **`Store::channel_list`**: `display_order`, keeping only channels with `VIEW_CHANNEL`,
  each followed by its listed threads ([Threads](#threads)). A category shows when it holds at least one visible channel; an empty
  category shows when the user can view it, because servers use empty categories as
  dividers. A channel whose permissions can't be computed (for example without the
  current user's member) is hidden. **Unverified**: the category rule; to be compared with
  the official client in the macOS app's manual check. Servers with opt-in channels show
  more channels than the official client, which hides those the user didn't pick
  ([user-settings.md](user-settings.md#opt-in-channels-community-onboarding)).
- **`Store::private_channel_list`**: the DM list. The latest conversation comes first, by
  `last_message_id`, or by the channel's own ID (its creation time) when it has none; ties
  by channel ID, newest first. The official client sorts the same way after the user's
  favorites, which are in the settings proto. Like it, Akari leaves out message requests
  and conversations marked as spam (`is_message_request`, `is_spam` from READY,
  CHANNEL_CREATE and CHANNEL_UPDATE; accepting a request brings the DM back).

Every channel keeps `last_message_id` from READY, CHANNEL_CREATE, CHANNEL_UPDATE and
MESSAGE_CREATE. In forum and media channels it holds the newest post's thread ID, so its
type is a generic snowflake. Only DMs and group DMs report a new value with `ChannelUpdated`,
because their list order depends on it. Guild channels change silently, and a later READY's
diff doesn't report a guild channel whose only change is its last message, so a reconnect
doesn't bring an event for every active channel.

## Open points

- **Previewing (lurking) guilds.** A guild the user previews without joining isn't in
  READY, so its channels aren't in the store, and viewing one does nothing: no window
  events and no subscription. akari-cli's `tail` warns about it.
- **Author nicknames.** Messages keep only their author as Discord sent it. Server
  nicknames will come from a member cache keyed by (guild, user) that resolves display
  names, filled by op 8 member requests and MESSAGE_CREATE's `member`. MESSAGE_CREATE's
  `member` isn't kept until then, so live and loaded messages show the same names.
- **Forum posts' newest messages:** READY threads' and post-data's `most_recent_message`
  aren't read; the official client keeps post-data's but reads it nowhere.
